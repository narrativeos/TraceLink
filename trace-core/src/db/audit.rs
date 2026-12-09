//! WP-38 追加式审计 —— 结论被谁、在何时、以什么动作改动的记录链。
//!
//! 设计要点（`REMEDIATION_PLAN.md` WP-37~44 卡，原则 3 + 约束 ③）：
//!  * **与业务写入同事务**：崩溃后不留「有改动无审计」的空隙 —— 那正是审计要防的那类事。
//!    因此本模块只接受 `&Connection`，由调用方在已有的事务里传入（WP-01 的 `unchecked_transaction` 模式）。
//!  * **追加式由数据库强制**：`audit_log` 上的 `BEFORE UPDATE / DELETE` 触发器 `RAISE(ABORT)`，
//!    不靠"应用代码不去调用 UPDATE"的自觉。
//!  * **逐行哈希链**：每行记 `prev_hash`（上一行的 `row_hash`）与本行 `row_hash`。删改中间任何一行
//!    都会让链断开，[`verify_chain`] 报出首个断点。
//!
//! 尚未落地、且**不得在 UI / 文档里超前表述**的部分（红线 R-I8）：
//!  * 约束 ③ 的**逐行身份密钥签名**：身份密钥属 WP-32（Keychain）+ WP-37（`app_user`），两者未开工。
//!    届时的签名输入就是本行 `row_hash`，历史行无需重写，故 `sig` 列现在不建 ——
//!    建一列不用的等于下一个 `report_onto_fail_count`。
//!  * `actor` 目前是**用户自声明**（取自 `sessions.operator`），本机无独立校验手段（红线 R-I9）。
//!  * 链只由本机作证：能整段重建本机数据库并重算哈希的人不受本表约束，抵住这条上限的是 WP-44
//!    的外部时间戳锚点，不是本模块。

use rusqlite::OptionalExtension;
use serde_json::json;
use sha2::{Digest, Sha256};

/// 链头之前的「上一行哈希」。
pub const GENESIS_HASH: &str = "0";

/// 一条审计事件的业务载荷。
///
/// `prev_hash` / `row_hash` 不在结构里 —— 由 [`record`] 计算。若让调用方自带哈希，
/// 「填什么哈希」就落回了写日志的那一方，链的意义即失效。
#[derive(Debug, Clone)]
pub struct AuditEvent {
    /// 自声明身份（WP-37 后为经本机核验的身份）
    pub actor: Option<String>,
    /// 动作标识，如 `session_save` / `matrix_save` / `session_delete`
    pub action: String,
    /// 被改动的实体表名
    pub entity: String,
    /// 实体主键（会话类为 `alignment_id`）
    pub entity_id: String,
    /// 载荷摘要（规模、状态迁移等）。**不得含报告或标准正文**：审计表不是第二份数据仓库，
    /// 正文入库会连带进入导出与备份，扩大 H3 的外发面。
    pub detail: serde_json::Value,
}

/// 行的规范化序列化：字段顺序固定、由 JSON 负责转义，因此与 SQLite 行格式无关
/// （原则 2：哈希输入必须 canonical，schema 一动历史哈希不能失效）。
fn canonical_row(ts: &str, ev: &AuditEvent, prev_hash: &str) -> String {
    json!([
        ts,
        ev.actor.as_deref().unwrap_or(""),
        ev.action,
        ev.entity,
        ev.entity_id,
        ev.detail,
        prev_hash,
    ])
    .to_string()
}

/// 行哈希（WP-38 审计链 / WP-39 结论快照链共用同一摘要算法）。
pub fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

/// 链的校验结果。
#[derive(Debug, PartialEq, Eq)]
// WP-39（verify_integrity 命令）是它的读路径；本 WP 先把链与校验算出来并测准，
// 不提前开面向用户的命令 —— 那属于 WP-39 的「结论哈希链 + 完整性校验」范围。
#[allow(dead_code)]
pub enum ChainStatus {
    /// 链连续，行数为 `rows`（0 行也是连续 —— 空链不是错误）
    Intact { rows: i64 },
    /// 首个不一致处：行号 + 人可读的原因
    Broken { id: i64, reason: String },
}

