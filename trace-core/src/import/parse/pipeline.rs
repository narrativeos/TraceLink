// ============================================================================
// 解析流水线（P0 验收：一个 PDF → MinerU middle_json → Popo tree → 产物落盘带 hash）
// ----------------------------------------------------------------------------
// 阶段名（`PARSE_PIPELINE_DESIGN.md` §6）：
//   submit_mineru / poll_mineru / fetch_artifact / submit_popo / poll_popo / adapt
// 旧任务的 checkpoint 按旧名读，新任务用新名（只增不改）。
// 续跑纪律：**先 attach 后重投** —— 服务进程重启后 job/task id 必然失效（官方契约），
// attach 失败即重投；已落盘产物命中即跳过对应阶段，不重复消耗服务端配额。
// 取消：MinerU 有 cancel 端点（真取消）；Popo 没有 ⇒ 只能停止等待并把 task id 记成
// `orphaned_task`，不得谎称已取消。
// ============================================================================
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::db::parse_artifacts::{self, ArtifactRow};
use crate::db::DbState;
use crate::import::blog;
use crate::import::jobs::{append_stage_log, job_row, set_artifact};

use super::artifacts::{self, sha256_hex_of_file, ArtifactDir};
use super::mineru_client::{self, JobState, MinerUClient};
use super::popo_client::PopoClient;
use super::settings::ParseSettings;
use super::ParseError;

pub const STAGES: [&str; 6] = [
    "submit_mineru",
    "poll_mineru",
    "fetch_artifact",
    "submit_popo",
    "poll_popo",
    "adapt",
];

fn mineru_is_terminal(st: &JobState) -> bool {
    mineru_client::is_terminal(&st.status)
}
fn mineru_is_completed(st: &JobState) -> bool {
    st.status == "completed"
}

/// 记住服务端任务 id（v64 加列）：重启后 attach 靠它，不记住就等于放弃续跑
fn remember_task_ids(
    db: &DbState,
    job_id: &str,
    mineru_job_id: Option<&str>,
    popo_task_id: Option<&str>,
) {
    let conn = db.lock();
    if let Some(m) = mineru_job_id {
        conn.execute(
            "UPDATE import_jobs SET mineru_job_id=?1, updated_at=datetime('now') WHERE job_id=?2",
            rusqlite::params![m, job_id],
        )
        .ok();
    }
    if let Some(p) = popo_task_id {
        conn.execute(
            "UPDATE import_jobs SET popo_task_id=?1, updated_at=datetime('now') WHERE job_id=?2",
            rusqlite::params![p, job_id],
        )
        .ok();
    }
}

