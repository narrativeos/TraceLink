// ============================================================================
// 标准侧导入流水线（从 jobs.rs 拆出，M1 结构重组）
// ============================================================================
use crate::db::DbState;
use crate::import::jobs::{append_stage_log, job_row, set_artifact};
use crate::import::report_pipeline::{classify_domain, embed_clauses};
use crate::import::{
    annotate, blog, chapter_onto, clause_onto, clause_refs, llm, maintenance, meta, scope, toc,
    traceview,
};
use serde_json::{json, Value};
use std::path::Path;

/// 把 LLM 提取的标准元数据应用到解析结果
/// - 编号变化时按新编号重算 standard_id（与 JSON 导入路径的派生规则一致）
/// - 同步 raw 备份（traceview_source.json）
pub fn apply_meta(parsed: &mut traceview::ParsedStandard, meta: &Value) {
    if let Some(no) = meta
        .get("standard_no")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        if no != parsed.standard_no {
            parsed.standard_no = no.clone();
            parsed.standard_id = format!(
                "STD-{}",
                no.replace(|c: char| !c.is_ascii_alphanumeric(), "")
            );
        }
    }
    if let Some(name) = meta
        .get("standard_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        parsed.standard_name = name;
    }
    for (key, slot) in [
        ("nature", &mut parsed.nature),
        ("version_status", &mut parsed.version_status),
        ("supersedes", &mut parsed.supersedes),
        ("scope_note", &mut parsed.scope_note),
    ] {
        if let Some(v) = meta
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            *slot = Some(v);
        }
    }
    // 同步 raw 备份
    parsed.raw["standard_id"] = json!(parsed.standard_id);
    parsed.raw["standard_no"] = json!(parsed.standard_no);
    parsed.raw["standard_name"] = json!(parsed.standard_name);
    parsed.raw["nature"] = json!(parsed.nature);
    parsed.raw["version_status"] = json!(parsed.version_status);
    parsed.raw["supersedes"] = json!(parsed.supersedes);
    parsed.raw["scope_note"] = json!(parsed.scope_note);
}

