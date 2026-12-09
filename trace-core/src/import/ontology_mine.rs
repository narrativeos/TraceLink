// ============================================================================
// 本体关系边自动挖掘（WP-3：全自动本体维护，无人在环）
// ----------------------------------------------------------------------------
// 从既有标引数据（ontology_concepts / clause_ontology / embeddings）挖掘概念关系边，
// 写入 concept_relations（经 save_concept_relations_impl，自动多源佐证 + 置信度 + 剪枝）。
// 挖掘是幂等的：同源（source_ref）重复挖掘不增佐证、不重复建边。
//
// 挖掘通道（WP-3 确定性部分；LLM part_of/measures 见后续 WP）：
//   1. equal by alias：名称/别名归一化后交集 → equal（身份等价，Union-Find 依据）
//   2. related_to by co-occurrence：同条款共现 → related_to（跨标准佐证提升置信度）
//   3. equal by embedding：向量余弦 ≥ 阈值 → equal（语义等价，规模守卫）
// 安全机制：所有挖掘边 source='mined'（基础置信度 0.5），靠多源佐证提升、时间衰减剪枝，
// 无人在环下由置信度模型（db/ontology/confidence.rs）兜底质量。
// ============================================================================
use std::collections::{HashMap, HashSet};

use crate::alignment::ontology_index::normalize_concept_key;
use crate::db::ontology::{
    prune_low_confidence_edges_impl, save_concept_relations_impl, ConceptRelation,
};
use serde::Serialize;

/// 挖掘报告（各通道候选边数 + 剪枝后活跃边总数）
#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct MineReport {
    /// alias 交集挖掘出的 equal 候选边数
    pub equal_alias: usize,
    /// 向量相似挖掘出的 equal 候选边数
    pub equal_embed: usize,
    /// 条款共现挖掘出的 related_to 候选边数（按 标准×对 计）
    pub related_cooccur: usize,
    /// 剪枝后 concept_relations 中 status='active' 的边总数
    pub total_active_edges: usize,
    /// 本次挖掘涉及的概念节点 ID（供前端精准动效）
    pub changed_node_ids: Vec<String>,
}

/// 语义等价余弦阈值（保守，避免误判同义为等价）
const EMBED_EQUAL_THRESHOLD: f64 = 0.95;
/// 语义等价挖掘的规模守卫（超过则跳过 O(N²) 向量比对，返回 0）
const EMBED_EQUAL_MAX_CONCEPTS: usize = 5000;
/// 单条款共现概念数上限（超过视为「枢纽条款」，共现信号弱，跳过）
const COOCCUR_MAX_CONCEPTS_PER_CLAUSE: usize = 8;

/// 挖掘本体关系边（全自动，无人在环）。幂等：重复挖掘不增佐证、不重复建边。
/// `include_embedding=false` 跳过 O(N²) 向量通道（导入后实时快跑用）；`true` 全量（启动/手动）。
pub fn mine_ontology_edges_impl(
    conn: &mut rusqlite::Connection,
    include_embedding: bool,
) -> Result<MineReport, String> {
    let mut report = MineReport::default();
    let (alias_count, alias_nodes) = mine_equal_by_alias(conn)?;
    report.equal_alias = alias_count;
    report.changed_node_ids.extend(alias_nodes);
    let (cooccur_count, cooccur_nodes) = mine_related_by_cooccurrence(conn)?;
    report.related_cooccur = cooccur_count;
    report.changed_node_ids.extend(cooccur_nodes);
    if include_embedding {
        let (embed_count, embed_nodes) = mine_equal_by_embedding(conn)?;
        report.equal_embed = embed_count;
        report.changed_node_ids.extend(embed_nodes);
    }
    // 去重
    report.changed_node_ids.sort();
    report.changed_node_ids.dedup();
    // 挖掘后剪枝（衰减后的低置信边）
    let _ = prune_low_confidence_edges_impl(conn)?;
    let active_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM concept_relations WHERE COALESCE(status, 'active') = 'active'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    report.total_active_edges = active_count as usize;
    Ok(report)
}

/// 对称关系端点归一化（from ≤ to），避免 (A,B) 与 (B,A) 重复建边
fn normalize_pair(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

/// 概念的 identity 字符串集合（名称 + 别名，归一化；≥2 字符避免单字误配）
fn identity_strings(name: &str, aliases: &Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    let k = normalize_concept_key(name);
    if k.chars().count() >= 2 {
        out.push(k);
    }
    if let Some(a) = aliases {
        if let Ok(arr) = serde_json::from_str::<Vec<String>>(a) {
            for alias in arr {
                let k = normalize_concept_key(&alias);
                if k.chars().count() >= 2 {
                    out.push(k);
                }
            }
        }
    }
    out
}

/// 余弦相似度（维度不一致或零向量 → 0.0）
fn cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(x, y)| (*x as f64) * (*y as f64))
        .sum();
    let mag_a: f64 = a.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    let mag_b: f64 = b.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    if mag_a > 0.0 && mag_b > 0.0 {
        dot / (mag_a * mag_b)
    } else {
        0.0
    }
}

