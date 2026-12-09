// ============================================================================
// parse_artifacts：解析产物落库（WP-B 溯源 + 去重复用）
// ----------------------------------------------------------------------------
// 一行 = 一份自持产物（一个 PDF 的一次解析结果）。作用：
//   1) 复现归因：`producer.version` / `tier` / `parse_mode` / `sha256` 必须可查（WP-05）；
//   2) 去重复用：`(sha256, mineru_tier, popo_model)` 命中 ⇒ 跳过 MinerU/Popo，不重复消耗配额；
//   3) 出境归因：`endpoint_class`（local/remote）随产物落库 —— 解析通道也要能回答
//      「这份结果是不是把 PDF 全文送出去了」。
// 产物文件不在库里（可能几十 MB），库里存路径 + 哈希：库备份轻、产物可单独清理，
// 但清理后必须能如实回答「产物已清理，无法复现解析」（O2：默认保留 + 手动清理入口）。
// ============================================================================
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

#[derive(Debug, Clone, Default)]
pub struct ArtifactRow {
    pub doc_id: String,
    pub pdf_path: String,
    pub pdf_sha256: String,
    pub artifact_dir: String,
    pub sha256: String,
    pub mineru_base: String,
    pub mineru_job_id: String,
    pub mineru_version: String,
    pub mineru_tier: String,
    pub mineru_parse_mode: String,
    pub mineru_model: String,
    pub mineru_duration_ms: i64,
    pub popo_base: String,
    pub popo_task_id: String,
    pub popo_model: String,
    pub popo_version: String,
    pub tree_path: String,
    pub page_count: i64,
    pub node_count: i64,
    pub grid_count: i64,
    pub location_count: i64,
    pub endpoint_class: String,
    pub meta: Value,
}

const SELECT_COLS: &str = "doc_id, pdf_path, pdf_sha256, artifact_dir, sha256, \
     mineru_base, mineru_job_id, mineru_version, mineru_tier, mineru_parse_mode, mineru_model, \
     mineru_duration_ms, popo_base, popo_task_id, popo_model, popo_version, tree_path, \
     page_count, node_count, grid_count, location_count, endpoint_class, meta, created_at, updated_at";

fn row_to_json(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let meta_raw: Option<String> = r.get(22)?;
    Ok(json!({
        "doc_id": r.get::<_, String>(0)?,
        "pdf_path": r.get::<_, String>(1)?,
        "pdf_sha256": r.get::<_, String>(2)?,
        "artifact_dir": r.get::<_, String>(3)?,
        "sha256": r.get::<_, String>(4)?,
        "mineru_base": r.get::<_, Option<String>>(5)?,
        "mineru_job_id": r.get::<_, Option<String>>(6)?,
        "mineru_version": r.get::<_, Option<String>>(7)?,
        "mineru_tier": r.get::<_, Option<String>>(8)?,
        "mineru_parse_mode": r.get::<_, Option<String>>(9)?,
        "mineru_model": r.get::<_, Option<String>>(10)?,
        "mineru_duration_ms": r.get::<_, i64>(11)?,
        "popo_base": r.get::<_, Option<String>>(12)?,
        "popo_task_id": r.get::<_, Option<String>>(13)?,
        "popo_model": r.get::<_, Option<String>>(14)?,
        "popo_version": r.get::<_, Option<String>>(15)?,
        "tree_path": r.get::<_, Option<String>>(16)?,
        "page_count": r.get::<_, i64>(17)?,
        "node_count": r.get::<_, i64>(18)?,
        "grid_count": r.get::<_, i64>(19)?,
        "location_count": r.get::<_, i64>(20)?,
        "endpoint_class": r.get::<_, Option<String>>(21)?,
        "meta": meta_raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
        "created_at": r.get::<_, String>(23)?,
        "updated_at": r.get::<_, String>(24)?,
    }))
}

