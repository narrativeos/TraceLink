// ============================================================================
// 引用链（v15 层级对齐，N4）（P5-C2b）
// ----------------------------------------------------------------------------
// 移植自前端 utils/referenceChain.js（语义逐行对齐）：
// clause_relations（L6 references）：条款 A 引用条款 B（「应按 4.1 的规定执行」）。
// 若 A 已匹配到报告检测项（A 的试验按 B 的规定执行，含 B 的试验内容），
// 则 B 视为「引用覆盖」（covered_by_reference）——报告无需为 B 单列检测项，
// 避免必检项 B 被误报为「必检项缺失」（假阳性 red）。
// 方向：from(A) references to(B)；A 匹配 → B 覆盖。BFS 传递（A→B→C 链）。
// 纯函数、无副作用；跨标准引用（to 不在本标准条款集）不覆盖。
// ============================================================================
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};

/// clauseRefs: [{fromClauseId, toClauseId, relation}] → fromClauseId -> [(toClauseId, relation)]
pub fn build_reference_adjacency(clause_refs: &[Value]) -> HashMap<String, Vec<(String, String)>> {
    let mut adj: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for r in clause_refs {
        let (Some(from), Some(to)) = (
            r.get("fromClauseId").and_then(|v| v.as_str()),
            r.get("toClauseId").and_then(|v| v.as_str()),
        ) else {
            continue;
        };
        let relation = r
            .get("relation")
            .and_then(|v| v.as_str())
            .unwrap_or("references")
            .to_string();
        adj.entry(from.to_string())
            .or_default()
            .push((to.to_string(), relation));
    }
    adj
}

/// 覆盖信息：via = 直接引用方；chain = 引用链（[via, target]）
#[derive(Debug, Clone, PartialEq)]
pub struct CoveredInfo {
    pub via: String,
    pub chain: Vec<String>,
}

/// 从已匹配条款沿引用边 BFS → Map<被覆盖 clauseId, CoveredInfo>
/// all_clause_ids：本标准条款号集合（跨标准引用不覆盖）；None = 不校验
pub fn expand_covered_clauses(
    matched_clause_ids: &[String],
    clause_refs: &[Value],
    all_clause_ids: Option<&[String]>,
) -> HashMap<String, CoveredInfo> {
    let adj = build_reference_adjacency(clause_refs);
    let valid: Option<HashSet<String>> = all_clause_ids.map(|ids| ids.iter().cloned().collect());
    let mut covered: HashMap<String, CoveredInfo> = HashMap::new();
    let mut visited: HashSet<String> = matched_clause_ids.iter().cloned().collect();
    let mut queue: VecDeque<String> = matched_clause_ids.iter().cloned().collect();
    while let Some(cur) = queue.pop_front() {
        if let Some(edges) = adj.get(&cur) {
            for (to, _relation) in edges {
                if visited.contains(to) {
                    continue;
                }
                if let Some(valid) = &valid {
                    if !valid.contains(to) {
                        continue; // 跨标准引用 → 不覆盖
                    }
                }
                visited.insert(to.clone());
                covered.insert(
                    to.clone(),
                    CoveredInfo {
                        via: cur.clone(),
                        chain: vec![cur.clone(), to.clone()],
                    },
                );
                queue.push_back(to.clone());
            }
        }
    }
    covered
}

/// 未匹配条款标记引用覆盖：命中 coveredMap → reason 改「引用覆盖：…」+ covered_by_reference 字段
/// 返回新数组（不改输入）；未命中原样保留
pub fn mark_covered_by_reference(
    unmatched_standard: &[Value],
    covered_map: &HashMap<String, CoveredInfo>,
) -> Vec<Value> {
    if covered_map.is_empty() {
        return unmatched_standard.to_vec();
    }
    unmatched_standard
        .iter()
        .map(|u| {
            let clause_id = u.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            match covered_map.get(clause_id) {
                Some(cov) => {
                    let mut out = Map::new();
                    for (k, v) in u.as_object().unwrap() {
                        out.insert(k.clone(), v.clone());
                    }
                    out.insert(
                        "reason".to_string(),
                        Value::String(format!(
                            "引用覆盖：由第{}条的检测项覆盖（引用链 {}）",
                            cov.via,
                            cov.chain.join(" → ")
                        )),
                    );
                    out.insert(
                        "covered_by_reference".to_string(),
                        Value::String(cov.via.clone()),
                    );
                    Value::Object(out)
                }
                None => u.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn refs(pairs: &[(&str, &str)]) -> Vec<Value> {
        pairs
            .iter()
            .map(|(f, t)| json!({"fromClauseId": f, "toClauseId": t, "relation": "references"}))
            .collect()
    }

    /// 直接引用覆盖：A 匹配 → B 覆盖（via=A）
    #[test]
    fn direct_coverage() {
        let covered = expand_covered_clauses(&["4.1".into()], &refs(&[("4.1", "4.2")]), None);
        let info = covered.get("4.2").unwrap();
        assert_eq!(info.via, "4.1");
        assert_eq!(info.chain, vec!["4.1", "4.2"]);
        assert!(!covered.contains_key("4.1"), "已匹配条款自身不算被覆盖");
    }

    /// BFS 传递：A→B→C 链，C 的 via=B
    #[test]
    fn transitive_chain() {
        let covered = expand_covered_clauses(&["1".into()], &refs(&[("1", "2"), ("2", "3")]), None);
        assert_eq!(covered.get("2").unwrap().via, "1");
        assert_eq!(covered.get("3").unwrap().via, "2");
        assert_eq!(covered.get("3").unwrap().chain, vec!["2", "3"]);
    }

    /// 跨标准引用不覆盖（to 不在本标准条款集）
    #[test]
    fn cross_standard_not_covered() {
        let covered = expand_covered_clauses(
            &["4.1".into()],
            &refs(&[("4.1", "9.9")]),
            Some(&["4.1".to_string(), "4.2".to_string()]),
        );
        assert!(covered.is_empty());
    }

    /// 环安全：A→B→A 不死循环
    #[test]
    fn cycle_safe() {
        let covered = expand_covered_clauses(&["1".into()], &refs(&[("1", "2"), ("2", "1")]), None);
        assert!(covered.contains_key("2"));
        assert!(!covered.contains_key("1"));
    }

    /// mark_covered_by_reference：命中改 reason + 加 covered_by_reference；未命中原样
    #[test]
    fn mark_covered() {
        let covered = expand_covered_clauses(&["4.1".into()], &refs(&[("4.1", "4.2")]), None);
        let unmatched = vec![
            json!({"standard_id": "s1", "clause_id": "4.2", "reason": "必检项缺失"}),
            json!({"standard_id": "s1", "clause_id": "4.3", "reason": "必检项缺失"}),
        ];
        let marked = mark_covered_by_reference(&unmatched, &covered);
        assert_eq!(marked[0]["covered_by_reference"], "4.1");
        assert!(marked[0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("引用覆盖：由第4.1条"));
        assert!(marked[1].get("covered_by_reference").is_none());
        assert_eq!(marked[1]["reason"], "必检项缺失");
    }

    /// 空 coveredMap → 原样返回
    #[test]
    fn empty_map_passthrough() {
        let unmatched = vec![json!({"clause_id": "4.2"})];
        let marked = mark_covered_by_reference(&unmatched, &HashMap::new());
        assert_eq!(marked, unmatched);
    }
}
