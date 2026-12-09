// ============================================================================
// 数据规模观测（架构决策可观测性）
// ----------------------------------------------------------------------------
// 图数据（概念/关系边/条款引用边）走「全量加载 + 内存遍历」模型，向量走暴力
// 余弦（O(N)/查询）。本模块提供规模计数，越过阈值时触发存储/检索方案重估
// （如 sqlite-vec，见 REMEDIATION_PLAN #29 / F1）。同一指标集由
// scripts/eval/run.mjs 输出进 eval 报告（经 sqlite3 CLI 读同一 DB）。
// 阈值不在此定义：决策面在 eval 报告的 SCALE_THRESHOLDS，避免两处漂移。
// ============================================================================
use serde_json::{json, Value};

/// 规模指标：图数据表计数 + 向量按 collection 计数（纯函数，可单测）
pub fn scale_metrics(conn: &rusqlite::Connection) -> Result<Value, String> {
    let count = |sql: &str| -> Result<i64, String> {
        conn.query_row(sql, [], |r| r.get(0))
            .map_err(|e| e.to_string())
    };
    let mut stmt = conn
        .prepare(
            "SELECT collection, COUNT(*) FROM embeddings GROUP BY collection ORDER BY COUNT(*) DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let embeddings: Vec<Value> = rows
        .into_iter()
        .map(|(collection, n)| json!({ "collection": collection, "n": n }))
        .collect();
    Ok(json!({
        "ontology_concepts": count("SELECT COUNT(*) FROM ontology_concepts")?,
        "concept_relations": count("SELECT COUNT(*) FROM concept_relations")?,
        "review_concept_links": count("SELECT COUNT(*) FROM review_concept_links")?,
        "clause_relations": count("SELECT COUNT(*) FROM clause_relations")?,
        "clauses": count("SELECT COUNT(*) FROM clauses")?,
        "clauses_testable": count("SELECT COUNT(*) FROM clauses WHERE is_testable_item=1")?,
        "report_items": count("SELECT COUNT(*) FROM report_items")?,
        "embeddings_by_collection": embeddings,
    }))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/scale.rs → impl）----
pub fn db_scale_metrics_impl(db: &crate::db::DbState) -> Result<Value, String> {
    let conn = db.lock();
    scale_metrics(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE ontology_concepts (id TEXT PRIMARY KEY, name TEXT NOT NULL);
             CREATE TABLE concept_relations (from_concept_id TEXT, to_concept_id TEXT, relation TEXT);
             CREATE TABLE review_concept_links (from_concept_id TEXT, to_concept_id TEXT, relation TEXT, scope TEXT);
             CREATE TABLE clause_relations (from_clause_id TEXT, to_clause_id TEXT, relation TEXT);
             CREATE TABLE clauses (clause_id TEXT PRIMARY KEY, is_testable_item INTEGER);
             CREATE TABLE report_items (item_id TEXT PRIMARY KEY);
             CREATE TABLE embeddings (collection TEXT, ref_id TEXT, vector BLOB);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn counts_known_rows() {
        let conn = setup_db();
        conn.execute(
            "INSERT INTO ontology_concepts VALUES ('c1','变压器'),('c2','绕组')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO concept_relations VALUES ('c2','c1','part_of')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO review_concept_links VALUES ('c1','c2','related_to','global')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clause_relations VALUES ('4.1','4.2','references')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clauses VALUES ('4.1',1),('4.2',1),('4.3',0)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO report_items VALUES ('i1'),('i2'),('i3')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO embeddings VALUES ('concept','c1',x'00'),('concept','c2',x'00'),('clause','4.1',x'00')",
            [],
        )
        .unwrap();

        let m = scale_metrics(&conn).unwrap();
        assert_eq!(m["ontology_concepts"], 2);
        assert_eq!(m["concept_relations"], 1);
        assert_eq!(m["review_concept_links"], 1);
        assert_eq!(m["clause_relations"], 1);
        assert_eq!(m["clauses"], 3);
        assert_eq!(m["clauses_testable"], 2);
        assert_eq!(m["report_items"], 3);
        // 按 collection 分组、降序
        let emb = m["embeddings_by_collection"].as_array().unwrap();
        assert_eq!(emb.len(), 2);
        assert_eq!(emb[0]["collection"], "concept");
        assert_eq!(emb[0]["n"], 2);
        assert_eq!(emb[1]["collection"], "clause");
        assert_eq!(emb[1]["n"], 1);
    }

    #[test]
    fn empty_db_all_zero() {
        let conn = setup_db();
        let m = scale_metrics(&conn).unwrap();
        assert_eq!(m["ontology_concepts"], 0);
        assert_eq!(m["clauses_testable"], 0);
        assert!(m["embeddings_by_collection"].as_array().unwrap().is_empty());
    }
}
