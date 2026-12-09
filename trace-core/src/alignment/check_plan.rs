// ============================================================================
// 检验方案设计（P5-C3c，阶段②）：mapping → CheckPlan
// ----------------------------------------------------------------------------
// 移植自前端 src/llm/checkPlan.js：
//   a. 数据画像（纯代码）  profile_item（新管线 parse_poco_table / 旧管线 normalize_table）
//   b. 限值解读（LLM）     build_check_plan（structured_call + 保守降级）
//   c. 方案组装（纯代码）  select_executor（spec dry-run 验证）/ resolve_row_refs /
//                          fill_spec_from_profile（模板动态字段补全）
// 表格扁平化 to_flat_table（移植自 utils/zenTable.js，供 zen 规则引擎求值）。
// 注意（语义等价）：JS checkPlanPrompt 对新管线 profile（dims 为字符串数组）会抛
// TypeError 并被 buildCheckPlan catch 降级纯 LLM 方案（af3f00a 引入的潜在 bug）。
// Rust 侧以 Err 复刻该行为（check_plan_prompt 返回 Err → 同样降级路径）。
// ============================================================================
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde_json::{json, Value};

use super::pipeline::PipelineError;
use super::prompts::check_plan_prompt;
use super::schemas::check_plan_llm_schema;
use super::table_norm::apply_filter;
use super::table_norm::{find_row, normalize_table};
use super::table_parse::parse_poco_table;
use crate::import::llm::{judgment_call, LlmSettings};

