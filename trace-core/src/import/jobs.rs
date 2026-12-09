// ============================================================================
// 导入任务引擎：后台线程执行 TraceView 标准导入（关窗/重启不影响）
// ----------------------------------------------------------------------------
// - 任务串行队列（Condvar 等待，worker 常驻）
// - 进度落库 import_jobs + 批级 checkpoint import_job_batches
// - 每步 emit "import://progress" 事件供前端实时刷新
// - 应用启动时把 queued/running 标记为 interrupted（可断点续跑）
// ============================================================================
use super::worker::WorkerContext;
use crate::db::DbState;
use crate::events::event_names::IMPORT_PROGRESS;
use crate::events::EventSink;
use crate::import::{blog, traceview};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// 导入进度事件名（真源在 events.rs；此处 re-export 兼容既有引用）
pub use crate::events::event_names::IMPORT_PROGRESS as PROGRESS_EVENT;
/// 本体图谱变更事件（导入/挖掘后新节点/边产生时发射，前端图对话框据此实时增量更新）
/// 全局任务队列（串行执行，本地推理 concurrency=1 友好；Arc 化供 worker 克隆注入）
#[derive(Clone)]
pub struct JobQueue {
    pub inner: Arc<Mutex<VecDeque<String>>>,
    pub cv: Arc<Condvar>,
    pub started: Arc<Mutex<bool>>,
}

impl JobQueue {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(VecDeque::new())),
            cv: Arc::new(Condvar::new()),
            started: Arc::new(Mutex::new(false)),
        }
    }
}

impl Default for JobQueue {
    fn default() -> Self {
        Self::new()
    }
}

pub fn gen_job_id() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("IMP-{:x}{:04x}", ts.as_secs(), ts.subsec_nanos() as u16)
}

/// 读任务行（事件 payload 与列表展示共用）
pub fn job_row(conn: &rusqlite::Connection, job_id: &str) -> Option<Value> {
    conn.query_row(
        "SELECT job_id, kind, source_path, source_name, status, stage, stage_detail, total, done, dup_action, error, result_standard_id, result_report_id, created_at, updated_at, stage_log, artifacts, confirmed_stages
         FROM import_jobs WHERE job_id = ?1",
        [job_id],
        |r| {
            Ok(json!({
                "job_id": r.get::<_, String>(0)?,
                "kind": r.get::<_, String>(1)?,
                "source_path": r.get::<_, String>(2)?,
                "source_name": r.get::<_, Option<String>>(3)?,
                "status": r.get::<_, String>(4)?,
                "stage": r.get::<_, Option<String>>(5)?,
                "stage_detail": r.get::<_, Option<String>>(6)?,
                "total": r.get::<_, i64>(7)? as i32,
                "done": r.get::<_, i64>(8)? as i32,
                "dup_action": r.get::<_, Option<String>>(9)?,
                "error": r.get::<_, Option<String>>(10)?,
                "result_standard_id": r.get::<_, Option<String>>(11)?,
                "result_report_id": r.get::<_, Option<String>>(12)?,
                "created_at": r.get::<_, String>(13)?,
                "updated_at": r.get::<_, String>(14)?,
                "stage_log": r.get::<_, Option<String>>(15)?,
                "artifacts": r.get::<_, Option<String>>(16)?,
                "confirmed_stages": r.get::<_, Option<String>>(17)?,
            }))
        },
    )
    .ok()
}

