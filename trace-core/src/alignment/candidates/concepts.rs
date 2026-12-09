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
use serde_json::Value;
use std::collections::HashMap;

use super::super::ontology_index::{self, ConceptIndex};

// ============================================================================
// 概念中介候选（v15 层级对齐，N3）
// ----------------------------------------------------------------------------
// 条款级标引（L4 clauseOnto）vs 检测项级标引（L5 itemOnto）：
// 概念相关（equal/祖先/后代，conceptsRelated）→ 候选。
// 吸收关键词/向量都抓不到的「概念同、措辞异」配对。
// ============================================================================

/// 条款标引 → clause_id -> [conceptId]
pub fn build_clause_concept_map(clause_onto: &[Value]) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for e in clause_onto {
        let Some(cid) = e
            .get("conceptId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(clause_id) = e.get("clauseId").and_then(|v| v.as_str()) else {
            continue;
        };
        map.entry(clause_id.to_string())
            .or_default()
            .push(cid.to_string());
    }
    map
}

/// 检测项标引 → item_id -> [conceptId]
pub fn build_item_concept_map(item_onto: &[Value]) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for e in item_onto {
        let Some(cid) = e
            .get("conceptId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(item_id) = e.get("itemId").and_then(|v| v.as_str()) else {
            continue;
        };
        map.entry(item_id.to_string())
            .or_default()
            .push(cid.to_string());
    }
    map
}

/// 概念中介候选：条款概念与检测项概念相关（equal/祖先/横向关系）的检测项
/// 祖先匹配单向：条款概念必须是项概念的祖先或相等（项至少和条款一样具体），防止父概念过宽。
/// 横向关系（part_of/measures/related_to）对称：含复核沉淀边（A2 方向1），让"主变—主变压器"能召回。
/// 无信号 → []
pub fn concept_hits_for_clause(
    concept_index: Option<&ConceptIndex>,
    clause_concept_map: &HashMap<String, Vec<String>>,
    item_concept_map: &HashMap<String, Vec<String>>,
    test_items: &[Value],
    clause_id: &str,
) -> Vec<Value> {
    let Some(idx) = concept_index else {
        return Vec::new();
    };
    let Some(c_ids) = clause_concept_map.get(clause_id).filter(|v| !v.is_empty()) else {
        return Vec::new();
    };
    test_items
        .iter()
        .filter(|it| {
            let Some(i_ids) = it
                .get("item_id")
                .and_then(|v| v.as_str())
                .and_then(|id| item_concept_map.get(id))
                .filter(|v| !v.is_empty())
            else {
                return false;
            };
            c_ids.iter().any(|c| {
                i_ids.iter().any(|i| {
                    ontology_index::is_ancestor_or_self(idx, c, i)
                        || ontology_index::has_lateral_relation(idx, c, i)
                })
            })
        })
        .cloned()
        .collect()
}

/// 概念匹配评分（P2/P5/P6）：条款概念 vs 检测项概念的最优关系得分
/// equal → 1.0；条款是项祖先（差 1 层）→ 0.8；差 2+ 层 → 0.5；
/// 横向关系（part_of/measures/related_to）→ 0.6 × 置信度（低置信度边降权）；
/// 项是条款祖先 → 0.3；
/// 语义 fallback（P6）：无显式树/关系连接时，用概念 embedding 余弦相似度（弱信号，封顶 0.4）
/// 无关联 → 0；无标引 → 0
pub fn concept_score_for_pair(
    concept_index: Option<&ConceptIndex>,
    clause_concept_map: &HashMap<String, Vec<String>>,
    item_concept_map: &HashMap<String, Vec<String>>,
    clause_id: &str,
    item_id: &str,
    concept_vector_index: Option<&HashMap<String, Vec<f64>>>,
) -> f64 {
    let Some(idx) = concept_index else {
        return 0.0;
    };
    let Some(c_ids) = clause_concept_map.get(clause_id).filter(|v| !v.is_empty()) else {
        return 0.0;
    };
    let Some(i_ids) = item_concept_map.get(item_id).filter(|v| !v.is_empty()) else {
        return 0.0;
    };
    let mut best: f64 = 0.0;
    for c in c_ids {
        for i in i_ids {
            // equal 等价类（WP-1「equal 即身份」）：同一等价类视为同一概念 → 1.0
            if c == i || ontology_index::same_concept_class(idx, c, i) {
                best = best.max(1.0);
                continue;
            }
            // 横向关系（part_of/measures/related_to，含复核沉淀边）：0.6 × 置信度
            let lat = ontology_index::lateral_relation_score(idx, c, i);
            if lat > 0.0 {
                best = best.max(0.6 * lat);
                continue;
            }
            // 条款概念是项概念的祖先（项更具体）；class-aware：等价成员算同一层
            let item_ancestors = ontology_index::get_ancestors(idx, i);
            if let Some(depth_diff) = item_ancestors
                .iter()
                .position(|a| ontology_index::same_concept_class(idx, a, c))
            {
                // depth_diff=0 表示 c 与 i 同类（已排除），depth_diff=1 表示差 1 层
                best = best.max(if depth_diff == 1 { 0.8 } else { 0.5 });
                continue;
            }
            // 横向关系（P5）：部件/测量/关联（绕组 part_of 变压器）
            if ontology_index::has_lateral_relation(idx, c, i) {
                best = best.max(0.6);
                continue;
            }
            // 项概念是条款概念的祖先（项更宽泛，弱信号）；class-aware
            let clause_ancestors = ontology_index::get_ancestors(idx, c);
            if clause_ancestors
                .iter()
                .any(|a| ontology_index::same_concept_class(idx, a, i))
            {
                best = best.max(0.3);
                continue;
            }
            // 语义 fallback（P6）：无显式树/关系连接时，用 embedding 相似度（弱信号，封顶 0.4）
            // 显式本体边（≥0.3）比原始向量相似度更可靠，故语义分封顶在 0.4 以下
            if let Some(vi) = concept_vector_index {
                let sem = ontology_index::concept_semantic_score(vi, c, i);
                if sem > 0.0 {
                    best = best.max(sem.min(1.0) * 0.4);
                }
            }
        }
    }
    best
}