fn null_if_empty(s: &str) -> Option<&str> {
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// UPSERT（同一 doc_id 重跑覆盖，保留 created_at）
pub fn upsert(conn: &Connection, a: &ArtifactRow) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO parse_artifacts (doc_id, pdf_path, pdf_sha256, artifact_dir, sha256,
             mineru_base, mineru_job_id, mineru_version, mineru_tier, mineru_parse_mode, mineru_model,
             mineru_duration_ms, popo_base, popo_task_id, popo_model, popo_version, tree_path,
             page_count, node_count, grid_count, location_count, endpoint_class, meta)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)
         ON CONFLICT(doc_id) DO UPDATE SET
             pdf_path=excluded.pdf_path, pdf_sha256=excluded.pdf_sha256,
             artifact_dir=excluded.artifact_dir, sha256=excluded.sha256,
             mineru_base=excluded.mineru_base, mineru_job_id=excluded.mineru_job_id,
             mineru_version=excluded.mineru_version, mineru_tier=excluded.mineru_tier,
             mineru_parse_mode=excluded.mineru_parse_mode, mineru_model=excluded.mineru_model,
             mineru_duration_ms=excluded.mineru_duration_ms,
             popo_base=excluded.popo_base, popo_task_id=excluded.popo_task_id,
             popo_model=excluded.popo_model, popo_version=excluded.popo_version,
             tree_path=excluded.tree_path, page_count=excluded.page_count,
             node_count=excluded.node_count, grid_count=excluded.grid_count,
             location_count=excluded.location_count, endpoint_class=excluded.endpoint_class,
             meta=excluded.meta, updated_at=datetime('now')",
        rusqlite::params![
            a.doc_id, a.pdf_path, a.pdf_sha256, a.artifact_dir, a.sha256,
            null_if_empty(&a.mineru_base), null_if_empty(&a.mineru_job_id),
            null_if_empty(&a.mineru_version), null_if_empty(&a.mineru_tier),
            null_if_empty(&a.mineru_parse_mode), null_if_empty(&a.mineru_model),
            a.mineru_duration_ms,
            null_if_empty(&a.popo_base), null_if_empty(&a.popo_task_id),
            null_if_empty(&a.popo_model), null_if_empty(&a.popo_version),
            null_if_empty(&a.tree_path),
            a.page_count, a.node_count, a.grid_count, a.location_count,
            null_if_empty(&a.endpoint_class),
            a.meta.to_string()
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, doc_id: &str) -> Result<Option<Value>, rusqlite::Error> {
    conn.query_row(
        &format!("SELECT {SELECT_COLS} FROM parse_artifacts WHERE doc_id = ?1"),
        [doc_id],
        row_to_json,
    )
    .optional()
}

/// 去重复用：稳定产物哈希 + tier + Popo 模型都一致才可复用。
/// 为什么必须带 tier/model：换了 tier 或 Popo 模型，产物内容就不同 —— 只按 sha 复用
/// 等于把「不同解析」冒充成同一份证据。
pub fn find_reusable(
    conn: &Connection,
    sha256: &str,
    tier: &str,
    popo_model: &str,
) -> Result<Option<Value>, rusqlite::Error> {
    conn.query_row(
        &format!(
            "SELECT {SELECT_COLS} FROM parse_artifacts \
             WHERE sha256 = ?1 AND COALESCE(mineru_tier,'') = ?2 AND COALESCE(popo_model,'') = ?3 \
             ORDER BY updated_at DESC LIMIT 1"
        ),
        rusqlite::params![sha256, tier, popo_model],
        row_to_json,
    )
    .optional()
}

/// 按**输入 PDF** 哈希复用（同一 PDF + 同一 tier + 同一 Popo 模型 ⇒ 直接复用已有产物，
/// 不再消耗一次服务端配额）。
/// 诚实边界：MinerU 重跑不保证逐字节一致（模型非确定性），所以这里复用的是「已有证据」，
/// 不是「重跑预测」⇒ 必须同时命中 tier/model，且产物文件仍在（由调用方核验）。
pub fn find_reusable_by_pdf(
    conn: &Connection,
    pdf_sha256: &str,
    tier: &str,
    popo_model: &str,
) -> Result<Option<Value>, rusqlite::Error> {
    conn.query_row(
        &format!(
            "SELECT {SELECT_COLS} FROM parse_artifacts \
             WHERE pdf_sha256 = ?1 AND COALESCE(mineru_tier,'') = ?2 AND COALESCE(popo_model,'') = ?3 \
             ORDER BY updated_at DESC LIMIT 1"
        ),
        rusqlite::params![pdf_sha256, tier, popo_model],
        row_to_json,
    )
    .optional()
}

pub fn list(conn: &Connection, limit: i64) -> Result<Vec<Value>, rusqlite::Error> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SELECT_COLS} FROM parse_artifacts ORDER BY updated_at DESC LIMIT ?1"
    ))?;
    let rows = stmt.query_map([limit], row_to_json)?;
    rows.collect()
}