/// 阶段追加到 stage_log（JSON 数组，按序；连续重复去重）
/// 前端流水线可视化据此区分「已完成」与「已跳过」阶段（如 TOC 为空时 toc 阶段被跳过）
pub fn append_stage_log(conn: &rusqlite::Connection, job_id: &str, stage: &str) {
    let raw: String = conn
        .query_row(
            "SELECT COALESCE(stage_log, '[]') FROM import_jobs WHERE job_id = ?1",
            [job_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "[]".into());
    let mut arr: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
    if arr.last().map(|s| s.as_str()) != Some(stage) {
        arr.push(stage.to_string());
    }
    let _ = conn.execute(
        "UPDATE import_jobs SET stage_log = ?1 WHERE job_id = ?2",
        rusqlite::params![
            serde_json::to_string(&arr).unwrap_or_else(|_| "[]".into()),
            job_id
        ],
    );
}

/// 合并阶段成果到 import_jobs.artifacts（JSON：stage 键 → 成果对象；前端任务详情展示）
pub fn set_artifact(db: &DbState, job_id: &str, stage: &str, value: &Value) {
    let conn = db.lock();
    let raw: String = conn
        .query_row(
            "SELECT COALESCE(artifacts, '{}') FROM import_jobs WHERE job_id=?1",
            [job_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "{}".into());
    let mut obj: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    obj[stage] = value.clone();
    let _ = conn.execute(
        "UPDATE import_jobs SET artifacts=?1, updated_at=datetime('now') WHERE job_id=?2",
        rusqlite::params![
            serde_json::to_string(&obj).unwrap_or_else(|_| "{}".into()),
            job_id
        ],
    );
}

pub fn emit_progress(sink: &dyn EventSink, conn: &rusqlite::Connection, job_id: &str) {
    if let Some(job) = job_row(conn, job_id) {
        sink.emit(IMPORT_PROGRESS, job);
    }
}

/// 启动时调用：把上次未跑完的任务标记为 interrupted（可断点续跑）
pub fn mark_interrupted_on_startup(conn: &rusqlite::Connection) {
    let n = conn
        .execute(
            "UPDATE import_jobs SET status='interrupted', error='应用退出时任务中断，可断点续跑', updated_at=datetime('now')
             WHERE status IN ('queued','running')",
            [],
        )
        .unwrap_or(0);
    if n > 0 {
        eprintln!("[TraceLink] 已标记 {} 个中断的导入任务（可断点续跑）", n);
    }
}

/// 查询进行中任务数（退出拦截用）
pub fn count_active(conn: &rusqlite::Connection) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM import_jobs WHERE status IN ('queued','running')",
        [],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

/// 提交导入任务：每项目一个 job，入队后立即返回 job_ids（前端可立刻关窗）
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportItem {
    pub path: String,
    pub dup_action: String,
}

// ============================================================================
// 阶段 E（UI 重设计 §3.3/§4.2/§6.2）：阶段确认 + 成果修订 + 溯源持久化
// ----------------------------------------------------------------------------
// 留痕复用 audit_log（v51 哈希链，同事务）：
//   * 阶段确认 → action='import_stage_confirm'，entity='import_jobs'
//   * 检测项修订 → action='import_item_revise'，entity='report_items'（detail 含 from/to）
// 溯源快照 import_provenance 在任务完成时写入，存活于自动归档（import_jobs 行删除）。
// ============================================================================

/// 写导入溯源快照（任务完成时调用；UPSERT，重导入覆盖）。
/// 失败不阻断主流程（溯源是增强，不是导入正确性的前提）。
pub fn save_provenance_snapshot(conn: &rusqlite::Connection, job: &Value) {
    let is_report = job["kind"] == "report";
    let target_type = if is_report { "report" } else { "standard" };
    let target_id = if is_report {
        job.get("result_report_id").and_then(|v| v.as_str())
    } else {
        job.get("result_standard_id").and_then(|v| v.as_str())
    };
    let Some(target_id) = target_id else { return };
    let _ = conn.execute(
        "INSERT INTO import_provenance
             (target_type, target_id, job_id, source_name, stage_log, artifacts, confirmed_stages, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7, datetime('now'))
         ON CONFLICT(target_type, target_id) DO UPDATE SET
             job_id=excluded.job_id, source_name=excluded.source_name,
             stage_log=excluded.stage_log, artifacts=excluded.artifacts,
             confirmed_stages=excluded.confirmed_stages, updated_at=datetime('now')",
        rusqlite::params![
            target_type,
            target_id,
            job.get("job_id").and_then(|v| v.as_str()),
            job.get("source_name").and_then(|v| v.as_str()),
            job.get("stage_log").and_then(|v| v.as_str()),
            job.get("artifacts").and_then(|v| v.as_str()),
            job.get("confirmed_stages").and_then(|v| v.as_str()),
        ],
    );
}

/// 阶段确认（§3.3 增强 1）：关键阶段完成后人工确认锁定。
/// 校验阶段已执行（在 stage_log 中）→ 追加 confirmed_stages（去重）+ 审计留痕（同事务）。
/// confirm_import_stage 核心逻辑（conn 版，测试可直接调用）
pub fn confirm_import_stage_impl(
    conn: &rusqlite::Connection,
    job_id: &str,
    stage: &str,
    actor: Option<String>,
) -> Result<Value, String> {
    let job = job_row(conn, job_id).ok_or("任务不存在（可能已归档）")?;
    // 阶段必须已执行：stage_log 含该 stage（或 stage:warn: 前缀，非致命失败也算已跑过）
    let stage_log: Vec<String> = job
        .get("stage_log")
        .and_then(|v| v.as_str())
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let executed = stage_log
        .iter()
        .any(|s| s.as_str() == stage || s.starts_with(&format!("{stage}:warn:")));
    if !executed {
        return Err(format!("阶段「{stage}」尚未执行，无法确认"));
    }
    let now = chrono::Utc::now().to_rfc3339();
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    // 1. 追加 confirmed_stages（已确认则不重复）
    let raw: String = tx
        .query_row(
            "SELECT COALESCE(confirmed_stages,'[]') FROM import_jobs WHERE job_id=?1",
            [job_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "[]".into());
    let mut arr: Vec<Value> = serde_json::from_str(&raw).unwrap_or_default();
    let already = arr
        .iter()
        .any(|c| c.get("stage").and_then(|v| v.as_str()) == Some(stage));
    if !already {
        arr.push(json!({ "stage": stage, "at": now, "actor": actor }));
        tx.execute(
            "UPDATE import_jobs SET confirmed_stages=?1, updated_at=datetime('now') WHERE job_id=?2",
            rusqlite::params![serde_json::to_string(&arr).unwrap_or_else(|_| "[]".into()), job_id],
        )
        .map_err(|e| e.to_string())?;
    }
    // 2. 审计留痕（谁 / 何时 / 确认了哪个阶段）
    crate::db::audit::record(
        &tx,
        &crate::db::audit::AuditEvent {
            actor: actor.clone(),
            action: "import_stage_confirm".into(),
            entity: "import_jobs".into(),
            entity_id: job_id.to_string(),
            detail: json!({ "stage": stage }),
        },
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(json!({ "stage": stage, "at": now, "already_confirmed": already }))
}

/// 检测项修订（§3.3 增强 2）：改正检测项字段 + 审计留痕（from/to，同事务）。
/// 字段白名单：name / test_method / measured_values / item_conclusion。
/// revise_report_item 核心逻辑（conn 版，测试可直接调用）
pub fn revise_report_item_impl(
    conn: &rusqlite::Connection,
    report_id: &str,
    item_id: &str,
    field: &str,
    new_value: &str,
    note: Option<String>,
    actor: Option<String>,
) -> Result<Value, String> {
    let col = match field {
        "name" => "name",
        "test_method" => "test_method",
        "measured_values" => "measured_values",
        "item_conclusion" => "item_conclusion",
        other => {
            return Err(format!(
                "字段「{other}」不可修订（仅支持 name/test_method/measured_values/item_conclusion）"
            ))
        }
    };
    let from: Option<String> = conn
        .query_row(
            &format!("SELECT {col} FROM report_items WHERE item_id=?1 AND report_id=?2"),
            rusqlite::params![item_id, report_id],
            |r| r.get(0),
        )
        .map_err(|_| "检测项不存在（报告可能已删除）".to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute(
        &format!("UPDATE report_items SET {col}=?1 WHERE item_id=?2 AND report_id=?3"),
        rusqlite::params![new_value, item_id, report_id],
    )
    .map_err(|e| e.to_string())?;
    // 审计留痕（from/to 截断，避免审计表膨胀；detail 只放修订增量，不放正文）
    let trunc = |v: &str| {
        let s: String = v.chars().take(300).collect();
        if v.chars().count() > 300 {
            format!("{s}…")
        } else {
            s
        }
    };
    crate::db::audit::record(
        &tx,
        &crate::db::audit::AuditEvent {
            actor: actor.clone(),
            action: "import_item_revise".into(),
            entity: "report_items".into(),
            entity_id: item_id.to_string(),
            detail: json!({
                "report_id": report_id,
                "field": field,
                "from": from.as_deref().map(trunc),
                "to": trunc(new_value),
                "note": note,
            }),
        },
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(json!({ "item_id": item_id, "field": field, "from": from, "to": new_value }))
}

/// 读取导入修订时间线（§3.3 增强 3）：检测项修订 + 阶段确认，按发生顺序。
/// 返回 `{ item_revisions: [...], stage_confirms: [...] }`。
/// get_import_revisions 核心逻辑（conn 版，测试可直接调用）
pub fn get_import_revisions_impl(
    conn: &rusqlite::Connection,
    target_type: &str,
    target_id: &str,
) -> Result<Value, String> {
    let mut item_revisions: Vec<Value> = Vec::new();
    if target_type == "report" {
        // 1. 检测项修订：取该报告全部 item_id，再查审计链（entity='report_items'）
        let mut stmt = conn
            .prepare("SELECT item_id FROM report_items WHERE report_id=?1")
            .map_err(|e| e.to_string())?;
        let ids: Vec<String> = stmt
            .query_map([target_id], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        if !ids.is_empty() {
            let placeholders = vec!["?"; ids.len()].join(",");
            let sql = format!(
                "SELECT ts, actor, action, entity_id, detail FROM audit_log
                 WHERE entity='report_items' AND entity_id IN ({placeholders}) ORDER BY id"
            );
            let mut stmt2 = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt2
                .query_map(rusqlite::params_from_iter(ids.iter()), |r| {
                    Ok(json!({
                        "ts": r.get::<_, String>(0)?,
                        "actor": r.get::<_, Option<String>>(1)?,
                        "action": r.get::<_, String>(2)?,
                        "entity_id": r.get::<_, String>(3)?,
                        "detail": r.get::<_, String>(4)?,
                    }))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                item_revisions.push(row.map_err(|e| e.to_string())?);
            }
        }
    }
    // 2. 阶段确认：经溯源快照取 job_id，再查审计链（entity='import_jobs'）
    let mut stage_confirms: Vec<Value> = Vec::new();
    let job_id: Option<String> = conn
        .query_row(
            "SELECT job_id FROM import_provenance WHERE target_type=?1 AND target_id=?2",
            rusqlite::params![target_type, target_id],
            |r| r.get(0),
        )
        .ok();
    if let Some(jid) = job_id {
        let mut stmt = conn
            .prepare(
                "SELECT ts, actor, action, detail FROM audit_log
                 WHERE entity='import_jobs' AND entity_id=?1 AND action='import_stage_confirm' ORDER BY id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([jid], |r| {
                Ok(json!({
                    "ts": r.get::<_, String>(0)?,
                    "actor": r.get::<_, Option<String>>(1)?,
                    "action": r.get::<_, String>(2)?,
                    "detail": r.get::<_, String>(3)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            stage_confirms.push(row.map_err(|e| e.to_string())?);
        }
    }
    Ok(json!({ "item_revisions": item_revisions, "stage_confirms": stage_confirms }))
}

/// 读取导入溯源快照（§6.2 落点：标准/报告详情「导入溯源」）。
/// 返回 `{ job_id, source_name, stage_log, artifacts, confirmed_stages, created_at, updated_at }` 或 null。
/// get_import_provenance 核心逻辑（conn 版，测试可直接调用）
pub fn get_import_provenance_impl(
    conn: &rusqlite::Connection,
    target_type: &str,
    target_id: &str,
) -> Option<Value> {
    conn.query_row(
        "SELECT job_id, source_name, stage_log, artifacts, confirmed_stages, created_at, updated_at
         FROM import_provenance WHERE target_type=?1 AND target_id=?2",
        rusqlite::params![target_type, target_id],
        |r| {
            Ok(json!({
                "job_id": r.get::<_, Option<String>>(0)?,
                "source_name": r.get::<_, Option<String>>(1)?,
                "stage_log": r.get::<_, Option<String>>(2)?,
                "artifacts": r.get::<_, Option<String>>(3)?,
                "confirmed_stages": r.get::<_, Option<String>>(4)?,
                "created_at": r.get::<_, String>(5)?,
                "updated_at": r.get::<_, String>(6)?,
            }))
        },
    )
    .ok()
}

/// 入队 + 确保 worker 已启动（ctx 由调用方组装：desktop = Tauri State 注入）
pub fn enqueue(ctx: Arc<WorkerContext>, job_id: &str) {
    ctx.queue
        .inner
        .lock()
        .unwrap()
        .push_back(job_id.to_string());
    ctx.queue.cv.notify_one();
    ensure_worker(ctx);
}

/// 启动常驻 worker 线程（只启动一次）
fn ensure_worker(ctx: Arc<WorkerContext>) {
    {
        let mut started = ctx.queue.started.lock().unwrap();
        if *started {
            return;
        }
        *started = true;
    }
    std::thread::Builder::new()
        .name("import-worker".into())
        .spawn(move || loop {
            let job_id = {
                let mut guard = ctx.queue.inner.lock().unwrap();
                while guard.is_empty() {
                    guard = ctx.queue.cv.wait(guard).unwrap();
                }
                guard.pop_front().unwrap()
            };
            blog::log(&format!("[import] 开始执行任务: {}", job_id));
            run_job_safe(&ctx, &job_id);
            blog::log(&format!("[import] 任务结束: {}", job_id));
        })
        .expect("无法启动导入 worker 线程");
}

/// 执行单个任务（panic 隔离）：任务 panic 时标记 failed 并继续队列，
/// 避免 worker 线程死亡导致后续所有任务永远 queued（直到重启）。
/// 注：panic 若发生在持 DB 锁期间，Mutex 会中毒，但 DbState::lock()
/// 已用 into_inner() 恢复，不影响后续任务。
fn run_job_safe(ctx: &WorkerContext, job_id: &str) {
    let id2 = job_id.to_string();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        run_job(ctx, &id2);
    }));
    if result.is_err() {
        blog::log(&format!(
            "[import] 任务 {} 内部 panic，标记 failed（队列继续运行）",
            job_id
        ));
        let conn = ctx.db.lock();
        let _ = conn.execute(
            "UPDATE import_jobs SET status='failed', error='任务内部异常（panic），可断点续跑', updated_at=datetime('now') WHERE job_id=?1",
            [job_id],
        );
        if let Some(job) = job_row(&conn, job_id) {
            ctx.sink.emit(IMPORT_PROGRESS, job);
        }
    }
}

/// 扫描 ~/.TraceView 项目目录
/// 判断项目是否为报告类产物（标准导入时排除，引导到「导入报告」）
/// 依据：已有报告导入任务 / 已在报告库 / 根标题或项目名含"报告"
pub fn is_report_project(conn: &rusqlite::Connection, path: &Path) -> bool {
    let path_str = path.to_string_lossy();
    let clean = path_str.trim_end_matches('/');
    let report_job: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM import_jobs WHERE source_path = ?1 AND kind = 'report'",
            [clean],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    if report_job {
        return true;
    }
    let in_report_lib: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM reports WHERE report_no = ?1",
            [traceview::project_name_of(path)],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    in_report_lib || traceview::looks_like_report(path)
}

/// 预检：解析每个项目 + 重复检测（standard_no 与标准库比对）
/// 预检（报告）：解析每个项目为报告 + 重复检测（report_no 与报告库比对）
/// 执行单个导入任务：按 kind 分发（standard / report）
fn run_job(ctx: &WorkerContext, job_id: &str) {
    blog::set_sink(ctx.sink.clone());
    let db = ctx.db.clone();
    let data_dir = ctx.data_root.clone();
    // ★ 导入期间暂停优化任务
    ctx.optimize_task
        .paused
        .store(true, std::sync::atomic::Ordering::SeqCst);

    // 读取任务类型（缺失时按 standard 处理，兼容旧任务）
    let kind: String = {
        let conn = db.lock();
        conn.query_row(
            "SELECT kind FROM import_jobs WHERE job_id=?1",
            [job_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "standard".to_string())
    };
    // 统一本体变更回调：发射事件到前端
    let on_ontology_change =
        |source: &str, node_ids: Vec<String>, edge_count: usize, summary: &str| {
            crate::import::ontology_event::emit_ontology_change(
                ctx.sink.as_ref(),
                source,
                node_ids,
                edge_count,
                summary,
            );
        };
    if kind == "report" {
        run_report_job_core(
            &db,
            job_id,
            data_dir.as_deref(),
            |job| {
                ctx.sink.emit(IMPORT_PROGRESS, job.clone());
            },
            on_ontology_change,
        );
    } else if kind == "parse" {
        // 解析任务（自提 MinerU / Popo）：不需要 LLM 配置，产物落 ~/.TraceLink/parse/
        match data_dir.as_deref().map(crate::paths::parse_dir) {
            Some(parse_root) => crate::import::parse::pipeline::run_parse_job_core(
                &db,
                &parse_root,
                job_id,
                |job| {
                    ctx.sink.emit(IMPORT_PROGRESS, job.clone());
                },
            ),
            None => {
                {
                    let conn = db.lock();
                    conn.execute(
                        "UPDATE import_jobs SET status='failed', error='无法确定项目目录（TRACELINK_HOME 解析失败）', updated_at=datetime('now') WHERE job_id=?1",
                        [job_id],
                    )
                    .ok();
                }
                // 失败也要发事件：否则前端 JobCard 停在 queued，看不出来是「目录解析失败」
                let job = {
                    let conn = db.lock();
                    job_row(&conn, job_id)
                };
                if let Some(job) = job {
                    ctx.sink.emit(IMPORT_PROGRESS, job);
                }
            }
        }
    } else {
        run_standard_job_core(
            &db,
            job_id,
            data_dir.as_deref(),
            |job| {
                ctx.sink.emit(IMPORT_PROGRESS, job.clone());
            },
            on_ontology_change,
        );
    }
    // ★ 导入结束，恢复优化任务
    ctx.optimize_task
        .paused
        .store(false, std::sync::atomic::Ordering::SeqCst);
    // WP-6 实时动态图谱：导入完成后跑快挖掘（alias+共现，跳过 O(N²) 向量）→ 发图变更事件。
    // 解析任务只产产物、不产条款/概念 ⇒ 不触发挖掘（否则每次解析都白跑一遍全库扫描）。
    if kind != "parse" {
        run_ontology_mine_and_notify(ctx, "import", Some(job_id), false);
    }
}

/// 导入/启动后跑本体挖掘并发统一事件（前端图对话框据此实时增量更新）。
/// `include_embedding=false`（导入后快跑）；启动全量挖掘传 true。
fn run_ontology_mine_and_notify(
    ctx: &WorkerContext,
    reason: &str,
    _job_id: Option<&str>,
    include_embedding: bool,
) {
    let report = {
        let mut conn = ctx.db.lock();
        crate::import::ontology_mine::mine_ontology_edges_impl(&mut conn, include_embedding).ok()
    };
    if let Some(report) = report {
        let new_edges = report.equal_alias + report.equal_embed + report.related_cooccur;
        if new_edges > 0 || reason == "startup" {
            let summary = format!(
                "挖掘: 新增 {} 边 (alias={} embed={} cooccur={})",
                new_edges, report.equal_alias, report.equal_embed, report.related_cooccur
            );
            // ★ 统一事件（内部已同时发 GRAPH_CHANGED，前端 refetch 逻辑不变）
            crate::import::ontology_event::emit_ontology_change(
                ctx.sink.as_ref(),
                "mine",
                report.changed_node_ids.clone(),
                new_edges,
                &summary,
            );
        }
    }
}

/// 启动期后台快挖掘（alias+共现，跳过 O(N²) 向量）→ 发图变更事件。
/// 后台线程执行（延迟 3s 让应用启动完成），不阻塞启动；向量通道由手动命令全量跑。
/// 启动期后台快挖掘（alias+共现，跳过 O(N²) 向量）→ 发图变更事件。
/// `ctx` 由调用方组装（desktop = Tauri State 注入）。
pub fn run_startup_mining(ctx: Arc<WorkerContext>) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        run_ontology_mine_and_notify(&ctx, "startup", None, false);
    });
}

use crate::import::report_pipeline::run_report_job_core;
use crate::import::standard_pipeline::run_standard_job_core;

pub fn start_report_import_job_impl(
    ctx: std::sync::Arc<crate::import::worker::WorkerContext>,
    items: Vec<ImportItem>,
) -> Result<Vec<String>, String> {
    let conn = ctx.db.lock();

    if items.is_empty() {
        return Err("没有可导入的项目".into());
    }
    // LLM 配置校验
    {
        let s = crate::import::llm::load_settings(&conn)?;
        if s.base_url.is_empty() || s.model.is_empty() {
            return Err("LLM 未配置，请先在设置中配置模型".into());
        }
    }
    let mut ids = Vec::new();
    for item in &items {
        let job_id = gen_job_id();
        let name = Path::new(item.path.trim_end_matches('/'))
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
             VALUES (?1, 'report', ?2, ?3, 'queued', ?4)",
            rusqlite::params![job_id, item.path, name, item.dup_action],
        )
        .map_err(|e| e.to_string())?;
        ids.push(job_id);
    }
    // 锁内只读行（锁纪律：不持 DB 锁 emit，避免事件派发阻塞 worker 线程）
    let queued: Vec<Value> = ids.iter().filter_map(|id| job_row(&conn, id)).collect();
    drop(conn);
    // 立即推送「排队中」状态，前端面板可立刻展示全部排队任务
    for job in &queued {
        ctx.sink.emit(
            crate::events::event_names::IMPORT_PROGRESS,
            serde_json::to_value(job).unwrap_or_default(),
        );
    }
    for id in &ids {
        enqueue(ctx.clone(), id);
    }
    Ok(ids)
}
pub fn start_standard_import_job_impl(
    ctx: std::sync::Arc<crate::import::worker::WorkerContext>,
    items: Vec<ImportItem>,
) -> Result<Vec<String>, String> {
    let conn = ctx.db.lock();

    if items.is_empty() {
        return Err("没有可导入的项目".into());
    }
    // LLM 配置校验
    {
        let s = crate::import::llm::load_settings(&conn)?;
        if s.base_url.is_empty() || s.model.is_empty() {
            return Err("LLM 未配置，请先在设置中配置模型".into());
        }
    }
    let mut ids = Vec::new();
    for item in &items {
        // 报告类产物不能作为标准导入（纵深防御，前端预检已拦截）
        let path = Path::new(item.path.trim_end_matches('/'));
        if is_report_project(&conn, path) {
            return Err(format!(
                "「{}」为报告类型产物，请从「导入报告」导入",
                traceview::project_name_of(path)
            ));
        }
        let job_id = gen_job_id();
        let name = Path::new(item.path.trim_end_matches('/'))
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
             VALUES (?1, 'standard', ?2, ?3, 'queued', ?4)",
            rusqlite::params![job_id, item.path, name, item.dup_action],
        )
        .map_err(|e| e.to_string())?;
        ids.push(job_id);
    }
    // 锁内只读行（锁纪律：不持 DB 锁 emit，避免事件派发阻塞 worker 线程）
    let queued: Vec<Value> = ids.iter().filter_map(|id| job_row(&conn, id)).collect();
    drop(conn);
    // 立即推送「排队中」状态，前端面板可立刻展示全部排队任务（worker 串行执行，
    // 未取走的任务在开始 running 前不会有任何事件）
    for job in &queued {
        ctx.sink.emit(
            crate::events::event_names::IMPORT_PROGRESS,
            serde_json::to_value(job).unwrap_or_default(),
        );
    }
    for id in &ids {
        enqueue(ctx.clone(), id);
    }
    Ok(ids)
}
pub fn list_import_jobs_impl(
    conn: &rusqlite::Connection,
) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT job_id, kind, source_path, source_name, status, stage, stage_detail, total, done, dup_action, error, result_standard_id, result_report_id, created_at, updated_at, stage_log
             FROM import_jobs ORDER BY created_at DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "job_id": r.get::<_, String>(0)?,
                "kind": r.get::<_, String>(1)?,
                "source_path": r.get::<_, String>(2)?,
                "source_name": r.get::<_, Option<String>>(3)?,
                "status": r.get::<_, String>(4)?,
                "stage": r.get::<_, Option<String>>(5)?,
                "stage_detail": r.get::<_, Option<String>>(6)?,
                "total": r.get::<_, i64>(7)? as i32,
                "done": r.get::<_, i64>(8)? as i32,
                "dup_action": r.get::<_, Option<String>>(9)?,
                "error": r.get::<_, Option<String>>(10)?,
                "result_standard_id": r.get::<_, Option<String>>(11)?,
                "result_report_id": r.get::<_, Option<String>>(12)?,
                "created_at": r.get::<_, String>(13)?,
                "updated_at": r.get::<_, String>(14)?,
                "stage_log": r.get::<_, Option<String>>(15)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/jobs.rs → impl）----
pub fn resume_import_job_impl(
    db: &crate::db::DbState,
    worker: std::sync::Arc<crate::import::worker::WorkerContext>,
    sink: &dyn crate::events::EventSink,
    job_id: String,
) -> Result<(), String> {
    let conn = db.lock();
    let status: String = conn
        .query_row(
            "SELECT status FROM import_jobs WHERE job_id = ?1",
            [job_id.clone()],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !["failed", "interrupted", "cancelled"].contains(&status.as_str()) {
        return Err(format!("当前状态（{}）不可续跑", status));
    }
    conn.execute(
        "UPDATE import_jobs SET status='queued', error=NULL, updated_at=datetime('now') WHERE job_id = ?1",
        [job_id.clone()],
    )
    .map_err(|e| e.to_string())?;
    // 立即推送「排队中」状态，前端面板可立刻看到任务已重新入队
    emit_progress(sink, &conn, &job_id);
    drop(conn);
    enqueue(worker.clone(), &job_id);
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/jobs.rs → impl）----
pub fn cancel_import_job_impl(
    db: &crate::db::DbState,
    _worker: std::sync::Arc<crate::import::worker::WorkerContext>,
    sink: &dyn crate::events::EventSink,
    job_id: String,
) -> Result<(), String> {
    let conn = db.lock();
    conn.execute(
        "UPDATE import_jobs SET status='cancelled', updated_at=datetime('now')
         WHERE job_id = ?1 AND status IN ('queued','running')",
        [job_id.clone()],
    )
    .map_err(|e| e.to_string())?;
    emit_progress(sink, &conn, &job_id);
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/jobs.rs → impl）----
pub fn delete_import_job_impl(db: &crate::db::DbState, job_id: String) -> Result<(), String> {
    let conn = db.lock();
    let status: String = conn
        .query_row(
            "SELECT status FROM import_jobs WHERE job_id = ?1",
            [job_id.clone()],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if status == "running" || status == "queued" {
        return Err("任务进行中，请先取消再删除".into());
    }
    conn.execute(
        "DELETE FROM import_jobs WHERE job_id = ?1",
        [job_id.clone()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/jobs.rs → impl）----
pub fn get_import_job_impl(
    db: &crate::db::DbState,
    job_id: String,
) -> Result<Option<Value>, String> {
    let conn = db.lock();
    Ok(job_row(&conn, &job_id))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/jobs.rs → impl）----
pub fn scan_traceview_projects_impl(_db: &crate::db::DbState) -> Result<Vec<Value>, String> {
    let home =
        std::path::PathBuf::from(std::env::var("HOME").map_err(|_| "HOME 未设置".to_string())?);
    let root = home.join(".TraceView");
    Ok(traceview::scan_projects(&root)
        .into_iter()
        .map(|p| serde_json::to_value(p).unwrap_or(Value::Null))
        .collect())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/jobs.rs → impl）----
pub fn precheck_traceview_import_impl(
    db: &crate::db::DbState,
    paths: Vec<String>,
) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    let mut out = Vec::new();
    for p in &paths {
        let clean = p.trim_end_matches('/');
        let path = Path::new(clean);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| p.clone());
        // 报告类产物：不在标准导入列表提供（引导到「导入报告」）
        if is_report_project(&conn, path) {
            out.push(json!({
                "path": clean,
                "name": name,
                "ok": false,
                "is_report": true,
                "error": "报告类型产物，请从「导入报告」导入",
                "standard_no": Value::Null,
                "standard_name": Value::Null,
                "clause_count": 0,
                "dup": false,
                "dup_standard_id": Value::Null,
                "job_active": false,
            }));
            continue;
        }
        match traceview::parse_standard(path) {
            Ok(parsed) => {
                let dup_id: Option<String> = conn
                    .query_row(
                        "SELECT standard_id FROM standards WHERE standard_no = ?1",
                        [parsed.standard_no.clone()],
                        |r| r.get(0),
                    )
                    .ok();
                // 同路径是否已有排队/进行中的导入任务（避免重复提交）
                let job_active: bool = conn
                    .query_row(
                        "SELECT COUNT(*) FROM import_jobs WHERE source_path = ?1 AND status IN ('queued','running')",
                        [clean],
                        |r| r.get::<_, i64>(0),
                    )
                    .map(|n| n > 0)
                    .unwrap_or(false);
                out.push(json!({
                    "path": clean,
                    "name": name,
                    "ok": true,
                    "error": Value::Null,
                    "standard_no": parsed.standard_no,
                    "standard_name": parsed.standard_name,
                    "clause_count": parsed.clauses.len(),
                    "dup": dup_id.is_some(),
                    "dup_standard_id": dup_id,
                    "job_active": job_active,
                }));
            }
            Err(e) => out.push(json!({
                "path": clean,
                "name": name,
                "ok": false,
                "error": e,
                "standard_no": Value::Null,
                "standard_name": Value::Null,
                "clause_count": 0,
                "dup": false,
                "dup_standard_id": Value::Null,
                "job_active": false,
            })),
        }
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/jobs.rs → impl）----
pub fn precheck_traceview_report_import_impl(
    db: &crate::db::DbState,
    paths: Vec<String>,
) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    let mut out = Vec::new();
    for p in &paths {
        let clean = p.trim_end_matches('/');
        let name = Path::new(clean)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| p.clone());
        match traceview::parse_report(Path::new(clean)) {
            Ok(parsed) => {
                let dup_id: Option<String> = conn
                    .query_row(
                        "SELECT report_id FROM reports WHERE report_no = ?1",
                        [parsed.report_no.clone()],
                        |r| r.get(0),
                    )
                    .ok();
                // 同路径是否已有排队/进行中的导入任务（避免重复提交）
                let job_active: bool = conn
                    .query_row(
                        "SELECT COUNT(*) FROM import_jobs WHERE source_path = ?1 AND status IN ('queued','running')",
                        [clean],
                        |r| r.get::<_, i64>(0),
                    )
                    .map(|n| n > 0)
                    .unwrap_or(false);
                out.push(json!({
                    "path": clean,
                    "name": name,
                    "ok": true,
                    "error": Value::Null,
                    "report_no": parsed.report_no,
                    "page_count": parsed.page_count,
                    "content_length": parsed.content.chars().count(),
                    "dup": dup_id.is_some(),
                    "dup_report_id": dup_id,
                    "job_active": job_active,
                }));
            }
            Err(e) => out.push(json!({
                "path": clean,
                "name": name,
                "ok": false,
                "error": e,
                "report_no": Value::Null,
                "page_count": 0,
                "content_length": 0,
                "dup": false,
                "dup_report_id": Value::Null,
                "job_active": false,
            })),
        }
    }
    Ok(out)
}

#[cfg(test)]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;
    use rusqlite::Connection;

    /// 建一个跑完全部迁移的内存库（含 import_jobs / report_items / audit_log / import_provenance）
    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn
    }

    /// 插一个已执行过 items 阶段的报告导入任务
    fn seed_report_job(conn: &Connection, job_id: &str) {
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, status, stage, stage_log, result_report_id)
             VALUES (?1, 'report', '/x', 'completed', 'done', ?2, 'r1')",
            rusqlite::params![job_id, r#"["parse","meta","toc","items","done"]"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1', 'RPT-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, test_method, measured_values)
             VALUES ('i1', 'r1', '绝缘电阻', '兆欧表', '[\"100MΩ\"]')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn v59_migration_adds_confirmed_stages_and_provenance() {
        let conn = setup();
        let cols: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(import_jobs)").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        assert!(
            cols.iter().any(|c| c == "confirmed_stages"),
            "import_jobs 缺 confirmed_stages 列"
        );
        let has_table: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='import_provenance'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has_table, 1, "import_provenance 表应存在");
    }

    #[test]
    fn save_provenance_snapshot_upserts() {
        let conn = setup();
        seed_report_job(&conn, "j1");
        let job = job_row(&conn, "j1").unwrap();
        save_provenance_snapshot(&conn, &job);
        let p = get_import_provenance_impl(&conn, "report", "r1").expect("应有溯源快照");
        assert_eq!(p["job_id"], "j1");
        // 重导入（新 job）→ UPSERT 覆盖
        conn.execute("UPDATE import_jobs SET job_id='j2' WHERE job_id='j1'", [])
            .unwrap();
        let job2 = job_row(&conn, "j2").unwrap();
        save_provenance_snapshot(&conn, &job2);
        let p2 = get_import_provenance_impl(&conn, "report", "r1").unwrap();
        assert_eq!(p2["job_id"], "j2", "重导入应覆盖旧快照");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM import_provenance", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1, "UPSERT 不应产生重复行");
    }

    #[test]
    fn confirm_stage_requires_executed_stage() {
        let conn = setup();
        seed_report_job(&conn, "j1");
        // 未执行阶段 → 拒绝
        let err = confirm_import_stage_impl(&conn, "j1", "embed", None).unwrap_err();
        assert!(err.contains("尚未执行"), "未执行阶段应拒绝确认：{err}");
        // 已执行阶段 → 成功 + 审计
        let r = confirm_import_stage_impl(&conn, "j1", "items", Some("张三".into())).unwrap();
        assert_eq!(r["stage"], "items");
        assert_eq!(r["already_confirmed"], false);
        // 重复确认 → 去重（不重复追加）
        let r2 = confirm_import_stage_impl(&conn, "j1", "items", Some("张三".into())).unwrap();
        assert_eq!(r2["already_confirmed"], true);
        let raw: String = conn
            .query_row(
                "SELECT confirmed_stages FROM import_jobs WHERE job_id='j1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let arr: Vec<Value> = serde_json::from_str(&raw).unwrap();
        assert_eq!(arr.len(), 1, "重复确认不应追加第二行");
        // 审计留痕
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action='import_stage_confirm' AND entity_id='j1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 2, "两次确认各留一条审计");
    }

    #[test]
    fn revise_item_updates_field_and_audits() {
        let conn = setup();
        seed_report_job(&conn, "j1");
        // 非法字段 → 拒绝
        let err =
            revise_report_item_impl(&conn, "r1", "i1", "page_no", "5", None, None).unwrap_err();
        assert!(err.contains("不可修订"), "白名单外字段应拒绝：{err}");
        // 合法字段 → 更新 + from/to 审计
        let r = revise_report_item_impl(
            &conn,
            "r1",
            "i1",
            "name",
            "绝缘电阻（修订）",
            Some("原识别错误".into()),
            Some("李四".into()),
        )
        .unwrap();
        assert_eq!(r["from"], "绝缘电阻");
        assert_eq!(r["to"], "绝缘电阻（修订）");
        let name: String = conn
            .query_row(
                "SELECT name FROM report_items WHERE item_id='i1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(name, "绝缘电阻（修订）", "字段应已更新");
        // 审计 from/to
        let detail: String = conn
            .query_row(
                "SELECT detail FROM audit_log WHERE action='import_item_revise' AND entity_id='i1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let d: Value = serde_json::from_str(&detail).unwrap();
        assert_eq!(d["from"], "绝缘电阻");
        assert_eq!(d["to"], "绝缘电阻（修订）");
        assert_eq!(d["note"], "原识别错误");
    }

    #[test]
    fn get_revisions_returns_item_and_stage() {
        let conn = setup();
        seed_report_job(&conn, "j1");
        save_provenance_snapshot(&conn, &job_row(&conn, "j1").unwrap());
        confirm_import_stage_impl(&conn, "j1", "items", Some("张三".into())).unwrap();
        revise_report_item_impl(&conn, "r1", "i1", "name", "新名", None, Some("李四".into()))
            .unwrap();
        let r = get_import_revisions_impl(&conn, "report", "r1").unwrap();
        assert_eq!(
            r["item_revisions"].as_array().unwrap().len(),
            1,
            "应有一条检测项修订"
        );
        assert_eq!(
            r["stage_confirms"].as_array().unwrap().len(),
            1,
            "应有一条阶段确认"
        );
    }
}
