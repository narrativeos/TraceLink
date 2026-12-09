// ============================================================================
// 本体核心（P5-C2c，纯函数，移植自前端 ontology/ontology.js）
// ----------------------------------------------------------------------------
// 概念树遍历 + 概念匹配 + 语义相似度。零领域知识、零副作用、零 LLM、零 DB。
//   - 概念树由 parentId 表达上下级（电力←变压器←油浸式变压器）
//   - 匹配 = 概念树相关（相等/祖先/后代）+ 横向关系边（part_of/measures/related_to）
//   - P6 语义 fallback：概念 embedding 余弦相似度（无树连接时的弱信号）
// ============================================================================
use serde_json::Value;
use std::collections::HashMap;

/// 概念索引：byId / byName(含别名) / children(parentId → [id]) / relations(横向关系边)
///
/// equal 等价类（WP-1「equal 即身份」）：`equal` 边是可传递的身份等价（不合并概念，
/// 用边表达同一）。`equal_canonical`（id → 规范代表）+ `equal_members`（代表 → 成员）
/// 让所有关系判定（相等/祖先/横向）把同一等价类内的概念视为同一概念。
#[derive(Default)]
pub struct ConceptIndex {
    pub by_id: HashMap<String, Value>,
    pub by_name: HashMap<String, String>,
    pub children: HashMap<String, Vec<String>>,
    /// from_id → [(to_id, relation, confidence)]
    pub relations: HashMap<String, Vec<(String, String, f64)>>,
    /// id → 所在 equal 等价类的规范代表 id（无 equal 边 → 自身）
    pub equal_canonical: HashMap<String, String>,
    /// 规范代表 id → 等价类全部成员 id（含代表自身）
    pub equal_members: HashMap<String, Vec<String>>,
}

/// 归一化 key：去空白/标点，用于概念名/别名比较（"主 变" → "主变"）
pub fn normalize_concept_key(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{00A0}' && !"-_·—~～()（）".contains(*c))
        .collect::<String>()
        .to_lowercase()
}

