// ============================================================================
// 概念中介候选 + 候选集构建 + prefilter 纯核心（P5-C2c，纯函数）
// ----------------------------------------------------------------------------
// 移植自前端：
//   - utils/conceptCandidates.js（概念中介候选 + 条款级本体判定）
//   - utils/candidateSet.js（候选集构建：keyword ∪ vector ∪ concept + 排序 + 来源归因）
//   - llm/graphs/matchingGraph.js prefilter 纯部分（适用性门控 + 候选生成）
//   - data/annotation.js deriveChapterScope（章级适用对象推导）
// IO 部分（embedding 生成 / 向量检索 / 本体快照加载 / 复核负例）由调用方预计算后
// 以参数传入（与 candidateSet.js 的 vectorHitIds 约定一致），本模块零 DB / 零 LLM。
// ============================================================================
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

pub use super::applicability::{
    applicability_reason, clause_is_testable, equipment_terms_from_title, is_applicable,
    merge_applies_to, normalize_applies_to,
};
pub use super::ontology_index::{self, ConceptIndex};
pub use super::test_item::{concept_matched_pairs, from_clause, from_item};

pub mod build;
pub mod chapter;
pub mod concepts;

pub use build::*;
pub use chapter::*;
pub use concepts::*;

pub struct PrefilterInput<'a> {
    pub standard: &'a Value,
    pub report: &'a Value,
    /// clause_id → 向量检索召回的 item_id（调用方预计算：embedding + 向量检索）
    pub clause_vector_hits: &'a HashMap<String, Vec<String>>,
    /// 概念索引（build_concept_index 产物；None=快照不可用，概念路静默降级）
    pub concept_index: Option<&'a ConceptIndex>,
    /// 概念向量索引（P6 语义 fallback；None=禁用）
    pub concept_vector_index: Option<&'a HashMap<String, Vec<f64>>>,
    /// clause_id → 复核驳回的 item_id（A2 方向1 v2，候选集排除抑制假阳性）
    pub negative_item_ids: &'a HashMap<String, HashSet<String>>,
}

/// prefilter 结果：{ pairs, skipped, itemSource }（与 JS prefilter 返回一致）
pub struct PrefilterResult {
    /// 匹配对：[{ clause, candidates, conceptCtx, applicability, candidate_source }]
    pub pairs: Vec<Value>,
    /// 跳过条款：[{ clause_id, reason }]
    pub skipped: Vec<Value>,
    /// per-item 候选来源：「clause_id#item_id」→ { keyword, vector, concept }（UI 溯源用）
    pub item_source: Map<String, Value>,
}