/// 追加一条审计。**必须与业务写入同事务**：调用方传入事务内的连接，本行随之一起提交或回滚。
pub fn record(conn: &rusqlite::Connection, ev: &AuditEvent) -> Result<(), String> {
    let prev_hash = last_row_hash(conn)?;
    let ts = chrono::Utc::now().to_rfc3339();
    let row_hash = sha256_hex(&canonical_row(&ts, ev, &prev_hash));
    conn.execute(
        "INSERT INTO audit_log (ts, actor, action, entity, entity_id, detail, prev_hash, row_hash)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        rusqlite::params![
            ts,
            ev.actor,
            ev.action,
            ev.entity,
            ev.entity_id,
            ev.detail.to_string(),
            prev_hash,
            row_hash,
        ],
    )
    .map_err(|e| format!("审计写入失败：{e}"))?;
    Ok(())
}

fn last_row_hash(conn: &rusqlite::Connection) -> Result<String, String> {
    conn.query_row(
        "SELECT row_hash FROM audit_log ORDER BY id DESC LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(|e| e.to_string())
    .map(|r| r.unwrap_or_else(|| GENESIS_HASH.to_string()))
}

/// 逐行重算哈希并核对链接：任何一行被改、被删、被重排都会在此报出首个断点。
///
/// 校验路径必须先于 WP-39 存在 —— 没有校验的链等于一条没人读过的日志。
#[allow(dead_code)] // 面向用户的读路径由 WP-39 的 verify_integrity 命令接走
pub fn verify_chain(conn: &rusqlite::Connection) -> Result<ChainStatus, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, ts, actor, action, entity, entity_id, detail, prev_hash, row_hash
             FROM audit_log ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut expected_prev = GENESIS_HASH.to_string();
    for (id, ts, actor, action, entity, entity_id, detail, prev_hash, row_hash) in &rows {
        if prev_hash != &expected_prev {
            return Ok(ChainStatus::Broken {
                id: *id,
                reason: "prev_hash 与上一行不接（链在此断裂或被重排）".to_string(),
            });
        }
        let ev = AuditEvent {
            actor: actor.clone(),
            action: action.clone(),
            entity: entity.clone(),
            entity_id: entity_id.clone(),
            detail: serde_json::from_str(detail).unwrap_or_else(|_| json!(detail)),
        };
        if &sha256_hex(&canonical_row(ts, &ev, prev_hash)) != row_hash {
            return Ok(ChainStatus::Broken {
                id: *id,
                reason: "本行内容与 row_hash 不符（字段被改写）".to_string(),
            });
        }
        expected_prev = row_hash.clone();
    }
    Ok(ChainStatus::Intact {
        rows: rows.len() as i64,
    })
}

/// 便捷构造：最常见的「某个对齐会话被某动作改动」。
pub fn session_event(
    actor: Option<String>,
    action: &str,
    alignment_id: &str,
    detail: serde_json::Value,
) -> AuditEvent {
    AuditEvent {
        actor,
        action: action.to_string(),
        entity: "sessions".to_string(),
        entity_id: alignment_id.to_string(),
        detail,
    }
}

/// 该会话当前的自声明身份（`sessions.operator`）。取不到就记 NULL，不猜。
pub fn actor_of(conn: &rusqlite::Connection, alignment_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT operator FROM sessions WHERE alignment_id = ?1",
        [alignment_id],
        |r| r.get::<_, Option<String>>(0),
    )
    .ok()
    .flatten()
}

/// 埋点一行式写法：动作 + 会话 + 规模摘要，身份自动取该会话的 operator。
///
/// 规模摘要（行数、状态迁移）**只放计数与状态**，不放正文 —— 见 [`AuditEvent::detail`]。
pub fn record_for_session(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    action: &str,
    detail: serde_json::Value,
) -> Result<(), String> {
    let actor = actor_of(conn, alignment_id);
    record(conn, &session_event(actor, action, alignment_id, detail))
}