/// 批量评分：返回 item_id → score 映射（仅 score > 0 的项）
/// concept_vector_index（可选）：透传给 concept_score_for_pair 启用语义 fallback
pub fn concept_scores_for_clause(
    concept_index: Option<&ConceptIndex>,
    clause_concept_map: &HashMap<String, Vec<String>>,
    item_concept_map: &HashMap<String, Vec<String>>,
    test_items: &[Value],
    clause_id: &str,
    concept_vector_index: Option<&HashMap<String, Vec<f64>>>,
) -> HashMap<String, f64> {
    let mut scores: HashMap<String, f64> = HashMap::new();
    if concept_index.is_none() {
        return scores;
    }
    if clause_concept_map
        .get(clause_id)
        .map(|v| v.is_empty())
        .unwrap_or(true)
    {
        return scores;
    }
    for it in test_items {
        let Some(item_id) = it.get("item_id").and_then(|v| v.as_str()) else {
            continue;
        };
        let s = concept_score_for_pair(
            concept_index,
            clause_concept_map,
            item_concept_map,
            clause_id,
            item_id,
            concept_vector_index,
        );
        if s > 0.0 {
            scores.insert(item_id.to_string(), s);
        }
    }
    scores
}

/// 概念名（LLM prompt 语义锚点用）：标引行自带 conceptName，无需查快照
pub fn clause_concept_names(clause_onto: &[Value], clause_id: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in clause_onto {
        if e.get("clauseId").and_then(|v| v.as_str()) != Some(clause_id) {
            continue;
        }
        if let Some(n) = e
            .get("conceptName")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            if !out.iter().any(|x| x == n) {
                out.push(n.to_string());
            }
        }
    }
    out
}

pub fn item_concept_names(item_onto: &[Value], item_id: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in item_onto {
        if e.get("itemId").and_then(|v| v.as_str()) != Some(item_id) {
            continue;
        }
        if let Some(n) = e
            .get("conceptName")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            if !out.iter().any(|x| x == n) {
                out.push(n.to_string());
            }
        }
    }
    out
}

/// 报告概念集 = 检测项级标引（L5 itemOnto）∪ 报告级标引（report_ontology entries）的全部 conceptId
/// 供条款级适用性门控：条款概念（L4 clauseOnto）vs 报告概念集，概念树匹配（equal/祖先/后代）。
pub fn collect_report_concept_ids(item_onto: &[Value], ontology_entries: &[Value]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for e in item_onto.iter().chain(ontology_entries) {
        if let Some(id) = e
            .get("conceptId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            if !ids.iter().any(|x| x == id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

/// 条款级本体适用性判定（纯函数，无 DB / 无 LLM）
/// 返回 (decided, matched, pairs)：
///   decided=false → 数据不全（无快照 / 条款无标引 / 报告无概念），调用方回退字符串匹配
///   decided=true  → matched=概念树是否命中（equal/祖先/后代），pairs=命中对
pub fn clause_ontology_applicable(
    concept_index: Option<&ConceptIndex>,
    clause_concept_ids: Option<&[String]>,
    report_concept_ids: Option<&[String]>,
) -> (bool, bool, Vec<(String, String, &'static str)>) {
    let clause_ids: Vec<String> = clause_concept_ids
        .unwrap_or(&[])
        .iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect();
    let rep_ids: Vec<String> = report_concept_ids
        .unwrap_or(&[])
        .iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect();
    let Some(idx) = concept_index else {
        return (false, false, Vec::new());
    };
    if clause_ids.is_empty() || rep_ids.is_empty() {
        return (false, false, Vec::new());
    }
    let (matched, pairs) = ontology_index::match_concepts(idx, &clause_ids, &rep_ids);
    (true, matched, pairs)
}
