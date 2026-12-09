// ============================================================================
// 报告侧导入流水线（从 jobs.rs 拆出，M1 结构重组）
// ============================================================================
use crate::db::DbState;
use crate::import::jobs::{append_stage_log, job_row, set_artifact};
use crate::import::{blog, llm, report_ingest, scope, traceview};
use crate::prompt_guard::{head, untrusted};
use serde_json::{json, Value};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// 执行报告导入任务（五阶段流水线，各阶段成果写 import_jobs.artifacts 供前端展示）：
/// parse → ① meta（LLM 元数据）→ ② toc（章节结构）→ ③ toc_check（校验+自动调整）
/// → ④ items（按章节 LLM 提取，批级 checkpoint）→ ⑤ 去重编号 → 入库 → embed
pub fn run_report_job_core(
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

        // ---- ① 解析 TraceView 报告产物 ----
        set_progress("parse", "解析 TraceView 报告产物", 0, 0, "running", None);
        let parsed = traceview::parse_report(Path::new(&source_path))
            .map_err(|e| format!("解析失败: {}", e))?;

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

        // ---- ② 报告标引五阶段流水线（批级 checkpoint：import_job_batches）----
        // ① meta（LLM 元数据）→ ② toc（章节结构）→ ③ toc_check（校验+自动调整）
        // → ④ items（按章节逐批 LLM 提取）→ ⑤ 入库
        // 各阶段成果写入 import_jobs.artifacts 供前端任务详情展示。
        // 无章节结构时跳过 toc/toc_check，全文作为单章节回退表格感知切分。
        let has_toc = !parsed.sections.is_empty();
        let mut sections: Vec<traceview::ReportSection> = if has_toc {
            parsed.sections.clone()
        } else {
            vec![traceview::ReportSection {
                title: String::new(),
                page: None,
                text: parsed.content.clone(),
            }]
        };
        let total = report_ingest::plan_section_batches(&sections).len() + 1; // +1 = meta 批
        {
            let conn = db.lock();
            for i in 0..total {
                conn.execute(
                    "INSERT OR IGNORE INTO import_job_batches (job_id, batch_idx, status) VALUES (?1, ?2, 'pending')",
                    rusqlite::params![job_id, i],
                )
                .ok();
            }
        }

        let get_batch = |idx: usize| -> Option<Value> {
            let conn = db.lock();
            conn.query_row(
                "SELECT result FROM import_job_batches WHERE job_id=?1 AND batch_idx=?2 AND status='done'",
                rusqlite::params![job_id, idx],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        };
        let save_batch = |idx: usize, res: &Value| {
            let conn = db.lock();
            if let Err(e) = conn.execute(
                "UPDATE import_job_batches SET status='done', result=?1, updated_at=datetime('now')
                 WHERE job_id=?2 AND batch_idx=?3",
                rusqlite::params![res.to_string(), job_id, idx],
            ) {
                // 检查点写失败不中断任务，但必须可见：断点续跑会重跑该批（可能重复 LLM 成本）
                eprintln!(
                    "[import] 任务 {} 批次 {} 检查点写入失败（续跑将重跑该批）: {}",
                    job_id, idx, e
                );
            }
        };

        // ---- ① 结构标准化：TOC（章节结构）+ TOC 校验与调整 ----
        let toc_of = |secs: &[traceview::ReportSection]| -> Value {
            json!({
                "sections": secs.iter().enumerate().map(|(i, s)| json!({
                    "index": i + 1,
                    "title": s.title,
                    "page": s.page,
                    "chars": s.text.chars().count(),
                })).collect::<Vec<_>>()
            })
        };
        if has_toc {
            set_progress(
                "toc",
                "提取目录（章节结构，LLM 耗时视模型速度而定）",
                0,
                0,
                "running",
                None,
            );
            eprintln!(
                "[import] 章节结构（{} 节）: {}",
                sections.len(),
                sections
                    .iter()
                    .map(|s| format!(
                        "[p{}] {}",
                        s.page.map(|p| p.to_string()).unwrap_or_default(),
                        s.title
                    ))
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
            set_artifact(db, job_id, "toc", &toc_of(&sections));

            set_progress("toc_check", "校验并调整目录", 0, 0, "running", None);
            let checks = traceview::check_toc(&mut sections);
            set_artifact(
                db,
                job_id,
                "toc_check",
                &json!({ "checks": checks, "toc": toc_of(&sections) }),
            );
        }

        // ---- ② 元数据（LLM，单次调用；结构稳定后提取）----
        set_progress(
            "meta",
            "提取报告元数据（LLM，耗时视模型速度而定）",
            0,
            0,
            "running",
            None,
        );
        let meta = report_ingest::extract_meta(
            &s,
            &parsed.report_no,
            &parsed.content,
            get_batch,
            save_batch,
            is_cancelled,
        )?;
        set_artifact(db, job_id, "meta", &meta);
        set_progress("meta", "提取报告元数据（LLM）", 0, 0, "running", None); // 完成态无需耗时提示

        // ---- ③ 概念/属性抽取（LLM；P4b 拆分 A 段：不依赖检测项，前移到 items 之前）----
        // checkpoint: import_jobs.scope_result.concepts_done；失败不阻塞
        // 单次 LLM 调用（+ 少量嵌入），无批次进度：total=0 → UI 显示「—」而非占位数字
        set_progress(
            "ontology",
            "概念/属性抽取（LLM，耗时视模型速度而定）",
            0,
            0,
            "running",
            None,
        );
        let mut report_concepts: Option<Value> = None;
        let checkpoint_onto: Value = {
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
        let onto_artifact = |ov: &Value| -> Value {
            let names = |key: &str| -> Vec<String> {
                ov.get(key)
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
                "concepts": names("concepts"),
                "properties": ov.get("properties").and_then(|v| v.as_array()).cloned().unwrap_or_default()
            })
        };
        let concepts_done = checkpoint_onto
            .get("concepts_done")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if concepts_done {
            report_concepts = Some(checkpoint_onto.clone()); // 断点续跑：复用已抽取概念
            set_progress("ontology", "概念/属性抽取（已恢复）", 0, 0, "running", None);
            set_artifact(db, job_id, "ontology", &onto_artifact(&checkpoint_onto));
        } else if is_cancelled() {
            return Err("cancelled".into());
        } else {
            let existing_concepts: Vec<Value> = {
                let conn = db.lock();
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
            // A 段在 items 之前：向量检索 query 用报告编号（此时尚无检测项名）
            // 锁纪律：smart_digest_state 内部短锁 + embedding HTTP 锁外
            let existing_digest =
                scope::smart_digest_state(&s, db, &existing_concepts, &parsed.report_no);
            match report_ingest::extract_report_concepts(
                &s,
                &parsed.report_no,
                &meta,
                &parsed.content,
                &existing_digest,
            ) {
                Some(ov) => {
                    report_concepts = Some(ov.clone());
                    // checkpoint A：写 {concepts, properties, concepts_done:true}
                    let mut ckpt = ov.clone();
                    ckpt["concepts_done"] = json!(true);
                    {
                        let conn = db.lock();
                        conn.execute(
                            "UPDATE import_jobs SET scope_result=?1, updated_at=datetime('now') WHERE job_id=?2",
                            rusqlite::params![ckpt.to_string(), job_id],
                        )
                        .ok();
                    }
                    set_artifact(db, job_id, "ontology", &onto_artifact(&ov));
                    eprintln!(
                        "[import] 报告 {} 概念抽取: {} 概念 / {} 属性",
                        parsed.report_no,
                        ov["concepts"].as_array().map(|a| a.len()).unwrap_or(0),
                        ov["properties"].as_array().map(|a| a.len()).unwrap_or(0)
                    );
                }
                None => {
                    eprintln!(
                        "[import] 报告 {} 概念抽取失败或无结果（跳过，不阻塞）",
                        parsed.report_no
                    );
                    set_artifact(
                        db,
                        job_id,
                        "ontology",
                        &json!({ "skipped": "概念抽取失败或无结果（不阻塞主流程）" }),
                    );
                }
            }
        }

        // ---- ④ 检测项（按章节，每章节一次 LLM 调用；超限章节内部多批）----
        set_progress(
            "items",
            "按章节提取检测项",
            total as i32,
            1,
            "running",
            None,
        );
        let mut section_results: Vec<Value> = Vec::new();
        let items = report_ingest::extract_items_by_sections(
            &s,
            &parsed.report_no,
            &sections,
            get_batch,
            save_batch,
            is_cancelled,
            |done, total, si, sc, title: String| {
                let detail = if has_toc {
                    format!("提取检测项（章节 {}/{} · {}）", si + 1, sc, title)
                } else {
                    format!("提取检测项（{}/{} 批）", done, total)
                };
                set_progress(
                    "items",
                    &detail,
                    total as i32,
                    done as i32 + 1,
                    "running",
                    None,
                );
            },
            &mut |si, _sc, title: String, count| {
                section_results.push(json!({ "index": si + 1, "title": title, "items": count }));
                set_artifact(db, job_id, "items", &json!({ "sections": section_results }));
            },
        )?;
        let mut report = report_ingest::finalize_report(&parsed.report_no, &meta, &items);

        // ---- 表格标准化 + 注入（P4b：parse_popo_table 双源校验 → StandardTable 落库）----
        if !parsed.tables.is_empty() {
            let mut n_std = 0;
            if let Some(arr) = report.get_mut("test_items").and_then(|v| v.as_array_mut()) {
                for item in arr.iter_mut() {
                    let item_section = item
                        .get("section_ref")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if let Some(tbl) = parsed.tables.iter().find(|t| {
                        table_matches_section(
                            t.get("section_ref").and_then(|v| v.as_str()).unwrap_or(""),
                            item_section,
                        )
                    }) {
                        // P4b: 标准化（双源校验）；失败时回退原始 table_data
                        if let Some(std_table) =
                            crate::import::table_standardize::parse_popo_table(tbl)
                        {
                            item["table_data"] = std_table;
                            n_std += 1;
                        } else if let Some(td) = tbl.get("table_data") {
                            item["table_data"] = td.clone();
                        }
                    }
                }
            }
            eprintln!(
                "[import] 报告 {} 表格标准化: {}/{} 个 table 节点",
                parsed.report_no,
                n_std,
                parsed.tables.len()
            );
        }
        // ---- P4b: 表格型检测项提取（结构化主路径）+ 与 LLM 项合并去重 ----
        {
            use crate::import::table_standardize;
            let mut table_items: Vec<Value> = Vec::new();
            for tbl in &parsed.tables {
                if let Some(std_table) = table_standardize::parse_popo_table(tbl) {
                    let columns = std_table
                        .get("columns")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let rows = std_table
                        .get("rows")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if rows.is_empty() {
                        continue;
                    }
                    let granularity = table_standardize::determine_row_granularity(&columns, &rows);
                    if granularity["granularity"] == "llm_fallback" {
                        continue;
                    }
                    let items =
                        table_standardize::extract_items_from_table(&std_table, &granularity);
                    table_items.extend(items);
                }
            }
            if !table_items.is_empty() {
                // 合并：表格型优先，按归一化名称去重
                if let Some(arr) = report.get_mut("test_items").and_then(|v| v.as_array_mut()) {
                    let norm = |s: &str| {
                        s.to_lowercase()
                            .replace(|c: char| !c.is_alphanumeric() && !c.is_ascii(), "")
                    };
                    let mut existing_names: std::collections::HashSet<String> = arr
                        .iter()
                        .filter_map(|it| it.get("name").and_then(|v| v.as_str()).map(&norm))
                        .collect();
                    let mut added = 0;
                    for ti in &table_items {
                        let name = ti.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        if name.is_empty() {
                            continue;
                        }
                        if existing_names.contains(&norm(name)) {
                            continue;
                        }
                        arr.push(ti.clone());
                        existing_names.insert(norm(name));
                        added += 1;
                    }
                    if added > 0 {
                        eprintln!(
                            "[import] 报告 {} 表格型检测项: +{} 项（结构化提取）",
                            parsed.report_no, added
                        );
                    }
                }
            }
        }
        // ---- 领域：LLM 抽取的 domain 解析到已有领域（精确/包含匹配，不自动创建）----
        if let Some(dom) = report
            .get("domain")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            let conn = db.lock();
            let domains: Vec<String> = conn
                .prepare("SELECT name FROM domains")
                .ok()
                .map(|mut stmt| {
                    stmt.query_map([], |r| r.get::<_, String>(0))
                        .ok()
                        .map(|rows| rows.filter_map(|r| r.ok()).collect::<Vec<String>>())
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            let norm = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
            let dom_n = norm(&dom);
            let hit = domains.iter().find(|d| norm(d) == dom_n).or_else(|| {
                domains.iter().find(|d| {
                    let dn = norm(d);
                    dn.len() >= 2 && (dn.contains(&dom_n) || dom_n.contains(&dn))
                })
            });
            if let Some(dname) = hit {
                if let Ok(did) =
                    conn.query_row("SELECT id FROM domains WHERE name = ?1", [dname], |r| {
                        r.get::<_, String>(0)
                    })
                {
                    report["domain_id"] = Value::String(did);
                    report["domain"] = Value::String(dname.clone());
                    eprintln!(
                        "[import] 报告 {} 领域: {} → {}",
                        parsed.report_no, dom, dname
                    );
                }
            }
        }
        let item_count = report["test_items"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0);
        if item_count == 0 {
            return Err("未提取出任何检测项".into());
        }

        // 注：P4b 拆分后，概念/属性抽取（A 段）已前移到 items 之前（见 ③）；
        // 检测项 measures 边（B 段）在报告入库 + 概念入库后执行（见 ⑥ 之后）。

        // ---- ⑥ 入库（覆盖：先清旧检测项）+ 原始文件备份 ----
        save_report_to_db(db, &parsed.report_id, &report, &source_path, data_dir)?;

        // 概念/属性标引入库（A 段结果；必须在报告入库后执行，否则 FK 约束失败；失败不阻塞）
        if let Some(ref ov) = report_concepts {
            let existing_concepts: Vec<Value> = {
                let conn = db.lock();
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
            let res = {
                let conn = db.lock();
                let mut c = conn;
                scope::register_report_ontology(&mut c, &parsed.report_id, ov, &existing_concepts)
            };
            match res {
                Ok(changed_ids) => {
                    if !changed_ids.is_empty() {
                        let summary = format!("报告概念注册: 新增 {} 概念", changed_ids.len());
                        on_ontology_change("import", changed_ids, 0, &summary);
                    }
                }
                Err(e) => {
                    eprintln!("[import] 报告本体标引写入失败（不影响主流程）: {}", e);
                }
            }
        }

        // ---- B 段：检测项 measures 边（LLM；需检测项名 + 已注册概念清单）----
        // checkpoint: import_jobs.scope_result.measures_done；失败不阻塞
        set_progress(
            "ontology",
            "检测项 measures 边（LLM）",
            0,
            0,
            "running",
            None,
        );
        let mut item_measures: Option<Value> = None;
        let measures_done = checkpoint_onto
            .get("measures_done")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if measures_done {
            if let Some(ic) = checkpoint_onto
                .get("item_concepts")
                .and_then(|v| v.as_array())
            {
                item_measures = Some(json!({ "item_concepts": ic }));
            }
            set_progress(
                "ontology",
                "检测项 measures 边（已恢复）",
                0,
                0,
                "running",
                None,
            );
        } else if is_cancelled() {
            return Err("cancelled".into());
        } else {
            // 概念清单：A 段抽取的概念名 + 已有本体概念名（供 item→concept 对齐）
            let mut concept_names: Vec<String> = report_concepts
                .as_ref()
                .and_then(|ov| ov.get("concepts").and_then(|v| v.as_array()))
                .map(|a| {
                    a.iter()
                        .filter_map(|c| c.get("name").and_then(|v| v.as_str()).map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            {
                let conn = db.lock();
                let mut stmt = conn
                    .prepare("SELECT name FROM ontology_concepts ORDER BY name")
                    .ok();
                let existing_names: Vec<String> = stmt
                    .as_mut()
                    .and_then(|st| st.query_map([], |r| r.get::<_, String>(0)).ok())
                    .map(|rows| rows.filter_map(|r| r.ok()).collect())
                    .unwrap_or_default();
                for n in existing_names {
                    if !concept_names.contains(&n) {
                        concept_names.push(n);
                    }
                }
            }
            let item_names: Vec<String> = items
                .iter()
                .filter_map(|it| it.get("name").and_then(|v| v.as_str()).map(String::from))
                .collect();
            match report_ingest::extract_item_measures(
                &s,
                &parsed.report_no,
                &item_names,
                &concept_names,
            ) {
                Some(ov) => {
                    // 合并进 checkpoint：读现有 scope_result，加 item_concepts + measures_done
                    {
                        let conn = db.lock();
                        let cur: Value = conn
                            .query_row(
                                "SELECT scope_result FROM import_jobs WHERE job_id=?1",
                                [job_id],
                                |r| r.get::<_, Option<String>>(0),
                            )
                            .ok()
                            .flatten()
                            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                            .unwrap_or(Value::Null);
                        let mut merged = if cur.is_object() { cur } else { json!({}) };
                        merged["item_concepts"] = ov["item_concepts"].clone();
                        merged["measures_done"] = json!(true);
                        conn.execute(
                            "UPDATE import_jobs SET scope_result=?1, updated_at=datetime('now') WHERE job_id=?2",
                            rusqlite::params![merged.to_string(), job_id],
                        )
                        .ok();
                    }
                    item_measures = Some(ov.clone());
                    eprintln!(
                        "[import] 报告 {} 检测项 measures: {} 条边",
                        parsed.report_no,
                        ov["item_concepts"].as_array().map(|a| a.len()).unwrap_or(0)
                    );
                }
                None => {
                    eprintln!(
                        "[import] 报告 {} 检测项 measures 抽取失败或无结果（跳过，不阻塞）",
                        parsed.report_no
                    );
                }
            }
        }

        // 检测项 measures 边入库（B 段结果；报告概念刚入库，重新加载后解析；失败不阻塞）
        if let Some(ref ov) = item_measures {
            if ov
                .get("item_concepts")
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false)
            {
                let concepts_now: Vec<Value> = {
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
                let res = {
                    let conn = db.lock();
                    let mut c = conn;
                    scope::register_item_ontology(&mut c, &parsed.report_id, ov, &concepts_now)
                };
                match res {
                    Ok(n) => eprintln!("[import] 检测项本体标引入库: {} 条边", n),
                    Err(e) => eprintln!("[import] 检测项本体标引写入失败: {}", e),
                }
            }
        }

        // ---- ④ 检测项嵌入（失败不阻塞）----
        // 关键：嵌入是多次 API 调用且耗时，必须先切阶段，否则 UI 停留在 ontology 文案看似卡死
        set_progress("embed", "生成检测项嵌入", 0, 0, "running", None);
        match embed_report_items(&s, db, &report) {
            Ok(n) if n > 0 => {
                eprintln!(
                    "[import] 报告 {} 已生成 {} 条检测项嵌入",
                    parsed.report_no, n
                )
            }
            Ok(_) => {}
            Err(e) => eprintln!("[import] 报告嵌入生成失败（不影响主流程）: {}", e),
        }

        // ---- 完成 ----
        // B1: 报告导入完整性校验 + 本体标引状态落库（v32）：
        // 本体阶段失败（LLM 超时/空结果，非致命跳过）→ report_ontology 为空，
        // 递增失败计数供启动兜底（backfill_report_ontology）重试；成功 → done + 清零。
        let mut rpt_warnings: Vec<String> = Vec::new();
        {
            let conn = db.lock();
            let onto_count: i32 = conn
                .query_row(
                    "SELECT COUNT(*) FROM report_ontology WHERE report_id=?1",
                    rusqlite::params![parsed.report_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let item_cnt: i32 = conn
                .query_row(
                    "SELECT COUNT(*) FROM report_items WHERE report_id=?1",
                    rusqlite::params![parsed.report_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let item_onto_count: i32 = conn
                .query_row(
                    "SELECT COUNT(*) FROM item_ontology WHERE item_id IN (SELECT item_id FROM report_items WHERE report_id=?1)",
                    rusqlite::params![parsed.report_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            // 本体标引状态（A 段 report_ontology + B 段 item_ontology 均需有数据才算 done）：
            // - 无检测项：A 段有数据 → done；否则 → empty（无需标引）
            // - 有检测项：A 段或 B 段为空 → failed（可从详情「重新标引」重跑）；均有数据 → done
            // 修复：原逻辑仅看 A 段，B 段（检测项 measures 边）LLM 失败被跳过时仍置 done，
            // 导致状态「已完成」但检测项本体为 0 条。
            let is_done = if item_cnt == 0 {
                onto_count > 0
            } else {
                onto_count > 0 && item_onto_count > 0
            };
            if onto_count == 0 {
                rpt_warnings.push("报告本体缺失（report_ontology 为空）".to_string());
            }
            if item_cnt > 0 && item_onto_count == 0 {
                rpt_warnings.push("检测项本体缺失（item_ontology 为空）".to_string());
            }
            if is_done {
                let _ = conn.execute(
                    "UPDATE reports SET report_onto_status = 'done', report_onto_fail_count = 0 WHERE report_id=?1",
                    rusqlite::params![parsed.report_id],
                );
            } else {
                let _ = conn.execute(
                    "UPDATE reports SET report_onto_status = ?1 WHERE report_id=?2",
                    rusqlite::params![
                        if item_cnt == 0 { "empty" } else { "failed" },
                        parsed.report_id
                    ],
                );
            }
        }
        let rpt_detail = format!("{} 个检测项已导入报告库", item_count);
        let rpt_detail = if rpt_warnings.is_empty() {
            rpt_detail
        } else {
            format!("{} ⚠ {}", rpt_detail, rpt_warnings.join("；"))
        };
        set_progress(
            "done",
            &rpt_detail,
            total as i32,
            total as i32,
            "completed",
            None,
        );
        {
            let job = {
                let conn = db.lock();
                conn.execute(
                    "UPDATE import_jobs SET result_report_id=?1, updated_at=datetime('now') WHERE job_id=?2",
                    rusqlite::params![parsed.report_id, job_id],
                )
                .ok();
                let job = job_row(&conn, job_id);
                // 阶段 E：写导入溯源快照（存活于自动归档，报告详情「导入溯源」据此取数）
                if let Some(ref j) = job {
                    crate::import::jobs::save_provenance_snapshot(&conn, j);
                }
                job
            };
            if let Some(ref job) = job {
                on_progress(job);
            }
        }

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

/// 报告入库（覆盖：先清旧检测项）+ 原始文件备份
/// - 真 upsert（存在则 UPDATE / 不存在则 INSERT）：INSERT OR REPLACE 的「先删后插」
///   会触发 sessions.report_id 的 ON DELETE CASCADE，静默删除该报告的全部对齐会话
/// - 事务包裹：失败回滚，避免「新报告行 + 半截检测项」的不一致状态
pub fn save_report_to_db(
    db: &DbState,
    report_id: &str,
    report: &Value,
    source_path: &str,
    data_dir: Option<&Path>,
) -> Result<(), String> {
    // PDF 路径解析是文件 IO，先于锁外完成
    let pdf_path = crate::import::traceview::resolve_pdf_path_from_source(&format!(
        "traceview/{}",
        source_path
    ))
    .and_then(|v| v.get("path").and_then(|p| p.as_str()).map(String::from))
    .filter(|p| std::path::Path::new(p).is_file());
    {
        let mut conn = db.lock();
        save_report_to_db_impl(
            &mut conn,
            report_id,
            report,
            source_path,
            pdf_path.as_deref(),
        )?;
    }
    // 原始文件备份（失败不影响主流程）
    if let Some(app_data) = data_dir {
        let dir = app_data.join("files").join("rpt").join(report_id);
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(
                dir.join("traceview_source.json"),
                serde_json::to_string_pretty(report).unwrap_or_default(),
            );
        }
    }
    Ok(())
}

/// 提取标题开头的数字章节号（"3.1 绝缘试验" → "3.1"，"13" → "13"，"附录A" → ""）
fn leading_section_number(s: &str) -> &str {
    let mut end = 0;
    for (i, ch) in s.char_indices() {
        if ch.is_ascii_digit() || ch == '.' {
            end = i + ch.len_utf8();
        } else {
            break;
        }
    }
    &s[..end]
}

/// 表格 section_ref ↔ 检测项 section_ref 匹配：
/// 数字章节号 → 精确 / 章节号前缀（带 "." 边界，避免 "13" 误配 "3"）；
/// 非数字 → 保留原 contains 兼容
fn table_matches_section(ts: &str, item_section: &str) -> bool {
    if ts.is_empty() || item_section.is_empty() {
        return false;
    }
    let item_num = leading_section_number(item_section);
    if !item_num.is_empty() {
        let ts_num = leading_section_number(ts);
        ts == item_section || ts_num == item_num || ts_num.starts_with(&format!("{}.", item_num))
    } else {
        ts.contains(item_section) || item_section.contains(ts)
    }
}

/// 报告入库（事务 + 真 upsert；独立可测）
pub fn save_report_to_db_impl(
    conn: &mut rusqlite::Connection,
    report_id: &str,
    report: &Value,
    source_path: &str,
    pdf_path: Option<&str>,
) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    // 1. upsert reports 行（保留 sessions/preflight_results，不触发级联）
    let exists: bool = tx
        .query_row(
            "SELECT 1 FROM reports WHERE report_id=?1",
            [report_id],
            |_| Ok(()),
        )
        .is_ok();
    let params = rusqlite::params![
        report_id,
        report.get("report_no").and_then(|v| v.as_str()),
        report.get("product_name").and_then(|v| v.as_str()),
        report.get("product_model").and_then(|v| v.as_str()),
        report.get("voltage_class").and_then(|v| v.as_str()),
        report.get("capacity").and_then(|v| v.as_str()),
        report.get("connection_group").and_then(|v| v.as_str()),
        report.get("tap_type").and_then(|v| v.as_str()),
        report.get("installation").and_then(|v| v.as_str()),
        report.get("manufacturer").and_then(|v| v.as_str()),
        report.get("test_date").and_then(|v| v.as_str()),
        report.get("received_date").and_then(|v| v.as_str()),
        report.get("report_date").and_then(|v| v.as_str()),
        report.get("test_env").and_then(|v| v.as_str()),
        report
            .get("declared_standards")
            .and_then(|v| serde_json::to_string(v).ok()),
        report.get("front_conclusion").and_then(|v| v.as_str()),
        report
            .get("subject")
            .and_then(|v| serde_json::to_string(v).ok()),
        Some(format!("traceview/{}", source_path)),
        report.get("domain_id").and_then(|v| v.as_str()),
        pdf_path,
    ];
    if exists {
        tx.execute(
            "UPDATE reports SET report_no=?2, product_name=?3, product_model=?4, voltage_class=?5, capacity=?6, connection_group=?7, tap_type=?8, installation=?9, manufacturer=?10, test_date=?11, received_date=?12, report_date=?13, test_env=?14, declared_standards=?15, front_conclusion=?16, subject=?17, source_file=?18, domain_id=?19, pdf_path=?20 WHERE report_id=?1",
            params,
        )
        .map_err(|e| e.to_string())?;
    } else {
        tx.execute(
            "INSERT INTO reports (report_id, report_no, product_name, product_model, voltage_class, capacity, connection_group, tap_type, installation, manufacturer, test_date, received_date, report_date, test_env, declared_standards, front_conclusion, subject, source_file, domain_id, pdf_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            params,
        )
        .map_err(|e| e.to_string())?;
    }
    // 2. 覆盖检测项（失败传播并整体回滚，不再静默吞错）
    tx.execute(
        "DELETE FROM report_items WHERE report_id = ?1",
        rusqlite::params![report_id],
    )
    .map_err(|e| e.to_string())?;
    // 2b. 清理旧检测项向量（重导入后 item_id 可能变化，避免孤儿向量参与检索）
    //     ref_id 格式为 "report_no#item_id"，按 report_no 前缀删除
    if let Some(rno) = report
        .get("report_no")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        tx.execute(
            "DELETE FROM embeddings WHERE collection='report_item'
             AND substr(ref_id, 1, instr(ref_id, '#') - 1) = ?1",
            rusqlite::params![rno],
        )
        .map_err(|e| e.to_string())?;
    }
    if let Some(items) = report["test_items"].as_array() {
        for it in items {
            tx.execute(
                "INSERT OR REPLACE INTO report_items (item_id, report_id, name, section_ref, page_no, test_method, item_conclusion, measured_values, table_data)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![
                    it.get("item_id").and_then(|v| v.as_str()).unwrap_or(""),
                    report_id,
                    it.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                    it.get("section_ref").and_then(|v| v.as_str()),
                    it.get("page_no").and_then(|v| v.as_i64()).map(|x| x as i32),
                    it.get("test_method").and_then(|v| v.as_str()),
                    it.get("item_conclusion").and_then(|v| v.as_str()),
                    it.get("measured_values").and_then(|v| serde_json::to_string(v).ok()),
                    it.get("table_data").and_then(|v| serde_json::to_string(v).ok()),
                ],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// 为报告检测项生成嵌入并写入 embeddings 表（移植自 embeddings.js embedReportItems）
pub fn embed_report_items(
    s: &llm::LlmSettings,
    db: &DbState,
    report: &Value,
) -> Result<usize, String> {
    let items = report["test_items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        return Ok(0);
    }
    let report_no = report
        .get("report_no")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let texts: Vec<String> = items
        .iter()
        .map(|it| {
            let mut parts = Vec::new();
            if let Some(n) = it.get("name").and_then(|v| v.as_str()) {
                parts.push(n);
            }
            if let Some(m) = it.get("test_method").and_then(|v| v.as_str()) {
                parts.push(m);
            }
            parts.join(" ")
        })
        .collect();

    let mut count = 0;
    for chunk_texts in texts.chunks(20) {
        let vectors = llm::embed_batch(s, chunk_texts)?;
        for (i, vec) in vectors.iter().enumerate() {
            let it = &items[i];
            let item_id = it.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
            let name = it.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let ref_id = format!("{}#{}", report_no, item_id);
            let dim = vec.len() as i32;
            let blob: Vec<u8> = vec.iter().flat_map(|f| f.to_le_bytes()).collect();
            let conn = db.lock();
            conn.execute(
                "INSERT OR REPLACE INTO embeddings (collection, ref_id, ref_context, model, dim, vector, text)
                 VALUES ('report_item', ?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    ref_id,
                    Some(format!("报告检测项 {}", name)),
                    s.embedding_model,
                    dim,
                    blob,
                    Some(texts[i].clone()),
                ],
            )
            .ok();
            count += 1;
        }
    }
    Ok(count)
}

/// 为可检条款生成嵌入并写入 embeddings 表（移植自 embeddings.js embedStandardClauses）
pub fn embed_clauses(
    s: &llm::LlmSettings,
    db: &DbState,
    parsed: &traceview::ParsedStandard,
    clauses: &[Value],
) -> Result<usize, String> {
    let testable: Vec<&Value> = clauses
        .iter()
        .filter(|c| {
            c.get("is_testable_item")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        })
        .collect();
    if testable.is_empty() {
        return Ok(0);
    }
    let texts: Vec<String> = testable
        .iter()
        .map(|c| {
            let mut parts = Vec::new();
            if let Some(t) = c.get("title").and_then(|v| v.as_str()) {
                parts.push(t);
            }
            if let Some(tr) = c.get("test_requirement").and_then(|v| v.as_object()) {
                if let Some(n) = tr.get("item_name").and_then(|v| v.as_str()) {
                    parts.push(n);
                }
                if let Some(kws) = tr.get("keywords").and_then(|v| v.as_array()) {
                    for k in kws {
                        if let Some(k) = k.as_str() {
                            parts.push(k);
                        }
                    }
                }
            }
            if let Some(kws) = c.get("keywords").and_then(|v| v.as_array()) {
                for k in kws {
                    if let Some(k) = k.as_str() {
                        parts.push(k);
                    }
                }
            }
            parts.join(" ")
        })
        .collect();

    let mut count = 0;
    for chunk_texts in texts.chunks(20) {
        let vectors = llm::embed_batch(s, chunk_texts)?;
        for (i, vec) in vectors.iter().enumerate() {
            let c = testable[i];
            let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            let ref_id = format!("{}#{}", parsed.standard_id, cid);
            let dim = vec.len() as i32;
            let blob: Vec<u8> = vec.iter().flat_map(|f| f.to_le_bytes()).collect();
            let conn = db.lock();
            conn.execute(
                "INSERT OR REPLACE INTO embeddings (collection, ref_id, ref_context, model, dim, vector, text)
                 VALUES ('clause', ?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    ref_id,
                    Some(format!("标准条款 {}", cid)),
                    s.embedding_model,
                    dim,
                    blob,
                    Some(texts[i].clone()),
                ],
            )
            .ok();
            count += 1;
        }
    }
    Ok(count)
}

/// 领域分类建议（移植自 domainClassifier.js；失败不阻塞）
pub fn classify_domain(
    s: &llm::LlmSettings,
    db: &DbState,
    parsed: &traceview::ParsedStandard,
    clauses: &[Value],
) {
    // 提取分类特征
    let mut chapters: Vec<String> = Vec::new();
    let mut keywords: Vec<String> = Vec::new();
    for c in clauses {
        if c.get("level").and_then(|v| v.as_i64()) == Some(1) {
            if let Some(ct) = c.get("chapter_title").and_then(|v| v.as_str()) {
                let cleaned = ct.trim_start_matches(|ch: char| {
                    ch.is_ascii_digit() || ch.is_whitespace() || ch == '.'
                });
                chapters.push(cleaned.to_string());
            }
        }
        if let Some(kws) = c.get("keywords").and_then(|v| v.as_array()) {
            for k in kws {
                if let Some(k) = k.as_str() {
                    keywords.push(k.to_string());
                }
            }
        }
    }
    let existing: Vec<String> = {
        let conn = db.lock();
        let mut stmt = match conn.prepare("SELECT name FROM domains") {
            Ok(s) => s,
            Err(_) => return,
        };
        stmt.query_map([], |r| r.get(0))
            .ok()
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    };
    let domain_list = if existing.is_empty() {
        "（暂无已有领域，请建议一个合适的领域名）".to_string()
    } else {
        existing
            .iter()
            .map(|d| format!("- {}", d))
            .collect::<Vec<_>>()
            .join("\n")
    };
    // 角色句 + 不可信数据处理约定由 head() 统一拼装（WP-03）；文档派生字段进不可信边界
    let prompt = format!(
        "{}## 标准信息\n- 编号：{}\n- 名称：{}\n- 适用范围：{}\n- 章节标题：{}\n- 典型关键词：{}\n\n## 已有领域列表\n{}\n\n## 要求\n1. 优先从已有领域中选择最匹配的一个\n2. 如果已有领域都不匹配，建议一个新领域名（2-4 个汉字，如「电力」「出版」）\n3. 给出置信度（0-1）和一句话理由\n4. 直接输出 JSON",
        head("你是一个标准分类专家。根据以下标准信息，判断它属于哪个领域。领域是相对抽象的分类概念，行业只是其中一种（如 电力、出版、机械、食品、药品），也可以是其他分类维度。"),
        parsed.standard_no,
        untrusted(&parsed.standard_name),
        untrusted(parsed.scope_note.as_deref().unwrap_or("未注明")),
        untrusted(&chapters.iter().take(15).cloned().collect::<Vec<_>>().join("、")),
        untrusted(&keywords.iter().take(20).cloned().collect::<Vec<_>>().join("、")),
        domain_list,
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "domain": { "type": "string", "description": "建议的领域名称" },
            "confidence": { "type": "number", "description": "置信度 0-1" },
            "reasoning": { "type": "string", "description": "一句话理由" },
            "isNewDomain": { "type": "boolean", "description": "是否为新建领域（不在已有列表中）" }
        },
        "required": ["domain", "confidence", "reasoning", "isNewDomain"]
    });
    match llm::structured_call(s, Some(0.0), &prompt, &schema) {
        Ok(res) => {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let sug_id = format!("sug-{:x}", ts.as_secs());
            let conn = db.lock();
            conn.execute(
                "INSERT OR REPLACE INTO domain_suggestions (id, standard_id, suggested_domain, confidence, reasoning, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'pending')",
                rusqlite::params![
                    sug_id,
                    parsed.standard_id,
                    res.get("domain").and_then(|v| v.as_str()).unwrap_or(""),
                    res.get("confidence").and_then(|v| v.as_f64()),
                    res.get("reasoning").and_then(|v| v.as_str()),
                ],
            )
            .ok();
            blog::log(&format!(
                "[import] 领域建议: {} → {}",
                parsed.standard_no,
                res.get("domain").and_then(|v| v.as_str()).unwrap_or("?")
            ));
        }
        Err(e) => blog::log(&format!("[import] 领域分类失败: {}", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::annotate;
    use crate::import::jobs::is_report_project;
    use crate::import::standard_pipeline::{apply_meta, run_standard_job_core};
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[test]
    fn test_apply_meta() {
        let mut parsed = traceview::ParsedStandard {
            standard_id: "STD-OLD".into(),
            standard_no: "旧编号".into(),
            standard_name: "前言".into(),
            project_name: String::new(),
            nature: None,
            version_status: None,
            supersedes: None,
            scope_note: None,
            clauses: vec![],
            toc: vec![],
            raw: json!({ "standard_id": "STD-OLD", "standard_no": "旧编号", "standard_name": "前言" }),
        };
        apply_meta(
            &mut parsed,
            &json!({
                "standard_no": "GB/T 24001-2016",
                "standard_name": "测试标准",
                "nature": "推荐性",
                "version_status": null,
                "supersedes": null,
                "scope_note": null
            }),
        );
        assert_eq!(parsed.standard_no, "GB/T 24001-2016");
        // 编号变化 → standard_id 按新编号重算
        assert_eq!(parsed.standard_id, "STD-GBT240012016");
        assert_eq!(parsed.standard_name, "测试标准");
        assert_eq!(parsed.nature.as_deref(), Some("推荐性"));
        assert!(parsed.version_status.is_none());
        // raw 备份同步
        assert_eq!(parsed.raw["standard_no"], "GB/T 24001-2016");
        assert_eq!(parsed.raw["standard_id"], "STD-GBT240012016");

        // 编号不变 → 保留原 standard_id，仅更新名称
        let mut p2 = traceview::ParsedStandard {
            standard_id: "STD-GBT240012016".into(),
            standard_no: "GB/T 24001-2016".into(),
            standard_name: "旧名称".into(),
            project_name: String::new(),
            nature: None,
            version_status: None,
            supersedes: None,
            scope_note: None,
            clauses: vec![],
            toc: vec![],
            raw: json!({}),
        };
        apply_meta(
            &mut p2,
            &json!({ "standard_no": "GB/T 24001-2016", "standard_name": "新名称" }),
        );
        assert_eq!(p2.standard_id, "STD-GBT240012016");
        assert_eq!(p2.standard_name, "新名称");
    }

    /// 端到端：真实 TraceView 项目 + 真实 LLM（ollama 默认配置）
    /// 只跑前 16 条款（2 批），验证 parse → structured_call → checkpoint → finalize
    #[test]
    #[ignore = "需要本地 LLM 服务，手动运行: cargo test -- --ignored"]
    fn test_full_pipeline_real() {
        let home = std::env::var("HOME").unwrap_or_default();
        let root = Path::new(&home).join(".TraceView");
        let project = std::fs::read_dir(&root)
            .ok()
            .and_then(|entries| {
                entries.flatten().map(|e| e.path()).find(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().contains("科技图书内容对象交互应用要求"))
                        .unwrap_or(false)
                })
            })
            .expect("测试项目不存在");

        // 1. 解析
        let parsed = traceview::parse_standard(&project).expect("解析失败");
        println!(
            "[e2e] 解析: {} | {} | {} 条款",
            parsed.standard_no,
            parsed.standard_name,
            parsed.clauses.len()
        );

        // 2. LLM 设置（空 settings 表 → 默认 ollama 配置）
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);")
            .unwrap();
        let s = llm::load_settings(&conn).unwrap();
        println!("[e2e] LLM: {} / {}", s.base_url, s.model);

        // 3. 标引（前 16 条款 = 2 批，内存 checkpoint）
        let clauses: Vec<Value> = parsed.clauses.iter().take(16).cloned().collect();
        let checkpoint: Mutex<HashMap<usize, Vec<Value>>> = Mutex::new(HashMap::new());
        let annotations = annotate::run_annotate(
            &s,
            &parsed.standard_no,
            &parsed.standard_name,
            None,
            &clauses,
            |idx| checkpoint.lock().unwrap().get(&idx).cloned(),
            |idx, anns| {
                checkpoint
                    .lock()
                    .unwrap()
                    .insert(idx, anns.as_array().expect("标引结果应为数组").to_vec());
            },
            || false,
            |done, total, elapsed| {
                let msg = if elapsed >= 1.0 {
                    format!("[e2e] 标引批次 {}/{} 完成（{:.1}s）", done, total, elapsed)
                } else {
                    format!("[e2e] 标引批次 {}/{} 完成（缓存）", done, total)
                };
                println!("{}", msg);
            },
        )
        .expect("标引失败");

        // 4. 收尾
        let final_clauses = annotate::finalize(&clauses, &annotations);
        let ok = final_clauses
            .iter()
            .filter(|c| c["_annotation_status"] == "ok")
            .count();
        println!("[e2e] {} 条款标引完成，{} 条有效", final_clauses.len(), ok);
        for c in final_clauses.iter().take(8) {
            println!(
                "[e2e]   {} | {} | testable={} | item={:?}",
                c["clause_id"],
                c["requirement_type"],
                c["is_testable_item"],
                c.pointer("/test_requirement/item_name")
                    .and_then(|v| v.as_str()),
            );
        }
        assert!(ok >= 10, "标引失败过多: {} / {}", ok, final_clauses.len());
    }

    /// 端到端（含落库）：真实项目 + 真实 LLM + 临时 DB
    /// 走完整 run_standard_job_core：parse → meta（LLM 编号/名称）→ annotate → embed → 写 standards/clauses → 领域分类
    #[test]
    #[ignore = "需要本地 LLM 服务，手动运行: cargo test -- --ignored"]
    fn test_run_job_full_persistence() {
        let home = std::env::var("HOME").unwrap_or_default();
        let root = Path::new(&home).join(".TraceView");
        let project = std::fs::read_dir(&root)
            .ok()
            .and_then(|entries| {
                entries.flatten().map(|e| e.path()).find(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().contains("科技图书内容对象交互应用要求"))
                        .unwrap_or(false)
                })
            })
            .expect("测试项目不存在");

        // 临时 DB（完整 v0→v5 迁移）
        let tmp_db = std::env::temp_dir().join(format!("tracelink_e2e_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp_db);
        let conn = rusqlite::Connection::open(&tmp_db).unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();

        // 复制真实应用的 LLM 设置（含 embedding 模型），与线上一致
        let real_db = crate::paths::default_db_path().unwrap_or_default();
        if real_db.exists() {
            if let Ok(rc) = rusqlite::Connection::open(&real_db) {
                if let Ok(raw) = rc.query_row(
                    "SELECT value FROM settings WHERE key='tracelink.llm.settings'",
                    [],
                    |r| r.get::<_, String>(0),
                ) {
                    conn.execute(
                        "INSERT OR REPLACE INTO settings (key, value) VALUES ('tracelink.llm.settings', ?1)",
                        [raw],
                    )
                    .ok();
                }
            }
        }

        let db = DbState {
            conn: std::sync::Arc::new(std::sync::Mutex::new(conn)),
        };

        // 建任务行
        let job_id = "IMP-E2E-TEST";
        db.lock()
            .execute(
                "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
                 VALUES (?1, 'standard', ?2, 'e2e', 'queued', 'overwrite')",
                rusqlite::params![job_id, project.to_string_lossy()],
            )
            .unwrap();

        // 临时数据目录（源文件备份用）
        let data_dir =
            std::env::temp_dir().join(format!("tracelink_e2e_data_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&data_dir);

        // 执行完整任务
        run_standard_job_core(
            &db,
            job_id,
            Some(&data_dir),
            |_job| {},
            |_s, _ids, _e, _sum| {},
        );

        // ---- 验证落库 ----
        let (status, result_id): (String, Option<String>) = db
            .lock()
            .query_row(
                "SELECT status, result_standard_id FROM import_jobs WHERE job_id=?1",
                [job_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        println!(
            "[e2e-db] 任务状态: {} | 标准: {:?} | 错误: {:?}",
            status,
            result_id,
            {
                db.lock()
                    .query_row(
                        "SELECT error FROM import_jobs WHERE job_id=?1",
                        [job_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .ok()
                    .flatten()
            }
        );
        assert_eq!(status, "completed", "任务未完成");
        let std_id = result_id.expect("result_standard_id 应有值");

        let (std_no, std_name): (String, String) = db
            .lock()
            .query_row(
                "SELECT standard_no, standard_name FROM standards WHERE standard_id=?1",
                [&std_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        println!("[e2e-db] 标准: {} | {}", std_no, std_name);

        let clause_count: i64 = db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM clauses WHERE standard_id=?1",
                [&std_id],
                |r| r.get(0),
            )
            .unwrap();
        println!("[e2e-db] 条款数: {}", clause_count);
        assert!(clause_count >= 40, "条款数异常: {}", clause_count);

        let done_batches: i64 = db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM import_job_batches WHERE job_id=?1 AND status='done'",
                [job_id],
                |r| r.get(0),
            )
            .unwrap();
        println!("[e2e-db] 完成批次: {}", done_batches);
        assert!(done_batches >= 5);

        // 源文件备份
        let backup = data_dir
            .join("files")
            .join("std")
            .join(&std_id)
            .join("traceview_source.json");
        println!("[e2e-db] 源文件备份: {}", backup.exists());

        // 清理
        let _ = std::fs::remove_file(&tmp_db);
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    /// 端到端（含落库）：真实报告项目 + 真实 LLM + 临时 DB
    /// 走完整 run_report_job_core：parse → meta（LLM 元数据）→ items（LLM 分片检测项）→ 写 reports/report_items
    #[test]
    #[ignore = "需要本地 LLM 服务，手动运行: cargo test -- --ignored"]
    fn test_run_report_job_full_persistence() {
        let home = std::env::var("HOME").unwrap_or_default();
        let root = Path::new(&home).join(".TraceView");
        // TRACELINK_E2E_PROJECT 可指定具体项目名（如「洛口主变试验报告_6」），默认取无后缀版本
        let want = std::env::var("TRACELINK_E2E_PROJECT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "洛口主变试验报告".into());
        let project = std::fs::read_dir(&root)
            .ok()
            .and_then(|entries| {
                entries.flatten().map(|e| e.path()).find(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy() == want)
                        .unwrap_or(false)
                })
            })
            .unwrap_or_else(|| root.join(&want));
        assert!(project.is_dir(), "测试项目不存在: {}", project.display());

        // 1. 解析
        let parsed = traceview::parse_report(&project).expect("解析失败");
        println!(
            "[e2e-rpt] 解析: {} | {} 页 | {} 字",
            parsed.report_no,
            parsed.page_count,
            parsed.content.chars().count()
        );

        // 临时 DB（完整迁移）
        let tmp_db =
            std::env::temp_dir().join(format!("tracelink_e2e_rpt_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp_db);
        let conn = rusqlite::Connection::open(&tmp_db).unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();

        // 复制真实应用的 LLM 设置（含 embedding 模型），与线上一致
        let real_db = crate::paths::default_db_path().unwrap_or_default();
        if real_db.exists() {
            if let Ok(rc) = rusqlite::Connection::open(&real_db) {
                if let Ok(raw) = rc.query_row(
                    "SELECT value FROM settings WHERE key='tracelink.llm.settings'",
                    [],
                    |r| r.get::<_, String>(0),
                ) {
                    conn.execute(
                        "INSERT OR REPLACE INTO settings (key, value) VALUES ('tracelink.llm.settings', ?1)",
                        [raw],
                    )
                    .ok();
                }
            }
        }

        let db = DbState {
            conn: std::sync::Arc::new(std::sync::Mutex::new(conn)),
        };

        // 建任务行（kind='report'）
        let job_id = "IMP-E2E-RPT-TEST";
        db.lock()
            .execute(
                "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
                 VALUES (?1, 'report', ?2, 'e2e', 'queued', 'overwrite')",
                rusqlite::params![job_id, project.to_string_lossy()],
            )
            .unwrap();

        // 临时数据目录（源文件备份用）
        let data_dir =
            std::env::temp_dir().join(format!("tracelink_e2e_rpt_data_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&data_dir);

        // 执行完整任务
        run_report_job_core(
            &db,
            job_id,
            Some(&data_dir),
            |_job| {},
            |_s, _ids, _e, _sum| {},
        );

        // ---- 验证落库 ----
        let (status, result_id): (String, Option<String>) = db
            .lock()
            .query_row(
                "SELECT status, result_report_id FROM import_jobs WHERE job_id=?1",
                [job_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        println!(
            "[e2e-rpt] 任务状态: {} | 报告: {:?} | 错误: {:?}",
            status,
            result_id,
            db.lock()
                .query_row(
                    "SELECT error FROM import_jobs WHERE job_id=?1",
                    [job_id],
                    |r| r.get::<_, Option<String>>(0),
                )
                .ok()
                .flatten()
        );
        assert_eq!(status, "completed", "任务未完成");
        let rpt_id = result_id.expect("result_report_id 应有值");

        let (rpt_no, product): (String, Option<String>) = db
            .lock()
            .query_row(
                "SELECT report_no, product_name FROM reports WHERE report_id=?1",
                [&rpt_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        println!("[e2e-rpt] 报告: {} | 产品: {:?}", rpt_no, product);

        let item_count: i64 = db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM report_items WHERE report_id=?1",
                [&rpt_id],
                |r| r.get(0),
            )
            .unwrap();
        println!("[e2e-rpt] 检测项数: {}", item_count);
        assert!(item_count >= 5, "检测项数异常: {}", item_count);

        let done_batches: i64 = db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM import_job_batches WHERE job_id=?1 AND status='done'",
                [job_id],
                |r| r.get(0),
            )
            .unwrap();
        println!("[e2e-rpt] 完成批次: {}", done_batches);
        assert!(done_batches >= 2);

        // 源文件备份
        let backup = data_dir
            .join("files")
            .join("rpt")
            .join(&rpt_id)
            .join("traceview_source.json");
        println!("[e2e-rpt] 源文件备份: {}", backup.exists());

        // 清理
        let _ = std::fs::remove_file(&tmp_db);
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    /// 真实库导入（开发工具）：设 TRACELINK_DB 时，对真实库执行报告导入
    /// （与 app 内 start_report_import_job 同一代码路径）。
    /// 用法：TRACELINK_DB="$HOME/.TraceLink/tracelink.db" \
    ///       TRACELINK_E2E_PROJECT="洛口主变试验报告_6" cargo test run_report_job_real_db -- --nocapture
    /// 报告已入库时不重复导入，仅校验完整性（检测项 + 本体标引）。
    #[test]
    fn test_run_report_job_real_db_if_env_set() {
        let db_path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB，跳过真实库报告导入");
                return;
            }
        };
        let home = std::env::var("HOME").unwrap_or_default();
        let root = Path::new(&home).join(".TraceView");
        let want = std::env::var("TRACELINK_E2E_PROJECT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "洛口主变试验报告_6".into());
        let project = root.join(&want);
        assert!(project.is_dir(), "测试项目不存在: {}", project.display());

        let conn = rusqlite::Connection::open(&db_path).expect("无法打开真实 DB");
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .unwrap();
        crate::db::schema::migrate(&conn).expect("真实库迁移失败");
        let db = DbState {
            conn: std::sync::Arc::new(std::sync::Mutex::new(conn)),
        };

        let report_no = want.clone();
        // 已入库 → 仅校验完整性
        let existing: Option<String> = db
            .lock()
            .query_row(
                "SELECT report_id FROM reports WHERE report_no=?1",
                [&report_no],
                |r| r.get(0),
            )
            .ok();
        if let Some(rpt_id) = existing {
            let item_count: i64 = db
                .lock()
                .query_row(
                    "SELECT COUNT(*) FROM report_items WHERE report_id=?1",
                    [&rpt_id],
                    |r| r.get(0),
                )
                .unwrap();
            let onto_count: i64 = db
                .lock()
                .query_row(
                    "SELECT COUNT(*) FROM report_ontology WHERE report_id=?1",
                    [&rpt_id],
                    |r| r.get(0),
                )
                .unwrap();
            println!(
                "[real-rpt] 已入库: {} | 检测项 {} | 本体标引 {}",
                rpt_id, item_count, onto_count
            );
            assert!(item_count >= 5, "检测项数异常: {}", item_count);
            return;
        }

        // 未入库 → 执行导入
        let job_id = format!(
            "IMP-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        db.lock()
            .execute(
                "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status) VALUES (?1,'report',?2,?3,'queued')",
                rusqlite::params![job_id, project.to_string_lossy().as_ref(), want.as_str()],
            )
            .unwrap();
        let data_dir = crate::paths::default_root().unwrap_or_default();
        run_report_job_core(
            &db,
            &job_id,
            Some(&data_dir),
            |_| {},
            |_s, _ids, _e, _sum| {},
        );

        let (status, result_id, err): (String, Option<String>, Option<String>) = db
            .lock()
            .query_row(
                "SELECT status, result_report_id, error FROM import_jobs WHERE job_id=?1",
                [job_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "completed", "任务未完成: {:?}", err);
        let rpt_id = result_id.expect("result_report_id 应有值");
        let item_count: i64 = db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM report_items WHERE report_id=?1",
                [&rpt_id],
                |r| r.get(0),
            )
            .unwrap();
        let onto_count: i64 = db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM report_ontology WHERE report_id=?1",
                [&rpt_id],
                |r| r.get(0),
            )
            .unwrap();
        // item_ontology 无 report_id 列（item_id → report_items.item_id），需经 report_items 关联
        let item_onto_count: i64 = db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM item_ontology io
                 JOIN report_items ri ON io.item_id = ri.item_id
                 WHERE ri.report_id=?1",
                [&rpt_id],
                |r| r.get(0),
            )
            .unwrap();
        println!(
            "[real-rpt] 导入成功: {} | 检测项 {} | 本体标引 {} | 检测项本体 {}",
            rpt_id, item_count, onto_count, item_onto_count
        );
        assert!(item_count >= 5, "检测项数异常: {}", item_count);
    }

    /// 端到端：报告类项目在标准导入预检中被识别为 is_report（真实 DB + 真实项目）
    #[test]
    fn test_is_report_project_real() {
        let home = std::env::var("HOME").unwrap_or_default();
        let real_db = crate::paths::default_db_path().unwrap_or_default();
        if !real_db.exists() {
            eprintln!("skip: 真实 DB 不存在");
            return;
        }
        let conn = match rusqlite::Connection::open(&real_db) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("skip: 无法打开真实 DB: {}", e);
                return;
            }
        };
        let root = Path::new(&home).join(".TraceView");
        let find = |pred: fn(&str) -> bool| {
            std::fs::read_dir(&root).ok().and_then(|entries| {
                entries.flatten().map(|e| e.path()).find(|p| {
                    p.file_name()
                        .map(|n| pred(&n.to_string_lossy()))
                        .unwrap_or(false)
                })
            })
        };
        // 报告项目（项目名含"报告"）→ 应识别为报告类
        if let Some(project) = find(|n| n.contains("洛口主变试验报告")) {
            assert!(
                is_report_project(&conn, &project),
                "报告项目应被识别为报告类"
            );
            println!("[e2e-rpt-kind] 报告项目识别 OK: {}", project.display());
        } else {
            eprintln!("skip: 报告测试项目不存在");
        }
        // 标准项目（项目名/根标题不含"报告"，且无报告任务）→ 不应识别为报告类
        if let Some(project) = find(|n| n.contains("科技图书内容对象交互应用要求")) {
            assert!(
                !is_report_project(&conn, &project),
                "标准项目不应被识别为报告类"
            );
            println!("[e2e-rpt-kind] 标准项目识别 OK: {}", project.display());
        } else {
            eprintln!("skip: 标准测试项目不存在");
        }
    }

    /// save_report_to_db：覆盖导入已有报告不得级联删除其对齐会话（INSERT OR REPLACE 会）
    #[test]
    fn test_save_report_to_db_upsert_keeps_sessions() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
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

        // 覆盖导入（模拟重新导入同一报告）
        let report = json!({
            "report_no": "R1-NEW",
            "test_items": [
                { "item_id": "RI-001", "name": "绝缘电阻", "measured_values": [] }
            ]
        });
        save_report_to_db_impl(&mut conn, "r1", &report, "proj1", None).unwrap();

        // 字段已更新
        let no: String = conn
            .query_row(
                "SELECT report_no FROM reports WHERE report_id='r1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(no, "R1-NEW");
        // 会话保留（INSERT OR REPLACE 会级联删除）
        let s: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE alignment_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(s, 1, "session 不得被级联删除");
        // 检测项已写入
        let items: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM report_items WHERE report_id='r1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(items, 1);
    }

    /// 表格章节匹配：数字章节号带 "." 边界，"13" 不得误配 "3"（旧 contains 逻辑会）
    #[test]
    fn test_table_matches_section_numeric_boundary() {
        // 精确匹配
        assert!(table_matches_section("3", "3"));
        // 章节号前缀（带边界）
        assert!(table_matches_section("3.1 绝缘试验", "3"));
        assert!(table_matches_section("3.1 绝缘试验", "3.1"));
        assert!(table_matches_section("3.1.2 细节", "3.1"));
        // 边界：13 ≠ 3（旧 contains 会误配）
        assert!(!table_matches_section("13", "3"));
        assert!(!table_matches_section("13.1 绝缘试验", "3"));
        assert!(!table_matches_section("31", "3"));
        // 非数字回退 contains
        assert!(table_matches_section("附录A 试验", "附录"));
        // 空值
        assert!(!table_matches_section("", "3"));
        assert!(!table_matches_section("3", ""));
    }
}