/// 通道 1：equal by alias —— 名称/别名归一化后交集的概念两两 equal。
/// 用 identity 字符串 → 概念 id 的哈希表，避免 O(N²) 全对比较。
fn mine_equal_by_alias(conn: &mut rusqlite::Connection) -> Result<(usize, Vec<String>), String> {
    let concepts = load_concepts(conn)?;
    let mut by_identity: HashMap<String, Vec<String>> = HashMap::new();
    for (id, name, aliases) in &concepts {
        for s in identity_strings(name, aliases) {
            by_identity.entry(s).or_default().push(id.clone());
        }
    }
    let mut edges: HashSet<(String, String)> = HashSet::new();
    for ids in by_identity.values() {
        if ids.len() < 2 {
            continue;
        }
        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                edges.insert(normalize_pair(&ids[i], &ids[j]));
            }
        }
    }
    let relations: Vec<ConceptRelation> = edges
        .iter()
        .map(|(f, t)| ConceptRelation {
            from_concept_id: f.clone(),
            to_concept_id: t.clone(),
            relation: "equal".into(),
            source: "mined".into(),
            source_side: "standard".into(),
            source_ref: "mine:alias".into(),
            ..Default::default()
        })
        .collect();
    save_concept_relations_impl(conn, relations)?;
    // 收集涉及的概念节点 ID
    let mut node_ids: Vec<String> = edges
        .iter()
        .flat_map(|(f, t)| vec![f.clone(), t.clone()])
        .collect();
    node_ids.sort();
    node_ids.dedup();
    Ok((edges.len(), node_ids))
}

/// 通道 3：equal by embedding —— 概念向量余弦 ≥ 阈值的两两 equal（规模守卫）。
fn mine_equal_by_embedding(
    conn: &mut rusqlite::Connection,
) -> Result<(usize, Vec<String>), String> {
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM ontology_concepts", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if count as usize > EMBED_EQUAL_MAX_CONCEPTS {
        return Ok((0, Vec::new())); // 规模过大，跳过 O(N²)
    }
    let vectors = load_concept_vectors(conn)?;
    let ids: Vec<&String> = vectors.keys().collect();
    let mut edges: HashSet<(String, String)> = HashSet::new();
    for i in 0..ids.len() {
        for j in (i + 1)..ids.len() {
            if cosine(&vectors[ids[i]], &vectors[ids[j]]) >= EMBED_EQUAL_THRESHOLD {
                edges.insert(normalize_pair(ids[i], ids[j]));
            }
        }
    }
    let relations: Vec<ConceptRelation> = edges
        .iter()
        .map(|(f, t)| ConceptRelation {
            from_concept_id: f.clone(),
            to_concept_id: t.clone(),
            relation: "equal".into(),
            source: "mined".into(),
            source_side: "standard".into(),
            source_ref: "mine:embed".into(),
            ..Default::default()
        })
        .collect();
    save_concept_relations_impl(conn, relations)?;
    let mut node_ids: Vec<String> = edges
        .iter()
        .flat_map(|(f, t)| vec![f.clone(), t.clone()])
        .collect();
    node_ids.sort();
    node_ids.dedup();
    Ok((edges.len(), node_ids))
}

