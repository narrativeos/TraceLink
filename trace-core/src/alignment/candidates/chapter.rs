use super::*;
use crate::import::scope::derive_chapter_id;
use serde_json::{json, Value};

// ============================================================================
// prefilter 纯核心（移植自 matchingGraph.js prefilter 纯部分 + annotation.js）
// ----------------------------------------------------------------------------
// 纯代码预筛：适用性判定（章级+条款级三层合并 + 词表归一）+ 关键词双向包含
// + 向量语义候选 + 概念中介候选；无候选时回退全量候选（保召回）。
// IO 部分（embedding 生成 / 向量检索 / 本体快照 / 复核负例）由调用方预计算后传入。
// ============================================================================

/// 章级范围的来源（决定「报告缺该维度时它还配不配拦条款」）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScopeSource {
    /// 该章 ≥3 条已标注条款的众数（人工/LLM 逐条标注的聚合，有依据）
    Annotated,
    /// 纯章标题正则兜底猜出来的（路2）：标题里有设备词 ≠ 这章只管该设备
    TitleInferred,
}

/// 章级适用对象推导结果：范围表 + 每个章号的来源
#[derive(Default)]
pub struct ChapterScope {
    pub meta: Map<String, Value>,
    sources: HashMap<String, ScopeSource>,
}

impl ChapterScope {
    pub fn get(&self, chapter_id: &str) -> Option<&Value> {
        self.meta.get(chapter_id)
    }

    pub fn source(&self, chapter_id: &str) -> Option<ScopeSource> {
        self.sources.get(chapter_id).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.meta.is_empty()
    }

    pub fn len(&self) -> usize {
        self.meta.len()
    }

    /// 撤掉纯标题推导的章级范围（只保留有标注依据的）。
    /// 报告在某维度没有任何信号时调用：缺元数据不是「不适用」的证据。
    pub fn drop_title_inferred(&mut self) {
        let guess: Vec<String> = self
            .meta
            .keys()
            .filter(|ch| self.source(ch) == Some(ScopeSource::TitleInferred))
            .cloned()
            .collect();
        for ch in guess {
            self.meta.remove(&ch);
        }
    }

    /// 报告在 `dim` 上给不出具体值（缺键 / 空 / 「通用」）⇒ 猜出来的章级范围不设限。
    /// 章节硬门控对同一条件本来就是放行（gating.rs「无 subject 设备 → 整体跳过」，
    /// golden case-chapter-no-subject-pass），条款级这一侧过去却把整章判成不适用，
    /// 两个门控方向相反 ⇒ 报告少写一个字段就能让一章条款静默消失。
    pub fn relax_without_subject_signal(&mut self, subject: &Value, dim: &str) {
        if subject_signal(subject, dim).is_none() {
            self.drop_title_inferred();
        }
    }

    fn insert(&mut self, chapter_id: String, scope: Value, source: ScopeSource) {
        self.sources.insert(chapter_id.clone(), source);
        self.meta.insert(chapter_id, scope);
    }
}

/// 报告在某维度上的有效信号：非空且不是「通用」通配 → Some(原值)
/// 归一后的 subject 值可能是字符串或数组（normalize_applies_to 视来源而定）
fn subject_signal<'a>(subject: &'a Value, dim: &str) -> Option<&'a Value> {
    fn meaningful(v: &Value) -> bool {
        match v {
            Value::String(s) => !s.trim().is_empty() && s != "通用",
            Value::Array(a) => a.iter().any(meaningful),
            Value::Null => false,
            _ => true,
        }
    }
    subject.get(dim).filter(|v| meaningful(v))
}