/// 产物文件是否还在（清理过后必须能如实回答「无法复现」）
pub fn artifacts_present(conn: &Connection, doc_id: &str) -> bool {
    let dir: Option<String> = conn
        .query_row(
            "SELECT artifact_dir FROM parse_artifacts WHERE doc_id = ?1",
            [doc_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    match dir {
        Some(d) => {
            let p = std::path::Path::new(&d);
            p.join("middle_json.json").is_file() && p.join("markdown.md").is_file()
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE parse_artifacts (
                doc_id TEXT PRIMARY KEY, pdf_path TEXT NOT NULL, pdf_sha256 TEXT NOT NULL,
                artifact_dir TEXT NOT NULL, sha256 TEXT NOT NULL,
                mineru_base TEXT, mineru_job_id TEXT, mineru_version TEXT, mineru_tier TEXT,
                mineru_parse_mode TEXT, mineru_model TEXT, mineru_duration_ms INTEGER DEFAULT 0,
                popo_base TEXT, popo_task_id TEXT, popo_model TEXT, popo_version TEXT,
                tree_path TEXT,
                page_count INTEGER DEFAULT 0, node_count INTEGER DEFAULT 0,
                grid_count INTEGER DEFAULT 0, location_count INTEGER DEFAULT 0,
                endpoint_class TEXT, meta TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );",
        )
        .unwrap();
        c
    }

    fn row(sha: &str, tier: &str, model: &str) -> ArtifactRow {
        ArtifactRow {
            doc_id: format!("doc-{sha}"),
            pdf_path: "/x/y.pdf".into(),
            pdf_sha256: "pdfsha".into(),
            artifact_dir: format!("/parse/{sha}"),
            sha256: sha.into(),
            mineru_tier: tier.into(),
            mineru_model: "MinerU2.5-Pro".into(),
            mineru_version: "4.0.1".into(),
            popo_model: model.into(),
            popo_task_id: "t1".into(),
            node_count: 67,
            grid_count: 8,
            endpoint_class: "local".into(),
            meta: json!({ "page_range": "1-11" }),
            ..Default::default()
        }
    }

    #[test]
    fn upsert_then_get_roundtrip_keeps_provenance() {
        let c = setup();
        upsert(&c, &row("sha-a", "standard", "mineru")).unwrap();
        let got = get(&c, "doc-sha-a").unwrap().unwrap();
        assert_eq!(got["mineru_version"], "4.0.1");
        assert_eq!(got["mineru_tier"], "standard");
        assert_eq!(got["node_count"], 67);
        assert_eq!(got["meta"]["page_range"], "1-11", "meta JSON 必须原样取回");
        assert_eq!(got["endpoint_class"], "local");
    }

    #[test]
    fn reuse_requires_same_tier_and_popo_model() {
        let c = setup();
        upsert(&c, &row("sha-a", "standard", "mineru")).unwrap();
        assert!(find_reusable(&c, "sha-a", "standard", "mineru")
            .unwrap()
            .is_some());
        assert!(
            find_reusable(&c, "sha-a", "flash", "mineru")
                .unwrap()
                .is_none(),
            "换 tier 不是同一份证据"
        );
        assert!(
            find_reusable(&c, "sha-a", "standard", "glm-ocr")
                .unwrap()
                .is_none(),
            "换 Popo 模型同理"
        );
    }

    #[test]
    fn upsert_twice_updates_in_place_without_duplicating() {
        let c = setup();
        upsert(&c, &row("sha-a", "standard", "mineru")).unwrap();
        let mut r = row("sha-a", "standard", "mineru");
        r.node_count = 70;
        r.popo_task_id = "t2".into();
        upsert(&c, &r).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM parse_artifacts", [], |x| x.get(0))
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(get(&c, "doc-sha-a").unwrap().unwrap()["node_count"], 70);
    }

    #[test]
    fn artifacts_present_reports_cleaned_up_artifacts_honestly() {
        let c = setup();
        let dir = std::env::temp_dir().join(format!("tl-parse-present-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("middle_json.json"), "{}").unwrap();
        let mut r = row("sha-p", "standard", "mineru");
        r.doc_id = "d-p".into();
        r.artifact_dir = dir.to_string_lossy().to_string();
        upsert(&c, &r).unwrap();
        assert!(!artifacts_present(&c, "d-p"), "缺 markdown.md 就是证据不全");
        std::fs::write(dir.join("markdown.md"), "# x").unwrap();
        assert!(artifacts_present(&c, "d-p"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