fn job_field(conn: &rusqlite::Connection, job_id: &str, col: &str) -> Option<String> {
    // 列名白名单（不把输入拼进 SQL）
    let sql = match col {
        "mineru_job_id" => "SELECT mineru_job_id FROM import_jobs WHERE job_id=?1",
        "popo_task_id" => "SELECT popo_task_id FROM import_jobs WHERE job_id=?1",
        _ => return None,
    };
    conn.query_row(sql, [job_id], |r| r.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
}

/// 把取消/失败统一成流水线可识别的错误串（`"cancelled"` 沿用 import_jobs 的取消语义）
fn err_of(e: ParseError) -> String {
    e.label()
}

/// 任务核心（与 `AppHandle` 解耦，便于测试与命令复用）
pub fn run_parse_job_core(
    db: &DbState,
    parse_root: &Path,
    job_id: &str,
    mut on_progress: impl FnMut(&Value),
) {
    // FnMut 而非 Fn：调用方可能要聚合进度（测试里的阶段序列、上层的进度表），
    // 用 Fn 就等于逼调用方上 RefCell —— 无谓的样板。
    let mut set_progress = |stage: &str,
                            detail: &str,
                            total: i32,
                            done: i32,
                            status: &str,
                            error: Option<&str>| {
        let job = {
            let conn = db.lock();
            conn.execute(
                "UPDATE import_jobs SET stage=?1, stage_detail=?2, total=?3, done=?4, status=?5, error=?6, updated_at=datetime('now')
                 WHERE job_id=?7",
                rusqlite::params![stage, detail, total, done, status, error, job_id],
            )
            .ok();
            append_stage_log(&conn, job_id, stage);
            job_row(&conn, job_id)
        };
        // 锁已释放再发事件（锁纪律：持锁 emit 会与前端 invoke 互等）
        if let Some(ref job) = job {
            on_progress(job);
        }
    };

    let result: Result<(), String> = (|| {
        // ---- 读取任务 ----
        let (source_path, source_name, force) = {
            let conn = db.lock();
            let job = job_row(&conn, job_id).ok_or("任务不存在")?;
            (
                job["source_path"].as_str().unwrap_or("").to_string(),
                job["source_name"]
                    .as_str()
                    .unwrap_or("document")
                    .to_string(),
                job["dup_action"].as_str() == Some("force"),
            )
        };
        let settings = {
            let conn = db.lock();
            ParseSettings::load(&conn)
        };
        settings.egress_guard().map_err(err_of)?;

        let pdf = Path::new(&source_path);
        if !pdf.is_file() {
            return Err(format!("PDF 文件不存在: {source_path}"));
        }
        let pdf_sha = sha256_hex_of_file(pdf).map_err(err_of)?;
        let doc_id = artifacts::doc_id_for(&source_name, &pdf_sha[..8]);
        let dir = ArtifactDir::new(parse_root, &doc_id);
        dir.ensure().map_err(err_of)?;
        {
            let conn = db.lock();
            conn.execute(
                "UPDATE import_jobs SET artifact_dir=?1, updated_at=datetime('now') WHERE job_id=?2",
                rusqlite::params![dir.dir.to_string_lossy(), job_id],
            )
            .ok();
        }
        let is_cancelled = || {
            let conn = db.lock();
            conn.query_row(
                "SELECT status FROM import_jobs WHERE job_id=?1",
                [job_id],
                |r| r.get(0),
            )
            .ok()
                == Some("cancelled".to_string())
        };

        // ---- 复用判定（已落盘产物优先，不重复消耗服务端配额）----
        let mut mineru_done =
            !force && dir.path("middle_json.json").is_file() && dir.path("markdown.md").is_file();
        if !mineru_done && !force {
            // 同一 PDF + 同一 tier + 同一 Popo 模型 ⇒ 复用已有产物（改名/重投都不必再解析一次）。
            // 复用的是「已有证据」而非「重跑预测」：MinerU 重跑不保证逐字节一致。
            let key_tier = if settings.tier.is_empty() {
                "auto".to_string()
            } else {
                settings.tier.clone()
            };
            let hit = {
                let conn = db.lock();
                parse_artifacts::find_reusable_by_pdf(
                    &conn,
                    &pdf_sha,
                    &key_tier,
                    &settings.popo_model,
                )
                .ok()
                .flatten()
            };
            if let Some(hit) = hit {
                let src = std::path::PathBuf::from(hit["artifact_dir"].as_str().unwrap_or(""));
                if src.join("middle_json.json").is_file() && src.join("markdown.md").is_file() {
                    for name in artifacts::STABLE_ARTIFACTS {
                        std::fs::copy(src.join(name), dir.path(name))
                            .map_err(|e| format!("复用产物失败 {name}: {e}"))?;
                    }
                    if let Some(mut m) = dir.read_json("mineru_job.json").or_else(|| {
                        std::fs::read_to_string(src.join("mineru_job.json"))
                            .ok()
                            .and_then(|s| serde_json::from_str(&s).ok())
                    }) {
                        m["reused_from"] = json!(hit["doc_id"]);
                        let _ = dir.write_json("mineru_job.json", &m);
                    }
                    blog::log(&format!(
                        "[parse] 复用已有产物 {}（同 PDF/tier/model，跳过 MinerU）",
                        hit["doc_id"].as_str().unwrap_or("")
                    ));
                    mineru_done = true;
                }
            }
        }
        let popo_done = mineru_done && dir.path("popo_result.json").is_file();
        if mineru_done {
            set_progress(
                "fetch_artifact",
                "已存在解析产物 ⇒ 跳过 MinerU（要重解析请在提交时勾选重新解析）",
                6,
                3,
                "running",
                None,
            );
        }
        if popo_done {
            set_progress(
                "poll_popo",
                "已存在 Popo 结果树 ⇒ 跳过提交与等待",
                6,
                5,
                "running",
                None,
            );
        }

        let mineru = MinerUClient::new(
            &settings.mineru_base,
            settings.mineru_api_key.clone(),
            settings.timeout_secs,
        );
        let popo = PopoClient::new(&settings.popo_base, settings.timeout_secs);
        let deadline = Instant::now() + Duration::from_secs(settings.timeout_secs);

        // ---- ① submit_mineru（attach 优先，失败即重投）----
        let mut job_state: Option<JobState> = None;
        let mineru_job_id = if mineru_done {
            String::new()
        } else {
            set_progress(
                "submit_mineru",
                "提交 MinerU 解析任务",
                6,
                0,
                "running",
                None,
            );
            let attach = if force {
                None
            } else {
                let conn = db.lock();
                job_field(&conn, job_id, "mineru_job_id")
            };
            let mut id = String::new();
            if let Some(a) = attach {
                match mineru.job(&a) {
                    Ok(st) if mineru_is_completed(&st) => {
                        job_state = Some(st);
                        id = a;
                    }
                    Ok(st) if mineru_is_terminal(&st) => blog::log(&format!(
                        "[parse] attach MinerU job {a} 终态={} ⇒ 重投",
                        st.status
                    )),
                    Ok(_) => id = a, // 仍在跑 ⇒ 继续等同一个任务，不重复提交
                    Err(e) => blog::log(&format!(
                        "[parse] attach MinerU job {a} 失败 ⇒ 重投：{}",
                        e.label()
                    )),
                }
            }
            if id.is_empty() {
                let st = mineru
                    .submit_local(
                        pdf,
                        &settings.tier,
                        &settings.ocr_mode,
                        &settings.output_formats,
                    )
                    .map_err(err_of)?;
                if mineru_is_completed(&st) {
                    job_state = Some(st.clone());
                }
                id = st.job_id;
            }
            remember_task_ids(db, job_id, Some(&id), None);
            id
        };

        // ---- ② poll_mineru ----
        let final_job: Option<JobState> = if mineru_done {
            None
        } else if let Some(st) = job_state {
            Some(st)
        } else {
            set_progress(
                "poll_mineru",
                "等待 MinerU 解析（退避轮询）",
                6,
                1,
                "running",
                None,
            );
            match mineru.wait_terminal(
                &mineru_job_id,
                settings.poll_interval_ms,
                deadline,
                &is_cancelled,
            ) {
                Ok(st) => Some(st),
                Err(e) if e.is_cancelled() => {
                    // MinerU 有 cancel 端点 ⇒ 真取消
                    let _ = mineru.cancel(&mineru_job_id);
                    return Err("cancelled".into());
                }
                Err(e) => return Err(err_of(e)),
            }
        };

        // ---- ③ fetch_artifact ----
        if !mineru_done {
            let st = final_job.as_ref().ok_or("MinerU 任务无结果")?;
            if st.status != "completed" {
                let why: Vec<String> = st.files.iter().filter_map(|f| f.error.clone()).collect();
                return Err(format!(
                    "MinerU 解析未完成（status={}）{}",
                    st.status,
                    if why.is_empty() {
                        String::new()
                    } else {
                        format!("：{}", why.join("；"))
                    }
                ));
            }
            set_progress(
                "fetch_artifact",
                "取回并落盘解析产物",
                6,
                2,
                "running",
                None,
            );
            let mut got: Vec<String> = Vec::new();
            for f in &st.files {
                for o in &f.outputs {
                    let name = match o.format.as_str() {
                        "middle_json" => "middle_json.json",
                        "markdown" => "markdown.md",
                        // P0 只落这两项；zip/layout_* 的消费在 P1（images 走 zip）
                        other => {
                            blog::log(&format!("[parse] 跳过暂未消费的产物格式 {other}"));
                            continue;
                        }
                    };
                    mineru
                        .download(&o.file_id, &dir.path(name), o.bytes)
                        .map_err(err_of)?;
                    got.push(o.format.clone());
                }
            }
            for need in ["middle_json", "markdown"] {
                if !got.iter().any(|g| g == need) {
                    return Err(format!(
                        "MinerU 未返回 {need} 产物（output_files 缺项或为 null）：已取回 {got:?}"
                    ));
                }
            }
            let first = st.files.first();
            dir.write_json(
                "mineru_job.json",
                &json!({
                    "job_id": st.job_id,
                    "status": st.status,
                    "tier": st.tier,
                    "page_range": first.and_then(|f| f.page_range.clone()),
                    "parse": first.and_then(|f| f.parse.clone()),
                    "outputs": st.files.iter().flat_map(|f| f.outputs.iter()).map(|o| json!({
                        "format": o.format, "file_id": o.file_id, "bytes": o.bytes
                    })).collect::<Vec<_>>(),
                    "mineru_base": settings.mineru_base,
                    "ocr_mode": settings.ocr_mode,
                    "requested_formats": settings.output_formats,
                    "endpoint_class": crate::net_class::classify(&settings.mineru_base),
                }),
            )
            .map_err(err_of)?;
        }

        // ---- 产物哈希（去重复用键 + 复现归因留证）----
        let sha = dir.stable_sha256().map_err(err_of)?;
        let meta = dir
            .read_json("mineru_job.json")
            .unwrap_or_else(|| json!({}));
        let parse_meta = meta.get("parse").cloned().unwrap_or_else(|| json!({}));
        let eff_tier = {
            let t = final_job
                .as_ref()
                .map(|s| s.tier.clone())
                .or_else(|| {
                    meta.get("tier")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string())
                })
                .unwrap_or_default();
            if t.is_empty() {
                if settings.tier.is_empty() {
                    "auto".to_string()
                } else {
                    settings.tier.clone()
                }
            } else {
                t
            }
        };
        let endpoint_class = if settings.is_local_endpoint() {
            "local"
        } else {
            "remote"
        };
        let mut row = ArtifactRow {
            doc_id: doc_id.clone(),
            pdf_path: source_path.clone(),
            pdf_sha256: pdf_sha.clone(),
            artifact_dir: dir.dir.to_string_lossy().to_string(),
            sha256: sha.clone(),
            mineru_base: settings.mineru_base.clone(),
            mineru_job_id: meta
                .get("job_id")
                .and_then(|x| x.as_str())
                .unwrap_or(&mineru_job_id)
                .to_string(),
            mineru_version: parse_meta
                .get("parser_version")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            mineru_tier: eff_tier.clone(),
            mineru_parse_mode: settings.ocr_mode.clone(),
            mineru_model: parse_meta
                .get("model_used")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            mineru_duration_ms: parse_meta
                .get("duration_ms")
                .and_then(|x| x.as_i64())
                .unwrap_or(0),
            endpoint_class: endpoint_class.to_string(),
            meta: json!({
                "page_range": meta.get("page_range"),
                "requested_formats": meta.get("requested_formats"),
                "artifact_sha_files": artifacts::STABLE_ARTIFACTS,
            }),
            ..Default::default()
        };
        {
            let conn = db.lock();
            parse_artifacts::upsert(&conn, &row).map_err(|e| format!("产物落库失败: {e}"))?;
        }

        // ---- ④⑤ Popo 提交 / 等待（attach 优先；无 cancel 端点）----
        let cached_result = if popo_done {
            dir.read_json("popo_result.json")
        } else {
            None
        };
        let result = match cached_result {
            Some(r) => r,
            None => {
                set_progress("submit_popo", "提交 Popo 结构化任务", 6, 3, "running", None);
                let work = dir.prepare_popo_work().map_err(err_of)?;
                let attach = if force {
                    None
                } else {
                    let conn = db.lock();
                    job_field(&conn, job_id, "popo_task_id")
                };
                let mut task_id = String::new();
                if let Some(a) = attach {
                    match popo.status(&a) {
                        Ok(st) if st.status == "completed" => task_id = a,
                        Ok(st) if st.status == "failed" => {
                            blog::log(&format!("[parse] attach Popo task {a} 已失败 ⇒ 重投"))
                        }
                        Ok(_) => task_id = a, // pending/processing ⇒ 继续等，不重复提交
                        Err(e) => blog::log(&format!(
                            "[parse] attach Popo task {a} 失败 ⇒ 重投：{}",
                            e.label()
                        )),
                    }
                }
                if task_id.is_empty() {
                    // 显式传 doc_id：Popo 不传时用文件夹名推导，我们传同名保证两边一致
                    task_id = popo
                        .submit_folder(&work, &settings.popo_model, Some(&doc_id), "json")
                        .map_err(err_of)?;
                }
                remember_task_ids(db, job_id, None, Some(&task_id));
                dir.write_json(
                    "popo_task.json",
                    &json!({
                        "task_id": task_id,
                        "model": settings.popo_model,
                        "work_dir": work.to_string_lossy(),
                        "popo_base": settings.popo_base,
                        "endpoint_class": crate::net_class::classify(&settings.popo_base),
                    }),
                )
                .map_err(err_of)?;

                set_progress(
                    "poll_popo",
                    "等待 Popo 结构化任务（退避轮询）",
                    6,
                    4,
                    "running",
                    None,
                );
                match popo.wait_terminal(
                    &task_id,
                    settings.poll_interval_ms,
                    deadline,
                    &is_cancelled,
                ) {
                    Ok(st) if st.status == "failed" => {
                        return Err(format!(
                            "Popo 任务失败: {}",
                            st.error.unwrap_or_else(|| "服务端未给错误信息".into())
                        ))
                    }
                    Ok(_) => {}
                    Err(e) if e.is_cancelled() => {
                        // **Popo 没有 cancel 端点**：只能停止等待 ⇒ 如实记孤儿任务，不谎称已取消
                        let _ = dir.write_json(
                            "popo_task.json",
                            &json!({
                                "task_id": task_id,
                                "orphaned_task": true,
                                "note": "已停止等待；Popo 无取消端点，服务端任务仍在跑",
                            }),
                        );
                        blog::log(&format!(
                            "[parse] Popo 任务 {task_id} 停止等待（服务端孤儿任务）"
                        ));
                        return Err("cancelled".into());
                    }
                    Err(e) => return Err(err_of(e)),
                }

                // ⑥ adapt：P0 只取回结果树 + 统计留证（字段级适配是 WP-C）
                set_progress("adapt", "取回结果树并统计", 6, 5, "running", None);
                let r = popo.result(&task_id).map_err(err_of)?;
                dir.write_json("popo_result.json", &r).map_err(err_of)?;
                r
            }
        };

        // ---- 统计落库（去重复用键 + 复现归因留证）----
        let stats = artifacts::tree_stats(&result);
        let popo_task = dir.read_json("popo_task.json").unwrap_or_else(|| json!({}));
        row.popo_base = settings.popo_base.clone();
        row.popo_task_id = popo_task
            .get("task_id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        row.popo_model = settings.popo_model.clone();
        row.tree_path = dir.path("popo_result.json").to_string_lossy().to_string();
        row.page_count = stats
            .get("page_count")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        row.node_count = stats
            .get("node_count")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        row.grid_count = stats
            .get("grid_count")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        row.location_count = stats
            .get("location_count")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        row.meta = json!({
            "page_range": meta.get("page_range"),
            "requested_formats": meta.get("requested_formats"),
            "artifact_sha_files": artifacts::STABLE_ARTIFACTS,
            "node_types": stats.get("node_types"),
            "toc_entry_count": stats.get("toc_entry_count"),
            "block_id_count": stats.get("block_id_count"),
        });
        // 同一内容已以别的 doc_id 存过 ⇒ 如实提示（不改数据，只让重复导入可见）
        {
            let conn = db.lock();
            if let Ok(Some(dup)) =
                parse_artifacts::find_reusable(&conn, &sha, &eff_tier, &settings.popo_model)
            {
                if dup["doc_id"]
                    .as_str()
                    .map(|s| s != doc_id.as_str())
                    .unwrap_or(false)
                {
                    blog::log(&format!(
                        "[parse] 产物内容重复：{} 与已有 {} 同 sha256/tier/model",
                        doc_id,
                        dup["doc_id"].as_str().unwrap_or("")
                    ));
                }
            }
        }
        {
            let conn = db.lock();
            parse_artifacts::upsert(&conn, &row).map_err(|e| format!("产物落库失败: {e}"))?;
        }

        let summary = json!({
            "doc_id": doc_id,
            "artifact_dir": dir.dir.to_string_lossy(),
            "sha256": sha,
            "mineru_job_id": row.mineru_job_id,
            "mineru_version": row.mineru_version,
            "mineru_tier": row.mineru_tier,
            "mineru_parse_mode": row.mineru_parse_mode,
            "mineru_model": row.mineru_model,
            "popo_task_id": row.popo_task_id,
            "popo_model": row.popo_model,
            "stats": stats,
            "endpoint_class": endpoint_class,
            "reused_artifacts": mineru_done,
        });
        // 成果挂在 done 阶段键下：前端阶段可视化按 stage 键展开成果（PARSE_STAGES 末位是 done）
        set_artifact(db, job_id, "done", &summary);
        // 留证惯例（同 full_run_determinism）：版本 / tier / parse_mode / sha 必须可见
        blog::log(&format!(
            "[parse] 完成 doc_id={doc_id} sha256={}… tier={} parse_mode={} nodes={} grids={}",
            &sha[..12.min(sha.len())],
            row.mineru_tier,
            row.mineru_parse_mode,
            row.node_count,
            row.grid_count
        ));
        let detail = format!(
            "解析完成：{} 节点 / {} 表格 / {} 定位（产物 {doc_id}）",
            row.node_count, row.grid_count, row.location_count
        );
        set_progress("done", &detail, 6, 6, "completed", None);
        Ok(())
    })();

    if let Err(e) = result {
        if e != "cancelled" {
            let job = {
                let conn = db.lock();
                conn.execute(
                    "UPDATE import_jobs SET status='failed', error=?1, updated_at=datetime('now')
                     WHERE job_id=?2 AND status NOT IN ('cancelled','completed')",
                    rusqlite::params![e, job_id],
                )
                .ok();
                job_row(&conn, job_id)
            };
            if let Some(ref job) = job {
                on_progress(job);
            }
        }
    }
}

// ============================================================================
// Tauri 命令
// ============================================================================

// ============================================================================
// 流水线级冒烟（默认 ignore）：真 MinerU + Popo + 真迁移库
// ----------------------------------------------------------------------------
// 与 tests/parse_smoke.rs 的分工：那边只碰公开客户端（契约有没有变），这里跑
// `run_parse_job_core` 本身 —— 状态机、列名、复用判定、溯源落库。客户端全绿而
// 流水线接错（比如 import_jobs 列名拼错、复用判定不生效）在这一层才会红。
// 跑法：
//   TRACELINK_MINERU_URL=http://127.0.0.1:8401 TRACELINK_POPO_URL=http://127.0.0.1:8412 \
//   TRACELINK_SMOKE_PDF=/path/to/one-page.pdf \
//   cargo test parse_pipeline_core_smoke -- --ignored --nocapture
// 前置条件不成立（缺 env / 服务不可达 / 未开 local source）⇒ 打印 SKIP 并 pass，
// 与 tests/helpers/real-data.mjs 同一语义。
// ============================================================================

/// 提交解析任务（`kind='parse'` 走 import_jobs 队列 ⇒ 进度/取消/续跑沿用既有机制，
/// 前端 JobCard 不用新写一套）。`force=true` 忽略已落盘产物重新解析。
pub fn start_parse_job_impl(
    db: &crate::db::DbState,
    worker: std::sync::Arc<crate::import::worker::WorkerContext>,
    pdf_path: String,
    doc_name: Option<String>,
    force: Option<bool>,
) -> Result<Value, String> {
    let path = pdf_path.trim();
    if path.is_empty() {
        return Err("未选择文件".into());
    }
    let p = std::path::Path::new(path);
    if !p.is_file() {
        return Err(format!("文件不存在: {path}"));
    }
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !matches!(ext.as_str(), "pdf" | "png" | "jpg" | "jpeg") {
        return Err(format!(
            "暂不支持的文件类型 .{ext}（解析链路 P0 支持 pdf/png/jpg）"
        ));
    }
    let name = doc_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "document".into())
        });
    let job_id = crate::import::jobs::gen_job_id();
    {
        let conn = db.lock();
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
             VALUES (?1, 'parse', ?2, ?3, 'queued', ?4)",
            rusqlite::params![
                job_id,
                path,
                name,
                if force.unwrap_or(false) {
                    "force"
                } else {
                    "overwrite"
                }
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    crate::import::jobs::enqueue(worker.clone(), &job_id);
    let job = {
        let conn = db.lock();
        job_row(&conn, &job_id)
    };
    if let Some(ref job) = job {
        let _ = job; // 进度事件由宿主回调
    }
    Ok(json!({ "job_id": job_id, "doc_name": name }))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/parse/pipeline.rs → impl）----
/// 列出已自持的解析产物（含 sha / 版本 / 统计，供「复用已有产物」与溯源展示）
pub fn list_parse_artifacts_impl(
    db: &crate::db::DbState,
    limit: Option<i64>,
) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    let mut rows = parse_artifacts::list(&conn, limit.unwrap_or(50).clamp(1, 500))
        .map_err(|e| e.to_string())?;
    for r in rows.iter_mut() {
        let present = r
            .get("doc_id")
            .and_then(|d| d.as_str())
            .map(|d| parse_artifacts::artifacts_present(&conn, d))
            .unwrap_or(false);
        r["artifacts_present"] = json!(present);
    }
    Ok(rows)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/parse/pipeline.rs → impl）----
/// 单个产物详情（`artifacts_present=false` ⇒ 如实说明「产物已清理，无法复现解析」）
pub fn get_parse_artifact_impl(db: &crate::db::DbState, doc_id: String) -> Result<Value, String> {
    let conn = db.lock();
    let mut row = parse_artifacts::get(&conn, &doc_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("未找到解析产物: {doc_id}"))?;
    let present = parse_artifacts::artifacts_present(&conn, &doc_id);
    row["artifacts_present"] = json!(present);
    if !present {
        row["cleanup_note"] = json!("产物文件已清理或丢失：无法复现该次解析（对齐侧溯源会断）");
    }
    Ok(row)
}

#[cfg(test)]
mod smoke_tests {
    use super::*;
    use crate::db::{schema, DbState};

    fn env(name: &str) -> Option<String> {
        std::env::var(name)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    #[test]
    #[ignore]
    fn parse_pipeline_core_smoke() {
        let mineru_url = match env("TRACELINK_MINERU_URL") {
            Some(v) => v,
            None => return println!("SKIP: 未设置 TRACELINK_MINERU_URL"),
        };
        let popo_url = match env("TRACELINK_POPO_URL") {
            Some(v) => v,
            None => return println!("SKIP: 未设置 TRACELINK_POPO_URL"),
        };
        let pdf = match env("TRACELINK_SMOKE_PDF") {
            Some(v) => v,
            None => return println!("SKIP: 未设置 TRACELINK_SMOKE_PDF"),
        };
        if !std::path::Path::new(&pdf).is_file() {
            return println!("SKIP: TRACELINK_SMOKE_PDF 不存在: {pdf}");
        }
        let probe = MinerUClient::new(&mineru_url, env("TRACELINK_MINERU_API_KEY"), 30);
        let h = match probe.health() {
            Ok(h) => h,
            Err(e) => return println!("SKIP: MinerU 不可达（{mineru_url}）: {}", e.message),
        };
        if !h.supports_local_source() {
            return println!(
                "SKIP: MinerU 未开启 local source（sources={:?}）",
                h.sources
            );
        }
        let popo_probe = PopoClient::new(&popo_url, 30);
        if let Err(e) = popo_probe.health() {
            return println!("SKIP: Popo 不可达（{popo_url}）: {}", e.message);
        }

        // 真迁移库（与 app 启动同一代码路径），不是手搓表
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        schema::migrate(&conn).expect("schema 迁移失败");
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
            rusqlite::params![
                crate::import::parse::settings::SETTINGS_KEY,
                json!({"mineru_base": mineru_url, "popo_base": popo_url, "tier": "standard", "poll_interval_ms": 500}).to_string()
            ],
        )
        .unwrap();
        let db = DbState {
            conn: std::sync::Arc::new(std::sync::Mutex::new(conn)),
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("tl-parse-core-{stamp}"));

        // ---- 第一跑：完整链路 ⇒ 任务 completed + 产物落盘 + 溯源落库 ----
        {
            let conn = db.lock();
            conn.execute(
                "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
                 VALUES ('smoke-1', 'parse', ?1, '冒烟 标准.pdf', 'queued', 'force')",
                [&pdf],
            )
            .unwrap();
        }
        let mut stages: Vec<String> = Vec::new();
        run_parse_job_core(&db, &root, "smoke-1", |job| {
            stages.push(job["stage"].as_str().unwrap_or("").to_string());
        });
        let (status, err, adir) = {
            let conn = db.lock();
            conn.query_row(
                "SELECT status, COALESCE(error,''), COALESCE(artifact_dir,'') FROM import_jobs WHERE job_id='smoke-1'",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            )
            .unwrap()
        };
        assert_eq!(status, "completed", "解析任务未 completed: {err}");
        assert!(
            !adir.is_empty(),
            "artifact_dir 未落库（前端找不到产物目录）"
        );
        let dir = std::path::PathBuf::from(&adir);
        for f in [
            "middle_json.json",
            "markdown.md",
            "popo_result.json",
            "mineru_job.json",
            "popo_task.json",
        ] {
            assert!(dir.join(f).is_file(), "产物目录缺 {f}");
        }
        assert!(
            stages.iter().any(|s| s == "submit_mineru") && stages.iter().any(|s| s == "adapt"),
            "阶段序列缺首尾: {stages:?}"
        );

        let rows = {
            let conn = db.lock();
            parse_artifacts::list(&conn, 20).unwrap()
        };
        assert_eq!(rows.len(), 1, "溯源行应为 1，实际 {}", rows.len());
        let r0 = &rows[0];
        assert_eq!(
            r0["sha256"].as_str().unwrap_or("").len(),
            64,
            "产物哈希不是 sha256 hex"
        );
        assert_eq!(
            r0["pdf_sha256"].as_str().unwrap_or("").len(),
            64,
            "PDF 哈希缺失 ⇒ 复用键失效"
        );
        assert!(
            r0["node_count"].as_i64().unwrap_or(0) > 0,
            "树节点数未落库 ⇒ 结果规模归因丢失"
        );
        assert_eq!(
            r0["endpoint_class"].as_str(),
            Some("local"),
            "出境归因必须落库（local）"
        );
        {
            let conn = db.lock();
            assert!(
                parse_artifacts::artifacts_present(&conn, r0["doc_id"].as_str().unwrap()),
                "artifacts_present 应为 true"
            );
        }

        // ---- 第二跑：同一 PDF 改名 ⇒ 必须复用已有产物（不重复消耗服务端配额）----
        {
            let conn = db.lock();
            conn.execute(
                "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
                 VALUES ('smoke-2', 'parse', ?1, '改名后的 标准.pdf', 'queued', 'reuse')",
                [&pdf],
            )
            .unwrap();
        }
        run_parse_job_core(&db, &root, "smoke-2", |_| {});
        let (status2, adir2) = {
            let conn = db.lock();
            conn.query_row(
                "SELECT status, COALESCE(artifact_dir,'') FROM import_jobs WHERE job_id='smoke-2'",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .unwrap()
        };
        assert_eq!(status2, "completed", "复用跑未 completed");
        let dir2 = std::path::PathBuf::from(&adir2);
        assert_ne!(dir2, dir, "改名应得到不同 doc_id 目录");
        assert!(
            dir2.join("middle_json.json").is_file(),
            "复用跑没拿到 middle_json"
        );
        let sidecar: Value = std::fs::read_to_string(dir2.join("mineru_job.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .expect("复用跑缺 mineru_job.json sidecar");
        assert!(
            sidecar
                .get("reused_from")
                .and_then(|x| x.as_str())
                .is_some(),
            "复用跑未记录 reused_from ⇒ 说不清这批产物来自哪次解析: {sidecar}"
        );
        let rows2 = {
            let conn = db.lock();
            parse_artifacts::list(&conn, 20).unwrap()
        };
        assert_eq!(rows2.len(), 2, "两次跑应各有一行溯源，实际 {}", rows2.len());
        assert_eq!(
            rows2[0]["sha256"], rows2[1]["sha256"],
            "同一 PDF 复用 ⇒ 产物哈希必须一致"
        );
        println!("OK: 流水线冒烟通过 stages={stages:?} dirs={adir} / {adir2}");
    }
}