/// 加载全部概念 (id, name, aliases)
fn load_concepts(
    conn: &rusqlite::Connection,
) -> Result<Vec<(String, String, Option<String>)>, String> {
    let mut stmt = conn
        .prepare("SELECT id, name, aliases FROM ontology_concepts ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    rows.map(|r| r.map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, String>>()
}

/// 加载全部概念向量（collection='concept'；同一 ref_id 取最新一条，后写覆盖）
fn load_concept_vectors(conn: &rusqlite::Connection) -> Result<HashMap<String, Vec<f32>>, String> {
    let mut stmt = conn
        .prepare("SELECT ref_id, vector FROM embeddings WHERE collection = 'concept' ORDER BY ref_id, id")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut out: HashMap<String, Vec<f32>> = HashMap::new();
    for row in rows {
        let (ref_id, blob) = row.map_err(|e| e.to_string())?;
        let vec: Vec<f32> = blob
            .chunks(4)
            .filter_map(|c| {
                if c.len() == 4 {
                    Some(f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                } else {
                    None
                }
            })
            .collect();
        if !vec.is_empty() {
            out.insert(ref_id, vec);
        }
    }
    Ok(out)
}

/// 通道 2：related_to by co-occurrence —— 同条款共现的概念两两 related_to。
/// 跨标准佐证：source_ref = "mine:cooccur:<standard_id>"，同一对在不同标准各算一次佐证。
fn mine_related_by_cooccurrence(
    conn: &mut rusqlite::Connection,
) -> Result<(usize, Vec<String>), String> {
    // 块内完成查询并释放 stmt 的不可变借用，供后续 save 的可变借用
    let collected: Vec<(String, String, String)> = {
        let mut stmt = conn
            .prepare("SELECT standard_id, clause_id, concept_id FROM clause_ontology")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.map(|r| r.map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, String>>()?
    };

    // 按 (standard_id, clause_id) 分组概念
    let mut by_clause: HashMap<(String, String), HashSet<String>> = HashMap::new();
    for (std, clause, concept) in collected {
        by_clause.entry((std, clause)).or_default().insert(concept);
    }

    // 对每个「适中」条款，概念两两 related_to；收集 (from, to, standard_id) 三元组
    let mut edges: HashSet<(String, String, String)> = HashSet::new();
    for ((std, _clause), concepts) in &by_clause {
        if concepts.len() < 2 || concepts.len() > COOCCUR_MAX_CONCEPTS_PER_CLAUSE {
            continue;
        }
        let sorted: Vec<&String> = concepts.iter().collect();
        for i in 0..sorted.len() {
            for j in (i + 1)..sorted.len() {
                let (f, t) = normalize_pair(sorted[i], sorted[j]);
                edges.insert((f, t, std.clone()));
            }
        }
    }

    let relations: Vec<ConceptRelation> = edges
        .iter()
        .map(|(f, t, std)| ConceptRelation {
            from_concept_id: f.clone(),
            to_concept_id: t.clone(),
            relation: "related_to".into(),
            source: "mined".into(),
            source_side: "standard".into(),
            source_ref: format!("mine:cooccur:{}", std),
            ..Default::default()
        })
        .collect();
    save_concept_relations_impl(conn, relations)?;
    // 收集涉及的概念节点 ID
    let mut node_ids: Vec<String> = edges
        .iter()
        .flat_map(|(f, t, _)| vec![f.clone(), t.clone()])
        .collect();
    node_ids.sort();
    node_ids.dedup();
    Ok((edges.len(), node_ids))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ontology::list_concept_relations_impl;
    use crate::db::schema::migrate;

    fn fresh_conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn
    }

    fn add_concept(conn: &rusqlite::Connection, id: &str, name: &str, aliases: Option<&str>) {
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, aliases) VALUES (?1, ?2, ?3)",
            rusqlite::params![id, name, aliases],
        )
        .unwrap();
    }

    fn add_standard(conn: &rusqlite::Connection, id: &str) {
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES (?1, ?2, ?3)",
            rusqlite::params![id, format!("GB{}", id), format!("Std {}", id)],
        )
        .unwrap();
    }

    /// 通道 1：共享别名的两个概念 → equal 边（source=mined, source_ref=mine:alias）
    #[test]
    fn mine_equal_by_alias_shared_alias() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a", "主变", Some(r#"["主变压器"]"#));
        add_concept(&conn, "c-b", "主变压器", None);
        add_concept(&conn, "c-c", "绝缘油", None); // 无关

        let (n, _nodes) = mine_equal_by_alias(&mut conn).unwrap();
        assert_eq!(n, 1);
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].relation, "equal");
        assert_eq!(rels[0].source, "mined");
        assert_eq!(rels[0].source_ref, "mine:alias");
        // 端点归一化（c-a < c-b）
        assert_eq!(rels[0].from_concept_id, "c-a");
        assert_eq!(rels[0].to_concept_id, "c-b");
    }

    /// 通道 2：同条款共现 → related_to；跨标准佐证提升置信度
    #[test]
    fn mine_related_by_cooccurrence_cross_standard() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a", "绕组", None);
        add_concept(&conn, "c-b", "变压器", None);
        add_standard(&conn, "s1");
        // 标准 s1 的条款 cl1 同时标引 c-a + c-b
        conn.execute(
            "INSERT INTO clauses (standard_id, clause_id, title) VALUES ('s1', 'cl1', 'T')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clause_ontology (standard_id, clause_id, concept_id) VALUES ('s1', 'cl1', 'c-a'), ('s1', 'cl1', 'c-b')",
            [],
        )
        .unwrap();

        let (n, _nodes) = mine_related_by_cooccurrence(&mut conn).unwrap();
        assert_eq!(n, 1);
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].relation, "related_to");
        assert_eq!(rels[0].corroborations, 1);
        assert!((rels[0].confidence - 0.5).abs() < 1e-9); // mined 单来源

        // 标准 s2 也有同一对共现 → 佐证 +1 → 0.6
        add_standard(&conn, "s2");
        conn.execute(
            "INSERT INTO clauses (standard_id, clause_id, title) VALUES ('s2', 'cl1', 'T')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clause_ontology (standard_id, clause_id, concept_id) VALUES ('s2', 'cl1', 'c-a'), ('s2', 'cl1', 'c-b')",
            [],
        )
        .unwrap();
        let _ = mine_related_by_cooccurrence(&mut conn).unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1); // 不重复建边
        assert_eq!(rels[0].corroborations, 2);
        assert!((rels[0].confidence - 0.6).abs() < 1e-9);
    }

    /// 通道 3：向量余弦 ≥ 阈值 → equal 边
    #[test]
    fn mine_equal_by_embedding_similar_vectors() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a", "A", None);
        add_concept(&conn, "c-b", "B", None);
        add_concept(&conn, "c-c", "C", None);
        // c-a 与 c-b 向量相同（余弦 1.0），c-c 正交（余弦 0）
        let blob = |v: &[f32]| -> Vec<u8> {
            let mut b = Vec::new();
            for x in v {
                b.extend_from_slice(&x.to_le_bytes());
            }
            b
        };
        conn.execute(
            "INSERT INTO embeddings (collection, ref_id, model, dim, vector) VALUES ('concept', 'c-a', 'm', 2, ?1), ('concept', 'c-b', 'm', 2, ?2), ('concept', 'c-c', 'm', 2, ?3)",
            rusqlite::params![blob(&[1.0, 0.0]), blob(&[1.0, 0.0]), blob(&[0.0, 1.0])],
        )
        .unwrap();

        let (n, _nodes) = mine_equal_by_embedding(&mut conn).unwrap();
        assert_eq!(n, 1); // 只有 c-a~c-b
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].relation, "equal");
        assert_eq!(rels[0].source_ref, "mine:embed");
        assert_eq!(rels[0].from_concept_id, "c-a");
        assert_eq!(rels[0].to_concept_id, "c-b");
    }

    /// 幂等：重复挖掘不增佐证、不重复建边
    #[test]
    fn mine_is_idempotent() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a", "主变", Some(r#"["主变压器"]"#));
        add_concept(&conn, "c-b", "主变压器", None);
        add_standard(&conn, "s1");
        conn.execute(
            "INSERT INTO clauses (standard_id, clause_id, title) VALUES ('s1', 'cl1', 'T')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clause_ontology (standard_id, clause_id, concept_id) VALUES ('s1', 'cl1', 'c-a'), ('s1', 'cl1', 'c-b')",
            [],
        )
        .unwrap();

        let r1 = mine_ontology_edges_impl(&mut conn, true).unwrap();
        let count1: i64 = conn
            .query_row("SELECT COUNT(*) FROM concept_relations", [], |r| r.get(0))
            .unwrap();
        let corr1 = list_concept_relations_impl(&conn)
            .unwrap()
            .iter()
            .find(|r| r.relation == "related_to")
            .map(|r| r.corroborations)
            .unwrap();

        // 再跑一次
        let r2 = mine_ontology_edges_impl(&mut conn, true).unwrap();
        let count2: i64 = conn
            .query_row("SELECT COUNT(*) FROM concept_relations", [], |r| r.get(0))
            .unwrap();
        let corr2 = list_concept_relations_impl(&conn)
            .unwrap()
            .iter()
            .find(|r| r.relation == "related_to")
            .map(|r| r.corroborations)
            .unwrap();

        assert_eq!(count1, count2); // 边数不变
        assert_eq!(corr1, corr2); // 佐证数不变
        assert_eq!(r1.total_active_edges, r2.total_active_edges);
    }

    /// 真实 DB 挖掘（开发工具）：设 TRACELINK_DB 时对真实库跑挖掘并报告边数（只报告，不断言）。
    /// 幂等：重复跑不增边。
    /// 用法：TRACELINK_DB="$HOME/.TraceLink/tracelink.db" \
    ///       cargo test mine_real_db -- --nocapture
    #[test]
    fn mine_real_db_if_env_set() {
        let path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB，跳过真实库挖掘");
                return;
            }
        };
        let mut conn = rusqlite::Connection::open(&path).expect("无法打开真实 DB");
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .unwrap();
        let before: i64 = conn
            .query_row("SELECT COUNT(*) FROM concept_relations", [], |r| r.get(0))
            .unwrap();
        let report = mine_ontology_edges_impl(&mut conn, true).expect("挖掘失败");
        let after: i64 = conn
            .query_row("SELECT COUNT(*) FROM concept_relations", [], |r| r.get(0))
            .unwrap();
        eprintln!(
            "[TraceLink] 真实库挖掘: {} → {} 条边（equal_alias={}, equal_embed={}, related_cooccur={}, active={}）",
            before, after, report.equal_alias, report.equal_embed, report.related_cooccur, report.total_active_edges
        );
    }
}