/// 非会话实体的改动（删报告 / 删标准会级联清掉整批结论）。
///
/// 这类入口没有单一 `operator` 可依附（`reports` / `standards` 表上不记身份），
/// 故 `actor` 记 NULL —— 与「不知道是谁」一致，不拿当前登录者冒充（红线 R-I8）。
pub fn record_entity(
    conn: &rusqlite::Connection,
    entity: &str,
    entity_id: &str,
    action: &str,
    detail: serde_json::Value,
) -> Result<(), String> {
    record(
        conn,
        &AuditEvent {
            actor: None,
            action: action.to_string(),
            entity: entity.to_string(),
            entity_id: entity_id.to_string(),
            detail,
        },
    )
}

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

    fn ev(action: &str, id: &str) -> AuditEvent {
        session_event(
            Some("tester".into()),
            action,
            id,
            json!({ "n": action.len() }),
        )
    }

    /// 链的接续：第二条的 prev_hash 必须等于第一条的 row_hash，否则 WP-39 的「链连续」维度无从计算。
    #[test]
    fn two_rows_chain_by_prev_hash() {
        let conn = setup();
        assert_eq!(
            verify_chain(&conn).unwrap(),
            ChainStatus::Intact { rows: 0 }
        );
        record(&conn, &ev("session_save", "a1")).unwrap();
        record(&conn, &ev("matrix_save", "a1")).unwrap();
        let (p1, h1, p2, h2): (String, String, String, String) = conn
            .query_row(
                "SELECT (SELECT prev_hash FROM audit_log WHERE id=1),
                        (SELECT row_hash FROM audit_log WHERE id=1),
                        (SELECT prev_hash FROM audit_log WHERE id=2),
                        (SELECT row_hash FROM audit_log WHERE id=2)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(p1, GENESIS_HASH, "首行的 prev_hash 应是链头");
        assert_eq!(p2, h1, "第二行的 prev_hash 必须等于第一行的 row_hash");
        assert_ne!(h1, h2, "两行内容不同，哈希不得相同");
        assert_eq!(
            verify_chain(&conn).unwrap(),
            ChainStatus::Intact { rows: 2 }
        );
    }

    /// 链防的是**离线重建**：触发器挡住应用内的 UPDATE/DELETE，但能直接改库文件的人可以
    /// 先把触发器删掉再改 —— 那时唯一还能发现篡改的就是逐行重算的哈希。
    /// 本测试正是走这条路（DROP TRIGGER 后改数据），断言 verify_chain 报出断点。
    #[test]
    fn chain_detects_offline_row_rewrite_even_after_dropping_triggers() {
        let conn = setup();
        record(&conn, &ev("session_save", "a1")).unwrap();
        record(&conn, &ev("matrix_save", "a1")).unwrap();
        conn.execute_batch("DROP TRIGGER audit_log_no_update;")
            .unwrap();
        conn.execute("UPDATE audit_log SET actor='伪造者' WHERE id=1", [])
            .unwrap();

        let got = verify_chain(&conn).unwrap();
        match got {
            ChainStatus::Broken { id, reason } => {
                assert_eq!(id, 1, "断点应落在被改的第一行");
                assert!(
                    reason.contains("row_hash"),
                    "原因应写明是本行内容不符：{}",
                    reason
                );
            }
            other => panic!("改过内容后链竟仍显示完整：{:?}", other),
        }
    }

    /// 删掉中间一行 ⇒ 后继行的 prev_hash 不再接续（而不是"看起来仍然连续"）。
    #[test]
    fn chain_detects_row_removal() {
        let conn = setup();
        record(&conn, &ev("a", "x")).unwrap();
        record(&conn, &ev("b", "x")).unwrap();
        record(&conn, &ev("c", "x")).unwrap();
        conn.execute_batch("DROP TRIGGER audit_log_no_delete;")
            .unwrap();
        conn.execute("DELETE FROM audit_log WHERE id=2", [])
            .unwrap();

        let got = verify_chain(&conn).unwrap();
        match got {
            ChainStatus::Broken { id, reason } => {
                assert_eq!(id, 3, "断点应落在被删行之后的第一行");
                assert!(reason.contains("断裂"), "原因应写明链不接续：{}", reason);
            }
            other => panic!("删掉中间一行后链竟仍显示完整：{:?}", other),
        }
    }

    /// 审计与业务写入同事务（原则 3）：事务回滚时审计行也必须一起消失。
    /// 否则崩溃后留下「有审计无改动」的记录，或更糟 —— 「有改动无审计」的空隙由调用方自己保证。
    #[test]
    fn audit_row_rolls_back_with_its_transaction() {
        let conn = setup();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        {
            let tx = conn.unchecked_transaction().unwrap();
            tx.execute(
                "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('a9','r1','running')",
                [],
            )
            .unwrap();
            record(&tx, &ev("session_save", "a9")).unwrap();
            // 故意不 commit：tx drop 即 ROLLBACK
        }
        let sessions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE alignment_id='a9'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let audits: i64 = conn
            .query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sessions, 0, "测试前提不成立：事务应已回滚");
        assert_eq!(audits, 0, "业务改动回滚了，审计行却留下了");
    }

    /// 反向断言（防止 `verify_chain` 是个只会返回 Intact 的桩）：直接手写两行审计，
    /// 让第二行的 `prev_hash` 指错，校验必须报 Broken。上面三条 Broken 测试都靠
    /// DROP TRIGGER + 改数据，本条不靠 —— 它单独钉住「prev_hash 这一维真的被检查了」。
    #[test]
    fn verify_chain_flags_a_bogus_prev_hash_written_by_hand() {
        let conn = setup();
        record(&conn, &ev("session_save", "x")).unwrap();
        conn.execute(
            "INSERT INTO audit_log (ts, actor, action, entity, entity_id, detail, prev_hash, row_hash)
             VALUES ('2026-09-24T00:00:00+00:00','t','a','sessions','x','{}','不是上一行的哈希','h2')",
            [],
        )
        .unwrap();
        match verify_chain(&conn).unwrap() {
            ChainStatus::Broken { id, reason } => {
                assert_eq!(id, 2, "第一行是 record 真实写入的，断点只能落在手写行");
                assert!(reason.contains("断裂"), "原因应写明链不接续：{}", reason);
            }
            other => panic!("prev_hash 指错却仍显示完整：{:?}", other),
        }
    }

    /// actor 缺省（尚未有身份概念时的常态）落 NULL 而不是空串 —— 「不知道是谁」与
    /// 「是一个名字叫空串的人」是两回事，前者才是如实记录。
    #[test]
    fn missing_actor_is_recorded_as_null() {
        let conn = setup();
        record(
            &conn,
            &session_event(
                None,
                "session_status",
                "a1",
                json!({ "status": "completed" }),
            ),
        )
        .unwrap();
        let is_null: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE actor IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(is_null, 1);
        assert_eq!(
            verify_chain(&conn).unwrap(),
            ChainStatus::Intact { rows: 1 }
        );
    }

    // ——— 结构测试：结论写入的审计覆盖面 ————————————————
    //
    // 结论写入点分散在 5 个文件、十余个函数里，靠人记「哪儿该埋点」一定会漏，
    // 而漏埋的代价是静默的（记录看起来完整，只是少了那一行）。所以覆盖面不由记忆保证，
    // 由这条测试每次跑门禁时代为核对：生产码里凡写结论表的函数，必须调用审计写入器。
    // 与 WP-05「谁走了判定口」同族 —— 判据来自 grep 真实代码，不来自清单。

    /// 结论表：改动任意一张即改变可采信结论，故必须留痕。
    const CONCLUSION_TABLES: &[&str] = &[
        "sessions",
        "session_standards",
        "mappings",
        "unmatched",
        "check_results",
        "matrix_rows",
        "evidence_chains",
    ];

    /// 豁免：本身不独立成事件、由调用方的审计行覆盖的函数
    /// （见下方「豁免不得变成静默漏洞」断言）。
    const AUDIT_COVERED_BY_CALLER: &[&str] = &["record_llm_attribution"];

    struct ProdFn {
        file: String,
        name: String,
        body: String,
    }

    impl ProdFn {
        /// 人可读定位：`db/sessions.rs::save_matrix`
        fn at(&self) -> String {
            format!("{}::{}", self.file, self.name)
        }
    }

    fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().map(|e| e == "rs").unwrap_or(false) {
                out.push(path);
            }
        }
    }

    /// 去掉行注释：`// 之前这里 UPDATE sessions …` 之类的说明文字不算写入点。
    fn strip_line_comments(src: &str) -> String {
        src.lines()
            .map(|l| match l.find("//") {
                Some(i) => l.get(..i).unwrap_or(l),
                None => l,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 从 `fn` 签名起做花括号配对，取出函数体。
    fn fn_body(from_sig: &str) -> String {
        let open = match from_sig.find('{') {
            Some(i) => i,
            None => return String::new(), // trait 里的无体签名
        };
        let mut depth = 0usize;
        for (offset, ch) in from_sig[open..].char_indices() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    return from_sig[..open + offset + 1].to_string();
                }
            }
        }
        from_sig[open..].to_string() // 花括号不配对：宁可多扫不可漏
    }

    /// 扫描 workspace 生产码（trace-core/src + desktop-app/src），返回其中的函数及其函数体
    /// （`#[cfg(test)]` 之后的内容不计）。WP-2 拆分后命令壳在 desktop-app，扫描面必须覆盖两侧。
    fn production_fns() -> Vec<ProdFn> {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_rs_files(&manifest_dir.join("src"), &mut files);
        collect_rs_files(&manifest_dir.join("../desktop-app/src"), &mut files);
        files.sort();

        let fn_re = regex::Regex::new(
            r"(?m)^[ \t]*(?:pub(?:\([^\)]*\))?[ \t]+)?(?:default[ \t]+|const[ \t]+|async[ \t]+|unsafe[ \t]+)*fn[ \t]+([A-Za-z_][A-Za-z0-9_]*)",
        )
        .unwrap();
        let mut out = Vec::new();
        for path in files {
            let raw = std::fs::read_to_string(&path).unwrap();
            let src = strip_line_comments(&raw);
            // 测试码里的写入不是产品行为，且必然需要手插数据 —— 只扫生产码
            let prod = match src.find("#[cfg(test)]") {
                Some(i) => src.get(..i).unwrap_or(&src),
                None => &src[..],
            };
            for cap in fn_re.captures_iter(prod) {
                let whole = cap.get(0).unwrap();
                let rel = path
                    .strip_prefix(manifest_dir)
                    .unwrap_or(path.as_path())
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/");
                out.push(ProdFn {
                    file: rel,
                    name: cap[1].to_string(),
                    body: fn_body(prod.get(whole.start()..).unwrap_or("")),
                });
            }
        }
        out
    }

    fn conclusion_write_re() -> regex::Regex {
        let altern = CONCLUSION_TABLES.join("|");
        regex::Regex::new(&format!(
            r"(?i)\b(?:INSERT\s+(?:OR\s+\w+\s+)?INTO|UPDATE|DELETE\s+FROM)\s+`?({})\b",
            altern
        ))
        .unwrap()
    }

    fn writes_conclusion(body: &str) -> bool {
        conclusion_write_re().is_match(body)
    }

    fn calls_audit_writer(body: &str) -> bool {
        body.contains("record_for_session")
            || body.contains("audit::record")
            || body.contains("AuditEvent")
    }

    #[test]
    fn scanner_sees_every_known_conclusion_writer() {
        // 自证探针（WP-10 的教训：探针正则失配会造出假绿）——覆盖面断言只有在
        // 「确实扫到了已知写入点」时才有意义，故先把扫描器本身钉住。
        let fns = production_fns();
        let writers: Vec<&ProdFn> = fns.iter().filter(|f| writes_conclusion(&f.body)).collect();
        for name in [
            "save_session",
            "save_mappings",
            "update_mapping_review_impl",
            "save_unmatched_impl",
            "save_check_results",
            "save_matrix_impl",
            "save_evidence_chains",
            "persist_pipeline_result_impl",
            "update_session_status",
            "delete_session_impl",
            "run_pipeline_inner",
            "delete_report_impl",
            "delete_standard_impl",
            "record_llm_attribution",
        ] {
            assert!(
                writers.iter().any(|f| f.name == name),
                "扫描器没把 {} 认成结论写入函数 ⇒ fn 正则或写库正则有失配，覆盖面断言不可信",
                name
            );
        }
        assert!(
            writers.len() >= 14,
            "只扫到 {} 个结论写入函数，少于已核实的 14 个 ⇒ 扫描器漏扫",
            writers.len()
        );
        // 测试码里的写入必须被排除（否则覆盖面断言会被自己的测试刷成假阳）
        assert!(
            !fns.iter()
                .any(|f| f.name.starts_with("test_") && writes_conclusion(&f.body)),
            "#[cfg(test)] 之后的内容没被切断"
        );
    }

    /// 结构测试只证明「函数体里确实写了埋点调用」；本条证明埋点真的落行、
    /// 动作名与身份符合预期，且多动作串起来仍是一条连续的链。
    #[test]
    fn instrumented_writes_actually_append_to_the_chain() {
        use crate::db::sessions::{
            persist_pipeline_result_impl, save_unmatched_impl, update_mapping_review_impl,
        };
        let conn = setup();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status, operator) VALUES ('a1','r1','running','张三')",
            [],
        )
        .unwrap();

        // 复核一条不存在的映射 ⇒ 无改动 ⇒ 也不该留下「改过」的记录
        let rows = update_mapping_review_impl(
            &conn,
            "a1",
            "s1",
            "9.1",
            "i1",
            "confirmed",
            Some("张三"),
            None,
        )
        .unwrap();
        assert_eq!(rows, 0);
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0,
            "0 行受影响却记了审计 —— 审计表会凭空多出没发生过的动作"
        );

        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id) VALUES ('a1','s1','9.1','i1')",
            [],
        )
        .unwrap();
        assert_eq!(
            update_mapping_review_impl(
                &conn,
                "a1",
                "s1",
                "9.1",
                "i1",
                "confirmed",
                Some("张三"),
                None
            )
            .unwrap(),
            1
        );
        save_unmatched_impl(
            &conn,
            "a1",
            json!({ "standard_clauses_without_match": [{ "clause_id": "9.2", "standard_id": "s1" }] }),
        )
        .unwrap();
        persist_pipeline_result_impl(
            &conn,
            "a1",
            &json!({
                "session": { "alignment_session": { "status": "completed", "operator": "张三" },
                             "mapping_layer": { "mappings": [] }, "output": {} },
                "report": { "report_id": "r1" },
                "standards": []
            }),
        )
        .unwrap();

        let mut stmt = conn
            .prepare("SELECT action, actor FROM audit_log ORDER BY id")
            .unwrap();
        let got: Vec<(String, String)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            got.iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>(),
            vec!["mapping_review", "unmatched_save", "pipeline_result"],
            "三个写入动作各留一条审计，顺序即发生顺序"
        );
        assert!(
            got.iter().all(|(_, actor)| actor == "张三"),
            "actor 应自动取自该会话的 operator（自声明身份，红线 R-I9）：{:?}",
            got
        );
        assert_eq!(
            verify_chain(&conn).unwrap(),
            ChainStatus::Intact { rows: 3 }
        );
    }

    #[test]
    fn every_conclusion_write_in_production_code_is_audited() {
        let fns = production_fns();
        let missing: Vec<String> = fns
            .iter()
            .filter(|f| writes_conclusion(&f.body))
            .filter(|f| !AUDIT_COVERED_BY_CALLER.contains(&f.name.as_str()))
            .filter(|f| !calls_audit_writer(&f.body))
            .map(|f| f.at())
            .collect();
        assert!(
            missing.is_empty(),
            "以下结论写入函数没有留审计（WP-38 覆盖面）：{}",
            missing.join("、")
        );

        // 豁免不得变成静默漏洞：被豁免的函数必须由一个已埋点的调用方来覆盖它。
        for name in AUDIT_COVERED_BY_CALLER {
            assert!(
                fns.iter()
                    .any(|f| calls_audit_writer(&f.body) && f.body.contains(name)),
                "{} 被豁免，但没有任何「已埋点且调用它」的函数 —— 豁免已失效，要么埋点要么从豁免表删除",
                name
            );
        }
    }
}
