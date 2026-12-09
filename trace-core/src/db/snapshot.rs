//! WP-39 结论快照哈希链 —— 结论数据本身的完整性校验。
//!
//! 设计要点（`REMEDIATION_PLAN.md` §10 H4 + 验收 line 778）：
//!  * **审计链（WP-38）记「谁在何时做了什么动作」，但对结论表本身的直接 UPDATE 失明**：
//!    一次绕过封装的 `UPDATE matrix_rows SET status='pass'` 不会留下任何审计行。
//!    本模块对每个会话的**结论数据本身**（8 张结论表）取快照哈希并串链：直接改结论表
//!    会让最新快照与重算值不符，[`verify_integrity_impl`] 报红。
//!  * **快照哈希必须 canonical**：表 / 行 / 列顺序固定，与 SQLite 行物理格式无关（原则 2）。
//!    因 `serde_json` 启用 `preserve_order`（对象是插入序），canonical 序列化**必须用数组**
//!    （位置定序），与 `audit::canonical_row` 同一手法。
//!  * **追加式由数据库强制**：`conclusion_snapshots` 上的 `BEFORE UPDATE / DELETE` 触发器
//!    `RAISE(ABORT)`（v56 迁移）。
//!  * **与业务写入同事务**：[`record_snapshot`] 只接受 `&Connection`，由调用方在已有事务里传入，
//!    快照行随业务改动一起提交或回滚（不留「有结论无快照」的空隙）。
//!
//! 诚实声明（红线 R-I8）：本模块只证明「结论自上次落库后未被改动」，**不等于**「结论可复现」。
//!
//! **哈希覆盖范围（v2，2026-10-05 起）**：WP-05 整跑确定性核验（3 次 × 390 行）证明结构化
//! 结论字段（status 等）390/390 逐行一致，但 LLM 自由文本（reason 等）非逐字节可复现。
//! 故 v2 哈希**只覆盖结构化结论字段**，自由文本证据字段（`HASH_EXCLUDED_FIELDS_V2`）移出
//! 哈希 —— 否则哈希链会把「随机措辞」固化成不可争辩的证据。已知上限（显式登记）：自由文本
//! 字段被直接改写时快照链**不报红**（它们仍在结论表里、照常展示，WP-38 审计链仍记录写动作）；
//! UI / 导出物不得把「快照链完整」表述为「证据文本已验证 / 结论可采信」。
//!
//! **版本兼容**：`hash_version` 列记录每行快照的哈希规则（1 = 全字段，2 = 剔除自由文本）。
//! 存量行按 v1 校验（不出现一次性假红），新快照按 v2；`verify_integrity` 按行版本重算。

use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::json;

use super::audit::{sha256_hex, GENESIS_HASH};

/// 结论快照哈希链的校验结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum SnapshotChainStatus {
    /// 链连续，行数为 `rows`（0 行也是连续 —— 空链不是错误）
    Intact { rows: i64 },
    /// 首个不一致处：行号 + 人可读的原因
    Broken { id: i64, reason: String },
}

/// 单个会话的快照比对结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SnapshotCheck {
    pub alignment_id: String,
    /// 最新快照记录的哈希
    pub recorded: String,
    /// 对当前结论数据重算的哈希
    pub recomputed: String,
    /// 两者是否一致
    pub matches: bool,
    /// 该快照用的哈希规则版本（1 = 全字段，2 = 剔除自由文本证据字段）
    pub hash_version: i32,
}

/// `verify_integrity` 的完整报告。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IntegrityReport {
    /// 快照哈希链是否连续
    pub chain: SnapshotChainStatus,
    /// 每个「仍有会话」的快照：最新快照 vs 当前数据重算
    pub sessions: Vec<SnapshotCheck>,
    /// WP-44 锚点一致性（无锚点 = NotAnchored，降级显式报「未锚定」，不静默通过）
    pub anchor: super::timestamp::AnchorStatus,
    /// 链连续 且 所有会话快照都匹配 且 已锚定（无锚点 ⇒ 非「完整性已验证」档）
    pub all_intact: bool,
}