/// aliases 归一为数组：DB 读出的是 JSON 数组字符串（如 '["主变"]'），内存新建的是数组
fn parse_aliases(a: &Value) -> Vec<String> {
    match a {
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        Value::String(s) if !s.trim().is_empty() => serde_json::from_str::<Value>(s)
            .ok()
            .and_then(|v| v.as_array().cloned())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// 构建概念索引（concepts: [{id, name, aliases, parentId, kind}]，relations 可选）
pub fn build_concept_index(concepts: &[Value], relations: &[Value]) -> ConceptIndex {
    let mut idx = ConceptIndex::default();
    for c in concepts {
        let Some(id) = c.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let mut names: Vec<&str> = vec![c.get("name").and_then(|v| v.as_str()).unwrap_or("")];
        let aliases = c.get("aliases").cloned().unwrap_or(Value::Null);
        let alias_list = parse_aliases(&aliases);
        names.extend(alias_list.iter().map(|s| s.as_str()));
        for n in names {
            let k = normalize_concept_key(n);
            if !k.is_empty() {
                idx.by_name.entry(k).or_insert_with(|| id.to_string());
            }
        }
        if let Some(pid) = c.get("parentId").and_then(|v| v.as_str()) {
            if !pid.is_empty() {
                idx.children
                    .entry(pid.to_string())
                    .or_default()
                    .push(id.to_string());
            }
        }
        idx.by_id.insert(id.to_string(), c.clone());
    }
    let mut equal_edges: Vec<(String, String)> = Vec::new();
    for r in relations {
        let from = r
            .get("fromConceptId")
            .or_else(|| r.get("from_concept_id"))
            .and_then(|v| v.as_str());
        let to = r
            .get("toConceptId")
            .or_else(|| r.get("to_concept_id"))
            .and_then(|v| v.as_str());
        let (Some(from), Some(to)) = (from, to) else {
            continue;
        };
        if from.is_empty() || to.is_empty() || from == to {
            continue;
        }
        // WP-2：剪枝后（pruned）与待复核（pending）的边召回时排除（置信度治理 + 人工复核的落点）
        let status = r.get("status").and_then(|v| v.as_str()).unwrap_or("active");
        if status == "pruned" || status == "pending" {
            continue;
        }
        let relation = r
            .get("relation")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let confidence = r.get("confidence").and_then(|v| v.as_f64()).unwrap_or(1.0);
        if relation == "equal" {
            equal_edges.push((from.to_string(), to.to_string()));
        }
        idx.relations.entry(from.to_string()).or_default().push((
            to.to_string(),
            relation,
            confidence,
        ));
    }
    // equal 等价类（可传递）：让 equal 边两端（及传递相连者）在所有关系判定中视为同一概念
    let all_ids: Vec<String> = idx.by_id.keys().cloned().collect();
    let (canonical, members) = build_equal_classes(&all_ids, &equal_edges);
    idx.equal_canonical = canonical;
    idx.equal_members = members;
    idx
}

/// equal 等价类（并查集/BFS，可传递）：对 equal 边求连通分量。
/// 返回 (id → 规范代表 id, 规范代表 id → 成员列表)。规范代表取类内最小 id（确定性）。
/// 无 equal 边的概念 → 自身（单元素类）。
fn build_equal_classes(
    all_ids: &[String],
    equal_edges: &[(String, String)],
) -> (HashMap<String, String>, HashMap<String, Vec<String>>) {
    let mut adj: HashMap<String, Vec<String>> = HashMap::new();
    for (a, b) in equal_edges {
        adj.entry(a.clone()).or_default().push(b.clone());
        adj.entry(b.clone()).or_default().push(a.clone());
    }
    let mut canonical: HashMap<String, String> = HashMap::new();
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    for id in all_ids {
        if canonical.contains_key(id) {
            continue;
        }
        // BFS 求整个等价类
        let mut class: Vec<String> = Vec::new();
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(id.clone());
        canonical.insert(id.clone(), String::new()); // 占位标记 visited
        while let Some(cur) = queue.pop_front() {
            class.push(cur.clone());
            if let Some(neighbors) = adj.get(&cur) {
                for n in neighbors {
                    if !canonical.contains_key(n) {
                        canonical.insert(n.clone(), String::new());
                        queue.push_back(n.clone());
                    }
                }
            }
        }
        let rep = class.iter().cloned().min().unwrap();
        for member in &class {
            canonical.insert(member.clone(), rep.clone());
        }
        members.insert(rep, class);
    }
    (canonical, members)
}

/// a 和 b 是否同一 equal 等价类（a==b，或经 equal 边可传递相连）
pub fn same_concept_class(index: &ConceptIndex, a_id: &str, b_id: &str) -> bool {
    if a_id == b_id {
        return true;
    }
    let ca = index
        .equal_canonical
        .get(a_id)
        .map(|s| s.as_str())
        .unwrap_or(a_id);
    let cb = index
        .equal_canonical
        .get(b_id)
        .map(|s| s.as_str())
        .unwrap_or(b_id);
    ca == cb
}

/// id 所在 equal 等价类的全部成员（含自身）。无 equal 边 → [id]。
pub fn class_members(index: &ConceptIndex, id: &str) -> Vec<String> {
    let rep = index
        .equal_canonical
        .get(id)
        .map(|s| s.as_str())
        .unwrap_or(id);
    index
        .equal_members
        .get(rep)
        .cloned()
        .unwrap_or_else(|| vec![id.to_string()])
}

/// 按名称/别名查找已有概念（实体对齐核心）
pub fn find_concept<'a>(index: &'a ConceptIndex, name: &str) -> Option<&'a Value> {
    let k = normalize_concept_key(name);
    if k.is_empty() {
        return None;
    }
    index.by_name.get(&k).and_then(|id| index.by_id.get(id))
}

/// 祖先链（含自身，从自身到根）
pub fn get_ancestors(index: &ConceptIndex, concept_id: &str) -> Vec<String> {
    let mut chain = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut cur: Option<&str> = Some(concept_id);
    while let Some(c) = cur {
        if !seen.insert(c.to_string()) {
            break;
        }
        chain.push(c.to_string());
        cur = index
            .by_id
            .get(c)
            .and_then(|v| v.get("parentId").and_then(|p| p.as_str()))
            .filter(|p| !p.is_empty());
    }
    chain
}

/// 所有后代 id（含自身，BFS 序）
pub fn get_descendants(index: &ConceptIndex, concept_id: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![concept_id.to_string()];
    let mut queue = std::collections::VecDeque::new();
    queue.push_back(concept_id.to_string());
    while let Some(id) = queue.pop_front() {
        if let Some(kids) = index.children.get(&id) {
            for child in kids {
                if !out.contains(child) {
                    out.push(child.clone());
                    queue.push_back(child.clone());
                }
            }
        }
    }
    out
}

