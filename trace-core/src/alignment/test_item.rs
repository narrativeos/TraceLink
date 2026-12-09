// ============================================================================
// 统一检测项规范模型（P6 Step 1：标准侧归一）
// ----------------------------------------------------------------------------
// 对齐最佳实践「先归一再对齐」：标准和报告都归一到同一个规范模型（TestItem），
// 对齐在规范模型上做（concept_id 第一信号），而非原始文本/两套异构结构。
//
// 现状差距（ALIGNMENT_DESIGN.md §11）：
//   - 标准条款（clauses）与报告检测项（report_items）是两套结构，无统一中间表示
//   - 本体 concept_id 是三路候选之一，未作第一锚点
//
// 本模块职责（纯函数，无 DB / 无 LLM）：
//   - 定义 TestItem 规范模型（标准侧 + 报告侧字段的并集）
//   - 标准条款 → TestItem（from_clause）
//   - 报告检测项 → TestItem（from_item）
//   - 批量归一（normalize_clauses / normalize_items）
//
// concept_id 来自分离的本体标引表（clause_ontology / item_ontology），
// 由调用方预计算 concept map 后传入（与 candidates.rs 的 clause_concept_map 约定一致）。
// ============================================================================
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 检测项来源（标准条款 / 报告检测项）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestItemSource {
    /// 标准条款（clauses 表）
    Clause,
    /// 报告检测项（report_items 表）
    Item,
}

impl TestItemSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            TestItemSource::Clause => "clause",
            TestItemSource::Item => "item",
        }
    }
}

/// 统一检测项规范模型（P6 Step 1）
///
/// 标准和报告都归一到这个模型。字段是两侧字段的并集：
/// - 标准侧独有：limit / requirement_type / trigger_condition / dims
/// - 报告侧独有：method / measured_values / conclusion
/// - 两侧共有：concept_ids / canonical_name / keywords
///
/// 对齐时按 source 区分可用字段（标准侧无 measured_values，报告侧无 limit）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestItem {
    /// 本体概念 ID（对齐第一信号；空 = 无标引，概念路降级）
    pub concept_ids: Vec<String>,
    /// 规范名（标准=条款标题；报告=检测项名称）
    pub canonical_name: String,
    /// 关键词（标准=标题+keywords+检测项名/别名；报告=名称+方法词）
    pub keywords: Vec<String>,
    /// 维度（适用对象：相/分接/侧/时间/电压等级；标准侧 applies_to 结构，报告侧 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dims: Option<Value>,
    /// 限值（标准侧；单值/范围文本；报告侧 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    /// 方法（报告侧；标准侧 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// 必检性（标准侧：mandatory/conditional/optional；报告侧 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement_type: Option<String>,
    /// 触发条件（标准侧条件项；报告侧 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger_condition: Option<String>,
    /// 实测值（报告侧 [{param,value,unit}]；标准侧 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured_values: Option<Value>,
    /// 单项结论（报告侧；标准侧 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conclusion: Option<String>,
    /// 原始 ID（clause_id 或 item_id）
    pub source_id: String,
    /// 来源（clause / item）
    pub source: TestItemSource,
}

impl TestItem {
    /// 是否为标准侧检测项
    pub fn is_clause(&self) -> bool {
        self.source == TestItemSource::Clause
    }

    /// 是否为报告侧检测项
    pub fn is_item(&self) -> bool {
        self.source == TestItemSource::Item
    }

    /// 是否有本体标引（concept_id 第一信号可用）
    pub fn has_concept(&self) -> bool {
        !self.concept_ids.is_empty()
    }
}

// ============================================================================
// 标准条款 → TestItem
// ----------------------------------------------------------------------------
// clause 字段（clauses 表 + 标引）：
//   clause_id / title / keywords(JSON 数组) / applies_to(JSON) /
//   requirement_type / trigger_condition / test_requirement(JSON: item_name/limit/...)
// concept_ids 由调用方从 clause_ontology 预计算（clause_concept_map）。
// ============================================================================