/// 参与快照的结论表：(表名, 按主键排序的 SELECT)。
///
/// **顺序固定**（canonical 的一部分）——新增结论表必须在此登记，否则它就不在完整性校验范围内。
/// 列顺序即 SELECT 顺序，行顺序由 `ORDER BY` 主键钉死，三者共同保证同一份数据恒得同一哈希。
const SNAPSHOT_TABLES: &[(&str, &str)] = &[
    (
        "sessions",
        "SELECT alignment_id, report_id, engine_version, status, operator, summary
         FROM sessions WHERE alignment_id = ?1",
    ),
    (
        "session_standards",
        "SELECT alignment_id, standard_id FROM session_standards
         WHERE alignment_id = ?1 ORDER BY standard_id",
    ),
    (
        "mappings",
        "SELECT alignment_id, standard_id, clause_id, item_id, match_type, similarity_score,
                confidence, match_evidence, review_status, reviewer, reviewed_at
         FROM mappings WHERE alignment_id = ?1
         ORDER BY standard_id, clause_id, item_id",
    ),
    (
        "unmatched",
        "SELECT alignment_id, side, ref_id, standard_id, reason, covered_by_reference
         FROM unmatched WHERE alignment_id = ?1 ORDER BY side, ref_id",
    ),
    (
        "check_results",
        "SELECT alignment_id, mapping_key, check_type, result, borderline, numeric_warning,
                measured, \"limit\", note, standard_ref, report_ref
         FROM check_results WHERE alignment_id = ?1 ORDER BY mapping_key, check_type",
    ),
    (
        "internal_logic",
        "SELECT alignment_id, conclusion_vs_data, declared_vs_actual, front_vs_back
         FROM internal_logic WHERE alignment_id = ?1",
    ),
    (
        "matrix_rows",
        "SELECT alignment_id, row_index, standard, item, requirement_type, status, reason, category
         FROM matrix_rows WHERE alignment_id = ?1 ORDER BY row_index",
    ),
    (
        "evidence_chains",
        "SELECT alignment_id, ev_id, clause, report_item, finding, standard_location, report_location
         FROM evidence_chains WHERE alignment_id = ?1 ORDER BY ev_id",
    ),
];

/// 快照哈希规则版本。
///
/// * `1` = v56 首发规则：`SNAPSHOT_TABLES` 的**全部** SELECT 列都进哈希。
/// * `2` = 2026-10-05 起（方向 a）：剔除 [`HASH_EXCLUDED_FIELDS_V2`] 里的 LLM 自由文本证据字段，
///   只哈希结构化结论字段。依据：WP-05 整跑核验证明结构化字段可复现、自由文本不可。
///
/// 私有常量（`db` 模块非 `pub`，crate 外不可达）。
const SNAPSHOT_HASH_VERSION_V1: i32 = 1;
const SNAPSHOT_HASH_VERSION_V2: i32 = 2;
/// v3 = 2026-10-06 起（P0 判定语义结构化）：matrix_rows 的 category 列纳入哈希。
/// category 是「为什么是这个灯」的结构化判定类别（代码生成，非 LLM 自由文本），
/// 篡改它（如 over_limit→compliant）会改变判定结论，必须进哈希链。
const SNAPSHOT_HASH_VERSION_V3: i32 = 3;
/// 新快照一律用当前版本。
const CURRENT_SNAPSHOT_HASH_VERSION: i32 = SNAPSHOT_HASH_VERSION_V3;