/// 章级适用对象推导（移植自 annotation.js deriveChapterScope）
/// 章号从 clause_id 反推（derive_chapter_id，可靠；存储 chapter_id 可能损坏）。
/// 两路推导，取并（路1 优先）：
///   1. 条款标注聚合：该章具体「适用对象」标注 ≥3 条且众数占比 ≥60% → 采纳众数
///   2. 标题兜底：未推导出的章，若章标题含设备词 → 从标题推导（抓稀疏标注的专章）
///
/// 设备专章里被懒标「通用」/未标注的条款，经三层合并继承章级范围（防对无关设备放行）。
/// 路2 的结论记为 `TitleInferred`：报告未声明适用对象时不得拿它拦条款（见 prefilter）。
pub fn derive_chapter_scope(clauses: &[Value]) -> ChapterScope {
    let mut by_chapter: Vec<(String, Vec<String>)> = Vec::new();
    // chapter_id → [(标题, 次数)]（保插入序，平票时先出现者胜，与 JS 稳定排序一致）
    let mut chapter_title_votes: Vec<(String, Vec<(String, u32)>)> = Vec::new();
    // chapter_id → 章标题条款的标题（权威，优先于投票）
    let mut chapter_heading_title: HashMap<String, String> = HashMap::new();
    for c in clauses {
        let clause_id = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
        let Some(ch) = derive_chapter_id(clause_id) else {
            continue;
        };
        if let Some(ct) = c
            .get("chapter_title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            // 众数投票（抗 -2 重复条款标题错配污染）
            if let Some((_, votes)) = chapter_title_votes.iter_mut().find(|(k, _)| *k == ch) {
                if let Some(v) = votes.iter_mut().find(|(t, _)| t == ct) {
                    v.1 += 1;
                } else {
                    votes.push((ct.to_string(), 1));
                }
            } else {
                chapter_title_votes.push((ch.clone(), vec![(ct.to_string(), 1)]));
            }
            // 章标题条款：clause_id 去重号后 == 章号（如 "10"、"11"、"10-2"）→ 其标题最权威
            let base = clause_id
                .rsplit_once('-')
                .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
                .map(|(b, _)| b)
                .unwrap_or(clause_id);
            if base == ch {
                chapter_heading_title.insert(ch.clone(), ct.to_string());
            }
        }
        let Some(v) = c
            .get("applies_to")
            .and_then(|o| o.get("适用对象"))
            .filter(|v| !v.is_null())
        else {
            continue;
        };
        let vals: Vec<String> = match v {
            Value::Array(arr) => arr
                .iter()
                .filter_map(|x| x.as_str())
                .filter(|s| !s.is_empty() && *s != "通用")
                .map(|s| s.to_string())
                .collect(),
            Value::String(s) if !s.is_empty() && s != "通用" => vec![s.clone()],
            _ => continue,
        };
        if vals.is_empty() {
            continue;
        }
        if let Some((_, existing)) = by_chapter.iter_mut().find(|(k, _)| *k == ch) {
            existing.extend(vals);
        } else {
            by_chapter.push((ch, vals));
        }
    }
    let mut out = ChapterScope::default();
    // 路1：条款标注聚合
    for (ch, vals) in &by_chapter {
        let mut freq: Vec<(String, u32)> = Vec::new();
        for v in vals {
            if let Some(e) = freq.iter_mut().find(|(k, _)| k == v) {
                e.1 += 1;
            } else {
                freq.push((v.clone(), 1));
            }
        }
        // 按次数降序稳定排序（JS sort 稳定：平票 → 先出现者胜）
        freq.sort_by_key(|a| std::cmp::Reverse(a.1));
        let (top, top_count) = &freq[0];
        if vals.len() >= 3 && (*top_count as f64) / (vals.len() as f64) >= 0.6 {
            out.insert(
                ch.clone(),
                json!({ "适用对象": [top] }),
                ScopeSource::Annotated,
            );
        }
    }
    // 路2：标题兜底（未推导出的章，章标题条款优先，否则众数标题；含设备词则推导）
    for (ch, votes) in &chapter_title_votes {
        if out.get(ch).is_some() {
            continue;
        }
        let top_title = chapter_heading_title.get(ch).cloned().or_else(|| {
            let mut v: Vec<(&String, &u32)> = votes.iter().map(|(k, c)| (k, c)).collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            v.into_iter().next().map(|(k, _)| k.clone())
        });
        let Some(top_title) = top_title else {
            continue;
        };
        let Some(canon) = equipment_terms_from_title(&top_title).into_iter().next() else {
            continue;
        };
        out.insert(
            ch.clone(),
            json!({ "适用对象": [canon] }),
            ScopeSource::TitleInferred,
        );
    }
    out
}

/// 值是否「通用」（通配）：字符串 "通用" 或全元素为 "通用" 的数组
fn is_gen_val(v: &Value) -> bool {
    if v == &Value::String("通用".into()) {
        return true;
    }
    if let Value::Array(arr) = v {
        return !arr.is_empty() && arr.iter().all(|x| x == &Value::String("通用".into()));
    }
    false
}