/// a 是否是 b 的祖先或自身（class-aware：equal 等价类内视为同一；
/// a 的任一等价成员是 b 的任一等价成员的祖先即成立）
pub fn is_ancestor_or_self(index: &ConceptIndex, ancestor_id: &str, node_id: &str) -> bool {
    if same_concept_class(index, ancestor_id, node_id) {
        return true;
    }
    for n in class_members(index, node_id) {
        for x in get_ancestors(index, &n) {
            if same_concept_class(index, ancestor_id, &x) {
                return true;
            }
        }
    }
    false
}

/// 原始横向边最高置信度（不含 equal 类展开、不含 equal 边；对称，0 表示无横向关系）
fn raw_lateral_score(index: &ConceptIndex, a_id: &str, b_id: &str) -> f64 {
    let mut best: f64 = 0.0;
    for (from, to) in [(a_id, b_id), (b_id, a_id)] {
        if let Some(rels) = index.relations.get(from) {
            for (_t, rel, conf) in rels.iter().filter(|(t, _, _)| t == to) {
                if rel != "equal" {
                    best = best.max(*conf);
                }
            }
        }
    }
    best
}

/// a 和 b 是否存在横向关系边（part_of/measures/related_to，双向判定；
/// class-aware：任一等价成员间有横向边即成立；equal 边不计入横向）
pub fn has_lateral_relation(index: &ConceptIndex, a_id: &str, b_id: &str) -> bool {
    for a in class_members(index, a_id) {
        for b in class_members(index, b_id) {
            if a != b && raw_lateral_score(index, &a, &b) > 0.0 {
                return true;
            }
        }
    }
    false
}

/// 横向关系最高置信度（对称，0 表示无横向关系；class-aware；不含 equal 边）
pub fn lateral_relation_score(index: &ConceptIndex, a_id: &str, b_id: &str) -> f64 {
    let mut best: f64 = 0.0;
    for a in class_members(index, a_id) {
        for b in class_members(index, b_id) {
            if a != b {
                best = best.max(raw_lateral_score(index, &a, &b));
            }
        }
    }
    best
}

/// a 和 b 是否相关（equal 同类 / 互为祖先后代 / 横向关系）
pub fn concepts_related(index: &ConceptIndex, a_id: &str, b_id: &str) -> bool {
    if a_id.is_empty() || b_id.is_empty() {
        return false;
    }
    same_concept_class(index, a_id, b_id)
        || is_ancestor_or_self(index, a_id, b_id)
        || is_ancestor_or_self(index, b_id, a_id)
        || has_lateral_relation(index, a_id, b_id)
}

