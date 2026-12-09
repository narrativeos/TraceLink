// ============================================================================
// 检验方案实例化（P5-C4c，移植自前端 llm/verificationPlan.js）
// ----------------------------------------------------------------------------
// 匹配阶段完成后，为每个 mapping 实例化一个具体的检验方案：
//   1. 加载条款的检验方法模板（clause_check_templates）
//   2. 结合报告项的数据画像
//   3. 生成具体 checks[]（含 spec + executor 选型）
//   4. 写入 verification_plans 表（独立实体，可审计/恢复/复用）
// 执行阶段直接加载 plans 执行，不再临时生成。
// ============================================================================
use rusqlite::Connection;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

static PLAN_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn generate_plan_id() -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let n = PLAN_COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("VP-{:06}-{:03}", ts % 1_000_000, n % 1000)
}

/// 从数据画像补全 spec 模板中的动态字段（filter.dim→in / expect.dim→values）
fn fill_spec_from_profile(spec_template: &Value, data_profile: &Value) -> Option<Value> {
    if spec_template.is_null() {
        return None;
    }
    let mut spec = spec_template.clone();
    let dims = data_profile
        .get("dims")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    // filter.dim → in
    if let Some(filter) = spec.get("filter").and_then(|f| f.as_object()).cloned() {
        if let Some(dim) = filter.get("dim").and_then(|v| v.as_str()) {
            let in_empty = filter
                .get("in")
                .and_then(|v| v.as_array())
                .map(|a| a.is_empty())
                .unwrap_or(true);
            if in_empty {
                if let Some(dim_info) = dims
                    .iter()
                    .find(|d| d.get("key").and_then(|v| v.as_str()) == Some(dim))
                {
                    if let Some(values) = dim_info
                        .get("values")
                        .and_then(|v| v.as_array())
                        .filter(|a| !a.is_empty())
                    {
                        if let Some(obj) = spec.get_mut("filter").and_then(|f| f.as_object_mut()) {
                            obj.insert("in".into(), Value::Array(values.clone()));
                        }
                    }
                }
            }
        }
    }
    // expect.dim → values
    if let Some(expect) = spec.get("expect").and_then(|f| f.as_object()).cloned() {
        if let Some(dim) = expect.get("dim").and_then(|v| v.as_str()) {
            let values_empty = expect
                .get("values")
                .and_then(|v| v.as_array())
                .map(|a| a.is_empty())
                .unwrap_or(true);
            if values_empty {
                if let Some(dim_info) = dims
                    .iter()
                    .find(|d| d.get("key").and_then(|v| v.as_str()) == Some(dim))
                {
                    if let Some(values) = dim_info
                        .get("values")
                        .and_then(|v| v.as_array())
                        .filter(|a| !a.is_empty())
                    {
                        if let Some(obj) = spec.get_mut("expect").and_then(|f| f.as_object_mut()) {
                            obj.insert("values".into(), Value::Array(values.clone()));
                        }
                    }
                }
            }
        }
    }
    Some(spec)
}