/// 从标准条款归一为 TestItem
///
/// `concept_map`：clause_id → [conceptId]（build_clause_concept_map 产物；None=无标引）
pub fn from_clause(
    clause: &Value,
    concept_map: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> TestItem {
    let clause_id = clause
        .get("clause_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // concept_ids：本体标引（第一信号）
    let concept_ids = concept_map
        .and_then(|m| m.get(&clause_id))
        .cloned()
        .unwrap_or_default();

    // 规范名：条款标题
    let canonical_name = clause
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // 关键词：标题 + keywords 数组 + test_requirement 的检测项名/别名/关键词
    let mut keywords: Vec<String> = Vec::new();
    let mut push_kw = |s: &str| {
        let n = s.trim();
        if !n.is_empty() && !keywords.iter().any(|x| x == n) {
            keywords.push(n.to_string());
        }
    };
    push_kw(&canonical_name);
    if let Some(kws) = clause.get("keywords").and_then(|v| v.as_array()) {
        for k in kws {
            push_kw(k.as_str().unwrap_or(""));
        }
    }
    if let Some(tr) = clause.get("test_requirement").filter(|v| !v.is_null()) {
        push_kw(tr.get("item_name").and_then(|v| v.as_str()).unwrap_or(""));
        if let Some(aliases) = tr.get("item_aliases").and_then(|v| v.as_array()) {
            for a in aliases {
                push_kw(a.as_str().unwrap_or(""));
            }
        }
        if let Some(kws) = tr.get("keywords").and_then(|v| v.as_array()) {
            for k in kws {
                push_kw(k.as_str().unwrap_or(""));
            }
        }
    }

    // 维度：applies_to（适用对象结构）
    let dims = clause.get("applies_to").filter(|v| !v.is_null()).cloned();

    // 限值：test_requirement.limit（单值/范围文本）
    let limit = clause
        .get("test_requirement")
        .and_then(|tr| tr.get("limit"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    // 必检性 / 触发条件
    let requirement_type = clause
        .get("requirement_type")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let trigger_condition = clause
        .get("trigger_condition")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    TestItem {
        concept_ids,
        canonical_name,
        keywords,
        dims,
        limit,
        method: None,
        requirement_type,
        trigger_condition,
        measured_values: None,
        conclusion: None,
        source_id: clause_id,
        source: TestItemSource::Clause,
    }
}

/// 批量归一标准条款（仅可检条款；虚拟章节条款由调用方另行处理）
pub fn normalize_clauses(
    clauses: &[Value],
    concept_map: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<TestItem> {
    clauses
        .iter()
        .filter(|c| {
            c.get("is_testable_item")
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                == 1
        })
        .map(|c| from_clause(c, Some(concept_map)))
        .collect()
}

// ============================================================================
// 报告检测项 → TestItem
// ----------------------------------------------------------------------------
// item 字段（report_items 表 + 标引）：
//   item_id / name / test_method / item_conclusion / measured_values(JSON)
// concept_ids 由调用方从 item_ontology 预计算（item_concept_map）。
// ============================================================================

/// 从报告检测项归一为 TestItem
///
/// `concept_map`：item_id → [conceptId]（build_item_concept_map 产物；None=无标引）
pub fn from_item(
    item: &Value,
    concept_map: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> TestItem {
    let item_id = item
        .get("item_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // concept_ids：本体标引（第一信号）
    let concept_ids = concept_map
        .and_then(|m| m.get(&item_id))
        .cloned()
        .unwrap_or_default();

    // 规范名：检测项名称
    let canonical_name = item
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // 方法 + 关键词（名称 + 方法词，与 candidates.rs item_text 口径一致）
    let method = item
        .get("test_method")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let mut keywords: Vec<String> = Vec::new();
    let mut push_kw = |s: &str| {
        let n = s.trim();
        if !n.is_empty() && !keywords.iter().any(|x| x == n) {
            keywords.push(n.to_string());
        }
    };
    push_kw(&canonical_name);
    if let Some(m) = &method {
        push_kw(m);
    }

    // 实测值 / 结论
    let measured_values = item
        .get("measured_values")
        .filter(|v| !v.is_null())
        .cloned();
    let conclusion = item
        .get("item_conclusion")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    TestItem {
        concept_ids,
        canonical_name,
        keywords,
        dims: None,
        limit: None,
        method,
        requirement_type: None,
        trigger_condition: None,
        measured_values,
        conclusion,
        source_id: item_id,
        source: TestItemSource::Item,
    }
}

/// 批量归一报告检测项
pub fn normalize_items(
    items: &[Value],
    concept_map: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<TestItem> {
    items
        .iter()
        .map(|i| from_item(i, Some(concept_map)))
        .collect()
}

// ============================================================================
// 概念匹配对（concept_id 第一信号）
// ----------------------------------------------------------------------------
// P6 核心：本体 concept_id 是对齐第一锚点。共享 concept_id 的（条款, 检测项）
// 对是确定性最强的高置信信号，优先于关键词/向量等文本信号。
//
// 与现状三路并集（keyword ∪ vector ∪ concept）的区别：
//   - 现状：concept 是三路之一，concept 命中不保证排前，LLM 总是被调用
//   - P6：concept 命中即高置信候选，排最前；无 concept 命中才回退文本信号
//
// 纯函数：无 DB / 无 LLM / 无向量检索。
// ============================================================================

/// 概念匹配对（concept_id 第一信号）
///
/// 返回所有共享至少一个 concept_id 的 (clause_source_id, item_source_id) 对。
/// 供 prefilter 作为第一路候选（高置信，排最前）。
///
/// 复杂度：O(C + I + P)，C/I 为两侧检测项数，P 为匹配对数。
pub fn concept_matched_pairs(clauses: &[TestItem], items: &[TestItem]) -> Vec<(String, String)> {
    use std::collections::{HashMap, HashSet};

    // concept_id → [item_source_id] 索引（报告侧）
    let mut concept_to_items: HashMap<&str, Vec<&str>> = HashMap::new();
    for item in items {
        for cid in &item.concept_ids {
            concept_to_items
                .entry(cid.as_str())
                .or_default()
                .push(&item.source_id);
        }
    }

    // 对每个标准侧检测项，找共享 concept_id 的报告侧检测项
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for clause in clauses {
        for cid in &clause.concept_ids {
            if let Some(item_ids) = concept_to_items.get(cid.as_str()) {
                for item_id in item_ids {
                    let pair = (clause.source_id.clone(), item_id.to_string());
                    if seen.insert(pair.clone()) {
                        pairs.push(pair);
                    }
                }
            }
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    fn clause_map() -> HashMap<String, Vec<String>> {
        let mut m = HashMap::new();
        m.insert("5.1".to_string(), vec!["c-绝缘电阻".to_string()]);
        m
    }

    fn item_map() -> HashMap<String, Vec<String>> {
        let mut m = HashMap::new();
        m.insert("it1".to_string(), vec!["c-绝缘电阻".to_string()]);
        m
    }

    #[test]
    fn from_clause_extracts_standard_fields() {
        let clause = json!({
            "clause_id": "5.1",
            "title": "绕组绝缘电阻",
            "is_testable_item": 1,
            "keywords": ["绝缘", "电阻"],
            "applies_to": {"适用对象": ["主变"], "电压等级": "110kV"},
            "requirement_type": "mandatory",
            "trigger_condition": null,
            "test_requirement": {"item_name": "绝缘电阻", "item_aliases": ["绝缘"], "limit": "≥1000MΩ"}
        });
        let ti = from_clause(&clause, Some(&clause_map()));
        assert_eq!(ti.source_id, "5.1");
        assert!(ti.is_clause());
        assert_eq!(ti.canonical_name, "绕组绝缘电阻");
        assert_eq!(ti.concept_ids, vec!["c-绝缘电阻"]);
        assert!(ti.has_concept());
        assert!(ti.keywords.contains(&"绕组绝缘电阻".to_string()));
        assert!(ti.keywords.contains(&"绝缘".to_string()));
        assert!(ti.keywords.contains(&"绝缘电阻".to_string())); // 来自 test_requirement.item_name
        assert_eq!(ti.dims.as_ref().unwrap()["适用对象"][0], "主变");
        assert_eq!(ti.limit.as_deref(), Some("≥1000MΩ"));
        assert_eq!(ti.requirement_type.as_deref(), Some("mandatory"));
        assert!(ti.trigger_condition.is_none());
        assert!(ti.method.is_none());
        assert!(ti.measured_values.is_none());
    }

    #[test]
    fn from_clause_no_concept_degrades() {
        let clause = json!({
            "clause_id": "5.9",
            "title": "外观检查",
            "is_testable_item": 1,
            "keywords": []
        });
        let ti = from_clause(&clause, Some(&clause_map())); // 5.9 无标引
        assert!(!ti.has_concept());
        assert!(ti.concept_ids.is_empty());
        assert!(ti.limit.is_none());
        assert!(ti.dims.is_none());
    }

    #[test]
    fn from_item_extracts_report_fields() {
        let item = json!({
            "item_id": "it1",
            "name": "绝缘电阻测量",
            "test_method": "兆欧表法",
            "item_conclusion": "合格",
            "measured_values": [{"param": "R60s", "value": "2000", "unit": "MΩ"}]
        });
        let ti = from_item(&item, Some(&item_map()));
        assert_eq!(ti.source_id, "it1");
        assert!(ti.is_item());
        assert_eq!(ti.canonical_name, "绝缘电阻测量");
        assert_eq!(ti.concept_ids, vec!["c-绝缘电阻"]);
        assert!(ti.has_concept());
        assert_eq!(ti.method.as_deref(), Some("兆欧表法"));
        assert_eq!(ti.conclusion.as_deref(), Some("合格"));
        assert_eq!(ti.measured_values.as_ref().unwrap()[0]["value"], "2000");
        assert!(ti.limit.is_none());
        assert!(ti.requirement_type.is_none());
        assert!(ti.dims.is_none());
    }

    #[test]
    fn normalize_clauses_filters_non_testable() {
        let clauses = vec![
            json!({"clause_id": "1", "title": "总则", "is_testable_item": 0}),
            json!({"clause_id": "5.1", "title": "绕组绝缘电阻", "is_testable_item": 1}),
        ];
        let items = normalize_clauses(&clauses, &clause_map());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].source_id, "5.1");
    }

    #[test]
    fn normalize_items_all() {
        let items = vec![
            json!({"item_id": "it1", "name": "绝缘电阻测量"}),
            json!({"item_id": "it2", "name": "耐压试验"}),
        ];
        let tis = normalize_items(&items, &item_map());
        assert_eq!(tis.len(), 2);
        assert!(tis[0].has_concept());
        assert!(!tis[1].has_concept());
    }

    #[test]
    fn test_item_serializes_roundtrip() {
        let clause = json!({"clause_id": "5.1", "title": "绕组绝缘电阻", "is_testable_item": 1});
        let ti = from_clause(&clause, Some(&clause_map()));
        let s = serde_json::to_string(&ti).unwrap();
        let back: TestItem = serde_json::from_str(&s).unwrap();
        assert_eq!(back.source_id, "5.1");
        assert!(back.is_clause());
        assert_eq!(back.concept_ids, vec!["c-绝缘电阻"]);
    }

    #[test]
    fn concept_matched_pairs_finds_shared_concept() {
        // 条款 5.1 → c-绝缘电阻；检测项 it1 → c-绝缘电阻（共享）
        let clauses = vec![from_clause(
            &json!({"clause_id": "5.1", "title": "绕组绝缘电阻", "is_testable_item": 1}),
            Some(&clause_map()),
        )];
        let items = vec![
            from_item(
                &json!({"item_id": "it1", "name": "绝缘电阻测量"}),
                Some(&item_map()),
            ),
            from_item(
                &json!({"item_id": "it2", "name": "耐压试验"}),
                Some(&item_map()),
            ), // 无标引
        ];
        let pairs = concept_matched_pairs(&clauses, &items);
        assert_eq!(pairs, vec![("5.1".to_string(), "it1".to_string())]);
    }

    #[test]
    fn concept_matched_pairs_no_match_when_no_concept() {
        // 两侧都无标引 → 无匹配对
        let clauses = vec![from_clause(
            &json!({"clause_id": "5.9", "title": "外观检查", "is_testable_item": 1}),
            Some(&clause_map()),
        )];
        let items = vec![from_item(
            &json!({"item_id": "it2", "name": "耐压试验"}),
            Some(&item_map()),
        )];
        let pairs = concept_matched_pairs(&clauses, &items);
        assert!(pairs.is_empty());
    }

    #[test]
    fn concept_matched_pairs_dedup_multi_concept() {
        // 条款和检测项共享多个 concept_id → 只返回一对（去重）
        let mut cm = HashMap::new();
        cm.insert(
            "5.1".to_string(),
            vec!["c-a".to_string(), "c-b".to_string()],
        );
        let mut im = HashMap::new();
        im.insert(
            "it1".to_string(),
            vec!["c-a".to_string(), "c-b".to_string()],
        );
        let clauses = vec![from_clause(
            &json!({"clause_id": "5.1", "title": "绕组绝缘电阻", "is_testable_item": 1}),
            Some(&cm),
        )];
        let items = vec![from_item(
            &json!({"item_id": "it1", "name": "绝缘电阻测量"}),
            Some(&im),
        )];
        let pairs = concept_matched_pairs(&clauses, &items);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0], ("5.1".to_string(), "it1".to_string()));
    }

    #[test]
    fn concept_matched_pairs_one_to_many() {
        // 一个条款匹配多个检测项（同一 concept 被多个检测项标引）
        let mut im = HashMap::new();
        im.insert("it1".to_string(), vec!["c-绝缘电阻".to_string()]);
        im.insert("it2".to_string(), vec!["c-绝缘电阻".to_string()]);
        let clauses = vec![from_clause(
            &json!({"clause_id": "5.1", "title": "绕组绝缘电阻", "is_testable_item": 1}),
            Some(&clause_map()),
        )];
        let items = vec![
            from_item(&json!({"item_id": "it1", "name": "绝缘电阻A"}), Some(&im)),
            from_item(&json!({"item_id": "it2", "name": "绝缘电阻B"}), Some(&im)),
        ];
        let pairs = concept_matched_pairs(&clauses, &items);
        assert_eq!(pairs.len(), 2);
    }
}