/// 概念匹配（标准 vs 报告）：返回 (matched, pairs[(std_id, rep_id, relation)])
/// relation: equal / std_ancestor（标准覆盖更广）/ rep_ancestor（报告是上位）
pub fn match_concepts(
    index: &ConceptIndex,
    std_concept_ids: &[String],
    rep_concept_ids: &[String],
) -> (bool, Vec<(String, String, &'static str)>) {
    let mut pairs: Vec<(String, String, &'static str)> = Vec::new();
    for s in std_concept_ids.iter().filter(|s| !s.is_empty()) {
        for r in rep_concept_ids.iter().filter(|s| !s.is_empty()) {
            if s == r || same_concept_class(index, s, r) {
                pairs.push((s.clone(), r.clone(), "equal"));
                continue;
            }
            if is_ancestor_or_self(index, s, r) {
                pairs.push((s.clone(), r.clone(), "std_ancestor"));
                continue;
            }
            if is_ancestor_or_self(index, r, s) {
                pairs.push((s.clone(), r.clone(), "rep_ancestor"));
            }
        }
    }
    (!pairs.is_empty(), pairs)
}
/// 余弦相似度（纯函数）：a·b / (|a||b|)；零向量 / 维度不符 → 0
pub fn cosine_similarity(a: &[f64], b: &[f64]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..a.len() {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// 概念向量索引：concept_id → vector（输入 [{conceptId|id, vector}]）
pub fn build_concept_vector_index(concept_vectors: &[Value]) -> HashMap<String, Vec<f64>> {
    let mut m = HashMap::new();
    for cv in concept_vectors {
        let id = cv
            .get("conceptId")
            .or_else(|| cv.get("id"))
            .and_then(|v| v.as_str());
        let vec = cv.get("vector").and_then(|v| v.as_array());
        if let (Some(id), Some(arr)) = (id, vec) {
            let v: Vec<f64> = arr.iter().filter_map(|x| x.as_f64()).collect();
            if !id.is_empty() && !v.is_empty() {
                m.insert(id.to_string(), v);
            }
        }
    }
    m
}

/// 概念语义相似度得分（0~1）：两概念 embedding 的余弦相似度（负值截断为 0）
/// 无向量索引 / 任一侧无向量 → 0；同一概念 → 1
pub fn concept_semantic_score(
    vector_index: &HashMap<String, Vec<f64>>,
    a_id: &str,
    b_id: &str,
) -> f64 {
    if a_id.is_empty() || b_id.is_empty() {
        return 0.0;
    }
    if a_id == b_id {
        return 1.0;
    }
    match (vector_index.get(a_id), vector_index.get(b_id)) {
        (Some(va), Some(vb)) => cosine_similarity(va, vb).max(0.0),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree_index() -> ConceptIndex {
        // 电力 ← 变压器 ← 油浸式变压器；绕组 part_of 变压器
        let concepts = vec![
            serde_json::json!({"id": "c-power", "name": "电力"}),
            serde_json::json!({"id": "c-tf", "name": "变压器", "parentId": "c-power", "aliases": "[\"主变\"]"}),
            serde_json::json!({"id": "c-oil-tf", "name": "油浸式变压器", "parentId": "c-tf"}),
            serde_json::json!({"id": "c-winding", "name": "绕组", "kind": "part"}),
        ];
        let relations = vec![serde_json::json!({
            "fromConceptId": "c-winding", "toConceptId": "c-tf", "relation": "part_of", "confidence": 0.9
        })];
        build_concept_index(&concepts, &relations)
    }

    #[test]
    fn find_by_name_and_alias() {
        let idx = tree_index();
        assert_eq!(find_concept(&idx, "变压器").unwrap()["id"], "c-tf");
        assert_eq!(find_concept(&idx, "主变").unwrap()["id"], "c-tf");
        assert_eq!(find_concept(&idx, "主 变").unwrap()["id"], "c-tf");
        assert!(find_concept(&idx, "不存在").is_none());
    }

    #[test]
    fn ancestor_chain_and_relations() {
        let idx = tree_index();
        assert_eq!(
            get_ancestors(&idx, "c-oil-tf"),
            vec!["c-oil-tf", "c-tf", "c-power"]
        );
        assert!(is_ancestor_or_self(&idx, "c-power", "c-oil-tf"));
        assert!(!is_ancestor_or_self(&idx, "c-oil-tf", "c-power"));
        assert_eq!(
            get_descendants(&idx, "c-power"),
            vec!["c-power", "c-tf", "c-oil-tf"]
        );
        assert!(has_lateral_relation(&idx, "c-winding", "c-tf"));
        assert!((lateral_relation_score(&idx, "c-tf", "c-winding") - 0.9).abs() < 1e-9);
        assert!(concepts_related(&idx, "c-winding", "c-tf")); // 横向关系边
        assert!(!concepts_related(&idx, "c-winding", "c-oil-tf")); // 无直接树/关系连接（与 JS 一致，不做传递组合）
    }

    #[test]
    fn match_concepts_relations() {
        let idx = tree_index();
        let (m, pairs) = match_concepts(&idx, &["c-tf".into()], &["c-oil-tf".into()]);
        assert!(m);
        assert_eq!(pairs[0].2, "std_ancestor");
        let (m, pairs) = match_concepts(&idx, &["c-oil-tf".into()], &["c-tf".into()]);
        assert!(m);
        assert_eq!(pairs[0].2, "rep_ancestor");
        let (m, _) = match_concepts(&idx, &["c-power".into()], &["c-winding".into()]);
        assert!(!m); // 无树/关系连接
    }

    #[test]
    fn equal_class_identity() {
        // 主变(c-a) equal 主变压器(c-b) equal 主变压器(110kV)(c-c)：可传递等价类
        // c-b 是 c-child 的父（parentId），验证 equal 类与树结构组合
        let concepts = vec![
            serde_json::json!({"id": "c-a", "name": "主变"}),
            serde_json::json!({"id": "c-b", "name": "主变压器"}),
            serde_json::json!({"id": "c-c", "name": "主变压器(110kV)"}),
            serde_json::json!({"id": "c-child", "name": "主变绕组", "parentId": "c-b"}),
            serde_json::json!({"id": "c-other", "name": "无关概念"}),
        ];
        let relations = vec![
            serde_json::json!({"fromConceptId": "c-a", "toConceptId": "c-b", "relation": "equal", "confidence": 1.0}),
            serde_json::json!({"fromConceptId": "c-b", "toConceptId": "c-c", "relation": "equal", "confidence": 1.0}),
        ];
        let idx = build_concept_index(&concepts, &relations);

        // 传递性：a~b~c 同类
        assert!(same_concept_class(&idx, "c-a", "c-b"));
        assert!(same_concept_class(&idx, "c-b", "c-c"));
        assert!(same_concept_class(&idx, "c-a", "c-c")); // 传递
        assert!(!same_concept_class(&idx, "c-a", "c-other"));
        // 等价类成员（规范代表 = 最小 id = c-a）
        let members = class_members(&idx, "c-c");
        assert_eq!(members.len(), 3);
        assert!(members.contains(&"c-a".to_string()));

        // equal 同类 → match_concepts 判 equal
        let (m, pairs) = match_concepts(&idx, &["c-a".into()], &["c-c".into()]);
        assert!(m);
        assert_eq!(pairs[0].2, "equal");

        // equal 类 + 树组合：c-a（=c-b）是 c-child 的祖先（c-b 是 c-child 父）
        assert!(is_ancestor_or_self(&idx, "c-a", "c-child"));
        assert!(concepts_related(&idx, "c-a", "c-child"));

        // equal 边不计入横向关系
        assert!(!has_lateral_relation(&idx, "c-a", "c-b"));
        assert_eq!(lateral_relation_score(&idx, "c-a", "c-b"), 0.0);
    }

    /// WP-2：status='pruned' 的边在构建概念索引时被排除（召回时不可见）
    #[test]
    fn pruned_edges_excluded_from_index() {
        let concepts = vec![
            serde_json::json!({"id": "c-a", "name": "A"}),
            serde_json::json!({"id": "c-b", "name": "B"}),
            serde_json::json!({"id": "c-c", "name": "C"}),
        ];
        // c-a→c-b 是 active，c-a→c-c 是 pruned
        let relations = vec![
            serde_json::json!({"fromConceptId": "c-a", "toConceptId": "c-b", "relation": "part_of", "confidence": 0.9, "status": "active"}),
            serde_json::json!({"fromConceptId": "c-a", "toConceptId": "c-c", "relation": "part_of", "confidence": 0.2, "status": "pruned"}),
        ];
        let idx = build_concept_index(&concepts, &relations);
        // active 边在索引中
        assert!(idx
            .relations
            .get("c-a")
            .map(|v| v.iter().any(|(to, rel, _)| to == "c-b" && rel == "part_of"))
            .unwrap_or(false));
        // pruned 边被排除
        assert!(!idx
            .relations
            .get("c-a")
            .map(|v| v.iter().any(|(to, _, _)| to == "c-c"))
            .unwrap_or(false));
    }

    /// WP-2：status='pending'（单源 mined 待复核）的边在构建概念索引时被排除（召回时不可见，也不进 equal 等价类）
    #[test]
    fn pending_edges_excluded_from_index() {
        let concepts = vec![
            serde_json::json!({"id": "c-a", "name": "A"}),
            serde_json::json!({"id": "c-b", "name": "B"}),
            serde_json::json!({"id": "c-c", "name": "C"}),
        ];
        // c-a→c-b 是 active，c-a→c-c 是 pending（单源 mined 待复核）
        let relations = vec![
            serde_json::json!({"fromConceptId": "c-a", "toConceptId": "c-b", "relation": "part_of", "confidence": 0.9, "status": "active"}),
            serde_json::json!({"fromConceptId": "c-a", "toConceptId": "c-c", "relation": "equal", "confidence": 0.5, "status": "pending"}),
        ];
        let idx = build_concept_index(&concepts, &relations);
        // active 边在索引中
        assert!(idx
            .relations
            .get("c-a")
            .map(|v| v.iter().any(|(to, rel, _)| to == "c-b" && rel == "part_of"))
            .unwrap_or(false));
        // pending 边被排除
        assert!(!idx
            .relations
            .get("c-a")
            .map(|v| v.iter().any(|(to, _, _)| to == "c-c"))
            .unwrap_or(false));
        // pending 的 equal 边不得把 c-a/c-c 并入同一等价类
        assert_ne!(
            idx.equal_canonical.get("c-a"),
            idx.equal_canonical.get("c-c")
        );
    }

    #[test]
    fn semantic_score() {
        let vi = build_concept_vector_index(&[
            serde_json::json!({"conceptId": "a", "vector": [1.0, 0.0]}),
            serde_json::json!({"id": "b", "vector": [1.0, 1.0]}),
        ]);
        assert_eq!(concept_semantic_score(&vi, "a", "a"), 1.0);
        assert!(
            (concept_semantic_score(&vi, "a", "b") - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9
        );
        assert_eq!(concept_semantic_score(&vi, "a", "missing"), 0.0);
        assert_eq!(cosine_similarity(&[0.0, 0.0], &[1.0, 1.0]), 0.0);
    }
}
