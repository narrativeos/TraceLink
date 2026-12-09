// ============================================================================
// 门控（P5-C2c，纯函数，无 LLM）
// ----------------------------------------------------------------------------
// 移植自前端：
//   - utils/standardApplicability.js（标准级门控 + 章节级收窄 getExcludedChapterIds）
//   - utils/chapterGate.js（declared 章节硬门控 getDeclaredChapterExclusions）
//   - data/annotation.js（相关设备组 EQUIPMENT_GROUPS）
//   - utils/conceptCandidates.js（equipmentRelated：设备词并入概念维度）
// 保守原则：仅「明确不适用」时门控；不确定一律放行（门控是优化，非正确性要求）。
// ============================================================================
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

use super::applicability::{
    canonical_equipment_term, clause_is_testable, equipment_terms_from_title, normalize_applies_to,
};
use super::ontology_index::{self, ConceptIndex};
use crate::import::scope::derive_chapter_id;

/// 可排除的「真·设备类型」（白名单）：仅这些设备词触发设备维度排除。
/// 材料（绝缘油）/通用主题（接地装置/二次回路…）不在其中 → 一律放行，
/// 避免误删对多类设备都相关的章节（与 getExcludedChapterIds 同口径）。
fn excludable_equipment() -> HashSet<&'static str> {
    [
        "变压器",
        "电抗器",
        "互感器",
        "组合电器",
        "断路器",
        "套管",
        "绝缘子",
        "电力电缆",
        "电容器",
        "避雷器",
        "发电机",
        "电机",
        "电除尘器",
    ]
    .iter()
    .copied()
    .collect()
}

/// 版本状态归一：吸收 TraceView 自由文本差异（"现行有效"/"现行" → "现行"）
pub fn normalize_version_status(v: &str) -> String {
    let s = v.trim();
    if s.is_empty() {
        return "未知".to_string();
    }
    // 与前端一致：英文词大小写不敏感（/.../i）
    let re = |p: &str| Regex::new(p).unwrap();
    if re(r"(?i)废止|作废|deprecated|repealed|abolished").is_match(s) {
        "废止".to_string()
    } else if re(r"(?i)即将实施|待实施|upcoming|forthcoming").is_match(s) {
        "即将实施".to_string()
    } else if re(r"(?i)现行|有效|current|active|in\s*force").is_match(s) {
        "现行".to_string()
    } else {
        "未知".to_string()
    }
}