/// 任务核心逻辑（与 AppHandle 解耦，便于端到端测试）
pub fn run_standard_job_core(
    db: &DbState,
    job_id: &str,
    data_dir: Option<&Path>,
    on_progress: impl Fn(&Value),
    on_ontology_change: impl Fn(&str, Vec<String>, usize, &str),
) {
    // 进度更新 + 事件推送（关键：不在持锁期间调用 on_progress，避免与主线程 Tauri invoke 死锁）
    let set_progress = |stage: &str,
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
        // 锁已释放，安全发射事件
        if let Some(ref job) = job {
            on_progress(job);
        }
    };

    let result: Result<(), String> = (|| {
        // ---- 读取任务 ----
        let source_path = {
            let conn = db.lock();
            let job = job_row(&conn, job_id).ok_or("任务不存在")?;
            job["source_path"].as_str().unwrap_or("").to_string()
        };

        // ---- ① 解析 TraceView 产物 ----
        set_progress("parse", "解析 TraceView 产物", 0, 0, "running", None);
        let mut parsed = traceview::parse_standard(Path::new(&source_path))
            .map_err(|e| format!("解析失败: {}", e))?;
        if parsed.clauses.is_empty() {
            return Err("未解析出任何条款".into());
        }

        let s = llm::load_settings(&db.lock()).map_err(|e| e.to_string())?;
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

        // ---- ①.5 结构标准化：目录 LLM 标准化 + 条款重构 + TOC 校验（checkpoint: import_jobs.toc_result）----
        if !parsed.toc.is_empty() {
            set_progress(
                "toc",
                "标准化目录（LLM，耗时视模型速度而定）",
                1,
                0,
                "running",
                None,
            );
            let std_toc: Vec<Value> = {
                let conn = db.lock();
                conn.query_row(
                    "SELECT toc_result FROM import_jobs WHERE job_id=?1",
                    [job_id],
                    |r| r.get::<_, Option<String>>(0),
                )
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_array().cloned())
                .filter(|a| !a.is_empty())
                .unwrap_or_default()
            };
            let std_toc = if std_toc.is_empty() {
                if is_cancelled() {
                    return Err("cancelled".into());
                }
                match toc::standardize_toc(&s, &parsed.standard_no, &parsed.toc) {
                    Ok(v) => {
                        let conn = db.lock();
                        conn.execute(
                            "UPDATE import_jobs SET toc_result=?1, updated_at=datetime('now') WHERE job_id=?2",
                            rusqlite::params![serde_json::to_string(&v).unwrap_or_default(), job_id],
                        )
                        .ok();
                        v
                    }
                    Err(e) => {
                        blog::log(&format!(
                            "[import] 目录 LLM 标准化失败（回退规则式标准化）: {}",
                            e
                        ));
                        toc::rule_standardize(&parsed.toc)
                    }
                }
            } else {
                std_toc // 断点续跑：复用已标准化结果
            };
            let before = parsed.clauses.len();
            toc::restructure(&mut parsed, &std_toc);
            set_progress(
                "toc",
                &format!(
                    "目录标准化完成（{} → {} 条款）",
                    before,
                    parsed.clauses.len()
                ),
                1,
                1,
                "running",
                None,
            );
        }
        // TOC 成果：章节列表（level-1 条款 + 各章条款数）
        let chapters_of = |clauses: &[Value]| -> Value {
            let mut chapters = Vec::new();
            for (i, c) in clauses.iter().enumerate() {
                if c.get("level").and_then(|v| v.as_i64()) != Some(1) {
                    continue;
                }
                let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
                let count = clauses
                    .iter()
                    .filter(|o| o.get("chapter_id").and_then(|v| v.as_str()) == Some(cid))
                    .count()
                    .max(1);
                chapters.push(json!({
                    "index": i + 1,
                    "title": format!("{} {}", cid, c.get("title").and_then(|v| v.as_str()).unwrap_or("")).trim(),
                    "page": c.get("source_page").and_then(|v| v.as_i64()),
                    "clauses": count,
                }));
            }
            json!(chapters)
        };
        set_artifact(
            db,
            job_id,
            "toc",
            &json!({ "total": parsed.clauses.len(), "chapters": chapters_of(&parsed.clauses) }),
        );

        // ---- ①.6 TOC 校验 + 自动调整（规则式、确定性；标题/页码补齐，章号/层级/stub 告警）----
        set_progress("toc_check", "校验并调整目录", 1, 1, "running", None);
        let toc_checks = toc::check_toc_clauses(&mut parsed.clauses);
        set_artifact(
            db,
            job_id,
            "toc_check",
            &json!({ "checks": toc_checks, "chapters": chapters_of(&parsed.clauses) }),
        );

        // ---- ①.6 标准编号/名称 LLM 提取（结构稳定后校正元数据；checkpoint: import_jobs.meta_result）----
        //      checkpoint: import_jobs.meta_result，失败回退规则式值）----
        set_progress(
            "meta",
            "提取标准编号/名称（LLM，耗时视模型速度而定）",
            1,
            0,
            "running",
            None,
        );
        let meta: Value = {
            let conn = db.lock();
            conn.query_row(
                "SELECT meta_result FROM import_jobs WHERE job_id=?1",
                [job_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(|v| v.is_object())
            .unwrap_or(Value::Null)
        };
        let meta = if meta.is_null() {
            if is_cancelled() {
                return Err("cancelled".into());
            }
            match meta::extract_meta(&s, &parsed) {
                Ok(v) => {
                    let conn = db.lock();
                    conn.execute(
                        "UPDATE import_jobs SET meta_result=?1, updated_at=datetime('now') WHERE job_id=?2",
                        rusqlite::params![v.to_string(), job_id],
                    )
                    .ok();
                    v
                }
                Err(e) => {
                    blog::log(&format!(
                        "[import] 标准编号/名称 LLM 提取失败（回退规则式值）: {}",
                        e
                    ));
                    Value::Null
                }
            }
        } else {
            meta // 断点续跑：复用已提取结果
        };
        if !meta.is_null() {
            apply_meta(&mut parsed, &meta);
            set_progress(
                "meta",
                &format!(
                    "标准编号/名称：{}《{}》",
                    parsed.standard_no, parsed.standard_name
                ),
                1,
                1,
                "running",
                None,
            );
        } else {
            set_progress(
                "meta",
                "LLM 提取失败，使用规则式编号/名称",
                1,
                1,
                "running",
                None,
            );
        }
        set_artifact(
            db,
            job_id,
            "meta",
            &json!({
                "standard_no": parsed.standard_no,
                "standard_name": parsed.standard_name,
                "nature": parsed.nature,
                "version_status": parsed.version_status,
                "supersedes": parsed.supersedes,
            }),
        );

        let total_batches = parsed.clauses.len().div_ceil(annotate::BATCH_SIZE);
        // 进度 total 包含标引 + scope + embed + finalize 四步，避免标引完成后进度条提前到 100%
        let job_total = total_batches + 3;
        // ---- ② 本体提取：scope + chapter_onto + clause_onto（LLM；对全部条款）----
        set_progress(
            "scope",
            "范围抽取 + 本体标引（LLM，耗时视模型速度而定）",
            job_total as i32,
            total_batches as i32,
            "running",
            None,
        );
        let mut scope_metadata: Option<Value> = None;
        let checkpoint_scope: Value = {
            let conn = db.lock();
            conn.query_row(
                "SELECT scope_result FROM import_jobs WHERE job_id=?1",
                [job_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(|v| v.is_object())
            .unwrap_or(Value::Null)
        };
        let scope_artifact = |sm: &Value| -> Value {
            let names = |key: &str| -> Vec<String> {
                sm.get(key)
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|c| {
                                c.get("name").and_then(|v| v.as_str()).map(String::from)
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };
            json!({
                "scope_text": sm.get("scope_text").and_then(|v| v.as_str()).unwrap_or(""),
                "concepts": names("concepts"),
                "properties": names("properties"),
            })
        };
        if !checkpoint_scope.is_null() {
            scope_metadata = Some(checkpoint_scope.clone()); // 断点续跑：复用已抽取结果
            set_progress(
                "scope",
                "范围/本体标引（已恢复）",
                job_total as i32,
                (total_batches + 1) as i32,
                "running",
                None,
            );
            set_artifact(db, job_id, "scope", &scope_artifact(&checkpoint_scope));
        } else {
            let scope_text = scope::extract_scope_text(&parsed.clauses);
            if scope_text.trim().is_empty() {
                set_progress(
                    "scope",
                    "未找到范围/总则章节，跳过",
                    job_total as i32,
                    (total_batches + 1) as i32,
                    "running",
                    None,
                );
                set_artifact(
                    db,
                    job_id,
                    "scope",
                    &json!({ "skipped": "未找到范围/总则章节" }),
                );
            } else if is_cancelled() {
                return Err("cancelled".into());
            } else {
                let existing_concepts: Vec<Value> = {
                    let conn = db.lock();
                    let mut stmt = conn
                        .prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
                        .ok();
                    stmt.as_mut()
                        .and_then(|st| {
                            st.query_map([], |row| {
                                Ok(json!({
                                    "id": row.get::<_, String>(0)?,
                                    "name": row.get::<_, String>(1)?,
                                    "aliases": row.get::<_, Option<String>>(2)?,
                                    "parent_id": row.get::<_, Option<String>>(3)?,
                                }))
                            })
                            .ok()
                        })
                        .map(|rows| rows.filter_map(|r| r.ok()).collect())
                        .unwrap_or_default()
                };
                // 自生长 digest：小本体全量 / 大本体向量检索 top-k（失败降级全量，非致命）
                // 锁纪律：smart_digest_state 内部短锁 + embedding HTTP 锁外
                let query = format!("{} {}", parsed.standard_name, scope_text);
                let existing_digest = scope::smart_digest_state(&s, db, &existing_concepts, &query);
                let t0 = std::time::Instant::now();
                match scope::extract_standard_scope(
                    &s,
                    &parsed.standard_no,
                    &parsed.standard_name,
                    parsed.scope_note.as_deref(),
                    &parsed.clauses,
                    &existing_digest,
                ) {
                    Some(sm) => {
                        let elapsed = t0.elapsed().as_secs_f64();
                        {
                            let conn = db.lock();
                            conn.execute(
                                "UPDATE import_jobs SET scope_result=?1, updated_at=datetime('now') WHERE job_id=?2",
                                rusqlite::params![sm.to_string(), job_id],
                            )
                            .ok();
                        }
                        let n_concepts = sm
                            .get("concepts")
                            .and_then(|v| v.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                        let n_props = sm
                            .get("properties")
                            .and_then(|v| v.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                        scope_metadata = Some(sm.clone());
                        set_artifact(db, job_id, "scope", &scope_artifact(&sm));
                        blog::log(&format!(
                            "[import] 范围抽取完成，耗时 {:.1}s（{} 概念 / {} 属性）",
                            elapsed, n_concepts, n_props
                        ));
                        set_progress(
                            "scope",
                            &format!(
                                "范围抽取完成（{} 概念 / {} 属性，{:.0}s）",
                                n_concepts, n_props, elapsed
                            ),
                            job_total as i32,
                            (total_batches + 1) as i32,
                            "running",
                            None,
                        );
                    }
                    None => {
                        let elapsed = t0.elapsed().as_secs_f64();
                        blog::log(&format!(
                            "[import] 范围/本体抽取失败（{:.1}s），跳过（可续跑重试）",
                            elapsed
                        ));
                        set_progress(
                            "scope",
                            &format!("范围抽取失败（{:.0}s，可续跑重试）", elapsed),
                            job_total as i32,
                            (total_batches + 1) as i32,
                            "running",
                            None,
                        );
                        set_artifact(
                            db,
                            job_id,
                            "scope",
                            &json!({ "skipped": "LLM 抽取失败（可续跑重试）" }),
                        );
                    }
                }
            }
        }

        // ---- ④a 章节级本体标引（LLM 单次调用；失败不阻塞）----
        let mut chapter_result: Option<Value> = None;
        let chapter_list = chapter_onto::build_chapter_list(&parsed.clauses);
        if !chapter_list.is_empty() && !is_cancelled() {
            set_progress(
                "chapter_onto",
                &format!("章节级本体标引（{} 章）", chapter_list.len()),
                job_total as i32,
                (total_batches + 1) as i32,
                "running",
                None,
            );
            let doc_concepts: Vec<Value> = scope_metadata
                .as_ref()
                .and_then(|sm| sm.get("concepts").and_then(|v| v.as_array()))
                .cloned()
                .unwrap_or_default();
            match chapter_onto::extract_chapters(
                &s,
                &parsed.standard_no,
                &parsed.standard_name,
                &chapter_list,
                &doc_concepts,
            ) {
                Ok(mut r) => {
                    // 合并 chapter_list 的统计字段（level/seq/clause_count/testable_count）到 LLM 结果
                    if let Some(llm_chapters) = r.get_mut("chapters").and_then(|v| v.as_array_mut())
                    {
                        for lc in llm_chapters.iter_mut() {
                            let cid = lc.get("chapter_id").and_then(|v| v.as_str()).unwrap_or("");
                            if let Some(src) = chapter_list
                                .iter()
                                .find(|c| c.get("chapter_id").and_then(|v| v.as_str()) == Some(cid))
                            {
                                for key in ["level", "seq", "clause_count", "testable_count"] {
                                    if let Some(val) = src.get(key) {
                                        lc[key] = val.clone();
                                    }
                                }
                            }
                        }
                    }
                    chapter_result = Some(r);
                    blog::log(&format!(
                        "[import] 章节本体标引完成: {} 章",
                        chapter_list.len()
                    ));
                }
                Err(e) => {
                    // 兜底：LLM 彻底失败时用确定性章节结构（目录解析产物），
                    // 保证 standard_chapters 不缺失（scope/concepts 留空，章节级门控不启用）
                    blog::log(&format!(
                        "[import] 章节本体标引失败（{}），回退确定性章节结构",
                        e
                    ));
                    chapter_result = Some(chapter_onto::fallback_chapter_result(&chapter_list));
                }
            }
        }

        // ---- ④b 条款级本体标引（LLM；checkpoint: import_jobs.clause_onto_result；失败不阻塞）----
        let mut clause_links: Option<Value> = None;
        let checkpoint_onto: Value = {
            let conn = db.lock();
            conn.query_row(
                "SELECT clause_onto_result FROM import_jobs WHERE job_id=?1",
                [job_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(|v| v.is_object())
            .unwrap_or(Value::Null)
        };
        // P4b: 本体提取对全部条款执行（不再过滤 is_testable_item，因本阶段在 classify 之前）
        let testable: Vec<Value> = parsed.clauses.clone();
        if testable.is_empty() {
            set_progress(
                "clause_onto",
                "无条款，跳过",
                job_total as i32,
                (total_batches + 1) as i32,
                "running",
                None,
            );
        } else if is_cancelled() {
            return Err("cancelled".into());
        } else {
            // checkpoint 格式：{"0": [links...], "1": [...]}（按批索引，防 LLM 返回条数不齐错位）
            let n_batches = testable.len().div_ceil(clause_onto::BATCH_SIZE);
            let checkpoint_complete = (0..n_batches).all(|i| {
                checkpoint_onto
                    .get(i.to_string())
                    .and_then(|v| v.as_array())
                    .is_some()
            });
            if checkpoint_complete {
                let merged: Vec<Value> = (0..n_batches)
                    .flat_map(|i| {
                        checkpoint_onto
                            .get(i.to_string())
                            .and_then(|v| v.as_array())
                            .cloned()
                            .unwrap_or_default()
                    })
                    .collect();
                clause_links = Some(Value::Array(merged)); // 断点续跑：复用已抽取结果
                set_progress(
                    "clause_onto",
                    "条款本体标引（已恢复）",
                    job_total as i32,
                    n_batches as i32,
                    "running",
                    None,
                );
            } else {
                let existing_concepts: Vec<Value> = {
                    let conn = db.lock();
                    let mut stmt = conn
                        .prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
                        .ok();
                    stmt.as_mut()
                        .and_then(|st| {
                            st.query_map([], |row| {
                                Ok(json!({
                                    "id": row.get::<_, String>(0)?,
                                    "name": row.get::<_, String>(1)?,
                                    "aliases": row.get::<_, Option<String>>(2)?,
                                    "parent_id": row.get::<_, Option<String>>(3)?,
                                }))
                            })
                            .ok()
                        })
                        .map(|rows| rows.filter_map(|r| r.ok()).collect())
                        .unwrap_or_default()
                };
                let doc_concepts: Vec<Value> = scope_metadata
                    .as_ref()
                    .and_then(|sm| sm.get("concepts").and_then(|v| v.as_array()))
                    .cloned()
                    .unwrap_or_default();
                // 锁纪律：build_clause_digest_state 内部短锁 + embedding HTTP 锁外
                let query = format!(
                    "{} {}",
                    parsed.standard_name,
                    scope::extract_scope_text(&parsed.clauses)
                );
                let mut digest = clause_onto::build_clause_digest_state(
                    &s,
                    db,
                    &existing_concepts,
                    &doc_concepts,
                    &query,
                );
                set_progress(
                    "clause_onto",
                    "条款级本体标引（LLM）",
                    job_total as i32,
                    n_batches as i32,
                    "running",
                    None,
                );
                let get_batch = |idx: usize| -> Option<Vec<Value>> {
                    checkpoint_onto
                        .get(idx.to_string())
                        .and_then(|v| v.as_array())
                        .cloned()
                };
                let save_batch = |idx: usize, batch_links: &Value| {
                    // 从 DB 读当前累积状态（闭包捕获的 checkpoint_onto 是初始快照，不能用于累积）
                    let mut obj = {
                        let conn = db.lock();
                        conn.query_row(
                            "SELECT clause_onto_result FROM import_jobs WHERE job_id=?1",
                            [job_id],
                            |r| r.get::<_, Option<String>>(0),
                        )
                        .ok()
                        .flatten()
                        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                        .filter(|v| v.is_object())
                        .unwrap_or(json!({}))
                    };
                    obj[idx.to_string()] = batch_links.clone();
                    let conn = db.lock();
                    conn.execute(
                        "UPDATE import_jobs SET clause_onto_result=?1, updated_at=datetime('now') WHERE job_id=?2",
                        rusqlite::params![obj.to_string(), job_id],
                    )
                    .ok();
                };
                match clause_onto::run_clause_onto(
                    &s,
                    &parsed.standard_no,
                    &parsed.standard_name,
                    &mut digest,
                    &testable,
                    get_batch,
                    save_batch,
                    is_cancelled,
                    |done, total, elapsed| {
                        set_progress(
                            "clause_onto",
                            &format!("条款本体标引（批次 {}/{}，{:.0}s）", done, total, elapsed),
                            job_total as i32,
                            done as i32,
                            "running",
                            None,
                        );
                    },
                    |idx, batch_links| {
                        // 逐批实时生长：注册本批新概念 → 若概念数变化则重建 digest
                        let (new_count, changed_ids) = {
                            let mut conn = db.lock();
                            let concepts: Vec<Value> = {
                                let mut stmt = conn
                                    .prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
                                    .ok()?;
                                let rows = stmt
                                    .query_map([], |row| {
                                        Ok(json!({
                                            "id": row.get::<_, String>(0)?,
                                            "name": row.get::<_, String>(1)?,
                                            "aliases": row.get::<_, Option<String>>(2)?,
                                            "parent_id": row.get::<_, Option<String>>(3)?,
                                        }))
                                    })
                                    .ok()?;
                                Some(rows.filter_map(|r| r.ok()).collect())
                            }?;
                            clause_onto::register_batch_concepts(&mut conn, &concepts, batch_links)
                                .unwrap_or((0, Vec::new()))
                        };
                        // ★ 逐批 emit：通知前端图谱实时生长
                        if new_count > 0 {
                            let summary = format!(
                                "导入批次 {}/{}: 新增 {} 概念",
                                idx + 1,
                                n_batches,
                                new_count
                            );
                            on_ontology_change("import", changed_ids.clone(), 0, &summary);
                        }
                        if new_count > 0 {
                            let concepts: Vec<Value> = {
                                let conn = db.lock();
                                let mut stmt = conn
                                    .prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
                                    .ok()?;
                                let rows = stmt
                                    .query_map([], |row| {
                                        Ok(json!({
                                            "id": row.get::<_, String>(0)?,
                                            "name": row.get::<_, String>(1)?,
                                            "aliases": row.get::<_, Option<String>>(2)?,
                                            "parent_id": row.get::<_, Option<String>>(3)?,
                                        }))
                                    })
                                    .ok()?;
                                rows.filter_map(|r| r.ok()).collect()
                            };
                            if !concepts.is_empty() {
                                eprintln!("[import] 逐批生长: 批 {} 新增 {} 概念，刷新 digest（共 {} 概念）", idx + 1, new_count, concepts.len());
                                Some(clause_onto::build_clause_digest_state(
                                    &s,
                                    db,
                                    &concepts,
                                    &doc_concepts,
                                    &query,
                                ))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    },
                ) {
                    Ok(links) => {
                        clause_links = Some(Value::Array(links.clone()));
                        let conn = db.lock();
                        conn.execute(
                            "UPDATE import_jobs SET clause_onto_result=?1, updated_at=datetime('now') WHERE job_id=?2",
                            rusqlite::params![Value::Array(links).to_string(), job_id],
                        )
                        .ok();
                        blog::log("[import] 条款本体标引完成");
                    }
                    Err(e) => {
                        blog::log(&format!("[import] 条款本体标引失败（{}，可续跑重试）", e));
                        if e == "cancelled" {
                            return Err("cancelled".into());
                        }
                        // 失败可见性：stage_log 追加警告标记（前端任务详情显示黄色警告，
                        // 避免 LLM 失败被静默吞掉后 clause_ontology 悄悄为空）
                        {
                            let conn = db.lock();
                            append_stage_log(&conn, job_id, &format!("clause_onto:warn:{}", e));
                        }
                    }
                }
            }
        }

        // ---- ③ 条款标引（批级 checkpoint；分类 + 规则提取）----
        set_progress(
            "annotate",
            "开始条款标引",
            job_total as i32,
            0,
            "running",
            None,
        );
        {
            let conn = db.lock();
            for i in 0..total_batches {
                conn.execute(
                    "INSERT OR IGNORE INTO import_job_batches (job_id, batch_idx, status) VALUES (?1, ?2, 'pending')",
                    rusqlite::params![job_id, i],
                )
                .ok();
            }
        }

        let get_batch = |idx: usize| -> Option<Vec<Value>> {
            let conn = db.lock();
            conn.query_row(
                "SELECT result FROM import_job_batches WHERE job_id=?1 AND batch_idx=?2 AND status='done'",
                rusqlite::params![job_id, idx],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
        };
        let save_batch = |idx: usize, anns: &Value| {
            let conn = db.lock();
            conn.execute(
                "UPDATE import_job_batches SET status='done', result=?1, updated_at=datetime('now')
                 WHERE job_id=?2 AND batch_idx=?3",
                rusqlite::params![anns.to_string(), job_id, idx],
            )
            .ok();
        };
        // 按章标引进度（阶段成果：各章 done/clauses）
        let mut chapter_totals: Vec<(String, String, usize)> = Vec::new(); // (chapter_id, label, total)
        let chapter_of: Vec<String> = parsed
            .clauses
            .iter()
            .map(|c| {
                let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
                let ch_id = c
                    .get("chapter_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(cid);
                let label = if ch_id == cid {
                    format!(
                        "{} {}",
                        cid,
                        c.get("title").and_then(|v| v.as_str()).unwrap_or("")
                    )
                    .trim()
                    .to_string()
                } else {
                    c.get("chapter_title")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| ch_id.to_string())
                };
                match chapter_totals.iter_mut().find(|(k, _, _)| k == ch_id) {
                    Some(e) => {
                        e.2 += 1;
                    }
                    None => chapter_totals.push((ch_id.to_string(), label, 1)),
                }
                ch_id.to_string()
            })
            .collect();
        let mut chapter_done: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        let annotations = annotate::run_annotate(
            &s,
            &parsed.standard_no,
            &parsed.standard_name,
            parsed.scope_note.as_deref(),
            &parsed.clauses,
            get_batch,
            save_batch,
            is_cancelled,
            |done, total, elapsed| {
                // 本批覆盖的条款 → 按章累计（retry 阶段 done 可能超出原 total，截断保护）
                let lo = ((done - 1) * annotate::BATCH_SIZE).min(chapter_of.len());
                let hi = (lo + annotate::BATCH_SIZE).min(chapter_of.len());
                for k in &chapter_of[lo..hi] {
                    *chapter_done.entry(k.clone()).or_insert(0) += 1;
                }
                let cur = chapter_of
                    .get(lo)
                    .and_then(|k| chapter_totals.iter().find(|(tk, _, _)| tk == k))
                    .map(|(_, l, _)| l.clone())
                    .unwrap_or_default();
                let cache = elapsed < 1.0;
                let msg = if cache {
                    format!("标引（{} · 批次 {}/{}，缓存）", cur, done, total)
                } else {
                    format!("标引（{} · 批次 {}/{}，{:.0}s）", cur, done, total, elapsed)
                };
                set_progress("annotate", &msg, job_total as i32, done as i32, "running", None);
                let chapters: Vec<Value> = chapter_totals
                    .iter()
                    .map(|(k, l, t)| {
                        json!({ "title": l, "clauses": t, "done": chapter_done.get(k).copied().unwrap_or(0).min(*t) })
                    })
                    .collect();
                set_artifact(
                    db,
                    job_id,
                    "annotate",
                    &json!({ "total": total, "done": done, "chapters": chapters }),
                );
            },
        )
        .map_err(|e| if e == "cancelled" { "cancelled".into() } else { e })?;

        // ---- ④ 收尾合并（标注结果合并到条款）----
        let clauses = annotate::finalize(&parsed.clauses, &annotations);
        let failed_count = clauses
            .iter()
            .filter(|c| c.get("_annotation_status").and_then(|v| v.as_str()) == Some("failed"))
            .count();
        // ---- ⑤ 条款嵌入（向量检索用；失败不阻塞）----
        set_progress(
            "embed",
            "生成条款嵌入",
            job_total as i32,
            (total_batches + 1) as i32,
            "running",
            None,
        );
        if let Err(e) = embed_clauses(&s, db, &parsed, &clauses) {
            blog::log(&format!("[import] 标准嵌入生成失败（不影响匹配）: {}", e));
        }

        // ---- ⑥ 入库（覆盖语义）----
        set_progress(
            "finalize",
            "写入标准库",
            job_total as i32,
            (total_batches + 2) as i32,
            "running",
            None,
        );
        let standard_id = parsed.standard_id.clone();
        // PDF 路径解析是文件 IO，先于锁外完成（项目文件夹移动后仍可预览）
        let pdf_path = crate::import::traceview::resolve_pdf_path_from_source(&format!(
            "traceview/{}",
            source_path
        ))
        .and_then(|v| v.get("path").and_then(|p| p.as_str()).map(String::from))
        .filter(|p| std::path::Path::new(p).is_file());
        {
            let mut conn = db.lock();
            // 事务：清旧条款 + upsert 标准 + 写条款（失败回滚，避免半截状态）
            save_standard_core(
                &mut conn,
                &standard_id,
                &parsed,
                &clauses,
                &source_path,
                scope_metadata.as_ref(),
                pdf_path.as_deref(),
            )?;
            // L6 条款引用边（规则抽取，零 LLM；覆盖语义）
            if let Err(e) =
                clause_refs::register_clause_relations(&mut conn, &standard_id, &clauses)
            {
                eprintln!("[import] 条款引用边写入失败: {}", e);
            }
            // 本体标引（必须在标准入库后执行，否则 FK 约束失败）
            if let Some(ref sm) = scope_metadata {
                let existing_concepts: Vec<Value> = {
                    let mut stmt = conn
                        .prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
                        .ok();
                    stmt.as_mut()
                        .and_then(|st| {
                            st.query_map([], |row| {
                                Ok(json!({
                                    "id": row.get::<_, String>(0)?,
                                    "name": row.get::<_, String>(1)?,
                                    "aliases": row.get::<_, Option<String>>(2)?,
                                    "parent_id": row.get::<_, Option<String>>(3)?,
                                }))
                            })
                            .ok()
                        })
                        .map(|rows| rows.filter_map(|r| r.ok()).collect())
                        .unwrap_or_default()
                };
                match scope::register_standard_ontology(
                    &mut conn,
                    &standard_id,
                    sm,
                    &existing_concepts,
                ) {
                    Ok(changed_ids) => {
                        if !changed_ids.is_empty() {
                            let summary = format!("导入 finalize: 新增 {} 概念", changed_ids.len());
                            on_ontology_change("import", changed_ids, 0, &summary);
                        }
                    }
                    Err(e) => {
                        eprintln!("[import] 本体标引写入失败: {}", e);
                    }
                }
            }
            // L3 章节级 + L4 条款级本体标引（须在文档级之后：文档概念/属性已入库可复用）
            let load_concepts = |conn: &rusqlite::Connection| -> Vec<Value> {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name",
                    )
                    .ok();
                stmt.as_mut()
                    .and_then(|st| {
                        st.query_map([], |row| {
                            Ok(json!({
                                "id": row.get::<_, String>(0)?,
                                "name": row.get::<_, String>(1)?,
                                "aliases": row.get::<_, Option<String>>(2)?,
                                "parent_id": row.get::<_, Option<String>>(3)?,
                            }))
                        })
                        .ok()
                    })
                    .map(|rows| rows.filter_map(|r| r.ok()).collect())
                    .unwrap_or_default()
            };
            let mut concepts_now: Vec<Value> = load_concepts(&conn);
            if let Some(ref cr) = chapter_result {
                match chapter_onto::register_chapters(&mut conn, &standard_id, cr, &concepts_now) {
                    Ok(n) => eprintln!("[import] 章节本体标引入库: {} 章", n),
                    Err(e) => eprintln!("[import] 章节本体标引入库失败: {}", e),
                }
                // 章节级可能新建了概念 → 重新加载，供条款级复用（避免重复建）
                concepts_now = load_concepts(&conn);
            }
            if let Some(ref links_v) = clause_links {
                if let Some(links) = links_v.as_array() {
                    let valid_ids: std::collections::HashSet<String> = clauses
                        .iter()
                        .filter_map(|c| {
                            c.get("clause_id")
                                .and_then(|v| v.as_str())
                                .map(String::from)
                        })
                        .collect();
                    match clause_onto::register_clause_ontology(
                        &mut conn,
                        &standard_id,
                        links,
                        &concepts_now,
                        &valid_ids,
                    ) {
                        Ok(n) => {
                            eprintln!("[import] 条款本体标引入库: {} 条边", n);
                        }
                        Err(e) => eprintln!("[import] 条款本体标引入库失败: {}", e),
                    }
                }
            }
            // WP-11 C2：状态不在此处自述（旧写法按「本次写了几条边」判 done/empty，
            // 会把级联清空后的残留 done 继续留在库里）；统一由完成块的终检按库内实况判定。
            // v20: 生成预存检验方案模板（确定性转换，非 LLM）
            let _ = crate::db::standards::generate_check_templates_inner(&conn, &standard_id);
        }

        // 原始文件备份（失败不影响主流程）
        if let Some(app_data) = data_dir {
            let dir = app_data.join("files").join("std").join(&standard_id);
            if std::fs::create_dir_all(&dir).is_ok() {
                let _ = std::fs::write(
                    dir.join("traceview_source.json"),
                    serde_json::to_string_pretty(&parsed.raw).unwrap_or_default(),
                );
            }
        }

        // ---- 完成 ----
        // B1: 导入完整性校验 — 检查关键表是否填充，缺失则在 detail 中告警
        let mut warnings: Vec<String> = Vec::new();
        {
            let mut conn = db.lock();
            let ch_count: i32 = conn
                .query_row(
                    "SELECT COUNT(*) FROM standard_chapters WHERE standard_id=?1",
                    rusqlite::params![standard_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if ch_count == 0 {
                warnings.push("章节结构缺失（standard_chapters 为空）".to_string());
            }
            let ch_onto_count: i32 = conn
                .query_row(
                    "SELECT COUNT(*) FROM chapter_ontology WHERE standard_id=?1",
                    rusqlite::params![standard_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if ch_onto_count == 0 {
                warnings.push("章节本体缺失（chapter_ontology 为空）".to_string());
            }
            // WP-11 C2：条款本体状态按库内实况终检（不采信「本次写了几条边」的自述）。
            // 重新导入时 save_standard_core 的 DELETE FROM clauses 会 FK 级联清空 clause_ontology，
            // 若随后标引未入库，旧 done 会残留 → 终检拉回 failed，详情徽标/对齐前体检据此提示。
            let clause_status = clause_onto::finalize_clause_onto_status(&mut conn, &standard_id);
            if clause_status == "failed" {
                warnings.push("条款本体缺失（有可测条款但 clause_ontology 为空）".to_string());
            }
            // 写统一本体标引状态：与「重新标引本体」阶段共用同一个终检判定点
            maintenance::finalize_standard_onto_status(&conn, &standard_id);
        }
        let detail = if failed_count > 0 {
            format!("{} 条标引完成（{} 条待人工）", clauses.len(), failed_count)
        } else {
            format!("{} 条标引完成", clauses.len())
        };
        let detail = if warnings.is_empty() {
            detail
        } else {
            format!("{} ⚠ {}", detail, warnings.join("；"))
        };
        set_progress(
            "done",
            &detail,
            job_total as i32,
            job_total as i32,
            "completed",
            None,
        );
        {
            let job = {
                let conn = db.lock();
                conn.execute(
                    "UPDATE import_jobs SET result_standard_id=?1, updated_at=datetime('now') WHERE job_id=?2",
                    rusqlite::params![standard_id, job_id],
                )
                .ok();
                let job = job_row(&conn, job_id);
                // 阶段 E：写导入溯源快照（存活于自动归档，标准详情「导入溯源」据此取数）
                if let Some(ref j) = job {
                    crate::import::jobs::save_provenance_snapshot(&conn, j);
                }
                job
            };
            if let Some(ref job) = job {
                on_progress(job);
            }
        }

        // ---- 领域分类（异步建议，失败不阻塞）----
        classify_domain(&s, db, &parsed, &clauses);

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

/// 标准入库（事务：清旧条款 + upsert 标准 + 写条款；独立可测）
/// ⚠️ standards 行不能用 INSERT OR REPLACE：其「先删后插」语义会触发
/// session_standards.standard_id 的 FK 校验（NO ACTION）导致任务失败，
/// 并级联删除 standard_ontology/clauses 等子表。
pub fn save_standard_core(
    conn: &mut rusqlite::Connection,
    standard_id: &str,
    parsed: &traceview::ParsedStandard,
    clauses: &[Value],
    source_path: &str,
    scope_metadata: Option<&Value>,
    pdf_path: Option<&str>,
) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM clauses WHERE standard_id = ?1", [standard_id])
        .map_err(|e| e.to_string())?;
    // upsert standards 行（保留 session_standards 引用，不触发 FK 失败 / 级联）
    let exists: bool = tx
        .query_row(
            "SELECT 1 FROM standards WHERE standard_id=?1",
            [standard_id],
            |_| Ok(()),
        )
        .is_ok();
    let params = rusqlite::params![
        standard_id,
        parsed.standard_no,
        parsed.standard_name,
        parsed.nature,
        parsed.version_status,
        parsed.supersedes,
        parsed.scope_note,
        scope_metadata.map(|v| v.to_string()),
        Some(format!("traceview/{}", source_path)),
        pdf_path,
    ];
    if exists {
        tx.execute(
            "UPDATE standards SET standard_no=?2, standard_name=?3, nature=?4, version_status=?5, supersedes=?6, scope_note=?7, scope_metadata=?8, source_file=?9, pdf_path=?10, updated_at=datetime('now') WHERE standard_id=?1",
            params,
        )
        .map_err(|e| e.to_string())?;
    } else {
        tx.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name, nature, version_status, supersedes, scope_note, scope_metadata, source_file, pdf_path, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, datetime('now'))",
            params,
        )
        .map_err(|e| e.to_string())?;
    }
    for c in clauses {
        let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let content = c.get("content").and_then(|v| v.as_str()).unwrap_or("");
        let clause_role = crate::import::chapter_onto::detect_clause_role(title, content);
        tx.execute(
            "INSERT OR REPLACE INTO clauses (clause_id, standard_id, title, level, parent_id, chapter_id, chapter_title, section_id, section_title, source_page, content, requirement_type, is_testable_item, trigger_condition, test_requirement, keywords, applies_to, annotation_status, clause_role)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            rusqlite::params![
                c.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""),
                standard_id,
                title,
                c.get("level").and_then(|v| v.as_i64()).map(|x| x as i32),
                c.get("parent_id").and_then(|v| v.as_str()),
                c.get("chapter_id").and_then(|v| v.as_str()),
                c.get("chapter_title").and_then(|v| v.as_str()),
                c.get("section_id").and_then(|v| v.as_str()),
                c.get("section_title").and_then(|v| v.as_str()),
                c.get("source_page").and_then(|v| v.as_i64()).map(|x| x as i32),
                content,
                c.get("requirement_type").and_then(|v| v.as_str()),
                c.get("is_testable_item").and_then(|v| v.as_bool()).unwrap_or(false) as i32,
                c.get("trigger_condition").and_then(|v| v.as_str()),
                c.get("test_requirement").filter(|v| !v.is_null()).map(|v| v.to_string()),
                c.get("keywords").filter(|v| v.is_array()).map(|v| v.to_string()),
                c.get("applies_to").filter(|v| v.is_object()).map(|v| v.to_string()),
                c.get("_annotation_status").and_then(|v| v.as_str()).unwrap_or("ok"),
                clause_role,
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// save_standard_core：被会话引用的标准重新导入不得 FK 失败，且会话保留
    #[test]
    fn test_save_standard_core_upsert_with_session_ref() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        // 会话引用该标准（模拟历史对齐）
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('s1','r1','completed')",
            [],
        )
        .unwrap();

        let parsed = traceview::ParsedStandard {
            standard_id: "std1".into(),
            standard_no: "GB/T 1234".into(),
            standard_name: "测试标准".into(),
            project_name: "GB-T 1234 测试标准".into(),
            nature: None,
            version_status: None,
            supersedes: None,
            scope_note: None,
            clauses: vec![],
            toc: vec![],
            raw: json!({}),
        };
        let clauses: Vec<Value> = vec![json!({
            "clause_id": "c1",
            "title": "第 1 章 范围",
            "content": "本文件规定了……",
            "level": 1,
        })];

        // 首次导入
        save_standard_core(&mut conn, "std1", &parsed, &clauses, "proj1", None, None).unwrap();
        conn.execute(
            "INSERT INTO session_standards (alignment_id, standard_id) VALUES ('s1','std1')",
            [],
        )
        .unwrap();

        // 重新导入（覆盖）——旧 INSERT OR REPLACE 在此会 FK 报错
        save_standard_core(&mut conn, "std1", &parsed, &clauses, "proj1", None, None).unwrap();

        // 会话与引用保留
        let s: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE alignment_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(s, 1, "session 不得被删除");
        let ss: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM session_standards WHERE standard_id='std1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ss, 1, "session_standards 引用不得被删除");
        // 条款已覆盖写入
        let c: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM clauses WHERE standard_id='std1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(c, 1);
    }

    /// WP-11 卡③：条款重建必须整体在一个事务里 —— 中途写失败要回滚到旧条款。
    /// 这不是「数据难看」的问题：`DELETE FROM clauses` 会沿 FK 级联清空 clause_ontology，
    /// 若删成功、插失败，旧标引边就跟着没了（C2 的现场）。
    #[test]
    fn test_save_standard_core_rolls_back_when_clause_insert_fails() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        let parsed = traceview::ParsedStandard {
            standard_id: "std1".into(),
            standard_no: "GB/T 1234".into(),
            standard_name: "测试标准".into(),
            project_name: "GB-T 1234 测试标准".into(),
            nature: None,
            version_status: None,
            supersedes: None,
            scope_note: None,
            clauses: vec![],
            toc: vec![],
            raw: json!({}),
        };
        let old = vec![
            json!({"clause_id": "c1", "title": "第 1 章 范围", "content": "旧内容", "level": 1}),
        ];
        save_standard_core(&mut conn, "std1", &parsed, &old, "proj1", None, None).unwrap();
        // 旧标引边（级联对象）+ 状态自述 done：模拟「已标引完」的标准被重新导入
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('k1','变压器')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clause_ontology (standard_id, clause_id, concept_id) VALUES ('std1','c1','k1')",
            [],
        )
        .unwrap();
        // 状态走终检（有可测条款 + 有边 → done）；C2 门禁要求状态只能由 finalize 写
        conn.execute(
            "UPDATE clauses SET is_testable_item = 1 WHERE standard_id='std1'",
            [],
        )
        .unwrap();
        assert_eq!(
            clause_onto::finalize_clause_onto_status(&mut conn, "std1"),
            "done"
        );
        // 让新条款 c2 的插入失败（触发器模拟写库故障；比伪造约束更贴近真实中断）
        conn.execute_batch(
            "CREATE TRIGGER fail_c2 BEFORE INSERT ON clauses
             WHEN NEW.clause_id = 'c2' BEGIN SELECT RAISE(ABORT, '模拟写失败'); END;",
        )
        .unwrap();
        let fresh = vec![
            json!({"clause_id": "c1", "title": "第 1 章 范围", "content": "新内容", "level": 1}),
            json!({"clause_id": "c2", "title": "第 2 章", "content": "...", "level": 1}),
        ];
        assert!(
            save_standard_core(&mut conn, "std1", &parsed, &fresh, "proj1", None, None).is_err()
        );

        let c: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM clauses WHERE standard_id='std1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(c, 1, "回滚后旧条款应完整保留");
        let content: String = conn
            .query_row(
                "SELECT content FROM clauses WHERE standard_id='std1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(content, "旧内容", "不得留下半新半旧的条款集合");
        let edges: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM clause_ontology WHERE standard_id='std1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(edges, 1, "级联不得把旧标引边一起删掉");
    }
}