/// v2 哈希**剔除**的 LLM 自由文本证据字段：(表名, 列名…)。
///
/// 判据是「LLM 长文生成文本」，不是「某张表」—— 同一张表里结构化字段（status / result /
/// measured / limit / 各类 ID 与引用）照常进哈希。这些列**仍留在结论表里**（展示 / 审计不受
/// 影响），只是不在哈希覆盖范围内：直接改写它们快照链不报红（已知上限，见模块头诚实声明）。
/// 新增自由文本列必须在此登记，否则它会悄悄进入哈希、把不可复现的措辞固化进链。
const HASH_EXCLUDED_FIELDS_V2: &[(&str, &[&str])] = &[
    ("sessions", &["summary"]),
    ("mappings", &["match_evidence"]),
    ("unmatched", &["reason"]),
    ("check_results", &["note"]),
    ("matrix_rows", &["reason"]),
    ("evidence_chains", &["finding"]),
];

/// matrix_rows 各哈希版本应剔除的列。
///
/// 核心约束：**新列对旧版本快照透明**。category 列是 v61 schema 才加入 matrix_rows 的，
/// v1/v2 快照当初计算时该列不存在（重算读出来是 NULL）—— 若纳入哈希会让存量 v1/v2 快照
/// 假红。故 v1/v2 额外剔除 category；v3 起 category 作为结构化判定类别纳入哈希（只剔除
/// 自由文本 reason）。
const MATRIX_ROWS_EXCLUDE_V1: &[&str] = &["category"];
const MATRIX_ROWS_EXCLUDE_V2: &[&str] = &["reason", "category"];
const MATRIX_ROWS_EXCLUDE_V3: &[&str] = &["reason"];

/// 取某哈希版本下、某表应剔除的列名（v1 及以下无剔除；v2 起剔除自由文本 —— 从严）。
/// matrix_rows 单独处理：category 列 v3 才进哈希，v1/v2 需剔除以免存量快照假红。
fn excluded_columns(hash_version: i32, table: &str) -> &'static [&'static str] {
    if table == "matrix_rows" {
        return match hash_version {
            v if v <= SNAPSHOT_HASH_VERSION_V1 => MATRIX_ROWS_EXCLUDE_V1,
            v if v == SNAPSHOT_HASH_VERSION_V2 => MATRIX_ROWS_EXCLUDE_V2,
            _ => MATRIX_ROWS_EXCLUDE_V3,
        };
    }
    if hash_version <= SNAPSHOT_HASH_VERSION_V1 {
        return &[];
    }
    HASH_EXCLUDED_FIELDS_V2
        .iter()
        .find(|(t, _)| *t == table)
        .map(|(_, cols)| *cols)
        .unwrap_or(&[])
}

/// 把 SQLite 单元格值转成 canonical JSON 值（NULL→null，整数/实数/文本原样，BLOB→hex）。
fn cell_to_json(v: rusqlite::types::Value) -> serde_json::Value {
    match v {
        rusqlite::types::Value::Null => serde_json::Value::Null,
        rusqlite::types::Value::Integer(i) => json!(i),
        rusqlite::types::Value::Real(f) => json!(f),
        rusqlite::types::Value::Text(s) => json!(s),
        rusqlite::types::Value::Blob(b) => {
            json!(b.iter().map(|x| format!("{x:02x}")).collect::<String>())
        }
    }
}