/// 数据画像（阶段②a，纯代码）：紧凑描述供 LLM 设计 spec + UI 审计展示
///
/// 与 JS profileItem 一致：新管线（table_data）dims 为字符串数组（dimKeys），
/// 旧管线 dims 为 [{key, values}] 对象数组。
pub fn profile_item(item: &Value) -> Value {
    // 新管线：有 table_data 时优先使用标准化表格画像
    if let Some(std) = item
        .get("table_data")
        .and_then(|td| parse_poco_table(Some(td)))
    {
        let dim_keys: Vec<String> = std["dimKeys"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        let measure_keys: Vec<String> = std["measureKeys"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        let rows = std["rows"].as_array().cloned().unwrap_or_default();
        let units: Vec<String> = std
            .get("columns")
            .and_then(|v| v.as_array())
            .map(|cols| {
                let mut seen = Vec::new();
                for c in cols {
                    if let Some(u) = c
                        .get("unit")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        if !seen.contains(&u.to_string()) {
                            seen.push(u.to_string());
                        }
                    }
                }
                seen
            })
            .unwrap_or_default();
        let rows_sample: Vec<String> = rows
            .iter()
            .take(10)
            .map(|r| {
                let dims_part = dim_keys
                    .iter()
                    .map(|d| {
                        let dv = r["dims"]
                            .get(d.as_str())
                            .and_then(|v| v.as_str())
                            .unwrap_or("?");
                        format!("{d}={dv}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let measures_part = measure_keys
                    .iter()
                    .map(|m| {
                        let mv = r["values"]
                            .get(m.as_str())
                            .and_then(|v| v.as_str())
                            .unwrap_or("/");
                        format!("{m}={mv}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{dims_part} | {measures_part}")
            })
            .collect();
        return json!({
            "item_id": item.get("item_id").cloned().unwrap_or(Value::Null),
            "parse": "standard",
            "dims": dim_keys,
            "row_count": rows.len(),
            "units": units,
            "missing": [],
            "measure_keys": measure_keys,
            "rows_sample": rows_sample
        });
    }
    // 旧管线
    let table = normalize_table(item.get("measured_values").unwrap_or(&Value::Array(vec![])));
    let rows = table["rows"].as_array().cloned().unwrap_or_default();
    let rows_sample: Vec<String> = rows
        .iter()
        .take(10)
        .map(|r| {
            let value_str = r.get("valueStr").and_then(|v| v.as_str()).unwrap_or("/");
            let unit = r.get("unit").and_then(|v| v.as_str()).unwrap_or("");
            format!("{}={}{}", r["raw"].as_str().unwrap_or(""), value_str, unit)
        })
        .collect();
    json!({
        "item_id": item.get("item_id").cloned().unwrap_or(Value::Null),
        "parse": table.get("parse").cloned().unwrap_or(Value::Null),
        "dims": table.get("dims").cloned().unwrap_or(Value::Array(vec![])),
        "row_count": rows.len(),
        "units": table.get("units").cloned().unwrap_or(Value::Array(vec![])),
        "missing": table.get("missing").cloned().unwrap_or(Value::Array(vec![])),
        "rows_sample": rows_sample
    })
}

/// 表格扁平化（移植自 utils/zenTable.js）：报告项 → 统一扁平行（zen 规则引擎输入）
pub fn to_flat_table(item: &Value) -> Value {
    // 新管线：标准化表格（多测量列）→ 展平
    if let Some(std) = item
        .get("table_data")
        .and_then(|td| parse_poco_table(Some(td)))
    {
        let rows = std["rows"].as_array().cloned().unwrap_or_default();
        if !rows.is_empty() {
            let dim_keys: Vec<String> = std["dimKeys"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect();
            let measure_keys: Vec<String> = std["measureKeys"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect();
            let mut col_unit: std::collections::HashMap<String, Option<String>> =
                std::collections::HashMap::new();
            if let Some(cols) = std.get("columns").and_then(|v| v.as_array()) {
                for c in cols {
                    let key = c.get("key").and_then(|v| v.as_str()).unwrap_or("");
                    col_unit.insert(
                        key.to_string(),
                        c.get("unit")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                    );
                }
            }
            let mut flat = Vec::new();
            for r in &rows {
                for mk in &measure_keys {
                    let v = r["values"].get(&mk[..]).and_then(|x| x.as_f64());
                    let Some(v) = v.filter(|x| x.is_finite()) else {
                        continue;
                    };
                    let row_label: Vec<String> = dim_keys
                        .iter()
                        .filter_map(|d| {
                            r["dims"]
                                .get(&d[..])
                                .and_then(|x| x.as_str())
                                .filter(|s| !s.is_empty())
                        })
                        .chain(std::iter::once(&mk[..]))
                        .map(|s| s.to_string())
                        .collect();
                    flat.push(json!({
                        "row": row_label.join(" "),
                        "label": mk,
                        "dims": r.get("dims").cloned().unwrap_or(json!({})),
                        "value": v,
                        "unit": col_unit.get(mk).cloned().flatten()
                    }));
                }
            }
            return json!({ "rows": flat });
        }
    }
    // 旧管线：normalizeTable
    let t = normalize_table(item.get("measured_values").unwrap_or(&Value::Array(vec![])));
    let rows = t["rows"].as_array().cloned().unwrap_or_default();
    let flat: Vec<Value> = rows
        .iter()
        .filter(|r| r.get("value").is_some_and(|v| !v.is_null()))
        .map(|r| {
            json!({
                "row": r.get("raw").cloned().unwrap_or(Value::Null),
                "label": r.get("label").cloned().unwrap_or(Value::Null),
                "dims": r.get("dims").cloned().unwrap_or(json!({})),
                "value": r.get("value").cloned().unwrap_or(Value::Null),
                "unit": r.get("unit").and_then(|v| v.as_str()).map(|s| s.to_string())
            })
        })
        .collect();
    json!({ "rows": flat })
}

/// 执行器选型（阶段②c，纯代码）：zen dry-run 有把握 → code，否则 llm
///
/// 方法检查 → llm；携带 JDM → code（运行时 zen 不介入再降级 LLM）；
/// 无 spec → llm；spec 可编译 JDM 且 zen 求值 confidence → code，否则 llm。
pub fn select_executor(check: &Value, item: &Value) -> &'static str {
    if check.get("check_type").and_then(|v| v.as_str()) == Some("方法检查") {
        return "llm";
    }
    if check.get("jdm").is_some_and(|v| !v.is_null()) {
        return "code";
    }
    let Some(spec) = check.get("spec").filter(|v| !v.is_null()) else {
        return "llm";
    };
    // zen dry-run：spec 可编译且求值有把握 → code
    let Ok(jdm) = crate::rules::evaluate::compile_jdm(spec) else {
        return "llm";
    };
    let flat: crate::rules::features::FlatTable =
        serde_json::from_value(to_flat_table(item)).unwrap_or_default();
    match crate::rules::evaluate::evaluate_sync(&jdm, spec, &flat) {
        Ok(o) if o.confidence => "code",
        _ => "llm",
    }
}

/// row_refs 解析（阶段②c，纯代码）：spec 实际参与判定的行（审计用，非 LLM 选行）
pub fn resolve_row_refs(spec: &Value, table: &Value) -> Option<Vec<String>> {
    if spec.is_null() {
        return None;
    }
    let rows = table["rows"].as_array().cloned().unwrap_or_default();
    if spec.get("scope").and_then(|v| v.as_str()) == Some("derived")
        && spec["derive"].get("kind").and_then(|v| v.as_str()) == Some("ratio")
    {
        let derive = &spec["derive"];
        let num = derive.get("num");
        let den = derive.get("den");
        let num_row = find_row(
            &rows,
            num.and_then(|n| n.get("label")).and_then(|v| v.as_str()),
            num.and_then(|n| n.get("time")).and_then(|v| v.as_str()),
        );
        let den_row = find_row(
            &rows,
            den.and_then(|n| n.get("label")).and_then(|v| v.as_str()),
            den.and_then(|n| n.get("time")).and_then(|v| v.as_str()),
        );
        let refs = [
            num_row.and_then(|r| r.get("raw").and_then(|v| v.as_str()).map(|s| s.to_string())),
            den_row.and_then(|r| r.get("raw").and_then(|v| v.as_str()).map(|s| s.to_string())),
        ]
        .into_iter()
        .flatten()
        .collect();
        return Some(refs);
    }
    let filtered: Vec<Value> = rows
        .iter()
        .filter(|r| r.get("value").is_some_and(|v| !v.is_null()))
        .cloned()
        .collect();
    let applied = apply_filter(&filtered, spec.get("filter"));
    if applied.is_empty() {
        None
    } else {
        Some(
            applied
                .iter()
                .filter_map(|r| r.get("raw").and_then(|v| v.as_str()).map(|s| s.to_string()))
                .collect::<Vec<String>>(),
        )
    }
}

/// v20: 从数据画像补全 spec 模板中的动态字段
/// 模板中 filter.in / expect.values 为 null 时，从画像维度值补全
pub fn fill_spec_from_profile(spec_template: &Value, data_profile: &Value) -> Value {
    if spec_template.is_null() {
        return Value::Null;
    }
    let mut spec = spec_template.clone();
    let dims = data_profile
        .get("dims")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    // 补全 filter.in：模板指定了 dim 但 in 为 null → 从画像取该维度的全部值
    let filter_dim = spec
        .get("filter")
        .and_then(|f| f.get("dim"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if let (Some(dim), Some(filter)) = (filter_dim.as_deref(), spec.get_mut("filter")) {
        let need_in = filter.get("in").is_none_or(|v| v.is_null());
        if need_in {
            if let Some(values) = dims
                .iter()
                .find(|d| d.get("key").and_then(|v| v.as_str()) == Some(dim))
                .and_then(|d| d.get("values").and_then(|v| v.as_array()))
                .cloned()
                .filter(|a| !a.is_empty())
            {
                if let Some(obj) = filter.as_object_mut() {
                    obj.insert("in".into(), Value::Array(values));
                }
            }
        }
    }
    // 补全 expect.values：模板指定了 dim 但 values 为空 → 从画像取
    let expect_dim = spec
        .get("expect")
        .and_then(|f| f.get("dim"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if let (Some(dim), Some(expect)) = (expect_dim.as_deref(), spec.get_mut("expect")) {
        let need_values = expect
            .get("values")
            .is_none_or(|v| v.is_null() || v.as_array().is_some_and(|a| a.is_empty()));
        if need_values {
            if let Some(values) = dims
                .iter()
                .find(|d| d.get("key").and_then(|v| v.as_str()) == Some(dim))
                .and_then(|d| d.get("values").and_then(|v| v.as_array()))
                .cloned()
                .filter(|a| !a.is_empty())
            {
                if let Some(obj) = expect.as_object_mut() {
                    obj.insert("values".into(), Value::Array(values));
                }
            }
        }
    }
    spec
}

/// 为单个 mapping 设计检验方案（阶段②，含 LLM 限值解读）。
///
/// 与 JS buildCheckPlan 一致：
///   1. 数据画像
///   2. 优先加载预存模板（跳过 LLM，plan_confidence=high，_source=template）
///   3. 否则 LLM 限值解读（prompt 构造失败 / LLM 失败 → 保守降级纯 LLM 方案）
///   4. 方案组装（CK-NN 编号 + 执行器选型 + row_refs + JDM 编译）
///   5. 有 spec 时缓存模板到 DB（source=runtime）
pub fn build_check_plan(
    conn: &rusqlite::Connection,
    settings: &LlmSettings,
    standard: &Value,
    clause: &Value,
    item: &Value,
    mapping_key: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<Value, PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    let clause_id = clause
        .get("clause_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let std_table = item
        .get("table_data")
        .and_then(|td| parse_poco_table(Some(td)));
    let table = if std_table.is_some() {
        Value::Null
    } else {
        normalize_table(item.get("measured_values").unwrap_or(&Value::Array(vec![])))
    };
    let data_profile = profile_item(item);

    // 1. 优先加载预存检验方案模板（跳过 LLM）
    if let Ok(templates) = crate::db::standards::get_check_templates_conn(
        conn,
        standard
            .get("standard_id")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
        clause_id,
    ) {
        if !templates.is_empty() {
            let checks: Vec<Value> = templates
                .iter()
                .enumerate()
                .map(|(i, tpl)| {
                    let spec = if tpl.get("spec_template").is_some_and(|v| !v.is_null()) {
                        fill_spec_from_profile(tpl.get("spec_template").unwrap(), &data_profile)
                    } else {
                        Value::Null
                    };
                    let jdm = tpl.get("jdm").cloned().unwrap_or(Value::Null);
                    let executor_check = json!({ "spec": spec, "jdm": jdm });
                    json!({
                        "id": format!("CK-{:02}", i + 1),
                        "check_type": tpl.get("check_type").cloned().unwrap_or(Value::Null),
                        "limit_text": tpl.get("limit_text").cloned().unwrap_or(Value::Null),
                        "spec": spec,
                        "jdm": jdm,
                        "executor": select_executor(&executor_check, item),
                        "row_refs": resolve_row_refs(&spec, &table)
                    })
                })
                .collect();
            return Ok(plan_result(
                standard,
                clause_id,
                item,
                mapping_key,
                data_profile,
                checks,
                "high",
                Some("template"),
            ));
        }
    }

    // 2. 限值解读（LLM）：有限值或方法要求时才调用；无 tr 的条款走纯定性
    let tr = clause.get("test_requirement").filter(|v| !v.is_null());
    let mut llm_checks: Vec<Value> = Vec::new();
    let mut plan_confidence = String::from("medium");
    let has_limits_or_method = tr.is_some_and(|tr| {
        tr.get("limits")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
            || tr
                .get("test_method_ref")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.is_empty())
    });
    if tr.is_some() && has_limits_or_method {
        let prompt = check_plan_prompt(standard, clause, item, &data_profile);
        let out = prompt.and_then(|p| judgment_call(settings, &p, check_plan_llm_schema()));
        match out {
            Ok(out) => {
                llm_checks = out
                    .get("checks")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|c| {
                        c.is_object()
                            && c.get("limit_text")
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| !s.is_empty())
                    })
                    .collect();
                plan_confidence = out
                    .get("plan_confidence")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("medium")
                    .to_string();
            }
            Err(e) => {
                // 保守降级：spec 抽取失败（含新管线 profile 的 prompt 构造失败）→ 全部走 LLM 执行器
                crate::import::blog::log(&format!(
                    "[checkPlan] 限值解读失败（{mapping_key}），降级纯 LLM 方案: {e}"
                ));
                if let Some(limits) = tr
                    .and_then(|tr| tr.get("limits"))
                    .and_then(|v| v.as_array())
                {
                    for l in limits {
                        llm_checks.push(json!({
                            "check_type": "限值比对",
                            "limit_text": l.get("accept_criteria").cloned().unwrap_or(Value::Null),
                            "spec": null
                        }));
                    }
                }
                if let Some(method_ref) = tr
                    .and_then(|tr| tr.get("test_method_ref"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    llm_checks.push(json!({
                        "check_type": "方法检查",
                        "limit_text": method_ref,
                        "spec": null
                    }));
                }
                plan_confidence = String::from("low");
            }
        }
    } else if clause
        .get("content")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty())
    {
        // 无结构化限值：优先用概念约束（constrains）的 propertyValue 作限值（P3）
        let constrains: Vec<&Value> = standard
            .get("clauseOnto")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter(|e| {
                        e.get("clauseId").and_then(|v| v.as_str()) == Some(clause_id)
                            && e.get("relation").and_then(|v| v.as_str()) == Some("constrains")
                            && e.get("propertyValue")
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| !s.is_empty())
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !constrains.is_empty() {
            llm_checks = constrains
                .iter()
                .map(|e| {
                    json!({
                        "check_type": "限值比对",
                        "limit_text": format!("{} {} {}", e["conceptName"].as_str().unwrap_or(""), e["propertyName"].as_str().unwrap_or(""), e["propertyValue"].as_str().unwrap_or("")),
                        "spec": null
                    })
                })
                .collect();
            plan_confidence = String::from("medium");
        } else {
            // 无结构化限值：按条款正文定性判断（LLM 执行器）
            let content = clause.get("content").and_then(|v| v.as_str()).unwrap_or("");
            llm_checks = vec![json!({
                "check_type": "限值比对",
                "limit_text": content.chars().take(200).collect::<String>(),
                "spec": null
            })];
            plan_confidence = String::from("low");
        }
    }

    // 3. 方案组装（代码）：执行器选型 + row_refs + JDM 编译
    let checks: Vec<Value> = llm_checks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let spec = c.get("spec").cloned().unwrap_or(Value::Null);
            let mut check = json!({
                "id": format!("CK-{:02}", i + 1),
                "check_type": c.get("check_type").cloned().unwrap_or(Value::Null),
                "limit_text": c.get("limit_text").cloned().unwrap_or(Value::Null),
                "spec": spec,
                "jdm": null,
                "executor": select_executor(c, item),
                "row_refs": resolve_row_refs(&spec, &table)
            });
            // v33: 编译 JDM 决策表（Zen 规则引擎）——spec 可编译时携带
            if !spec.is_null() && check["check_type"].as_str() == Some("限值比对") {
                if let Ok(jdm) = crate::rules::evaluate::compile_jdm(&spec) {
                    check["jdm"] = Value::String(jdm);
                    check["executor"] = Value::String("code".into());
                }
            }
            check
        })
        .collect();

    // 4. LLM 生成成功后缓存到 DB（下次同条款直接复用）
    if checks
        .iter()
        .any(|c| c.get("spec").is_some_and(|v| !v.is_null()))
    {
        let templates: Vec<Value> = checks
            .iter()
            .map(|c| {
                json!({
                    "check_type": c.get("check_type").cloned().unwrap_or(Value::Null),
                    "limit_text": c.get("limit_text").cloned().unwrap_or(Value::Null),
                    "spec_template": c.get("spec").cloned().unwrap_or(Value::Null),
                    "jdm": c.get("jdm").cloned().unwrap_or(Value::Null),
                    "executor_hint": if c.get("executor").and_then(|v| v.as_str()) == Some("code") { "auto" } else { "llm" }
                })
            })
            .collect();
        let _ = crate::db::standards::save_check_templates_conn(
            conn,
            standard
                .get("standard_id")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            clause_id,
            &templates,
            "runtime",
        );
    }

    Ok(plan_result(
        standard,
        clause_id,
        item,
        mapping_key,
        data_profile,
        checks,
        &plan_confidence,
        None,
    ))
}

/// 组装 CheckPlan 返回结构（模板路径 / LLM 路径共用）
#[allow(clippy::too_many_arguments)]
fn plan_result(
    standard: &Value,
    clause_id: &str,
    item: &Value,
    mapping_key: &str,
    data_profile: Value,
    checks: Vec<Value>,
    plan_confidence: &str,
    source: Option<&str>,
) -> Value {
    let report_ref = item
        .get("section_ref")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| {
            format!(
                "报告 {} 节{}",
                s,
                item.get("page_no")
                    .and_then(|v| v.as_u64())
                    .map(|p| format!(" P.{p}"))
                    .unwrap_or_default()
            )
        });
    let mut plan = json!({
        "mapping_key": mapping_key,
        "standard_ref": format!("{} {}", standard.get("standard_no").and_then(|v| v.as_str()).unwrap_or(""), clause_id),
        "report_ref": report_ref,
        "item_id": item.get("item_id").cloned().unwrap_or(Value::Null),
        "data_profile": data_profile,
        "checks": checks,
        "plan_confidence": plan_confidence
    });
    if let Some(s) = source {
        plan["_source"] = Value::String(s.to_string());
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // ---- 真实数据夹具（与 test-checkplan.mjs 同源）----
    fn ri001() -> Value {
        let taps: [[f64; 3]; 17] = [
            [0.3523, 0.3533, 0.3554],
            [0.3464, 0.3476, 0.3493],
            [0.3388, 0.3399, 0.3418],
            [0.3325, 0.3339, 0.3357],
            [0.3254, 0.3265, 0.3281],
            [0.3190, 0.3203, 0.3218],
            [0.3120, 0.3130, 0.3147],
            [0.3055, 0.3071, 0.3085],
            [0.2960, 0.2968, 0.2977],
            [0.3033, 0.3051, 0.3069],
            [0.3105, 0.3122, 0.3142],
            [0.3168, 0.3187, 0.3207],
            [0.3244, 0.3259, 0.3278],
            [0.3305, 0.3323, 0.3342],
            [0.3382, 0.3397, 0.3418],
            [0.3444, 0.3464, 0.3481],
            [0.3520, 0.3535, 0.3553],
        ];
        let phases = ["A", "B", "C"];
        let mut arr = Vec::new();
        for (i, v) in taps.iter().enumerate() {
            for (j, x) in v.iter().enumerate() {
                arr.push(json!({
                    "param": format!("高压侧 分接{} {}-0", i + 1, phases[j]),
                    "unit": "Ω",
                    "value": format!("{x}")
                }));
            }
        }
        arr.push(json!({ "param": "低压侧 a-b", "unit": "Ω", "value": "0.005890" }));
        arr.push(json!({ "param": "低压侧 b-c", "unit": "Ω", "value": "0.005896" }));
        arr.push(json!({ "param": "低压侧 c-a", "unit": "Ω", "value": "0.005910" }));
        Value::Array(arr)
    }

    fn ri003() -> Value {
        json!([
            { "param": "绝缘电阻15s", "unit": "GΩ", "value": "11.34" },
            { "param": "绝缘电阻60s", "unit": "GΩ", "value": "16.80" },
            { "param": "绝缘电阻10min", "unit": "GΩ", "value": "/" },
            { "param": "吸收比R60s/R15s", "unit": null, "value": "1.48" },
            { "param": "极化指数R10min/R1min", "unit": null, "value": "/" }
        ])
    }

    fn item(id: &str, values: Value) -> Value {
        json!({ "item_id": id, "name": id, "measured_values": values })
    }

    #[test]
    fn profile_item_legacy_pipeline() {
        let p = profile_item(&item("RI-001", ri001()));
        assert_eq!(p["parse"], "rule");
        assert_eq!(p["row_count"], 54);
        let dim_keys: Vec<String> = p["dims"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["key"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(dim_keys, vec!["side", "tap", "phase"]);
        assert_eq!(p["units"], json!(["Ω"]));
        assert_eq!(p["rows_sample"].as_array().unwrap().len(), 10);
        assert_eq!(p["rows_sample"][0], "高压侧 分接1 A-0=0.3523Ω");
    }

    #[test]
    fn profile_item_missing() {
        let p = profile_item(&item("RI-003", ri003()));
        assert_eq!(
            p["missing"],
            json!(["绝缘电阻10min", "极化指数R10min/R1min"])
        );
    }

    fn dc_spec() -> Value {
        json!({
            "op": "<=", "value": 2, "unit": "%", "scope": "group", "group_by": ["tap"],
            "derive": { "kind": "phase_spread_pct" }, "filter": { "dim": "side", "in": ["高压侧"] }
        })
    }

    #[test]
    fn select_executor_dry_run() {
        let i001 = item("RI-001", ri001());
        let i003 = item("RI-003", ri003());
        assert_eq!(
            select_executor(
                &json!({ "check_type": "限值比对", "spec": dc_spec() }),
                &i001
            ),
            "code"
        );
        assert_eq!(
            select_executor(&json!({ "check_type": "限值比对", "spec": null }), &i001),
            "llm"
        );
        assert_eq!(
            select_executor(&json!({ "check_type": "方法检查", "spec": null }), &i001),
            "llm"
        );
        // spec 单位/维度不匹配 → zen dry-run 无把握 → llm
        let bad = json!({ "check_type": "限值比对", "spec": { "op": "<=", "value": 2, "unit": "%", "scope": "single", "filter": { "dim": "time", "in": ["15s"] } } });
        assert_eq!(select_executor(&bad, &i003), "llm");
    }

    #[test]
    fn resolve_row_refs_cases() {
        let t001 = normalize_table(&ri001());
        let t003 = normalize_table(&ri003());
        // ratio：num/den 行定位
        let ratio = json!({ "scope": "derived", "derive": { "kind": "ratio", "num": { "label": "绝缘电阻", "time": "60s" }, "den": { "label": "绝缘电阻", "time": "15s" } } });
        assert_eq!(
            resolve_row_refs(&ratio, &t003),
            Some(vec!["绝缘电阻60s".to_string(), "绝缘电阻15s".to_string()])
        );
        // filter 行数
        assert_eq!(resolve_row_refs(&dc_spec(), &t001).unwrap().len(), 51);
        // 无 spec
        assert_eq!(resolve_row_refs(&Value::Null, &t001), None);
    }

    #[test]
    fn fill_spec_from_profile_fills_in_and_values() {
        let profile = json!({ "dims": [ { "key": "tap", "values": ["1", "2", "3"] } ] });
        // filter.in 补全
        let spec = json!({ "filter": { "dim": "tap", "in": null } });
        let out = fill_spec_from_profile(&spec, &profile);
        assert_eq!(out["filter"]["in"], json!(["1", "2", "3"]));
        // expect.values 补全
        let spec2 = json!({ "expect": { "dim": "tap", "values": [] } });
        let out2 = fill_spec_from_profile(&spec2, &profile);
        assert_eq!(out2["expect"]["values"], json!(["1", "2", "3"]));
        // 无 dim 不补全
        let spec3 = json!({ "filter": { "dim": "phase", "in": null } });
        let out3 = fill_spec_from_profile(&spec3, &profile);
        assert!(out3["filter"].get("in").is_none_or(|v| v.is_null()));
    }

    #[test]
    fn to_flat_table_legacy_pipeline() {
        let it = item("RI-003", ri003());
        let flat = to_flat_table(&it);
        let rows = flat["rows"].as_array().unwrap();
        // 3 个有效值（15s/60s/吸收比），2 个 "/" 被过滤
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["row"], "绝缘电阻15s");
        assert_eq!(rows[0]["value"], 11.34);
        assert_eq!(rows[0]["unit"], "GΩ");
    }
}