/// 纯代码预筛：适用性判定（章级+条款级三层合并 + 词表归一）+ 关键词双向包含
/// + 向量语义候选 + 概念中介候选；无候选时回退全量候选（保召回）
pub fn prefilter(p: &PrefilterInput<'_>) -> PrefilterResult {
    // 词表归一：吸收 LLM 自由文本差异（条款「电力变压器」vs 报告「主变」→ 均归一「变压器」）
    let subject = normalize_applies_to(p.report.get("subject").unwrap_or(&Value::Null));
    let clauses = p
        .standard
        .get("clauses")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    // 章级适用对象（由条款标注推导）：设备专章里被懒标「通用」/未标注的条款继承章级范围
    let mut chapter_scope = derive_chapter_scope(&clauses);
    // 报告给不出设备（缺键/空/通用）⇒ 纯标题猜出来的章级范围不参与拦截（WP-09c）
    chapter_scope.relax_without_subject_signal(&subject, "适用对象");
    // 合并：真实可检条款 + 章节虚拟条款
    let virtual_clauses = build_chapter_virtual_clauses(p.standard);
    let all_matchable: Vec<Value> = clauses
        .iter()
        .filter(|c| clause_is_testable(c))
        .cloned()
        .chain(virtual_clauses)
        .collect();

    // 概念中介候选（v15）：条款级标引（L4 clauseOnto）vs 检测项级标引（L5 itemOnto）
    let clause_onto = p
        .standard
        .get("clauseOnto")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let item_onto = p
        .report
        .get("itemOnto")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let clause_concept_map = build_clause_concept_map(&clause_onto);
    let item_concept_map = build_item_concept_map(&item_onto);
    // P4c P1 条款级本体判定：报告概念集（L5 itemOnto ∪ 报告级 ontologyEntries），循环外算一次
    let ontology_entries: Vec<Value> = p
        .report
        .get("ontologyEntries")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let report_concept_ids = collect_report_concept_ids(&item_onto, &ontology_entries);
    let test_items = p
        .report
        .get("test_items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    // P6 第一信号：归一到 TestItem 规范模型 → concept_matched_pairs（不需要 ConceptIndex）
    let clause_tis: Vec<super::test_item::TestItem> = all_matchable
        .iter()
        .map(|c| from_clause(c, Some(&clause_concept_map)))
        .collect();
    let item_tis: Vec<super::test_item::TestItem> = test_items
        .iter()
        .map(|i| from_item(i, Some(&item_concept_map)))
        .collect();
    let matched_pairs = concept_matched_pairs(&clause_tis, &item_tis);
    // clause_id → HashSet<item_id>（P6 高置信候选集）
    let mut concept_matched_map: HashMap<String, HashSet<String>> = HashMap::new();
    for (cid, iid) in &matched_pairs {
        concept_matched_map
            .entry(cid.clone())
            .or_default()
            .insert(iid.clone());
    }
    let empty_set: HashSet<String> = HashSet::new();

    let mut pairs: Vec<Value> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut item_source: Map<String, Value> = Map::new();

    for clause in &all_matchable {
        if !clause_is_testable(clause) {
            continue;
        }
        let is_virtual = clause
            .get("_isChapterVirtual")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let meta = if is_virtual {
            clause
                .get("applies_to")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or(Value::Object(Map::new()))
        } else {
            effective_meta(clause, &chapter_scope.meta)
        };
        let string_ok = is_applicable(&meta, &subject);
        let clause_id = clause
            .get("clause_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        // P4c P1 条款级本体判定：概念树命中（equal/祖先/后代）作为增量召回路（并集，保召回）。
        // 数据不全（无快照 / 条款无标引 / 报告无概念）→ decided=false → 纯字符串回退。
        let (onto_decided, onto_matched, _) = clause_ontology_applicable(
            p.concept_index,
            clause_concept_map.get(clause_id).map(|v| v.as_slice()),
            Some(report_concept_ids.as_slice()),
        );
        let onto_ok = onto_decided && onto_matched;
        if !string_ok && !onto_ok {
            skipped.push(json!({
                "clause_id": clause_id,
                "reason": format!("不适用：{}", applicability_reason(&meta, &subject))
            }));
            continue;
        }
        // 适用性来源（UI 溯源 + 度量本体增量召回率）：both=两路都命中 / ontology=仅本体召回 / string=仅字符串
        let applicability = if string_ok && onto_ok {
            "both"
        } else if onto_ok {
            "ontology"
        } else {
            "string"
        };
        // 向量语义候选（调用方预计算）
        let vector_hit_ids = p
            .clause_vector_hits
            .get(clause_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        // 候选集构建（P6：concept_matched ∪ keyword ∪ vector ∪ concept，排序 + 来源归因）
        let concept_matched_ids = concept_matched_map.get(clause_id).unwrap_or(&empty_set);
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause,
            test_items: &test_items,
            vector_hit_ids,
            concept_index: p.concept_index,
            clause_concept_map: &clause_concept_map,
            item_concept_map: &item_concept_map,
            concept_vector_index: p.concept_vector_index,
            concept_matched_ids,
        });
        // 负例抑制（A2 方向1 v2）：被驳回的项从该条款候选集移除（抑制假阳性）
        let mut candidates = built.candidates;
        if let Some(neg) = p.negative_item_ids.get(clause_id) {
            if !neg.is_empty() {
                candidates.retain(|it| {
                    it.get("item_id")
                        .and_then(|v| v.as_str())
                        .map(|id| !neg.contains(id))
                        .unwrap_or(true)
                });
            }
        }
        for (k, v) in built.item_source {
            item_source.insert(k, v);
        }
        // 概念上下文（LLM prompt 用）：条款概念名 + 候选项概念名（仅标引非空的项）
        let mut concept_ctx_items: Map<String, Value> = Map::new();
        for it in &candidates {
            let id = it.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
            let names = item_concept_names(&item_onto, id);
            if !names.is_empty() {
                concept_ctx_items.insert(
                    id.to_string(),
                    Value::Array(names.into_iter().map(Value::String).collect()),
                );
            }
        }
        pairs.push(json!({
            "clause": clause,
            "candidates": candidates,
            "conceptCtx": {
                "clause": clause_concept_names(&clause_onto, clause_id),
                "items": concept_ctx_items
            },
            "conceptMatchedIds": concept_matched_ids.iter().cloned().collect::<Vec<_>>(),
            "applicability": applicability,
            "candidate_source": built.candidate_source
        }));
    }
    PrefilterResult {
        pairs,
        skipped,
        item_source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alignment::ontology_index::{build_concept_index, build_concept_vector_index};

    // ===== 测试数据（镜像 tests/test-concept-candidates.mjs）=====
    // 快照：绝缘电阻 / 变压器 ← 油浸式变压器 / 电力电缆
    fn snapshot_index() -> ConceptIndex {
        let concepts = vec![
            json!({"id": "c-绝缘电阻", "name": "绝缘电阻"}),
            json!({"id": "c-变压器", "name": "变压器"}),
            json!({"id": "c-油浸式", "name": "油浸式变压器", "parentId": "c-变压器"}),
            json!({"id": "c-电缆", "name": "电力电缆"}),
        ];
        build_concept_index(&concepts, &[])
    }

    fn clause_onto() -> Vec<Value> {
        vec![
            json!({"clauseId": "15.0.4", "conceptId": "c-绝缘电阻", "conceptName": "绝缘电阻"}),
            json!({"clauseId": "8.0.1", "conceptId": "c-油浸式", "conceptName": "油浸式变压器"}),
            json!({"clauseId": "8.0.1", "conceptId": "c-变压器", "conceptName": "变压器"}),
        ]
    }

    fn item_onto() -> Vec<Value> {
        vec![
            json!({"itemId": "i1", "conceptId": "c-绝缘电阻", "conceptName": "绝缘电阻"}),
            json!({"itemId": "i2", "conceptId": "c-变压器", "conceptName": "变压器"}),
            json!({"itemId": "i3", "conceptId": "c-电缆", "conceptName": "电力电缆"}),
        ]
    }

    fn test_items() -> Vec<Value> {
        vec![
            json!({"item_id": "i1", "name": "绝缘电阻测量"}),
            json!({"item_id": "i2", "name": "变压器油试验"}),
            json!({"item_id": "i3", "name": "电缆耐压"}),
            json!({"item_id": "i4", "name": "未标引项"}),
        ]
    }

    fn maps() -> (HashMap<String, Vec<String>>, HashMap<String, Vec<String>>) {
        (
            build_clause_concept_map(&clause_onto()),
            build_item_concept_map(&item_onto()),
        )
    }

    /// 1. equal：15.0.4（绝缘电阻）→ i1
    #[test]
    fn concept_hits_equal() {
        let idx = snapshot_index();
        let (cm, im) = maps();
        let hits = concept_hits_for_clause(Some(&idx), &cm, &im, &test_items(), "15.0.4");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["item_id"], "i1");
    }

    /// 2. 后代：8.0.1（油浸式变压器/变压器）→ i2（变压器，祖先方向）
    #[test]
    fn concept_hits_ancestor() {
        let idx = snapshot_index();
        let (cm, im) = maps();
        let hits = concept_hits_for_clause(Some(&idx), &cm, &im, &test_items(), "8.0.1");
        assert!(hits.iter().any(|h| h["item_id"] == "i2"));
        assert!(
            !hits.iter().any(|h| h["item_id"] == "i3"),
            "不相关概念不命中（i3 电缆）"
        );
        assert!(
            !hits.iter().any(|h| h["item_id"] == "i4"),
            "无标引项不命中（i4）"
        );
    }

    /// 3. 无标引条款 → 空；4. conceptIndex=None（快照加载失败）→ 空（降级安全）
    #[test]
    fn concept_hits_degrade() {
        let idx = snapshot_index();
        let (cm, im) = maps();
        assert!(concept_hits_for_clause(Some(&idx), &cm, &im, &test_items(), "9.9.9").is_empty());
        assert!(concept_hits_for_clause(None, &cm, &im, &test_items(), "15.0.4").is_empty());
    }

    /// 5. 空标引 → 空 Map
    #[test]
    fn concept_map_build() {
        assert!(build_clause_concept_map(&[]).is_empty());
        assert!(build_item_concept_map(&[]).is_empty());
        let (cm, im) = maps();
        assert_eq!(cm.get("15.0.4").unwrap(), &vec!["c-绝缘电阻".to_string()]);
        assert_eq!(
            cm.get("8.0.1").unwrap(),
            &vec!["c-油浸式".to_string(), "c-变压器".to_string()]
        );
        assert_eq!(im.get("i1").unwrap(), &vec!["c-绝缘电阻".to_string()]);
    }

    /// 6. 概念名提取（prompt 语义锚点）
    #[test]
    fn concept_names() {
        let onto = clause_onto();
        assert_eq!(
            clause_concept_names(&onto, "8.0.1"),
            vec!["油浸式变压器".to_string(), "变压器".to_string()]
        );
        assert!(clause_concept_names(&onto, "9.9.9").is_empty());
        let ionto = item_onto();
        assert_eq!(
            item_concept_names(&ionto, "i1"),
            vec!["绝缘电阻".to_string()]
        );
        assert!(item_concept_names(&ionto, "i4").is_empty());
    }

    /// 7. 候选上限截断（build_clause_candidates）：fallback 全量候选超 MAX_CANDIDATES_PER_CALL
    ///    → 截断至上限（防 LLM 输出超 maxTokens 被截断 → tool call 不完整 → 匹配失败）
    #[test]
    fn candidate_cap_truncation() {
        let many_items: Vec<Value> = (1..=30)
            .map(|i| {
                json!({
                    "item_id": format!("X{:02}", i),
                    "name": format!("无关检测项{}", i),
                    "test_method": "",
                    "item_conclusion": ""
                })
            })
            .collect();
        let clause = json!({"clause_id": "9.9.9", "title": "无关键词条款", "content": "", "test_requirement": null});
        let empty: HashMap<String, Vec<String>> = HashMap::new();
        // 三路皆空（无标引/无向量/无关键词命中）→ fallback 全量 30 项 → 截断至 12
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: &clause,
            test_items: &many_items,
            vector_hit_ids: &[],
            concept_index: None,
            clause_concept_map: &empty,
            item_concept_map: &empty,
            concept_vector_index: None,
            concept_matched_ids: &HashSet::new(),
        });
        assert_eq!(built.candidates.len(), MAX_CANDIDATES_PER_CALL);
        assert_eq!(
            built.candidates[0]["item_id"], "X01",
            "截断保留排序后头部（首项不变）"
        );
        assert_eq!(
            built.candidate_source["dropped"],
            30 - MAX_CANDIDATES_PER_CALL
        );
        assert_eq!(built.candidate_source["fallback"], true);
        // 未超上限 → 不截断
        let few = &many_items[..5];
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: &clause,
            test_items: few,
            vector_hit_ids: &[],
            concept_index: None,
            clause_concept_map: &empty,
            item_concept_map: &empty,
            concept_vector_index: None,
            concept_matched_ids: &HashSet::new(),
        });
        assert_eq!(built.candidates.len(), 5);
        assert_eq!(built.candidate_source["dropped"], 0);
    }

    /// 8. 报告概念集（itemOnto ∪ ontologyEntries 去重）+ 条款级本体判定
    #[test]
    fn report_concept_ids_and_applicable() {
        let ionto = item_onto();
        let entries = vec![
            json!({"conceptId": "c-变压器"}),
            json!({"conceptId": "c-绝缘电阻"}),
        ];
        let rep_ids = collect_report_concept_ids(&ionto, &entries);
        assert!(rep_ids.contains(&"c-绝缘电阻".to_string()));
        assert!(rep_ids.contains(&"c-电缆".to_string()));
        assert_eq!(
            rep_ids.iter().filter(|x| x.as_str() == "c-变压器").count(),
            1,
            "report 级概念去重"
        );
        assert!(collect_report_concept_ids(&[], &[]).is_empty());

        let idx = snapshot_index();
        let (cm, _) = maps();
        // equal：15.0.4（c-绝缘电阻）vs 报告含 c-绝缘电阻 → 命中
        let (decided, matched, _) = clause_ontology_applicable(
            Some(&idx),
            cm.get("15.0.4").map(|v| v.as_slice()),
            Some(&["c-绝缘电阻".to_string()][..]),
        );
        assert!(decided && matched);
        // 祖先：8.0.1（c-油浸式/c-变压器）vs 报告含 c-变压器 → 命中
        let (decided, matched, _) = clause_ontology_applicable(
            Some(&idx),
            cm.get("8.0.1").map(|v| v.as_slice()),
            Some(&["c-变压器".to_string()][..]),
        );
        assert!(decided && matched);
        // 无交集：15.0.4（c-绝缘电阻）vs 报告含 c-电缆 → decided 但 matched=false
        let (decided, matched, _) = clause_ontology_applicable(
            Some(&idx),
            cm.get("15.0.4").map(|v| v.as_slice()),
            Some(&["c-电缆".to_string()][..]),
        );
        assert!(decided && !matched);
        // 回退：无快照 → decided=false
        let (decided, matched, _) = clause_ontology_applicable(
            None,
            cm.get("15.0.4").map(|v| v.as_slice()),
            Some(&["c-绝缘电阻".to_string()][..]),
        );
        assert!(!decided && !matched);
        // 回退：条款无标引 → decided=false
        let (decided, _, _) =
            clause_ontology_applicable(Some(&idx), None, Some(&["c-绝缘电阻".to_string()][..]));
        assert!(!decided);
        // 回退：报告无概念 → decided=false
        let (decided, _, _) = clause_ontology_applicable(
            Some(&idx),
            cm.get("15.0.4").map(|v| v.as_slice()),
            Some(&[][..]),
        );
        assert!(!decided);
    }

    /// 概念评分：equal=1.0 / 祖先差1层=0.8 / 差2层=0.5 / 横向=0.6×conf / 项是条款祖先=0.3 / 语义fallback≤0.4
    #[test]
    fn concept_score() {
        // 电力 ← 变压器 ← 油浸式变压器；绕组 part_of 变压器（conf 0.9）；甲/乙 无树连接
        let concepts = vec![
            json!({"id": "c-power", "name": "电力"}),
            json!({"id": "c-tf", "name": "变压器", "parentId": "c-power"}),
            json!({"id": "c-oil", "name": "油浸式变压器", "parentId": "c-tf"}),
            json!({"id": "c-winding", "name": "绕组"}),
            json!({"id": "c-a", "name": "甲"}),
            json!({"id": "c-b", "name": "乙"}),
        ];
        let relations = vec![
            json!({"fromConceptId": "c-winding", "toConceptId": "c-tf", "relation": "part_of", "confidence": 0.9}),
        ];
        let idx = build_concept_index(&concepts, &relations);
        let cm: HashMap<String, Vec<String>> = [
            ("cl-eq", vec!["c-tf"]),
            ("cl-a1", vec!["c-tf"]),
            ("cl-a2", vec!["c-power"]),
            ("cl-lat", vec!["c-winding"]),
            ("cl-ia", vec!["c-oil"]),
            ("cl-sem", vec!["c-a"]),
        ]
        .into_iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                v.into_iter().map(|s| s.to_string()).collect(),
            )
        })
        .collect();
        let im: HashMap<String, Vec<String>> = [
            ("it-eq", vec!["c-tf"]),
            ("it-a1", vec!["c-oil"]),
            ("it-a2", vec!["c-oil"]),
            ("it-lat", vec!["c-tf"]),
            ("it-ia", vec!["c-tf"]),
            ("it-sem", vec!["c-b"]),
        ]
        .into_iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                v.into_iter().map(|s| s.to_string()).collect(),
            )
        })
        .collect();
        let score = |cl: &str, it: &str| concept_score_for_pair(Some(&idx), &cm, &im, cl, it, None);
        assert!((score("cl-eq", "it-eq") - 1.0).abs() < 1e-9, "equal → 1.0");
        assert!(
            (score("cl-a1", "it-a1") - 0.8).abs() < 1e-9,
            "条款是项祖先（差1层）→ 0.8"
        );
        assert!((score("cl-a2", "it-a2") - 0.5).abs() < 1e-9, "差2层 → 0.5");
        assert!(
            (score("cl-lat", "it-lat") - 0.54).abs() < 1e-9,
            "横向关系 → 0.6×0.9"
        );
        assert!(
            (score("cl-ia", "it-ia") - 0.3).abs() < 1e-9,
            "项是条款祖先 → 0.3"
        );
        // 语义 fallback：无树连接，cos([1,0],[1,1])=0.7071 → ×0.4
        let vi = build_concept_vector_index(&[
            json!({"conceptId": "c-a", "vector": [1.0, 0.0]}),
            json!({"conceptId": "c-b", "vector": [1.0, 1.0]}),
        ]);
        let sem = concept_score_for_pair(Some(&idx), &cm, &im, "cl-sem", "it-sem", Some(&vi));
        let expected = std::f64::consts::FRAC_1_SQRT_2 * 0.4;
        assert!((sem - expected).abs() < 1e-9, "语义 fallback 封顶 0.4");
        // 无向量索引 → 无信号 → 0
        assert_eq!(score("cl-sem", "it-sem"), 0.0);
        // 批量评分：仅 score > 0 的项
        let items = vec![json!({"item_id": "it-eq"}), json!({"item_id": "it-x"})];
        let scores = concept_scores_for_clause(Some(&idx), &cm, &im, &items, "cl-eq", None);
        assert_eq!(scores.len(), 1);
        assert!((scores["it-eq"] - 1.0).abs() < 1e-9);
    }

    /// 归一化：小写 + 全角转半角 + 去空白
    #[test]
    fn norm_function() {
        assert_eq!(norm("ＡＢＣ１２３"), "abc123");
        assert_eq!(norm("Hello World"), "helloworld");
        assert_eq!(norm("  变  压器 "), "变压器");
        assert_eq!(norm(""), "");
    }

    /// 条款关键词集合（标题 + keywords + 检测项名/别名/关键词，保序去重）
    #[test]
    fn clause_keywords_build() {
        let clause = json!({
            "clause_id": "1",
            "title": "绝缘电阻测量",
            "keywords": ["绝缘"],
            "test_requirement": {
                "item_name": "绝缘电阻",
                "item_aliases": ["兆欧"],
                "keywords": ["绝缘电阻"]
            }
        });
        assert_eq!(
            clause_keywords(&clause),
            vec!["绝缘", "绝缘电阻测量", "绝缘电阻", "兆欧"]
        );
        // 无 test_requirement → 仅 keywords + title
        let clause = json!({"clause_id": "2", "title": "甲", "keywords": []});
        assert_eq!(clause_keywords(&clause), vec!["甲"]);
    }

    /// 关键词候选：正向包含（关键词 ⊆ 项全文）+ 反向包含（项名称 ⊆ 关键词，名称 ≥4 字）
    #[test]
    fn keyword_hits() {
        let clause = json!({"clause_id": "1", "title": "变压器油试验", "keywords": ["绝缘电阻", "变压器油试验"]});
        let items = vec![
            json!({"item_id": "i1", "name": "绝缘电阻测量", "test_method": ""}),
            json!({"item_id": "i2", "name": "变压器油", "test_method": ""}),
            json!({"item_id": "i3", "name": "油", "test_method": ""}),
        ];
        let empty: HashMap<String, Vec<String>> = HashMap::new();
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: &clause,
            test_items: &items,
            vector_hit_ids: &[],
            concept_index: None,
            clause_concept_map: &empty,
            item_concept_map: &empty,
            concept_vector_index: None,
            concept_matched_ids: &HashSet::new(),
        });
        let ids: Vec<String> = built
            .candidates
            .iter()
            .map(|c| c["item_id"].as_str().unwrap().to_string())
            .collect();
        assert!(
            ids.contains(&"i1".to_string()),
            "正向包含：绝缘电阻 ⊆ 绝缘电阻测量"
        );
        assert!(
            ids.contains(&"i2".to_string()),
            "反向包含：变压器油（4字）⊆ 变压器油试验"
        );
        assert!(
            !ids.contains(&"i3".to_string()),
            "短名称（<4字）不参与反向包含"
        );
        assert_eq!(built.candidate_source["keyword"], 2);
    }

    /// B5: 2-gram 模糊匹配（中文同义不同词：如"绕组绝缘电阻" vs "绝缘电阻、吸收比"，包含率 0.6 命中）
    #[test]
    fn bigram_fuzzy() {
        let clause = json!({"clause_id": "2", "title": "绕组绝缘电阻", "keywords": []});
        let items = vec![
            json!({"item_id": "i1", "name": "绝缘电阻、吸收比", "test_method": ""}),
            json!({"item_id": "i2", "name": "完全无关文本", "test_method": ""}),
        ];
        let empty: HashMap<String, Vec<String>> = HashMap::new();
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: &clause,
            test_items: &items,
            vector_hit_ids: &[],
            concept_index: None,
            clause_concept_map: &empty,
            item_concept_map: &empty,
            concept_vector_index: None,
            concept_matched_ids: &HashSet::new(),
        });
        let ids: Vec<String> = built
            .candidates
            .iter()
            .map(|c| c["item_id"].as_str().unwrap().to_string())
            .collect();
        assert!(
            ids.contains(&"i1".to_string()),
            "2-gram 包含率 3/5=0.6 ≥ 0.6 命中"
        );
        assert!(!ids.contains(&"i2".to_string()), "无公共 bigram 不命中");
    }

    /// 三路并集（keyword ∪ vector ∪ concept）+ 来源归因 + 去重
    #[test]
    fn candidate_union_and_source() {
        let clause = json!({"clause_id": "c1", "title": "zzz", "keywords": ["甲项"]});
        let items = vec![
            json!({"item_id": "i1", "name": "甲项测试", "test_method": ""}),
            json!({"item_id": "i2", "name": "乙", "test_method": ""}),
            json!({"item_id": "i3", "name": "丙", "test_method": ""}),
        ];
        // 概念：c1 → c-x；i3 → c-x（equal 命中）
        let idx = build_concept_index(&[json!({"id": "c-x", "name": "x"})], &[]);
        let cm: HashMap<String, Vec<String>> = [("c1".to_string(), vec!["c-x".to_string()])]
            .into_iter()
            .collect();
        let im: HashMap<String, Vec<String>> = [("i3".to_string(), vec!["c-x".to_string()])]
            .into_iter()
            .collect();
        let vec_ids = vec!["i2".to_string(), "i1".to_string()]; // i1 同时被 keyword + vector 命中
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: &clause,
            test_items: &items,
            vector_hit_ids: &vec_ids,
            concept_index: Some(&idx),
            clause_concept_map: &cm,
            item_concept_map: &im,
            concept_vector_index: None,
            concept_matched_ids: &HashSet::new(),
        });
        // 概念评分非空 → 排序：i3（equal 1.0）> i1/i2（0 分，同分 kw 命中 i1 优先）
        let ids: Vec<String> = built
            .candidates
            .iter()
            .map(|c| c["item_id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, vec!["i3", "i1", "i2"]);
        assert_eq!(built.candidate_source["keyword"], 1);
        assert_eq!(built.candidate_source["vector"], 2);
        assert_eq!(built.candidate_source["concept"], 1);
        assert_eq!(built.candidate_source["fallback"], false);
        // 来源归因：i1 双路命中（keyword + vector）
        assert_eq!(built.item_source["c1#i1"]["keyword"], true);
        assert_eq!(built.item_source["c1#i1"]["vector"], true);
        assert_eq!(built.item_source["c1#i1"]["concept"], false);
        assert_eq!(built.item_source["c1#i2"]["vector"], true);
        assert_eq!(built.item_source["c1#i2"]["keyword"], false);
        assert_eq!(built.item_source["c1#i3"]["concept"], true);
    }

    /// 候选排序（P2）：concept score 降序 → keyword 命中优先 → 原始顺序
    #[test]
    fn candidate_sorting() {
        // cc ← ci1（差1层 0.8）；ci3a ← ci3（差2层 0.5）；ci4a ← ci4（差2层 0.5）
        let concepts = vec![
            json!({"id": "cc", "name": "根"}),
            json!({"id": "ci1", "name": "一", "parentId": "cc"}),
            json!({"id": "ci3a", "name": "三a", "parentId": "cc"}),
            json!({"id": "ci3", "name": "三", "parentId": "ci3a"}),
            json!({"id": "ci4a", "name": "四a", "parentId": "cc"}),
            json!({"id": "ci4", "name": "四", "parentId": "ci4a"}),
        ];
        let idx = build_concept_index(&concepts, &[]);
        let cm: HashMap<String, Vec<String>> = [("c1".to_string(), vec!["cc".to_string()])]
            .into_iter()
            .collect();
        let im: HashMap<String, Vec<String>> = [
            ("i1".to_string(), vec!["ci1".to_string()]),
            ("i2".to_string(), vec!["cc".to_string()]),
            ("i3".to_string(), vec!["ci3".to_string()]),
            ("i4".to_string(), vec!["ci4".to_string()]),
        ]
        .into_iter()
        .collect();
        let clause = json!({"clause_id": "c1", "title": "zzz", "keywords": ["kw-i1", "kw-i3"]});
        let items = vec![
            json!({"item_id": "i1", "name": "kw-i1 测试", "test_method": ""}),
            json!({"item_id": "i2", "name": "无关甲", "test_method": ""}),
            json!({"item_id": "i3", "name": "kw-i3 测试", "test_method": ""}),
            json!({"item_id": "i4", "name": "无关乙", "test_method": ""}),
        ];
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: &clause,
            test_items: &items,
            vector_hit_ids: &[],
            concept_index: Some(&idx),
            clause_concept_map: &cm,
            item_concept_map: &im,
            concept_vector_index: None,
            concept_matched_ids: &HashSet::new(),
        });
        // 分数：i2=1.0（equal）> i1=0.8 > i3=0.5（kw 命中）> i4=0.5（无 kw）
        let ids: Vec<String> = built
            .candidates
            .iter()
            .map(|c| c["item_id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, vec!["i2", "i1", "i3", "i4"]);
    }

    /// 章级适用对象推导：路1 条款标注聚合（≥3 条且众数占比 ≥60%）
    #[test]
    fn derive_chapter_scope_aggregation() {
        let clauses = vec![
            // 章5：4 条标注，变压器 3/4=0.75 ≥ 0.6 → 采纳众数
            json!({"clause_id": "5.1", "chapter_title": "变压器试验", "applies_to": {"适用对象": "变压器"}}),
            json!({"clause_id": "5.2", "chapter_title": "变压器试验", "applies_to": {"适用对象": "变压器"}}),
            json!({"clause_id": "5.3", "chapter_title": "变压器试验", "applies_to": {"适用对象": "电抗器"}}),
            json!({"clause_id": "5.4", "chapter_title": "变压器试验", "applies_to": {"适用对象": "变压器"}}),
            // 章6：仅 2 条标注（<3）→ 路1 不采纳；标题「总则」无设备词 → 路2 也不采纳
            json!({"clause_id": "6.1", "chapter_title": "总则", "applies_to": {"适用对象": "变压器"}}),
            json!({"clause_id": "6.2", "chapter_title": "总则", "applies_to": {"适用对象": "电抗器"}}),
        ];
        let out = derive_chapter_scope(&clauses);
        assert_eq!(out.get("5").unwrap()["适用对象"], json!(["变压器"]));
        assert!(out.get("6").is_none(), "标注 <3 条且标题无设备词 → 不推导");
        assert_eq!(
            out.source("5"),
            Some(ScopeSource::Annotated),
            "标注聚合出来的范围必须标为 Annotated（报告缺设备时仍然拦）"
        );
    }

    /// 章级适用对象推导：路2 标题兜底（章标题条款权威 + 设备词）
    #[test]
    fn derive_chapter_scope_title_fallback() {
        let clauses = vec![
            // 章7：无 applies_to 标注；章标题条款（clause_id="7"）标题「互感器试验」
            json!({"clause_id": "7", "chapter_title": "互感器试验"}),
            json!({"clause_id": "7.1", "chapter_title": "互感器试验"}),
        ];
        let out = derive_chapter_scope(&clauses);
        assert_eq!(out.get("7").unwrap()["适用对象"], json!(["互感器"]));
        assert_eq!(
            out.source("7"),
            Some(ScopeSource::TitleInferred),
            "标题猜出来的必须可辨识"
        );
        // 空输入 → 空
        assert!(derive_chapter_scope(&[]).is_empty());
    }

    /// 报告缺设备信号时：只撤「纯标题猜出来的」范围，标注聚合出来的保留
    #[test]
    fn chapter_scope_relax_keeps_annotated() {
        let clauses = vec![
            json!({"clause_id": "5.1", "chapter_title": "变压器试验", "applies_to": {"适用对象": "变压器"}}),
            json!({"clause_id": "5.2", "chapter_title": "变压器试验", "applies_to": {"适用对象": "变压器"}}),
            json!({"clause_id": "5.3", "chapter_title": "变压器试验", "applies_to": {"适用对象": "变压器"}}),
            json!({"clause_id": "7", "chapter_title": "7 互感器"}),
        ];
        let mut scope = derive_chapter_scope(&clauses);
        assert_eq!(scope.len(), 2);
        // 报告有设备 → 不撤
        scope.relax_without_subject_signal(&json!({"适用对象": ["变压器"]}), "适用对象");
        assert_eq!(
            scope.len(),
            2,
            "报告声明了设备 ⇒ 猜测范围照常参与门控（偏召回由 LLM 过滤）"
        );
        // 报告无信号（空数组）→ 只撤猜出来的
        let mut scope = derive_chapter_scope(&clauses);
        scope.relax_without_subject_signal(&json!({"适用对象": []}), "适用对象");
        assert!(scope.get("5").is_some(), "标注聚合出来的范围不能撤");
        assert!(scope.get("7").is_none(), "纯标题猜出来的范围必须撤");
        // 「通用」= 报告不限设备，等同无信号；缺键同样
        for subject in [json!({"适用对象": "通用"}), json!({})] {
            let mut scope = derive_chapter_scope(&clauses);
            scope.relax_without_subject_signal(&subject, "适用对象");
            assert!(
                scope.get("7").is_none(),
                "subject={subject} 时猜测范围不得拦条款"
            );
        }
    }

    /// 报告缺「适用对象」时，只有**猜出来的**章级范围不该拦条款（WP-09c 发现）
    /// 现状（本用例钉住修复前的行为）：路2 从章标题猜出 适用对象=互感器，报告又没声明设备，
    /// is_applicable 把「报告缺该维度」判成「不适用」⇒ 整章条款静默跳过、零候选。
    /// 而同一份输入下章节硬门控是**放行**的（golden case-chapter-no-subject-pass 明写
    /// 「不因缺设备误删章节」），两个门控方向相反，条款级这一侧把召回打死。
    /// 窄改：撤掉纯标题推导的章级约束；条款自己标注的 applies_to 仍然生效（不放宽人工判断）。
    #[test]
    fn missing_report_equipment_only_relaxes_title_derived_scope() {
        let standard = json!({
            "standard_id": "s-scope",
            "clauses": [
                // 章9：条款未标注 → 章级范围只能由标题「9 互感器」猜出
                json!({"clause_id": "9", "chapter_title": "9 互感器", "title": "互感器出厂试验",
                        "is_testable_item": true, "keywords": ["互感器"]}),
                // 章10：条款自己标了适用对象（逐条标注，非猜测）→ 仍应拦
                json!({"clause_id": "10.1", "chapter_title": "10 断路器", "title": "断路器例行试验",
                        "is_testable_item": true, "applies_to": {"适用对象": "断路器"},
                        "keywords": ["断路器"]}),
            ]
        });
        let report = json!({
            "subject": {},
            "test_items": [
                {"item_id": "i1", "name": "互感器出厂试验", "test_method": ""},
                {"item_id": "i2", "name": "断路器例行试验", "test_method": ""}
            ]
        });
        let result = prefilter(&PrefilterInput {
            standard: &standard,
            report: &report,
            clause_vector_hits: &HashMap::new(),
            concept_index: None,
            concept_vector_index: None,
            negative_item_ids: &HashMap::new(),
        });
        let pair_ids: Vec<&str> = result
            .pairs
            .iter()
            .map(|p| p["clause"]["clause_id"].as_str().unwrap())
            .collect();
        let skipped_ids: Vec<&str> = result
            .skipped
            .iter()
            .map(|s| s["clause_id"].as_str().unwrap())
            .collect();
        assert!(
            pair_ids.contains(&"9"),
            "报告未声明适用对象 ⇒ 猜出来的章级范围不该让整章条款消失，skipped={skipped_ids:?}"
        );
        assert!(
            !pair_ids.contains(&"10.1") && skipped_ids.contains(&"10.1"),
            "条款级人工标注必须继续生效：报告缺设备时仍判不适用（窄改不得放宽到这一路）"
        );
    }

    /// 条款有效元数据：三层合并 + 章级范围 union（只增不减）+ 归一
    #[test]
    fn effective_meta_union() {
        let scope_val = json!({"5": {"适用对象": ["变压器"]}});
        let chapter_scope = scope_val.as_object().unwrap();
        // 条款有具体值 → union（条款值在前）
        let clause = json!({"clause_id": "5.1", "applies_to": {"适用对象": "电抗器"}});
        let meta = effective_meta(&clause, chapter_scope);
        assert_eq!(meta["适用对象"], json!(["电抗器", "变压器"]));
        // 条款无标注 → 继承章级
        let clause = json!({"clause_id": "5.2", "applies_to": {}});
        let meta = effective_meta(&clause, chapter_scope);
        assert_eq!(meta["适用对象"], json!(["变压器"]));
        // 条款标「通用」→ 不覆盖章级
        let clause = json!({"clause_id": "5.3", "applies_to": {"适用对象": "通用"}});
        let meta = effective_meta(&clause, chapter_scope);
        assert_eq!(meta["适用对象"], json!(["变压器"]));
        // 维度名归一（设备类型→适用对象）+ 值归一（电力变压器→变压器）
        let clause = json!({"clause_id": "5.4", "applies_to": {"设备类型": "电力变压器"}});
        let meta = effective_meta(&clause, chapter_scope);
        assert!(meta["适用对象"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "变压器"));
        assert!(meta.get("设备类型").is_none());
    }

    /// 章节级虚拟条款：test_mode='chapter' 且 is_testable → CH:<章号>
    #[test]
    fn chapter_virtual_clauses() {
        let standard = json!({
            "chapters": [
                {"chapterId": "5", "title": "互感器试验", "test_mode": "chapter", "is_testable": 1, "scope": "互感器", "intro": "介绍文字"},
                {"chapterId": "6", "title": "变压器试验", "test_mode": "clause", "is_testable": 1}
            ],
            "clauses": [
                {"clause_id": "5.1", "chapter_id": "5", "title": "互感器外观"},
                {"clause_id": "5.2", "chapter_id": "5", "title": "互感器绝缘"},
                {"clause_id": "6.1", "chapter_id": "6", "title": "变压器外观"}
            ]
        });
        let vcs = build_chapter_virtual_clauses(&standard);
        assert_eq!(vcs.len(), 1, "仅 test_mode='chapter' 的章节生成虚拟条款");
        assert_eq!(vcs[0]["clause_id"], "CH:5");
        assert_eq!(vcs[0]["title"], "互感器试验");
        assert_eq!(vcs[0]["keywords"], json!(["互感器外观", "互感器绝缘"]));
        assert_eq!(vcs[0]["applies_to"], json!({"适用对象": "互感器"}));
        assert_eq!(vcs[0]["_isChapterVirtual"], true);
        assert_eq!(vcs[0]["_chapterId"], "5");
        // 真实 DB 数据为 camelCase（testMode/isTestable）→ 与 JS 运行时一致：不生成
        let standard_camel = json!({
            "chapters": [
                {"chapterId": "5", "title": "互感器试验", "testMode": "chapter", "isTestable": 1}
            ],
            "clauses": []
        });
        assert!(build_chapter_virtual_clauses(&standard_camel).is_empty());
    }

    /// prefilter 端到端：适用性跳过 + 候选生成 + 负例抑制 + 来源归因
    #[test]
    fn prefilter_end_to_end() {
        let standard = json!({
            "standard_id": "s1",
            "clauses": [
                {"clause_id": "5.1", "title": "变压器油试验", "is_testable_item": true, "applies_to": {"适用对象": "变压器"}, "keywords": ["变压器油", "互感器"]},
                {"clause_id": "6.1", "title": "互感器试验", "is_testable_item": true, "applies_to": {"适用对象": "互感器"}, "keywords": []},
                {"clause_id": "7.1", "title": "不可检条款", "is_testable_item": false, "applies_to": {"适用对象": "变压器"}, "keywords": []}
            ]
        });
        let report = json!({
            "subject": {"适用对象": "变压器"},
            "test_items": [
                {"item_id": "i1", "name": "变压器油试验", "test_method": ""},
                {"item_id": "i2", "name": "互感器试验", "test_method": ""}
            ]
        });
        let mut negatives: HashMap<String, HashSet<String>> = HashMap::new();
        negatives.insert("5.1".to_string(), HashSet::from(["i2".to_string()]));
        let result = prefilter(&PrefilterInput {
            standard: &standard,
            report: &report,
            clause_vector_hits: &HashMap::new(),
            concept_index: None,
            concept_vector_index: None,
            negative_item_ids: &negatives,
        });
        // 5.1 适用（string）；6.1 不适用（互感器 vs 变压器）→ skipped；7.1 不可检 → 不参与
        assert_eq!(result.pairs.len(), 1);
        assert_eq!(result.pairs[0]["clause"]["clause_id"], "5.1");
        assert_eq!(result.pairs[0]["applicability"], "string");
        // 负例抑制：i2 被驳回 → 候选仅剩 i1
        let cands: Vec<String> = result.pairs[0]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["item_id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(cands, vec!["i1"]);
        // 跳过原因
        assert_eq!(result.skipped.len(), 1);
        assert_eq!(result.skipped[0]["clause_id"], "6.1");
        assert!(result.skipped[0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("不适用："));
        // 来源归因（i1/i2 均 keyword 命中，负例抑制不影响 itemSource 记录）
        assert_eq!(result.item_source["5.1#i1"]["keyword"], true);
        assert_eq!(result.item_source["5.1#i2"]["keyword"], true);
    }

    /// prefilter 本体增量召回：字符串门控不命中但概念树命中 → applicability="ontology"
    #[test]
    fn prefilter_ontology_recall() {
        let idx = snapshot_index();
        let standard = json!({
            "standard_id": "s1",
            "clauses": [
                {"clause_id": "8.1", "title": "zzz", "is_testable_item": true, "applies_to": {"适用对象": "电抗器"}, "keywords": []}
            ],
            "clauseOnto": [
                {"clauseId": "8.1", "conceptId": "c-变压器", "conceptName": "变压器"}
            ]
        });
        let report = json!({
            "subject": {"适用对象": "变压器"},
            "test_items": [{"item_id": "i1", "name": "无关项", "test_method": ""}],
            "itemOnto": [
                {"itemId": "i1", "conceptId": "c-油浸式", "conceptName": "油浸式变压器"}
            ]
        });
        let result = prefilter(&PrefilterInput {
            standard: &standard,
            report: &report,
            clause_vector_hits: &HashMap::new(),
            concept_index: Some(&idx),
            concept_vector_index: None,
            negative_item_ids: &HashMap::new(),
        });
        // 字符串：电抗器 vs 变压器 不命中；本体：c-变压器 是 c-油浸式 祖先 → 召回
        assert_eq!(result.pairs.len(), 1);
        assert_eq!(result.pairs[0]["applicability"], "ontology");
        // 概念中介候选：i1 命中
        let cands: Vec<String> = result.pairs[0]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["item_id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(cands, vec!["i1"]);
        // 概念上下文（LLM prompt 语义锚点）
        assert_eq!(result.pairs[0]["conceptCtx"]["clause"], json!(["变压器"]));
        assert_eq!(
            result.pairs[0]["conceptCtx"]["items"]["i1"],
            json!(["油浸式变压器"])
        );
        assert_eq!(result.pairs[0]["candidate_source"]["concept"], 1);
    }

    /// P6: concept_matched 第一信号——精确 concept_id 匹配排最前，不依赖 ConceptIndex
    #[test]
    fn p6_concept_matched_first_signal() {
        let clause = json!({"clause_id": "c1", "title": "zzz", "keywords": ["kw-i3"]});
        let items = vec![
            json!({"item_id": "i1", "name": "无关甲", "test_method": ""}),
            json!({"item_id": "i2", "name": "kw-i3 测试", "test_method": ""}),
            json!({"item_id": "i3", "name": "无关乙", "test_method": ""}),
        ];
        // 无 ConceptIndex，但 concept_matched_ids 提供精确匹配
        let empty: HashMap<String, Vec<String>> = HashMap::new();
        let matched: HashSet<String> = ["i1".to_string()].into_iter().collect();
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: &clause,
            test_items: &items,
            vector_hit_ids: &[],
            concept_index: None,
            clause_concept_map: &empty,
            item_concept_map: &empty,
            concept_vector_index: None,
            concept_matched_ids: &matched,
        });
        // i1（concept_matched）排最前，即使无 concept_index 也无 keyword 命中
        let ids: Vec<String> = built
            .candidates
            .iter()
            .map(|c| c["item_id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids[0], "i1", "concept_matched 排最前（第一信号）");
        // i2 是 keyword 命中，排第二
        assert_eq!(ids[1], "i2", "keyword 命中排第二");
        // 来源归因
        assert_eq!(built.candidate_source["concept_matched"], 1);
        assert_eq!(built.candidate_source["keyword"], 1);
        assert_eq!(built.item_source["c1#i1"]["concept_matched"], true);
        assert_eq!(built.item_source["c1#i2"]["keyword"], true);
        assert_eq!(built.item_source["c1#i2"]["concept_matched"], false);
    }

    /// P6: concept_matched 与 concept 路去重（同一项被两路命中只出现一次）
    #[test]
    fn p6_concept_matched_dedup_with_concept() {
        let clause = json!({"clause_id": "c1", "title": "zzz", "keywords": []});
        let items = vec![
            json!({"item_id": "i1", "name": "绝缘电阻", "test_method": ""}),
            json!({"item_id": "i2", "name": "无关", "test_method": ""}),
        ];
        // 概念索引：c1 → c-x；i1 → c-x（equal）
        let idx = build_concept_index(&[json!({"id": "c-x", "name": "x"})], &[]);
        let cm: HashMap<String, Vec<String>> = [("c1".to_string(), vec!["c-x".to_string()])]
            .into_iter()
            .collect();
        let im: HashMap<String, Vec<String>> = [("i1".to_string(), vec!["c-x".to_string()])]
            .into_iter()
            .collect();
        // i1 同时被 concept_matched 和 concept 路命中
        let matched: HashSet<String> = ["i1".to_string()].into_iter().collect();
        let built = build_clause_candidates(&ClauseCandidatesParams {
            clause: &clause,
            test_items: &items,
            vector_hit_ids: &[],
            concept_index: Some(&idx),
            clause_concept_map: &cm,
            item_concept_map: &im,
            concept_vector_index: None,
            concept_matched_ids: &matched,
        });
        // i1 只出现一次（去重）
        let ids: Vec<String> = built
            .candidates
            .iter()
            .map(|c| c["item_id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, vec!["i1"], "去重：i1 只出现一次");
        // 来源归因：i1 同时标记 concept_matched + concept
        assert_eq!(built.item_source["c1#i1"]["concept_matched"], true);
        assert_eq!(built.item_source["c1#i1"]["concept"], true);
    }

    // ===== P6 Step 3: 多信号融合置信度 =====

    #[test]
    fn fused_confidence_concept_matched_is_one() {
        assert_eq!(fused_confidence(true, 0.0, false, false), 1.0);
        assert_eq!(fused_confidence(true, 0.8, true, true), 1.0);
    }

    #[test]
    fn fused_confidence_single_signals() {
        // concept_score alone
        assert!((fused_confidence(false, 0.8, false, false) - 0.8).abs() < 1e-9);
        // keyword alone
        assert!((fused_confidence(false, 0.0, true, false) - 0.4).abs() < 1e-9);
        // vector alone
        assert!((fused_confidence(false, 0.0, false, true) - 0.3).abs() < 1e-9);
        // no signals
        assert_eq!(fused_confidence(false, 0.0, false, false), 0.0);
    }

    #[test]
    fn fused_confidence_multi_signal_boost() {
        // concept + keyword: max(0.8, 0.4) + 0.1 = 0.9
        assert!((fused_confidence(false, 0.8, true, false) - 0.9).abs() < 1e-9);
        // keyword + vector: max(0.4, 0.3) + 0.1 = 0.5
        assert!((fused_confidence(false, 0.0, true, true) - 0.5).abs() < 1e-9);
        // all three: max(0.5, 0.4, 0.3) + 0.1 = 0.6
        assert!((fused_confidence(false, 0.5, true, true) - 0.6).abs() < 1e-9);
    }

    #[test]
    fn fused_confidence_capped_at_one() {
        // concept_score=1.0 + keyword + vector: max(1.0, 0.4, 0.3) + 0.1 = 1.1 → capped 1.0
        assert_eq!(fused_confidence(false, 1.0, true, true), 1.0);
    }

    #[test]
    fn fused_confidence_ranking_order() {
        // concept_matched > concept+kw > concept > kw > vec > none
        let scores = [
            fused_confidence(false, 0.0, false, true),  // vec: 0.3
            fused_confidence(false, 0.0, true, false),  // kw: 0.4
            fused_confidence(false, 0.8, false, false), // concept: 0.8
            fused_confidence(false, 0.8, true, false),  // concept+kw: 0.9
            fused_confidence(true, 0.0, false, false),  // matched: 1.0
        ];
        assert!(scores[0] < scores[1]);
        assert!(scores[1] < scores[2]);
        assert!(scores[2] < scores[3]);
        assert!(scores[3] < scores[4]);
    }
}