/// 全角转半角（\uFF01-\uFF5E → 对应 ASCII）
fn fullwidth_to_halfwidth(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0xFF01..=0xFF5E).contains(&u) {
                char::from_u32(u - 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// 电压范围解析：从 "750kV及以下" / "10kV～500kV" / "110kV" 提取 [min, max]（kV）
/// 只认带 "kv" 后缀的数字（报告变比 "(110±8×1.25%)/10.5" 无 kv → None，不阻塞）
fn parse_voltage_range(s: &str) -> Option<(f64, f64)> {
    if s.is_empty() {
        return None;
    }
    let t = fullwidth_to_halfwidth(&s.to_lowercase());
    let re = Regex::new(r"(\d+(?:\.\d+)?)\s*kv").unwrap();
    // 取捕获组 1（数字部分），与 JS matchAll 取 m[1] 一致
    let nums: Vec<f64> = re
        .captures_iter(&t)
        .filter_map(|m| m.get(1).and_then(|x| x.as_str().parse::<f64>().ok()))
        .collect();
    if nums.is_empty() {
        return None;
    }
    let below = Regex::new(r"及以下|以下").unwrap().is_match(&t);
    let above = Regex::new(r"及以上|以上").unwrap().is_match(&t);
    if nums.len() >= 2 {
        let min = nums.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = nums.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        Some((min, max))
    } else {
        let v = nums[0];
        if below {
            Some((0.0, v))
        } else if above {
            Some((v, f64::INFINITY))
        } else {
            Some((v, v)) // 单值：精确等级
        }
    }
}

/// 报告电压 vs 标准电压范围：有交集=适用；明确无交集=不适用；任一侧无法解析=不阻塞
fn voltage_check(report_voltage: &str, std_voltage_class: &str) -> (bool, Option<String>) {
    let Some(range) = parse_voltage_range(std_voltage_class) else {
        return (true, None);
    };
    let Some(rv) = parse_voltage_range(report_voltage) else {
        return (true, None);
    };
    if rv.1 < range.0 || rv.0 > range.1 {
        let fmt = |a: f64, b: f64| {
            if (a - b).abs() < 1e-9 {
                format!("{a}")
            } else if b.is_infinite() {
                format!("{a}~∞")
            } else {
                format!("{a}~{b}")
            }
        };
        return (
            false,
            Some(format!(
                "报告电压 {}kV 超出标准范围 {}kV",
                fmt(rv.0, rv.1),
                fmt(range.0, range.1)
            )),
        );
    }
    (true, None)
}

/// 上位设备类别词（非具体设备类型）：covers 含此类词时标准覆盖范围广，
/// 设备维度放行（不门控），交由条款级匹配精确判定
fn general_equipment() -> Regex {
    Regex::new(r"电气设备|输变电设备|电气装置|电力设备|变电设备|一次设备|交接试验").unwrap()
}

/// 设备覆盖：报告设备 vs 标准 covers（归一后相等 / 双向包含，≥2 字）
/// 返回 (status: "pass"|"fail", matched, reason)
fn equipment_coverage(
    covers: &[String],
    subject_equipment: &[String],
) -> (String, Vec<String>, String) {
    // 「通用」通配：仅当它是唯一 cover（整本通用）时放行；covers 同时含具体概念时忽略「通用」
    // （LLM 可能把「通用」用作概念树根节点，混入专标 covers 会击穿设备门控），继续设备匹配
    let specific: Vec<&str> = covers
        .iter()
        .map(|s| s.as_str())
        .filter(|c| *c != "通用")
        .collect();
    if specific.is_empty() {
        return ("pass".into(), vec![], "标准整本通用".into());
    }
    let ge = general_equipment();
    if specific.iter().any(|c| ge.is_match(c)) {
        return (
            "pass".into(),
            vec![],
            format!(
                "标准覆盖通用设备类别（{}），设备维度放行",
                specific.join("/")
            ),
        );
    }
    let mut canon_covers: Vec<String> = Vec::new();
    for c in &specific {
        let cc = canonical_equipment_term(c);
        if !canon_covers.contains(&cc) {
            canon_covers.push(cc);
        }
    }
    let mut matched: Vec<String> = Vec::new();
    for eq in subject_equipment {
        let ce = canonical_equipment_term(eq);
        let hit = canon_covers.iter().any(|c| {
            c == &ce
                || (c.chars().count() >= 2
                    && ce.chars().count() >= 2
                    && (c.contains(ce.as_str()) || ce.contains(c.as_str())))
        });
        if hit && !matched.contains(&ce) {
            matched.push(ce);
        }
    }
    if matched.is_empty() {
        let mut subj: Vec<String> = Vec::new();
        for eq in subject_equipment {
            let ce = canonical_equipment_term(eq);
            if !subj.contains(&ce) {
                subj.push(ce);
            }
        }
        return (
            "fail".into(),
            vec![],
            format!(
                "标准覆盖 {}，不含报告设备 {}",
                canon_covers.join("/"),
                subj.join("/")
            ),
        );
    }
    let reason = format!("设备命中 {}", matched.join("/"));
    ("pass".into(), matched, reason)
}
/// 标准级适用性核验（确定性，无 LLM）
/// 返回 { verdict: "applies"|"not_applicable", reasons[], confidence, gated, dimension }
///   gated=false 表示未做门控（无 scope_metadata），调用方应照常走条款级匹配
///   dimension 表示 not_applicable 的判定维度（"version"/"equipment"/"voltage"）
pub fn check_standard_applicability(standard: &Value, report: &Value) -> Value {
    // 0. 版本状态（最高优先级）：废止标准不参与合规判定（即使无 scope_metadata 也排除）
    let version = normalize_version_status(
        standard
            .get("version_status")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    );
    if version == "废止" {
        let raw_version = standard
            .get("version_status")
            .and_then(|v| v.as_str())
            .unwrap_or("废止");
        return serde_json::json!({
            "verdict": "not_applicable",
            "reasons": [format!("标准已废止（{raw_version}），不参与判定")],
            "confidence": "high",
            "gated": true,
            "dimension": "version"
        });
    }
    let Some(scope) = standard.get("scope_metadata").filter(|v| !v.is_null()) else {
        return serde_json::json!({
            "verdict": "applies",
            "reasons": ["无 scope_metadata，跳过标准级门控"],
            "confidence": "low",
            "gated": false,
            "dimension": Value::Null
        });
    };
    let subject = normalize_applies_to(report.get("subject").unwrap_or(&Value::Null));
    let raw = subject.get("适用对象");
    let subject_equipment: Vec<String> = match raw {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    };
    let covers: Vec<String> = scope
        .get("covers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();
    let mut reasons: Vec<String> = Vec::new();
    // 1. 设备覆盖（主信号，硬门控）
    let (status, _matched, eq_reason) = equipment_coverage(&covers, &subject_equipment);
    if status == "fail" {
        return serde_json::json!({
            "verdict": "not_applicable",
            "reasons": [eq_reason],
            "confidence": "high",
            "gated": true,
            "dimension": "equipment"
        });
    }
    reasons.push(eq_reason);
    // 2. 电压等级（次信号，best-effort，解析失败不阻塞）
    let (ok, volt_reason) = voltage_check(
        report
            .get("voltage_class")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
        scope
            .get("voltage_class")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    );
    if !ok {
        let mut all = reasons;
        all.push(volt_reason.unwrap_or_default());
        return serde_json::json!({
            "verdict": "not_applicable",
            "reasons": all,
            "confidence": "medium",
            "gated": true,
            "dimension": "voltage"
        });
    }
    serde_json::json!({
        "verdict": "applies",
        "reasons": reasons,
        "confidence": "high",
        "gated": true,
        "dimension": Value::Null
    })
}

/// 相关设备组（同组设备视为相关，收窄时不互相排除，避免误删相关章节造成假阴性）
/// 例：变压器/电抗器（电抗设备，常同范围）；断路器/组合电器（开关设备）
fn is_related_equipment(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let groups = [["变压器", "电抗器"], ["断路器", "组合电器"]];
    groups.iter().any(|g| g.contains(&a) && g.contains(&b))
}

/// 设备词 → 设备概念 id（kind=equipment）：无对应设备概念 → None（调用方回退硬编码匹配）
pub fn equipment_concept_id(concept_index: Option<&ConceptIndex>, word: &str) -> Option<String> {
    let idx = concept_index?;
    if word.is_empty() {
        return None;
    }
    let c = ontology_index::find_concept(idx, word)?;
    if c.get("kind").and_then(|v| v.as_str()) != Some("equipment") {
        return None;
    }
    c.get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// 设备词相关判定（并入概念维度）：设备词映射为设备概念，概念树匹配（equal/祖先/后代）为主；
/// 概念树映射不全 → 回退硬编码相关设备组 + 字符串包含（保召回下限）。
/// 并集语义：概念树命中 OR 硬编码命中 → 相关（放行）；**永不劣于基线**。
/// 返回 true=相关（放行）/ false=不相关（可排除）。
pub fn equipment_related(
    concept_index: Option<&ConceptIndex>,
    chapter_words: &[String],
    subject_words: &[String],
) -> bool {
    let ch: Vec<String> = chapter_words
        .iter()
        .filter(|w| !w.is_empty())
        .cloned()
        .collect();
    let rep: Vec<String> = subject_words
        .iter()
        .filter(|w| !w.is_empty())
        .cloned()
        .collect();
    if ch.is_empty() || rep.is_empty() {
        return true; // 无设备信号 → 放行（保守，与基线一致）
    }
    // 概念树匹配（主）
    if let Some(idx) = concept_index {
        let ch_ids: Vec<String> = ch
            .iter()
            .filter_map(|w| equipment_concept_id(Some(idx), w))
            .collect();
        let rep_ids: Vec<String> = rep
            .iter()
            .filter_map(|w| equipment_concept_id(Some(idx), w))
            .collect();
        if !ch_ids.is_empty() && !rep_ids.is_empty() {
            let (matched, _) = ontology_index::match_concepts(idx, &ch_ids, &rep_ids);
            if matched {
                return true;
            }
        }
    }
    // 回退：硬编码相关设备组 + 字符串包含（保召回下限；兄弟设备如变压器/电抗器靠此兜底）
    ch.iter().any(|e| {
        rep.iter()
            .any(|s| is_related_equipment(e, s) || e.contains(s.as_str()) || s.contains(e.as_str()))
    })
}
/// 返回应排除的章号集合（deriveChapterId 口径）；报告无设备 / 无明确章节设备信号 → 空集（全放行）
/// concept_index（可选）：概念树索引，提供时设备词经概念树匹配（并入概念维度），否则纯硬编码回退
pub fn get_excluded_chapter_ids(
    standard: &Value,
    report: &Value,
    concept_index: Option<&ConceptIndex>,
) -> HashSet<String> {
    let subject = normalize_applies_to(report.get("subject").unwrap_or(&Value::Null));
    let raw = subject.get("适用对象");
    let subject_equipment: Vec<String> = match raw {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    };
    if subject_equipment.is_empty() {
        return HashSet::new();
    }
    let subject_canon: Vec<String> = subject_equipment
        .iter()
        .map(|s| canonical_equipment_term(s))
        .collect();
    // 按真实章号（deriveChapterId 口径）收集章标题（chapter_title 比条款 title 干净）
    let mut chapter_titles: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(clauses) = standard.get("clauses").and_then(|v| v.as_array()) {
        for c in clauses {
            if !clause_is_testable(c) {
                continue;
            }
            let Some(ch) =
                derive_chapter_id(c.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""))
            else {
                continue;
            };
            if let Some(t) = c.get("chapter_title").and_then(|v| v.as_str()) {
                let set = chapter_titles.entry(ch).or_default();
                if !set.contains(&t.to_string()) {
                    set.push(t.to_string());
                }
            }
        }
    }
    let excl = excludable_equipment();
    let mut excluded = HashSet::new();
    for (ch, titles) in &chapter_titles {
        // 汇总该章所有章标题中的设备词，只认「可排除的真·设备类型」（白名单）
        let mut terms: Vec<String> = Vec::new();
        for t in titles {
            for e in equipment_terms_from_title(t) {
                if !terms.contains(&e) {
                    terms.push(e);
                }
            }
        }
        let specific: Vec<String> = terms
            .into_iter()
            .filter(|e| excl.contains(e.as_str()))
            .collect();
        if specific.is_empty() {
            continue; // 无可排除设备（材料/通用主题）→ 放行
        }
        if !equipment_related(concept_index, &specific, &subject_canon) {
            excluded.insert(ch.clone());
        }
    }
    excluded
}

/// 报告 subject 设备（归一后）
fn subject_equipment_of(report: &Value) -> Vec<String> {
    let subject = normalize_applies_to(report.get("subject").unwrap_or(&Value::Null));
    let raw = subject.get("适用对象");
    let vals: Vec<String> = match raw {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(|s| s.to_string())
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    };
    vals.into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| canonical_equipment_term(&s))
        .collect()
}

/// 章号归一：standard_chapters.chapter_id 来自 TOC 解析（可能损坏，如「10 互感器」→「1-2」），
/// 用条款的 (存储 chapter_id → deriveChapterId) 投票映射归一；映射不到的章号原样返回
fn build_chapter_id_map(clauses: &[Value]) -> HashMap<String, String> {
    // 保插入序（JS Object.entries 顺序；平票时先出现者胜，与 JS 稳定排序一致）
    let mut votes: Vec<(String, std::collections::HashMap<String, u32>)> = Vec::new();
    for c in clauses {
        let stored = c.get("chapter_id").and_then(|v| v.as_str()).unwrap_or("");
        let Some(derived) =
            derive_chapter_id(c.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""))
        else {
            continue;
        };
        if stored.is_empty() {
            continue;
        }
        let idx = votes
            .iter()
            .position(|(s, _)| s == stored)
            .unwrap_or_else(|| {
                votes.push((stored.to_string(), std::collections::HashMap::new()));
                votes.len() - 1
            });
        *votes[idx].1.entry(derived).or_insert(0) += 1;
    }
    let mut map = HashMap::new();
    for (stored, m) in &votes {
        let best = m
            .iter()
            .max_by_key(|(_, n)| *n)
            .map(|(k, _)| k.clone())
            .unwrap_or_default();
        map.insert(stored.clone(), best);
    }
    map
}

/// 语义概念匹配（P6）：两组概念 id 是否存在高相似度（embedding 余弦 ≥ threshold）的配对。
/// 用于概念维度硬排除前的 soft-pass：无显式树连接但语义相近 → 放行（防假阴性）。
/// 无向量索引 → false（保持原硬排除行为，保守）。
fn has_semantic_concept_match(
    vector_index: Option<&HashMap<String, Vec<f64>>>,
    a_ids: &[String],
    b_ids: &[String],
    threshold: f64,
) -> bool {
    let Some(vi) = vector_index else {
        return false;
    };
    a_ids.iter().any(|a| {
        b_ids
            .iter()
            .any(|b| ontology_index::concept_semantic_score(vi, a, b) >= threshold)
    })
}
// ============================================================================
// 章节级硬门控（v15 层级对齐，N2，移植自 utils/chapterGate.js）
// ----------------------------------------------------------------------------
// 对 scope_source='declared'（显式声明适配范围）的章节，判定是否适用于报告，
// 明确不适用 → 硬排除（可审计：chapter_gates 落 unmatched 表 side='chapter'）。
// 两个确定性维度（任一命中即排除）：
//   1. concept   — 章节概念 vs 报告概念，matchConcepts（equal/祖先/后代）无交集 → 排除
//   2. equipment — 章节 scope 文本 + 章标题抽「可排除的真·设备类型」，与报告设备不匹配 → 排除
// 保守原则：仅 declared 章节参与；无声明范围/无概念/无可排除设备词 → 放行。
// ============================================================================

/// 返回应硬排除的 declared 章节列表
/// standard: { chapters: [{chapterId, title, scope, scopeSource, concepts:[{conceptId}]}], clauses }
/// report: { subject, ontologyEntries: [{conceptId, propertyId}] }
/// snapshot: { concepts: [...] }
/// 返回 [{ chapterId, title, dimension: "concept"|"equipment", reason }]
pub fn get_declared_chapter_exclusions(
    standard: &Value,
    report: &Value,
    snapshot: &Value,
    concept_vector_index: Option<&HashMap<String, Vec<f64>>>,
) -> Vec<Value> {
    let Some(chapters) = standard
        .get("chapters")
        .and_then(|v| v.as_array())
        .filter(|v| !v.is_empty())
    else {
        return Vec::new();
    };
    let subject_canon = subject_equipment_of(report);
    // 报告概念集：ontologyEntries 中无 propertyId 的条目（纯概念，非属性）
    let rep_concept_ids: Vec<String> = report
        .get("ontologyEntries")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|e| {
            e.get("propertyId")
                .map(|v| v.is_null() || v.as_str().map(|s| s.is_empty()).unwrap_or(true))
                .unwrap_or(true)
        })
        .filter_map(|e| e.get("conceptId").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    let concepts: Vec<Value> = snapshot
        .get("concepts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let index = ontology_index::build_concept_index(&concepts, &[]);
    let concept_name = |ids: &[String]| -> String {
        let mut seen: Vec<&str> = Vec::new();
        ids.iter()
            .filter_map(|id| {
                if seen.contains(&id.as_str()) {
                    return None;
                }
                seen.push(id);
                Some(
                    index
                        .by_id
                        .get(id)
                        .and_then(|c| c.get("name").and_then(|v| v.as_str()))
                        .unwrap_or(id.as_str()),
                )
            })
            .collect::<Vec<_>>()
            .join("/")
    };
    let clauses: Vec<Value> = standard
        .get("clauses")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let ch_map = build_chapter_id_map(&clauses);
    let excl = excludable_equipment();

    let mut excluded: Vec<Value> = Vec::new();
    for ch in chapters {
        if ch.get("scopeSource").and_then(|v| v.as_str()) != Some("declared") {
            continue; // 仅显式声明范围的章节参与硬门控
        }
        let raw_ch_id = ch.get("chapterId").and_then(|v| v.as_str()).unwrap_or("");
        let chapter_id = ch_map
            .get(raw_ch_id)
            .cloned()
            .unwrap_or_else(|| raw_ch_id.to_string());
        let ch_concept_ids: Vec<String> = ch
            .get("concepts")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|e| e.get("conceptId").and_then(|v| v.as_str()))
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
        // 1. 概念维度：章节有概念 && 报告有概念 && 无交集（含祖孙关系）→ 排除
        if !ch_concept_ids.is_empty() && !rep_concept_ids.is_empty() {
            let (matched, _) =
                ontology_index::match_concepts(&index, &ch_concept_ids, &rep_concept_ids);
            if !matched
                && !has_semantic_concept_match(
                    concept_vector_index,
                    &ch_concept_ids,
                    &rep_concept_ids,
                    0.75,
                )
            {
                excluded.push(serde_json::json!({
                    "chapterId": chapter_id,
                    "title": ch.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                    "dimension": "concept",
                    "reason": format!(
                        "章节声明范围概念「{}」与报告概念「{}」无交集",
                        concept_name(&ch_concept_ids),
                        concept_name(&rep_concept_ids)
                    )
                }));
                continue;
            }
        }
        // 2. 设备词维度：章节 scope/标题含可排除设备 && 与报告设备不匹配 → 排除
        if !subject_canon.is_empty() {
            let mut terms: Vec<String> = Vec::new();
            for t in [
                ch.get("scope").and_then(|v| v.as_str()).unwrap_or(""),
                ch.get("title").and_then(|v| v.as_str()).unwrap_or(""),
            ] {
                for e in equipment_terms_from_title(t) {
                    if !terms.contains(&e) {
                        terms.push(e);
                    }
                }
            }
            let specific: Vec<String> = terms
                .into_iter()
                .filter(|e| excl.contains(e.as_str()))
                .collect();
            if !specific.is_empty() && !equipment_related(Some(&index), &specific, &subject_canon) {
                let mut subj: Vec<&str> = Vec::new();
                for s in &subject_canon {
                    if !subj.contains(&s.as_str()) {
                        subj.push(s);
                    }
                }
                excluded.push(serde_json::json!({
                    "chapterId": chapter_id,
                    "title": ch.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                    "dimension": "equipment",
                    "reason": format!(
                        "章节范围指向「{}」，与报告设备「{}」不匹配",
                        specific.join("/"),
                        subj.join("/")
                    )
                }));
            }
        }
    }
    excluded
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_status_normalize() {
        assert_eq!(normalize_version_status("现行有效"), "现行");
        assert_eq!(normalize_version_status("已废止"), "废止");
        assert_eq!(normalize_version_status("Repealed"), "废止");
        assert_eq!(normalize_version_status("即将实施"), "即将实施");
        assert_eq!(normalize_version_status(""), "未知");
        assert_eq!(normalize_version_status("in force"), "现行");
    }

    #[test]
    fn voltage_range_parse_and_check() {
        assert_eq!(parse_voltage_range("750kV及以下"), Some((0.0, 750.0)));
        assert_eq!(parse_voltage_range("10kV～500kV"), Some((10.0, 500.0)));
        assert_eq!(parse_voltage_range("110kV"), Some((110.0, 110.0)));
        assert_eq!(parse_voltage_range("(110±8×1.25%)/10.5"), None); // 无 kv 后缀
        assert!(voltage_check("110kV", "750kV及以下").0);
        assert!(!voltage_check("1000kV", "750kV及以下").0);
        assert!(voltage_check("无法解析", "750kV及以下").0); // 不阻塞
    }

    #[test]
    fn standard_gating_version_and_equipment() {
        let report = serde_json::json!({ "subject": { "适用对象": "变压器" } });
        // 废止 → 最高优先级排除
        let std = serde_json::json!({ "version_status": "已废止" });
        let r = check_standard_applicability(&std, &report);
        assert_eq!(r["verdict"], "not_applicable");
        assert_eq!(r["dimension"], "version");
        // 设备不覆盖
        let std = serde_json::json!({
            "version_status": "现行",
            "scope_metadata": { "covers": ["断路器"], "voltage_class": "750kV及以下" }
        });
        let r = check_standard_applicability(&std, &report);
        assert_eq!(r["verdict"], "not_applicable");
        assert_eq!(r["dimension"], "equipment");
        // 设备命中 + 电压超范围
        let std = serde_json::json!({
            "version_status": "现行",
            "scope_metadata": { "covers": ["变压器"], "voltage_class": "35kV及以下" }
        });
        let report =
            serde_json::json!({ "subject": { "适用对象": "变压器" }, "voltage_class": "220kV" });
        let r = check_standard_applicability(&std, &report);
        assert_eq!(r["verdict"], "not_applicable");
        assert_eq!(r["dimension"], "voltage");
        // 全通过
        let std = serde_json::json!({
            "version_status": "现行",
            "scope_metadata": { "covers": ["变压器"], "voltage_class": "750kV及以下" }
        });
        let r = check_standard_applicability(&std, &report);
        assert_eq!(r["verdict"], "applies");
        assert_eq!(r["gated"], true);
        // 无 scope_metadata → 跳过门控
        let r = check_standard_applicability(&serde_json::json!({}), &report);
        assert_eq!(r["verdict"], "applies");
        assert_eq!(r["gated"], false);
    }
    #[test]
    fn generic_cover_wildcard_only_when_sole() {
        // 「通用」混入具体概念（LLM 用作概念树根节点）→ 设备门控仍生效
        let std = serde_json::json!({
            "version_status": "现行",
            "scope_metadata": { "covers": ["通用", "油浸式变压器（电抗器）", "验收工作"] }
        });
        let report = serde_json::json!({ "subject": { "适用对象": "断路器" } });
        let r = check_standard_applicability(&std, &report);
        assert_eq!(r["verdict"], "not_applicable");
        assert_eq!(r["dimension"], "equipment");
        // 主变报告 → 变压器 ⊂ 油浸式变压器（电抗器）→ 放行
        let report = serde_json::json!({ "subject": { "适用对象": "主变" } });
        let r = check_standard_applicability(&std, &report);
        assert_eq!(r["verdict"], "applies");
        // 「通用」为唯一 cover → 整本通用放行
        let std = serde_json::json!({
            "version_status": "现行",
            "scope_metadata": { "covers": ["通用"] }
        });
        let report = serde_json::json!({ "subject": { "适用对象": "断路器" } });
        let r = check_standard_applicability(&std, &report);
        assert_eq!(r["verdict"], "applies");
    }

    #[test]
    fn excluded_chapter_ids_by_equipment() {
        let report = serde_json::json!({ "subject": { "适用对象": "变压器" } });
        let std = serde_json::json!({
            "clauses": [
                { "clause_id": "5.1", "is_testable_item": 1, "chapter_title": "互感器试验" },
                { "clause_id": "6.1", "is_testable_item": 1, "chapter_title": "变压器试验" },
                { "clause_id": "7.1", "is_testable_item": 1, "chapter_title": "绝缘油试验" },
                { "clause_id": "8.1", "is_testable_item": 0, "chapter_title": "断路器试验" }
            ]
        });
        let excluded = get_excluded_chapter_ids(&std, &report, None);
        assert!(excluded.contains("5"), "互感器章应排除");
        assert!(!excluded.contains("6"), "变压器章保留");
        assert!(!excluded.contains("7"), "绝缘油（材料）放行");
        assert!(!excluded.contains("8"), "非可测条款不参与");
        // 报告无设备 → 全放行
        let excluded = get_excluded_chapter_ids(&std, &serde_json::json!({}), None);
        assert!(excluded.is_empty());
    }

    #[test]
    fn related_equipment_group_not_excluded() {
        // 变压器/电抗器同组：电抗器章对变压器报告不互斥
        let report = serde_json::json!({ "subject": { "适用对象": "变压器" } });
        let std = serde_json::json!({
            "clauses": [
                { "clause_id": "9.1", "is_testable_item": 1, "chapter_title": "电抗器试验" }
            ]
        });
        let excluded = get_excluded_chapter_ids(&std, &report, None);
        assert!(excluded.is_empty(), "同组设备不互斥");
    }

    #[test]
    fn declared_chapter_exclusions() {
        let snapshot = serde_json::json!({
            "concepts": [
                { "id": "c-tf", "name": "变压器" },
                { "id": "c-ct", "name": "互感器" }
            ]
        });
        let report = serde_json::json!({
            "subject": { "适用对象": "变压器" },
            "ontologyEntries": [
                { "conceptId": "c-tf" },
                { "conceptId": "c-x", "propertyId": "p-voltage" }
            ]
        });
        let std = serde_json::json!({
            "chapters": [
                { "chapterId": "5", "title": "互感器", "scopeSource": "declared", "concepts": [{ "conceptId": "c-ct" }] },
                { "chapterId": "6", "title": "变压器", "scopeSource": "declared", "concepts": [{ "conceptId": "c-tf" }] },
                { "chapterId": "7", "title": "绝缘油", "scopeSource": "inherited", "concepts": [] }
            ],
            "clauses": []
        });
        let excluded = get_declared_chapter_exclusions(&std, &report, &snapshot, None);
        assert_eq!(excluded.len(), 1);
        assert_eq!(excluded[0]["chapterId"], "5");
        assert_eq!(excluded[0]["dimension"], "concept");
        assert!(excluded[0]["reason"].as_str().unwrap().contains("无交集"));
    }

    #[test]
    fn declared_chapter_equipment_dimension() {
        let snapshot = serde_json::json!({ "concepts": [] });
        let report = serde_json::json!({ "subject": { "适用对象": "变压器" } });
        let std = serde_json::json!({
            "chapters": [
                { "chapterId": "10", "title": "电力电缆", "scopeSource": "declared", "scope": "适用于电力电缆", "concepts": [] }
            ],
            "clauses": []
        });
        let excluded = get_declared_chapter_exclusions(&std, &report, &snapshot, None);
        assert_eq!(excluded.len(), 1);
        assert_eq!(excluded[0]["dimension"], "equipment");
        assert!(excluded[0]["reason"].as_str().unwrap().contains("电力电缆"));
    }
}