/// 条款有效元数据（移植自 prefilter effectiveMeta）：
/// 章级 ← 条款级（三层合并，「通用」不覆盖上级）+ 章级范围 union 进条款 applies_to（只增不减，保召回）+ 归一。
/// 子部件条款（套管/有载调压）的 applies_to 是子部件，会覆盖章级整机范围，
/// 导致整机报告（subject=变压器）匹配不上子部件条款 → 假阴性。
/// 故把章级范围 union 进条款 applies_to（假阳性由匹配 LLM 过滤）。
pub fn effective_meta(clause: &Value, chapter_scope: &Map<String, Value>) -> Value {
    let clause_id = clause
        .get("clause_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let ch_id = derive_chapter_id(clause_id).unwrap_or_default();
    let ch_scope = chapter_scope
        .get(&ch_id)
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    let cl_applies = clause.get("applies_to").cloned().unwrap_or(Value::Null);
    let mut merged = merge_applies_to(&Value::Object(Map::new()), &ch_scope, &cl_applies);
    // 章级范围 union 进条款 applies_to（只增不减，保召回）
    if let Some(ch_map) = ch_scope.as_object() {
        let mut merged_map = merged.as_object().cloned().unwrap_or_default();
        for (dim, ch_val) in ch_map {
            if is_gen_val(ch_val) {
                continue;
            }
            match merged_map.get(dim) {
                None => {
                    merged_map.insert(dim.clone(), ch_val.clone());
                }
                Some(m_val) => {
                    let a: Vec<Value> = match m_val {
                        Value::Array(arr) => arr.clone(),
                        other => vec![other.clone()],
                    };
                    let b: Vec<Value> = match ch_val {
                        Value::Array(arr) => arr.clone(),
                        other => vec![other.clone()],
                    };
                    let mut union = a;
                    for v in b {
                        if !union.contains(&v) {
                            union.push(v);
                        }
                    }
                    merged_map.insert(dim.clone(), Value::Array(union));
                }
            }
        }
        merged = Value::Object(merged_map);
    }
    normalize_applies_to(&merged)
}

/// 章节级虚拟条款（v19）：test_mode='chapter' 的章节整体作为一个"可检单元"参与匹配
/// 构建虚拟条款：clause_id='CH:<章号>'，title=章标题，keywords=章内条款标题词
/// 注意：键约定与 JS 源码一致（test_mode/is_testable 蛇形）；真实 DB 章节数据为
/// camelCase（testMode/isTestable），故该路径在前端与 Rust 当前均不激活（保持行为一致）。
pub fn build_chapter_virtual_clauses(standard: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let chapters = standard
        .get("chapters")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let clauses = standard
        .get("clauses")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for ch in &chapters {
        if ch.get("test_mode").and_then(|v| v.as_str()) != Some("chapter") {
            continue;
        }
        let is_testable = ch.get("is_testable").map(|v| match v {
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
            _ => false,
        }) == Some(true);
        if !is_testable {
            continue;
        }
        let chapter_id = ch.get("chapterId").and_then(|v| v.as_str()).unwrap_or("");
        // 从该章条款提取关键词（标题词）
        let kws: Vec<String> = clauses
            .iter()
            .filter(|c| {
                let stored = c
                    .get("chapter_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty());
                let derived =
                    derive_chapter_id(c.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""));
                stored.or(derived.as_deref()) == Some(chapter_id)
            })
            .filter_map(|c| {
                c.get("title")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
            })
            .take(10)
            .collect();
        let title = ch
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(chapter_id);
        let content = ch
            .get("intro")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(300)
            .collect::<String>();
        let mut obj = Map::new();
        obj.insert("clause_id".into(), json!(format!("CH:{chapter_id}")));
        obj.insert("title".into(), json!(title));
        obj.insert("content".into(), json!(content));
        obj.insert("is_testable_item".into(), json!(1));
        obj.insert(
            "keywords".into(),
            Value::Array(kws.into_iter().map(Value::String).collect()),
        );
        if let Some(scope) = ch
            .get("scope")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            obj.insert("applies_to".into(), json!({ "适用对象": scope }));
        }
        obj.insert("_isChapterVirtual".into(), json!(true));
        obj.insert("_chapterId".into(), json!(chapter_id));
        out.push(Value::Object(obj));
    }
    out
}