/// 为单个 mapping 实例化检验方案（与前端 instantiatePlan 一致）
pub fn instantiate_plan(
    conn: &Connection,
    session_id: &str,
    standard: &Value,
    clause: &Value,
    item: &Value,
    mapping_key: &str,
) -> Value {
    let data_profile = super::check_plan::profile_item(item);
    let std_id = standard
        .get("standard_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let clause_id = clause
        .get("clause_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let templates =
        crate::db::standards::get_check_templates_conn(conn, std_id, clause_id).unwrap_or_default();

    let mut checks: Vec<Value> = Vec::new();
    let mut plan_source: &str;
    if !templates.is_empty() {
        plan_source = "template";
        for (i, tpl) in templates.iter().enumerate() {
            let spec = tpl
                .get("spec_template")
                .and_then(|s| fill_spec_from_profile(s, &data_profile));
            let executor = if spec.is_some() {
                if tpl.get("executor_hint").and_then(|v| v.as_str()) == Some("llm") {
                    "llm"
                } else {
                    "auto"
                }
            } else {
                "llm"
            };
            checks.push(json!({
                "id": format!("CK-{:02}", i + 1),
                "check_type": tpl.get("check_type").cloned().unwrap_or(Value::Null),
                "limit_text": tpl.get("limit_text").cloned().unwrap_or(Value::Null),
                "spec": spec,
                "executor": executor,
                "row_refs": null
            }));
        }
    } else {
        plan_source = "derived";
        let tr = clause
            .get("test_requirement")
            .cloned()
            .unwrap_or(Value::Null);
        let role = clause
            .get("clause_role")
            .and_then(|v| v.as_str())
            .unwrap_or("general");
        let content = clause.get("content").and_then(|v| v.as_str()).unwrap_or("");
        let title = clause.get("title").and_then(|v| v.as_str()).unwrap_or("");
        if role == "criterion" || role == "general" {
            if !tr.is_null() {
                if let Some(limits) = tr.get("limits").and_then(|v| v.as_array()) {
                    for (i, lim) in limits.iter().enumerate() {
                        checks.push(json!({
                            "id": format!("CK-{:02}", i + 1),
                            "check_type": "限值比对",
                            "limit_text": lim.get("accept_criteria").and_then(|v| v.as_str()).unwrap_or(""),
                            "spec": null,
                            "executor": "llm",
                            "row_refs": null
                        }));
                    }
                }
            }
            if checks.is_empty() && !content.trim().is_empty() {
                checks.push(json!({
                    "id": "CK-01", "check_type": "限值比对",
                    "limit_text": &content[..content.char_indices().nth(200).map(|(i, _)| i).unwrap_or(content.len())],
                    "spec": null, "executor": "llm", "row_refs": null
                }));
            }
        } else if role == "method" {
            let method_ref = tr
                .get("test_method_ref")
                .and_then(|v| v.as_str())
                .unwrap_or(
                    &content[..content
                        .char_indices()
                        .nth(200)
                        .map(|(i, _)| i)
                        .unwrap_or(content.len())],
                );
            checks.push(json!({
                "id": "CK-01", "check_type": "方法检查",
                "limit_text": method_ref, "spec": null, "executor": "llm", "row_refs": null
            }));
        }
        // 兜底：无任何 check 时生成一个通用检查
        let skip_fallback = matches!(
            role,
            "subject" | "reference" | "definition" | "reporting" | "procedure"
        );
        if checks.is_empty() && !skip_fallback {
            let limit = if !content.trim().is_empty() {
                &content[..content
                    .char_indices()
                    .nth(200)
                    .map(|(i, _)| i)
                    .unwrap_or(content.len())]
            } else {
                title
            };
            checks.push(json!({
                "id": "CK-01", "check_type": "限值比对",
                "limit_text": limit, "spec": null, "executor": "llm", "row_refs": null
            }));
        }
    }

    // grid 表格 → 确定性异常检测（executor='code'，0 LLM）
    let td = item.get("table_data").cloned().unwrap_or(Value::Null);
    if td.get("headers").is_some() && td.get("rows").is_some() {
        let anomalies = super::data_anomaly::detect_grid_anomalies(&td);
        if !anomalies.is_empty() {
            checks.extend(super::data_anomaly::anomalies_to_checks(&anomalies));
            if plan_source == "derived" {
                plan_source = "hybrid";
            }
        }
    }

    let plan_type = if clause
        .get("_isChapterVirtual")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        "chapter"
    } else {
        "clause"
    };
    json!({
        "plan_id": generate_plan_id(),
        "session_id": session_id,
        "standard_id": std_id,
        "clause_id": clause_id,
        "item_id": item.get("item_id").cloned().unwrap_or(Value::Null),
        "mapping_key": mapping_key,
        "plan_type": plan_type,
        "checks": serde_json::to_string(&checks).unwrap_or_else(|_| "[]".into()),
        "status": "pending",
        "result": null,
        "evidence": null,
        "plan_source": plan_source,
        "data_profile": data_profile
    })
}

/// 写入检验方案（conn 版，供编排层使用）
fn save_verification_plans_conn(conn: &Connection, plans: &[Value]) -> Result<usize, String> {
    for plan in plans {
        conn.execute(
            "INSERT OR REPLACE INTO verification_plans (plan_id, session_id, standard_id, clause_id, item_id, mapping_key, plan_type, checks, status, result, evidence, plan_source, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, datetime('now'))",
            rusqlite::params![
                plan.get("plan_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("session_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("standard_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("item_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("mapping_key").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("plan_type").and_then(|v| v.as_str()).unwrap_or("clause"),
                plan.get("checks").and_then(|v| v.as_str()).unwrap_or("[]"),
                plan.get("status").and_then(|v| v.as_str()).unwrap_or("pending"),
                plan.get("result").and_then(|v| v.as_str()),
                plan.get("evidence").and_then(|v| v.as_str()),
                plan.get("plan_source").and_then(|v| v.as_str()).unwrap_or("template"),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(plans.len())
}

/// 删除某会话的所有检验方案（conn 版）
fn delete_verification_plans_conn(conn: &Connection, session_id: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM verification_plans WHERE session_id = ?1",
        rusqlite::params![session_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 批量实例化：为所有 mappings 生成检验方案并持久化（与前端 instantiatePlans 一致）
pub fn instantiate_plans(
    conn: &Connection,
    session_id: &str,
    mappings: &[Value],
    standards: &[Value],
    report: &Value,
) -> Vec<Value> {
    use std::collections::HashMap;
    let std_by_id: HashMap<&str, &Value> = standards
        .iter()
        .filter_map(|s| {
            s.get("standard_id")
                .and_then(|v| v.as_str())
                .map(|id| (id, s))
        })
        .collect();
    let item_by_id: HashMap<&str, &Value> = report
        .get("test_items")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("item_id").and_then(|v| v.as_str()).map(|id| (id, t)))
                .collect()
        })
        .unwrap_or_default();
    // clause 索引：standard_id#clause_id → clause（含虚拟章节 CH:<id>）
    let mut clause_by_key: HashMap<String, Value> = HashMap::new();
    for s in standards {
        let sid = s.get("standard_id").and_then(|v| v.as_str()).unwrap_or("");
        for c in s
            .get("clauses")
            .and_then(|v| v.as_array())
            .unwrap_or(&Vec::new())
        {
            let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            clause_by_key.insert(format!("{}#{}", sid, cid), c.clone());
        }
        for ch in s
            .get("chapters")
            .and_then(|v| v.as_array())
            .unwrap_or(&Vec::new())
        {
            let ch_id = ch.get("chapterId").and_then(|v| v.as_str()).unwrap_or("");
            let vcid = format!("CH:{}", ch_id);
            let key = format!("{}#{}", sid, vcid);
            clause_by_key.entry(key).or_insert_with(|| {
                json!({
                    "clause_id": vcid,
                    "title": ch.get("title").and_then(|v| v.as_str()).unwrap_or(ch_id),
                    "_isChapterVirtual": true
                })
            });
        }
    }

    let mut plans = Vec::new();
    for m in mappings {
        let std_ref = m.get("standard_ref").cloned().unwrap_or(Value::Null);
        let rep_ref = m.get("report_ref").cloned().unwrap_or(Value::Null);
        let sid = std_ref
            .get("standard_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let cid = std_ref
            .get("clause_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let iid = rep_ref
            .get("item_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let (Some(standard), Some(clause), Some(item)) = (
            std_by_id.get(sid),
            clause_by_key.get(&format!("{}#{}", sid, cid)),
            item_by_id.get(iid),
        ) else {
            continue;
        };
        let mapping_key = format!("{}#{}", sid, cid);
        let plan = instantiate_plan(conn, session_id, standard, clause, item, &mapping_key);
        plans.push(plan);
    }

    if !plans.is_empty() {
        let _ = delete_verification_plans_conn(conn, session_id);
        let _ = save_verification_plans_conn(conn, &plans);
    }
    plans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE verification_plans (
                plan_id TEXT PRIMARY KEY, session_id TEXT, standard_id TEXT, clause_id TEXT,
                item_id TEXT, mapping_key TEXT, plan_type TEXT, checks TEXT, status TEXT,
                result TEXT, evidence TEXT, plan_source TEXT, created_at TEXT, updated_at TEXT
            );
            CREATE TABLE clause_check_templates (
                standard_id TEXT, clause_id TEXT, check_index INTEGER, check_type TEXT,
                limit_text TEXT, spec_template TEXT, executor_hint TEXT, source TEXT, jdm TEXT
            );",
        )
        .unwrap();
        conn
    }

    #[test]
    fn fill_spec_from_profile_fills_filter_in() {
        let spec = json!({"filter": {"dim": "phase"}, "expect": {"dim": "phase"}});
        let profile = json!({"dims": [{"key": "phase", "values": ["A", "B", "C"]}]});
        let out = fill_spec_from_profile(&spec, &profile).unwrap();
        assert_eq!(out["filter"]["in"], json!(["A", "B", "C"]));
        assert_eq!(out["expect"]["values"], json!(["A", "B", "C"]));
    }

    #[test]
    fn instantiate_plan_derived_limit() {
        let conn = empty_db();
        let standard = json!({"standard_id": "s1"});
        let clause = json!({
            "clause_id": "5.1", "clause_role": "criterion",
            "test_requirement": {"limits": [{"accept_criteria": "≥1000MΩ"}]}
        });
        let item = json!({"item_id": "i1", "name": "绝缘电阻"});
        let plan = instantiate_plan(&conn, "sess", &standard, &clause, &item, "s1#5.1");
        assert_eq!(plan["plan_source"], "derived");
        let checks: Vec<Value> = serde_json::from_str(plan["checks"].as_str().unwrap()).unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0]["check_type"], "限值比对");
        assert_eq!(checks[0]["executor"], "llm");
    }

    #[test]
    fn instantiate_plan_grid_hybrid() {
        let conn = empty_db();
        let standard = json!({"standard_id": "s1"});
        let clause =
            json!({"clause_id": "5.1", "clause_role": "criterion", "content": "绝缘电阻应合格"});
        let item = json!({
            "item_id": "i1", "name": "绝缘",
            "table_data": {"headers": ["A相", "B相"], "rows": [["100", "200"]]}
        });
        let plan = instantiate_plan(&conn, "sess", &standard, &clause, &item, "s1#5.1");
        assert_eq!(plan["plan_source"], "hybrid");
        let checks: Vec<Value> = serde_json::from_str(plan["checks"].as_str().unwrap()).unwrap();
        assert!(checks
            .iter()
            .any(|c| c["check_type"] == "数据异常" && c["executor"] == "code"));
    }

    #[test]
    fn instantiate_plans_persists_and_virtual_chapter() {
        let conn = empty_db();
        let standards = vec![json!({
            "standard_id": "s1",
            "clauses": [{"clause_id": "5.1", "clause_role": "criterion", "content": "x"}],
            "chapters": [{"chapterId": "5", "title": "试验"}]
        })];
        let report = json!({"test_items": [{"item_id": "i1", "name": "n"}]});
        let mappings = vec![
            json!({"standard_ref": {"standard_id": "s1", "clause_id": "5.1"}, "report_ref": {"item_id": "i1"}}),
            json!({"standard_ref": {"standard_id": "s1", "clause_id": "CH:5"}, "report_ref": {"item_id": "i1"}}),
        ];
        let plans = instantiate_plans(&conn, "sess", &mappings, &standards, &report);
        assert_eq!(plans.len(), 2);
        // 虚拟章节 → plan_type=chapter
        assert!(plans.iter().any(|p| p["plan_type"] == "chapter"));
        // 持久化
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM verification_plans WHERE session_id='sess'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 2);
    }
}