/// 对给定会话的结论数据取 canonical 快照哈希（按 `hash_version` 规则）。
///
/// 逐表查询（按主键排序）→ 每行序列化为列序数组（v2 剔除自由文本列）→ 各表按固定表序拼成
/// `[[表名, [行…]]…]` 数组 → sha256。同一份数据 + 同一版本规则恒得同一哈希（与行在 SQLite
/// 里的物理顺序无关）。**版本不同规则不同，哈希不可跨版本比较** —— 调用方必须用记录该快照
/// 时的版本重算（[`verify_integrity_impl`] 按 `hash_version` 列逐行取版本）。
pub fn compute_snapshot_hash(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    hash_version: i32,
) -> Result<String, String> {
    let mut tables = Vec::with_capacity(SNAPSHOT_TABLES.len());
    for (name, query) in SNAPSHOT_TABLES {
        let mut stmt = conn.prepare(query).map_err(|e| e.to_string())?;
        let ncols = stmt.column_count();
        // 列名 + 是否进哈希（v2 剔除自由文本证据列；v1 全进）。列名取自 prepared statement，
        // 与 SELECT 顺序天然对齐，不靠人工维护第二份列清单。
        let included: Vec<bool> = (0..ncols)
            .map(|i| {
                let col = stmt.column_name(i).unwrap_or("");
                !excluded_columns(hash_version, name).contains(&col)
            })
            .collect();
        let rows = stmt
            .query_map([alignment_id], |r| {
                let mut row = Vec::with_capacity(ncols);
                for (i, &inc) in included.iter().enumerate() {
                    if !inc {
                        continue;
                    }
                    let v: rusqlite::types::Value = r.get(i)?;
                    row.push(cell_to_json(v));
                }
                Ok(row)
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        tables.push(json!([name, rows]));
    }
    Ok(sha256_hex(&json!(tables).to_string()))
}

/// 追加一条结论快照。**必须与业务写入同事务**：调用方传入事务内的连接，本行随之一起提交或回滚。
///
/// 快照按 [`CURRENT_SNAPSHOT_HASH_VERSION`] 规则计算，并把版本写入 `hash_version` 列 ——
/// 校验时按行版本重算，规则演进（v1→v2）不会让存量快照假红。
pub fn record_snapshot(conn: &rusqlite::Connection, alignment_id: &str) -> Result<(), String> {
    let snapshot_hash = compute_snapshot_hash(conn, alignment_id, CURRENT_SNAPSHOT_HASH_VERSION)?;
    let prev_hash = last_row_hash(conn)?;
    let ts = chrono::Utc::now().to_rfc3339();
    // row_hash 公式保持 v56 原样（[ts, alignment_id, snapshot_hash, prev_hash]）：链校验对
    // 存量行必须可重算。hash_version 不在 row_hash 输入里 —— 篡改它会让「按错版本重算」
    // 在会话比对处报 mismatch（仍被检出），且改列不改 row_hash 公式才能兼容存量行。
    let row_hash = sha256_hex(&json!([ts, alignment_id, snapshot_hash, prev_hash]).to_string());
    conn.execute(
        "INSERT INTO conclusion_snapshots
         (alignment_id, ts, snapshot_hash, prev_hash, row_hash, hash_version)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            alignment_id,
            ts,
            snapshot_hash,
            prev_hash,
            row_hash,
            CURRENT_SNAPSHOT_HASH_VERSION
        ],
    )
    .map_err(|e| format!("结论快照写入失败：{e}"))?;
    Ok(())
}

pub fn last_row_hash(conn: &rusqlite::Connection) -> Result<String, String> {
    conn.query_row(
        "SELECT row_hash FROM conclusion_snapshots ORDER BY id DESC LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(|e| e.to_string())
    .map(|r| r.unwrap_or_else(|| GENESIS_HASH.to_string()))
}

/// 逐行重算快照链的 row_hash 并核对链接：任何一行被改、被删、被重排都会在此报出首个断点。
pub fn verify_snapshot_chain(conn: &rusqlite::Connection) -> Result<SnapshotChainStatus, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, ts, alignment_id, snapshot_hash, prev_hash, row_hash
             FROM conclusion_snapshots ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut expected_prev = GENESIS_HASH.to_string();
    for (id, ts, alignment_id, snapshot_hash, prev_hash, row_hash) in &rows {
        if prev_hash != &expected_prev {
            return Ok(SnapshotChainStatus::Broken {
                id: *id,
                reason: "prev_hash 与上一行不接（链在此断裂或被重排）".to_string(),
            });
        }
        let recomputed =
            sha256_hex(&json!([ts, alignment_id, snapshot_hash, prev_hash]).to_string());
        if &recomputed != row_hash {
            return Ok(SnapshotChainStatus::Broken {
                id: *id,
                reason: "本行内容与 row_hash 不符（字段被改写）".to_string(),
            });
        }
        expected_prev = row_hash.clone();
    }
    Ok(SnapshotChainStatus::Intact {
        rows: rows.len() as i64,
    })
}

/// 完整性校验（`verify_integrity` 命令的核心）：
/// ① 校验快照哈希链连续；② 对每个「仍有会话」的快照，重算当前结论数据哈希并与最新快照比对。
///
/// 已删除会话的孤儿快照（无 FK，与 audit_log 行为一致）不参与数据比对 —— 其结论数据已随
/// 级联删除消失，无从比对；但链校验仍覆盖它们（链是全局的）。
pub fn verify_integrity_impl(conn: &rusqlite::Connection) -> Result<IntegrityReport, String> {
    let chain = verify_snapshot_chain(conn)?;

    // 每个会话的最新快照（id 最大者），且该会话仍存在（INNER JOIN sessions）。
    // 带上 hash_version：重算必须用记录该快照时的规则版本（v1 全字段 / v2 剔除自由文本），
    // 跨版本比较哈希没有意义。
    let mut stmt = conn
        .prepare(
            "SELECT s.alignment_id, s.snapshot_hash, s.hash_version FROM conclusion_snapshots s
             INNER JOIN sessions sess ON sess.alignment_id = s.alignment_id
             WHERE s.id = (SELECT MAX(id) FROM conclusion_snapshots
                           WHERE alignment_id = s.alignment_id)",
        )
        .map_err(|e| e.to_string())?;
    let latest = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i32>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut sessions = Vec::with_capacity(latest.len());
    for (alignment_id, recorded, hash_version) in latest {
        let recomputed = compute_snapshot_hash(conn, &alignment_id, hash_version)?;
        sessions.push(SnapshotCheck {
            matches: recomputed == recorded,
            alignment_id,
            recorded,
            recomputed,
            hash_version,
        });
    }
    sessions.sort_by(|a, b| a.alignment_id.cmp(&b.alignment_id));

    // WP-44：锚点一致性维度。无锚点 ⇒ NotAnchored（降级，显式报「未锚定」，不静默通过）；
    // 锚定哈希不在链中 ⇒ Mismatch（本机链被整段重建，报红）。
    let anchor = super::timestamp::verify_anchor(conn)?;

    let all_intact = matches!(chain, SnapshotChainStatus::Intact { .. })
        && sessions.iter().all(|s| s.matches)
        && matches!(anchor, super::timestamp::AnchorStatus::Anchored { .. });

    Ok(IntegrityReport {
        chain,
        sessions,
        anchor,
        all_intact,
    })
}

/// WP-39 完整性校验命令：校验结论快照哈希链 + 逐会话比对当前数据。
///
/// 诚实声明（红线 R-I8）：返回的 `all_intact` 只表示「**结构化结论字段**自上次落库后未被
/// 改动」，**不等于**「结论可复现」，也**不覆盖** LLM 自由文本证据字段（v2 哈希已将其剔除，
/// 见模块头诚实声明）。前端展示不得把本结果表述为「结论已验证 / 可采信 / 证据文本已验证」。
#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;
    use rusqlite::Connection;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn
    }

    /// 建一个最小会话 + 一条矩阵行（结论数据非空，含自由文本 reason 以便测 v2 剔除）。
    fn seed_session(conn: &Connection, alignment_id: &str) {
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1', 'RPT-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES (?1, 'r1', 'completed')",
            [alignment_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO matrix_rows (alignment_id, row_index, standard, item, status, reason)
             VALUES (?1, 0, 'GB/T 1', '绝缘电阻', 'fail', '实测值低于限值')",
            [alignment_id],
        )
        .unwrap();
    }

    #[test]
    fn empty_db_is_intact_but_not_anchored() {
        let conn = setup();
        let report = verify_integrity_impl(&conn).unwrap();
        assert_eq!(report.chain, SnapshotChainStatus::Intact { rows: 0 });
        assert!(report.sessions.is_empty());
        // WP-44：无锚点 ⇒ 非「完整性已验证」档（降级显式报「未锚定」，不静默通过）
        assert_eq!(
            report.anchor,
            super::super::timestamp::AnchorStatus::NotAnchored
        );
        assert!(!report.all_intact, "无锚点时 all_intact 必须为 false");
    }

    #[test]
    fn snapshot_hash_is_stable_and_data_dependent() {
        let conn = setup();
        seed_session(&conn, "a1");
        let h1 = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        let h2 = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        assert_eq!(h1, h2, "同一份数据必须恒得同一哈希");
        // 改一条结构化结论（status）→ 哈希必须变（v1 / v2 都覆盖 status）
        conn.execute(
            "UPDATE matrix_rows SET status = 'pass' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        let h3 = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        assert_ne!(h1, h3, "改结构化结论必须改变快照哈希");
    }

    #[test]
    fn v2_excludes_free_text_but_v1_includes_it() {
        let conn = setup();
        seed_session(&conn, "a1");
        // 同一份数据：v1（全字段）与 v2（剔除 reason）哈希必须不同
        let h1 = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V1).unwrap();
        let h2 = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        assert_ne!(h1, h2, "v1 含 reason、v2 不含，规则不同哈希必不同");
        // 只改自由文本 reason：v2 哈希不变（设计如此），v1 哈希必变
        conn.execute(
            "UPDATE matrix_rows SET reason = '措辞改了一点点' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        let h2b = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        assert_eq!(h2, h2b, "v2 哈希不覆盖 reason：改措辞不得改变哈希");
        let h1b = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V1).unwrap();
        assert_ne!(h1, h1b, "v1 哈希覆盖 reason：改措辞必须改变哈希");
    }

    #[test]
    fn v2_snapshot_ignores_reason_tampering_but_catches_status() {
        let conn = setup();
        seed_session(&conn, "a1");
        // record_snapshot 现在写 v3；此测试要锁定 v2 规则，故手动按 v2 规则落一行快照
        let v2_hash = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        let ts = "2026-01-01T00:00:00Z";
        let row_hash = sha256_hex(&json!([ts, "a1", v2_hash, GENESIS_HASH]).to_string());
        conn.execute(
            "INSERT INTO conclusion_snapshots
             (alignment_id, ts, snapshot_hash, prev_hash, row_hash, hash_version)
             VALUES ('a1', ?1, ?2, ?3, ?4, 2)",
            rusqlite::params![ts, v2_hash, GENESIS_HASH, row_hash],
        )
        .unwrap();
        // 篡改自由文本 reason：v2 快照链不报红（已知上限，设计如此）
        conn.execute(
            "UPDATE matrix_rows SET reason = '被改写的证据文本' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        let report = verify_integrity_impl(&conn).unwrap();
        assert!(
            report.sessions[0].matches,
            "v2 不覆盖 reason：改自由文本不应报 mismatch"
        );
        assert_eq!(report.sessions[0].hash_version, SNAPSHOT_HASH_VERSION_V2);
        // 再篡改结构化结论 status：v2 必须报红
        conn.execute(
            "UPDATE matrix_rows SET status = 'pass' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        let report = verify_integrity_impl(&conn).unwrap();
        assert!(!report.sessions[0].matches, "改结构化结论必须被 v2 检出");
        assert!(!report.all_intact);
    }

    #[test]
    fn v3_includes_category_but_v2_excludes_it() {
        let conn = setup();
        seed_session(&conn, "a1");
        // 给 matrix_rows 设一个 category（模拟 P0 结构化判定）
        conn.execute(
            "UPDATE matrix_rows SET category = 'over_limit' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        // 同一份数据：v2（剔除 category）与 v3（含 category）哈希必须不同
        let h2 = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        let h3 = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V3).unwrap();
        assert_ne!(
            h2, h3,
            "v2 剔除 category、v3 含 category，规则不同哈希必不同"
        );
        // 只改 category：v3 哈希必变（category 进哈希），v2 哈希不变（category 被剔除）
        conn.execute(
            "UPDATE matrix_rows SET category = 'compliant' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        let h3b = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V3).unwrap();
        assert_ne!(h3, h3b, "v3 哈希覆盖 category：改判定类别必须改变哈希");
        let h2b = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        assert_eq!(h2, h2b, "v2 哈希不覆盖 category：改判定类别不得改变哈希");
    }

    #[test]
    fn v3_snapshot_catches_category_tampering() {
        let conn = setup();
        seed_session(&conn, "a1");
        conn.execute(
            "UPDATE matrix_rows SET category = 'over_limit' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        record_snapshot(&conn, "a1").unwrap(); // 新快照 = v3
        assert_eq!(
            verify_integrity_impl(&conn).unwrap().sessions[0].hash_version,
            SNAPSHOT_HASH_VERSION_V3
        );
        // 篡改 category（判定类别）：v3 必须报红
        conn.execute(
            "UPDATE matrix_rows SET category = 'compliant' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        let report = verify_integrity_impl(&conn).unwrap();
        assert!(
            !report.sessions[0].matches,
            "改判定类别 category 必须被 v3 检出"
        );
        assert!(!report.all_intact);
    }

    #[test]
    fn legacy_v2_snapshot_still_verifies_with_v2_rule() {
        let conn = setup();
        seed_session(&conn, "a1"); // category 为 NULL（模拟 v2 时代数据）
                                   // 模拟 v2 时代写入的快照：按 v2 规则算哈希（v2 剔除 reason + category）
        let v2_hash = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V2).unwrap();
        let ts = "2026-01-01T00:00:00Z";
        let row_hash = sha256_hex(&json!([ts, "a1", v2_hash, GENESIS_HASH]).to_string());
        conn.execute(
            "INSERT INTO conclusion_snapshots
             (alignment_id, ts, snapshot_hash, prev_hash, row_hash, hash_version)
             VALUES ('a1', ?1, ?2, ?3, ?4, 2)",
            rusqlite::params![ts, v2_hash, GENESIS_HASH, row_hash],
        )
        .unwrap();
        // 数据未动（category 仍 NULL）→ v2 快照按 v2 规则重算，必须匹配（不出现一次性假红）
        let report = verify_integrity_impl(&conn).unwrap();
        assert!(
            report.sessions[0].matches,
            "存量 v2 快照（category 列已存在但为 NULL）按 v2 规则校验应匹配"
        );
        assert_eq!(report.sessions[0].hash_version, SNAPSHOT_HASH_VERSION_V2);
    }

    #[test]
    fn legacy_v1_snapshot_still_verifies_with_v1_rule() {
        let conn = setup();
        seed_session(&conn, "a1");
        // 模拟 v56 时代写入的 v1 快照（全字段规则）：直接按 v1 规则算哈希并落一行
        let v1_hash = compute_snapshot_hash(&conn, "a1", SNAPSHOT_HASH_VERSION_V1).unwrap();
        let ts = "2026-01-01T00:00:00Z";
        let row_hash = sha256_hex(&json!([ts, "a1", v1_hash, GENESIS_HASH]).to_string());
        conn.execute(
            "INSERT INTO conclusion_snapshots
             (alignment_id, ts, snapshot_hash, prev_hash, row_hash, hash_version)
             VALUES ('a1', ?1, ?2, ?3, ?4, 1)",
            rusqlite::params![ts, v1_hash, GENESIS_HASH, row_hash],
        )
        .unwrap();
        // 数据未动 → v1 快照按 v1 规则重算，必须匹配（不出现一次性假红）
        let report = verify_integrity_impl(&conn).unwrap();
        assert!(
            report.sessions[0].matches,
            "存量 v1 快照按 v1 规则校验应匹配"
        );
        assert_eq!(report.sessions[0].hash_version, SNAPSHOT_HASH_VERSION_V1);
        // v1 覆盖 reason：改自由文本会被 v1 检出（旧快照的覆盖范围不变）
        conn.execute(
            "UPDATE matrix_rows SET reason = '被改写了' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        let report = verify_integrity_impl(&conn).unwrap();
        assert!(
            !report.sessions[0].matches,
            "v1 快照覆盖 reason：改措辞应被检出"
        );
    }

    #[test]
    fn record_snapshot_chains_and_verifies_clean_but_not_anchored() {
        let conn = setup();
        seed_session(&conn, "a1");
        record_snapshot(&conn, "a1").unwrap();
        record_snapshot(&conn, "a1").unwrap();
        let report = verify_integrity_impl(&conn).unwrap();
        assert_eq!(report.chain, SnapshotChainStatus::Intact { rows: 2 });
        assert_eq!(report.sessions.len(), 1);
        assert!(report.sessions[0].matches);
        // WP-44：链完整 + 快照匹配，但无锚点 ⇒ 仍非「完整性已验证」档
        assert_eq!(
            report.anchor,
            super::super::timestamp::AnchorStatus::NotAnchored
        );
        assert!(!report.all_intact, "无锚点时 all_intact 必须为 false");
    }

    #[test]
    fn anchored_chain_is_fully_intact() {
        let conn = setup();
        seed_session(&conn, "a1");
        record_snapshot(&conn, "a1").unwrap();
        // 锚定当前链头（模拟 WP-44 取戳回存）
        let head: String = conn
            .query_row(
                "SELECT row_hash FROM conclusion_snapshots ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO timestamp_anchors (anchor_hash, tsa_url, token_der, gen_time)
             VALUES (?1, 'http://tsa.example', X'00', '260928120000Z')",
            [head],
        )
        .unwrap();
        let report = verify_integrity_impl(&conn).unwrap();
        assert_eq!(report.chain, SnapshotChainStatus::Intact { rows: 1 });
        assert!(report.sessions[0].matches);
        assert!(
            matches!(
                report.anchor,
                super::super::timestamp::AnchorStatus::Anchored { .. }
            ),
            "锚定后应为 Anchored"
        );
        assert!(report.all_intact, "链完整 + 快照匹配 + 已锚定 ⇒ all_intact");
    }

    #[test]
    fn tampering_with_conclusion_data_is_detected() {
        let conn = setup();
        seed_session(&conn, "a1");
        record_snapshot(&conn, "a1").unwrap();
        // 绕过封装直接改结论表（审计链对此失明，快照链必须抓到）
        conn.execute(
            "UPDATE matrix_rows SET status = 'pass' WHERE alignment_id = 'a1'",
            [],
        )
        .unwrap();
        let report = verify_integrity_impl(&conn).unwrap();
        assert_eq!(
            report.chain,
            SnapshotChainStatus::Intact { rows: 1 },
            "链本身没被改"
        );
        assert!(!report.sessions[0].matches, "改结论数据必须被检出");
        assert!(!report.all_intact);
    }

    #[test]
    fn tampering_with_snapshot_chain_is_detected() {
        let conn = setup();
        seed_session(&conn, "a1");
        record_snapshot(&conn, "a1").unwrap();
        // 直接插入一行 row_hash 不一致的快照（模拟外部篡改；触发器只禁 UPDATE/DELETE，不禁 INSERT）
        let row1_hash: String = conn
            .query_row(
                "SELECT row_hash FROM conclusion_snapshots WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO conclusion_snapshots (alignment_id, ts, snapshot_hash, prev_hash, row_hash)
             VALUES ('a1', '2026-01-01T00:00:00Z', 'tampered', ?1, 'wrong_hash')",
            [row1_hash],
        )
        .unwrap();
        let report = verify_integrity_impl(&conn).unwrap();
        assert!(
            matches!(report.chain, SnapshotChainStatus::Broken { .. }),
            "改链必须报断"
        );
        assert!(!report.all_intact);
    }
}
