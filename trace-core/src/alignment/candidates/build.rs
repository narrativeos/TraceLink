use super::*;
use serde_json::{json, Value};

// ============================================================================
// 候选集构建（移植自 candidateSet.js）
// ----------------------------------------------------------------------------
// 匹配预筛的核心候选生成逻辑：keyword ∪ vector ∪ concept + 排序 + 来源归因。
// 向量命中是 prefilter 的 IO 部分，由调用方预计算后以 vector_hit_ids 传入。
// ============================================================================

/// 归一化：小写 + 全角转半角 + 去空白（关键词包含匹配用）
pub fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| {
            let u = c as u32;
            if (0xFF01..=0xFF5E).contains(&u) {
                char::from_u32(u - 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// B5: 字符 2-gram 集合（中文技术文本同义不同词的模糊匹配）
fn char_bigrams(s: &str) -> HashSet<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut set = HashSet::new();
    for i in 0..chars.len().saturating_sub(1) {
        set.insert(format!("{}{}", chars[i], chars[i + 1]));
    }
    set
}

/// 单次 match 调用的候选上限：模型须对每个候选输出一条判定（~70 tokens/条），
/// 候选过多时输出超过 maxTokens 上限 → 流被截断 → tool call 不完整
/// → structuredCall 抛「模型未返回结构化结果」（实测 31 候选需 2284 tokens > 1000 上限）。
/// 排序后截断保留最相关候选；fallback（三路皆空回退全量）场景收益最大。
pub const MAX_CANDIDATES_PER_CALL: usize = 12;

/// 2-gram 包含率：a 的 bigrams 中有多少比例出现在 b 中（方向性）
fn bigram_containment(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let hit = a.iter().filter(|g| b.contains(*g)).count();
    hit as f64 / a.len() as f64
}

/// 条款关键词集合（标题 + keywords + 检测项名/别名/关键词）
pub fn clause_keywords(clause: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |v: String| {
        if !v.is_empty() && !out.iter().any(|x| x == &v) {
            out.push(v);
        }
    };
    if let Some(kws) = clause.get("keywords").and_then(|v| v.as_array()) {
        for k in kws {
            push(norm(k.as_str().unwrap_or("")));
        }
    }
    push(norm(
        clause.get("title").and_then(|v| v.as_str()).unwrap_or(""),
    ));
    if let Some(tr) = clause.get("test_requirement").filter(|v| !v.is_null()) {
        push(norm(
            tr.get("item_name").and_then(|v| v.as_str()).unwrap_or(""),
        ));
        if let Some(aliases) = tr.get("item_aliases").and_then(|v| v.as_array()) {
            for k in aliases {
                push(norm(k.as_str().unwrap_or("")));
            }
        }
        if let Some(kws) = tr.get("keywords").and_then(|v| v.as_array()) {
            for k in kws {
                push(norm(k.as_str().unwrap_or("")));
            }
        }
    }
    out
}

/// 检测项名称（反向包含用）与全文（名称 + 方法，正向包含用）
fn item_name(item: &Value) -> String {
    norm(item.get("name").and_then(|v| v.as_str()).unwrap_or(""))
}
fn item_text(item: &Value) -> String {
    norm(&format!(
        "{} {}",
        item.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        item.get("test_method")
            .and_then(|v| v.as_str())
            .unwrap_or("")
    ))
}

/// P6 Step 3: 多信号融合置信度
///
/// 将四路信号（concept_matched / concept_score / keyword / vector）融合为单一 0.0~1.0 分数。
/// 用于候选排序 + LLM 调用决策（Step 5：高置信跳过 LLM）。
///
/// 规则：
/// - concept_matched（精确 concept_id 共享）→ 1.0（确定性最强）
/// - 否则：取 max(concept_score, keyword_base, vector_base) 作为基础分
/// - 多路命中（≥2 路）→ +0.1 boost（多信号交叉验证增加置信）
/// - 封顶 1.0
pub fn fused_confidence(
    concept_matched: bool,
    concept_score: f64,
    keyword_hit: bool,
    vector_hit: bool,
) -> f64 {
    if concept_matched {
        return 1.0;
    }
    let kw_base = if keyword_hit { 0.4 } else { 0.0 };
    let vec_base = if vector_hit { 0.3 } else { 0.0 };
    let base = concept_score.max(kw_base).max(vec_base);
    let signals = [concept_score > 0.0, keyword_hit, vector_hit]
        .iter()
        .filter(|&&b| b)
        .count();
    if signals >= 2 {
        (base + 0.1).min(1.0)
    } else {
        base
    }
}

/// 构建单条条款的候选集参数（纯函数：无 DB / 无 LLM / 无向量检索）
pub struct ClauseCandidatesParams<'a> {
    /// 条款（clause_id/title/keywords/test_requirement）
    pub clause: &'a Value,
    /// 报告检测项
    pub test_items: &'a [Value],
    /// 向量检索召回的 item_id（调用方预计算）
    pub vector_hit_ids: &'a [String],
    /// 概念索引（build_concept_index 产物；None=快照不可用，概念路降级）
    pub concept_index: Option<&'a ConceptIndex>,
    /// 条款概念映射（build_clause_concept_map 产物）
    pub clause_concept_map: &'a HashMap<String, Vec<String>>,
    /// 检测项概念映射（build_item_concept_map 产物）
    pub item_concept_map: &'a HashMap<String, Vec<String>>,
    /// 概念向量索引（P6 语义 fallback；None=禁用）
    pub concept_vector_index: Option<&'a HashMap<String, Vec<f64>>>,
    /// P6 第一信号：concept_id 精确匹配的检测项 ID 集合（不需要 ConceptIndex）
    pub concept_matched_ids: &'a HashSet<String>,
}

/// 候选集构建结果
pub struct ClauseCandidates {
    pub candidates: Vec<Value>,
    /// 候选来源日志（评测假阴性归因用）：keyword/vector/concept 为各路径命中数，
    /// fallback=true 表示三路皆空、回退全量候选（此时漏配只能是 LLM 判错），
    /// dropped 为候选上限截断数
    pub candidate_source: Value,
    /// per-item 候选来源：「clause_id#item_id」→ { keyword, vector, concept }（UI 溯源 + 评测归因）
    pub item_source: Map<String, Value>,
}

/// 构建单条条款的候选集（keyword ∪ vector ∪ concept，排序 + 来源归因）
pub fn build_clause_candidates(p: &ClauseCandidatesParams<'_>) -> ClauseCandidates {
    let clause_id = p
        .clause
        .get("clause_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let kws = clause_keywords(p.clause);
    // 关键词候选：正向包含（关键词 ⊆ 项全文）+ 反向包含（项名称 ⊆ 关键词，名称 ≥4 字防短词误中）
    // B5: 2-gram 模糊匹配 fallback（中文同义不同词：如"绕组绝缘电阻" vs "绝缘电阻、吸收比"）
    let kw_hits: Vec<&Value> = p
        .test_items
        .iter()
        .filter(|it| {
            let t = item_text(it);
            let n = item_name(it);
            let n_len = n.chars().count();
            // 精确子串匹配（优先）
            if kws
                .iter()
                .any(|k| t.contains(k.as_str()) || (n_len >= 4 && k.contains(n.as_str())))
            {
                return true;
            }
            // 2-gram 模糊匹配（关键词 ≥4 字时启用，包含率 ≥0.6 视为命中）
            let item_bigrams = char_bigrams(&t);
            kws.iter().any(|k| {
                k.chars().count() >= 4 && bigram_containment(&char_bigrams(k), &item_bigrams) >= 0.6
            })
        })
        .collect();
    // 向量语义候选（由调用方预计算的 item_id）
    let vec_hit_set: HashSet<&str> = p.vector_hit_ids.iter().map(|s| s.as_str()).collect();
    let vec_hits: Vec<&Value> = p
        .test_items
        .iter()
        .filter(|it| {
            it.get("item_id")
                .and_then(|v| v.as_str())
                .map(|id| vec_hit_set.contains(id))
                .unwrap_or(false)
        })
        .collect();
    // 概念中介候选（v15 第三路）
    let concept_hits = concept_hits_for_clause(
        p.concept_index,
        p.clause_concept_map,
        p.item_concept_map,
        p.test_items,
        clause_id,
    );
    // P6 第一信号：concept_id 精确匹配（不需要 ConceptIndex，确定性最强）
    let concept_matched_set: HashSet<&str> =
        p.concept_matched_ids.iter().map(|s| s.as_str()).collect();
    let concept_matched_hits: Vec<&Value> = p
        .test_items
        .iter()
        .filter(|it| {
            it.get("item_id")
                .and_then(|v| v.as_str())
                .map(|id| concept_matched_set.contains(id))
                .unwrap_or(false)
        })
        .collect();
    // 概念评分（P2/P6）：用于候选排序；concept_vector_index 提供时启用语义 fallback
    let concept_scores = concept_scores_for_clause(
        p.concept_index,
        p.clause_concept_map,
        p.item_concept_map,
        p.test_items,
        clause_id,
        p.concept_vector_index,
    );
    // 取并集（concept_matched ∪ keyword ∪ vector ∪ concept），保插入序
    // P6：concept_matched 排最前（第一信号），其余路保原有顺序
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for it in concept_matched_hits
        .iter()
        .copied()
        .chain(kw_hits.iter().copied())
        .chain(vec_hits.iter().copied())
        .chain(concept_hits.iter())
    {
        if let Some(id) = it.get("item_id").and_then(|v| v.as_str()) {
            if seen.insert(id.to_string()) {
                candidate_ids.push(id.to_string());
            }
        }
    }
    // 四路皆空 → 回退全量候选（保召回）
    let candidates: Vec<Value> = if candidate_ids.is_empty() {
        p.test_items.to_vec()
    } else {
        let pos: HashMap<&str, usize> = p
            .test_items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| it.get("item_id").and_then(|v| v.as_str()).map(|id| (id, i)))
            .collect();
        candidate_ids
            .iter()
            .filter_map(|id| pos.get(id.as_str()).map(|&i| p.test_items[i].clone()))
            .collect()
    };
    // 候选排序（P6 Step 3）：融合置信度降序（多信号融合 → 单一分数排序）
    let mut candidates = candidates;
    let kw_ids: HashSet<&str> = kw_hits
        .iter()
        .filter_map(|it| it.get("item_id").and_then(|v| v.as_str()))
        .collect();
    let vec_ids: HashSet<&str> = vec_hits
        .iter()
        .filter_map(|it| it.get("item_id").and_then(|v| v.as_str()))
        .collect();
    // 计算每个候选的融合置信度（排序用）
    let conf_of = |id: &str| -> f64 {
        fused_confidence(
            concept_matched_set.contains(id),
            concept_scores.get(id).copied().unwrap_or(0.0),
            kw_ids.contains(id),
            vec_ids.contains(id),
        )
    };
    candidates.sort_by(|a, b| {
        let id_a = a.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
        let id_b = b.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
        let ca = conf_of(id_a);
        let cb = conf_of(id_b);
        cb.partial_cmp(&ca).unwrap_or(std::cmp::Ordering::Equal)
    });
    // 候选上限截断（排序后）：防止输出超 maxTokens 被截断（见 MAX_CANDIDATES_PER_CALL 注释）
    let dropped = candidates.len().saturating_sub(MAX_CANDIDATES_PER_CALL);
    if dropped > 0 {
        candidates.truncate(MAX_CANDIDATES_PER_CALL);
    }
    // per-item 候选来源：记录每个候选项由哪几路命中（concept_matched/keyword/vector/concept），供 UI 溯源 + 评测归因
    let mut src: Map<String, Value> = Map::new();
    let mark = |map: &mut Map<String, Value>, id: &str, key: &str| {
        let entry = map
            .entry(id.to_string())
            .or_insert_with(|| json!({ "concept_matched": false, "keyword": false, "vector": false, "concept": false }));
        entry[key] = json!(true);
    };
    for it in &concept_matched_hits {
        if let Some(id) = it.get("item_id").and_then(|v| v.as_str()) {
            mark(&mut src, id, "concept_matched");
        }
    }
    for it in &kw_hits {
        if let Some(id) = it.get("item_id").and_then(|v| v.as_str()) {
            mark(&mut src, id, "keyword");
        }
    }
    for it in &vec_hits {
        if let Some(id) = it.get("item_id").and_then(|v| v.as_str()) {
            mark(&mut src, id, "vector");
        }
    }
    for it in &concept_hits {
        if let Some(id) = it.get("item_id").and_then(|v| v.as_str()) {
            mark(&mut src, id, "concept");
        }
    }
    // P6 Step 4: 溯源完整化——将融合置信度写入 item_source（自动传播到 match_evidence）
    let mut item_source: Map<String, Value> = Map::new();
    for (id, s) in &src {
        let conf = conf_of(id);
        let mut entry = s.clone();
        if let Some(obj) = entry.as_object_mut() {
            obj.insert("fused_confidence".into(), json!(conf));
        }
        item_source.insert(format!("{clause_id}#{id}"), entry);
    }
    ClauseCandidates {
        candidates,
        candidate_source: json!({
            "concept_matched": concept_matched_hits.len(),
            "keyword": kw_hits.len(),
            "vector": vec_hits.len(),
            "concept": concept_hits.len(),
            "fallback": candidate_ids.is_empty(),
            "dropped": dropped
        }),
        item_source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ==== WP-09 跨语言契约（B1 第三处）=====================================
    // tests/fixtures/prefilter_candidates.json 是唯一事实源，前端克隆件
    // src/utils/candidateSet.js（仅评测可达）由 tests/test-prefilter-contract.mjs
    // 读同一份。收敛前 JS 侧停在 P2/P5（三路 + 概念分排序），Rust 侧已是 P6
    // （四路 concept_matched + 融合置信度排序 + item_source 带 fused_confidence）：
    // 分叉的后果不是「测试挂了」，而是 scripts/eval/run.mjs 的召回率描述了一个
    // 不存在于产品里的预筛器。
    // ========================================================================

    fn contract() -> Value {
        let raw = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../web-ui/tests/fixtures/prefilter_candidates.json"
        ))
        .expect("读取预筛契约 fixture 失败");
        serde_json::from_str(&raw).expect("预筛契约 fixture 不是合法 JSON")
    }

    /// 规范化序列化：对象键排序（键序不承载语义），数组保序（候选顺序正是契约内容）
    fn canon(v: &Value) -> String {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                let body = keys
                    .iter()
                    .map(|k| {
                        format!(
                            "{}:{}",
                            Value::String(k.to_string()),
                            canon(m.get(k.as_str()).unwrap())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{{{body}}}")
            }
            Value::Array(a) => {
                format!("[{}]", a.iter().map(canon).collect::<Vec<_>>().join(","))
            }
            other => other.to_string(),
        }
    }

    fn rows(v: Option<&Value>) -> Vec<Value> {
        v.and_then(|x| x.as_array()).cloned().unwrap_or_default()
    }

    fn strings(v: Option<&Value>) -> Vec<String> {
        rows(v)
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect()
    }

    fn str_field(v: &Value, key: &str) -> String {
        v.get(key)
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    }

    /// 跑一条用例，产出与 fixture `expect` 同形的三段结果
    fn run_case(c: &Value) -> Value {
        let index = ontology_index::build_concept_index(
            &rows(c.get("concepts")),
            &rows(c.get("relations")),
        );
        let clause_concept_map = build_clause_concept_map(&rows(c.get("clauseOnto")));
        let item_concept_map = build_item_concept_map(&rows(c.get("itemOnto")));
        let test_items = rows(c.get("testItems"));
        let vector_hit_ids = strings(c.get("vectorHitIds"));
        let concept_matched_ids: HashSet<String> =
            strings(c.get("conceptMatchedIds")).into_iter().collect();
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: c.get("clause").unwrap_or(&Value::Null),
            test_items: &test_items,
            vector_hit_ids: &vector_hit_ids,
            concept_index: Some(&index),
            clause_concept_map: &clause_concept_map,
            item_concept_map: &item_concept_map,
            concept_vector_index: None,
            concept_matched_ids: &concept_matched_ids,
        });
        let candidate_ids: Vec<String> = built
            .candidates
            .iter()
            .filter_map(|it| it.get("item_id").and_then(|v| v.as_str()).map(String::from))
            .collect();
        json!({
            "candidateIds": candidate_ids,
            "candidateSource": built.candidate_source,
            "itemSource": built.item_source,
        })
    }

    /// 用例与契约的差集（三段全比，空 = 相符）。抽成纯函数是为了能被反向探针
    /// 喂一份改坏的期望——比对器自己坏掉时，本文件所有断言会一起假绿。
    fn diff_cases(cases: &[Value]) -> Vec<String> {
        cases
            .iter()
            .filter(|c| {
                let got = run_case(c);
                let want = c.get("expect").unwrap_or(&Value::Null);
                ["candidateIds", "candidateSource", "itemSource"]
                    .iter()
                    .any(|k| canon(&got[*k]) != canon(&want[*k]))
            })
            .map(|c| str_field(c, "name"))
            .collect()
    }

    fn diff_norm(rows: &[Value]) -> Vec<String> {
        rows.iter()
            .filter(|r| norm(&str_field(r, "input")) != str_field(r, "expect"))
            .map(|r| str_field(r, "input"))
            .collect()
    }

    fn diff_keywords(rows: &[Value]) -> Vec<String> {
        rows.iter()
            .filter(|r| {
                let got = clause_keywords(r.get("clause").unwrap());
                let got: Vec<Value> = got.into_iter().map(Value::String).collect();
                canon(&Value::Array(got)) != canon(r.get("expect").unwrap_or(&Value::Null))
            })
            .map(|r| str_field(r, "name"))
            .collect()
    }

    #[test]
    fn max_candidates_per_call_matches_fixture() {
        let want = contract()["max_candidates_per_call"]
            .as_u64()
            .expect("fixture 必须声明 max_candidates_per_call");
        assert_eq!(
            MAX_CANDIDATES_PER_CALL as u64, want,
            "候选上限只能写在 fixture 里一份：改它要同时改两侧实现"
        );
    }

    #[test]
    fn contract_norm_all_match() {
        let bad = diff_norm(&rows(contract().get("norm")));
        assert!(bad.is_empty(), "norm 与契约不一致: {bad:?}");
    }

    #[test]
    fn contract_clause_keywords_all_match() {
        let bad = diff_keywords(&rows(contract().get("clause_keywords")));
        assert!(bad.is_empty(), "clause_keywords 与契约不一致: {bad:?}");
    }

    #[test]
    fn contract_cases_all_match() {
        let fx = contract();
        let cases = fx["cases"].as_array().expect("cases 必须是数组");
        assert!(cases.len() >= 6, "契约用例数量不应缩水: {}", cases.len());
        let bad = diff_cases(cases);
        assert!(
            bad.is_empty(),
            "build_clause_candidates 与契约不一致: {bad:?}"
        );
    }

    /// 反向探针：故意改坏一份期望，比对器必须只报出那一条。
    #[test]
    fn contract_reverse_probes_fire() {
        let fx = contract();
        let norm_rows_orig = rows(fx.get("norm"));
        let mut norm_rows = norm_rows_orig.clone();
        norm_rows[0]["expect"] = json!("___");
        assert_eq!(
            diff_norm(&norm_rows),
            vec![str_field(&norm_rows_orig[0], "input")],
            "norm 比对器没能报出被改坏的期望"
        );

        let kw_rows_orig = rows(fx.get("clause_keywords"));
        let mut kw_rows = kw_rows_orig.clone();
        kw_rows[1]["expect"] = json!(["___"]);
        assert_eq!(
            diff_keywords(&kw_rows),
            vec![str_field(&kw_rows_orig[1], "name")],
            "关键词比对器没能报出被改坏的期望"
        );

        let cases_orig = fx["cases"].as_array().cloned().unwrap();
        assert!(
            diff_cases(&cases_orig).is_empty(),
            "原样必须全绿，否则下面的探针无意义"
        );

        // 候选顺序被改坏 → 只报该用例
        let mut corrupted = cases_orig.clone();
        let mut reversed = strings(cases_orig[2]["expect"].get("candidateIds"));
        reversed.reverse();
        corrupted[2]["expect"]["candidateIds"] =
            Value::Array(reversed.into_iter().map(Value::String).collect());
        assert_eq!(
            diff_cases(&corrupted),
            vec![str_field(&cases_orig[2], "name")],
            "候选序比对器没能报出被改坏的期望"
        );

        // 融合置信度被改坏 → 只报该用例
        let key = cases_orig[3]["expect"]["itemSource"]
            .as_object()
            .and_then(|m| m.keys().next().cloned())
            .expect("用例 3 应有 item_source 期望");
        let mut corrupted = cases_orig.clone();
        corrupted[3]["expect"]["itemSource"][&key]["fused_confidence"] = json!(0.42);
        assert_eq!(
            diff_cases(&corrupted),
            vec![str_field(&cases_orig[3], "name")],
            "融合置信度比对器没能报出被改坏的期望"
        );
    }

    /// 覆盖面自证：fixture 必须真的含「只有一侧才会写错」的形态。
    #[test]
    fn contract_covers_p6_shapes() {
        let cases = rows(contract().get("cases"));
        let matched_first = cases
            .iter()
            .filter(|c| {
                let ids = strings(c.get("conceptMatchedIds"));
                let cand = strings(c["expect"].get("candidateIds"));
                !ids.is_empty() && cand.first() == ids.first()
            })
            .count();
        let boosted = cases
            .iter()
            .flat_map(|c| {
                c["expect"]["itemSource"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.values().cloned().collect::<Vec<_>>())
            })
            .filter(|v| v["fused_confidence"].as_f64() == Some(0.5))
            .count();
        let fallback = cases
            .iter()
            .filter(|c| c["expect"]["candidateSource"]["fallback"].as_bool() == Some(true))
            .count();
        let truncated = cases
            .iter()
            .filter(|c| {
                c["expect"]["candidateSource"]["dropped"]
                    .as_u64()
                    .unwrap_or(0)
                    > 0
            })
            .count();
        let concept_path = cases
            .iter()
            .filter(|c| !rows(c.get("concepts")).is_empty())
            .count();
        assert!(
            matched_first >= 1,
            "无用例覆盖 concept_matched 第一信号排序"
        );
        assert!(boosted >= 1, "无用例覆盖多信号 +0.1 boost");
        assert!(fallback >= 1, "无用例覆盖四路皆空回退全量");
        assert!(truncated >= 1, "无用例覆盖排序后截断");
        assert!(concept_path >= 1, "无用例覆盖概念中介路（含概念树输入）");
    }
    // 注：原 eval_clone_is_still_under_the_contract 契约测试已移除（WP-1）——它 include_str!
    // 前端克隆件 candidateSet.js + test-prefilter-contract.mjs 校验双侧一致。克隆件已删，
    // Rust 成为候选生成的单一事实来源，该双侧契约不再存在。
}
