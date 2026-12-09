// ============================================================================
// 求值编排：候选值 × JDM 决策表 → 判定结果（Tauri 命令）
// ----------------------------------------------------------------------------
// 流程：
//   1. features::compute_features —— 按 spec 结构参数从扁平表格提取候选判定值
//   2. 每个候选 → JDM 上下文 {val, unit_ok, missing} → zen 求值 → verdict
//   3. 最差原则选行（fail 优先；fail 取超最多；pass 取最贴近限值，与 JS 同口径）
//   4. 组装 detail / computed / completeness（展示信息在 Rust 侧生成，判定语义全在 JDM）
// ============================================================================
use serde::Deserialize;
use serde_json::{json, Value};

use super::compile::compile_check_spec;
use super::features::{compute_features, Cand, FlatTable};

/// 求值结果（与前端 checkTable 返回结构对齐，JS 侧零适配）
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalOutcome {
    /// false = 执行器不介入（定位歧义/单位不可比/缺结构参数）→ JS 侧降级 LLM 执行器
    pub confidence: bool,
    pub verdict: Option<String>,
    pub worst: Option<Value>,
    pub detail: String,
    pub computed: Option<Value>,
    pub completeness: Option<Value>,
}

#[derive(Debug, Deserialize)]
pub struct EvaluateArgs {
    /// JDM 决策表 JSON（模板携带；缺失时按 spec 现场编译）
    pub jdm: Option<String>,
    /// CheckSpec（结构参数：scope/filter/group_by/derive/expect + 限值）
    pub spec: Value,
    /// 统一扁平表格
    pub table: FlatTable,
}

/// 判定值 vs 限值的余量（最差行选择用；限值取 spec 原始值，口径与 JS 一致）
fn margin_of(spec: &Value, val: f64) -> f64 {
    match spec.get("op").and_then(|v| v.as_str()).unwrap_or("") {
        "range" => {
            let min = spec.get("min").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let max = spec.get("max").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let edge = if val - min <= max - val { min } else { max };
            if edge != 0.0 {
                (val - edge).abs() / edge.abs()
            } else {
                f64::INFINITY
            }
        }
        _ => {
            let limit = spec.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0);
            if limit != 0.0 {
                (val - limit).abs() / limit.abs()
            } else {
                f64::INFINITY
            }
        }
    }
}

/// 核心求值（供 Tauri 命令与单元测试共用）。
/// 注意：zen 的 Decision 含 Rc（!Send），必须在 spawn_blocking 线程内用
/// current-thread runtime 同步求值，不能在 async 上下文直接 await。
pub fn evaluate_sync(jdm: &str, spec: &Value, table: &FlatTable) -> Result<EvalOutcome, String> {
    let fs = compute_features(spec, table);
    if !fs.confidence {
        return Ok(EvalOutcome {
            confidence: false,
            verdict: None,
            worst: None,
            detail: "code 执行器不介入（定位歧义/单位不可比/缺结构参数）".into(),
            computed: None,
            completeness: (!fs.missing.is_empty()).then(|| json!({ "missing": fs.missing })),
        });
    }
    if fs.candidates.is_empty() {
        // 无数据：pending（数据不全不判）
        return Ok(EvalOutcome {
            confidence: true,
            verdict: Some("pending".into()),
            worst: None,
            detail: fs.prefix,
            computed: None,
            completeness: (!fs.missing.is_empty()).then(|| json!({ "missing": fs.missing })),
        });
    }

    // 编译/加载 JDM 决策（current-thread runtime 内同步求值）
    let content: zen_engine::model::DecisionContent =
        serde_json::from_str(jdm).map_err(|e| format!("JDM 解析失败: {e}"))?;
    let engine = zen_engine::DecisionEngine::default();
    let decision = engine
        .create_decision(std::sync::Arc::new(content))
        .map_err(|e| format!("JDM 决策创建失败: {e:?}"))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;

    // 逐候选求值（微秒级）
    let missing_n = fs.missing.len() as i64;
    let mut results: Vec<(f64, String, &Cand)> = vec![];
    for cand in &fs.candidates {
        let ctx = json!({
            "val": cand.value,
            "unit_ok": true,
            "missing": missing_n,
        });
        let resp = rt
            .block_on(decision.evaluate(ctx.into()))
            .map_err(|e| format!("JDM 求值失败: {e:?}"))?;
        let out = resp.result.to_value();
        let verdict = out
            .get("verdict")
            .and_then(|v| v.as_str())
            .unwrap_or("pending")
            .to_string();
        results.push((margin_of(spec, cand.value), verdict, cand));
    }

    // 最差原则选行：fail 优先；fail 取超最多（margin 大）；非 fail 取最贴近限值（margin 小）
    let mut worst: Option<&(f64, String, &Cand)> = None;
    for r in &results {
        match worst {
            None => worst = Some(r),
            Some(w) => {
                let worse = if r.1 == "fail" && w.1 != "fail" {
                    true
                } else if r.1 != "fail" && w.1 == "fail" {
                    false
                } else if r.1 == "fail" {
                    r.0 > w.0
                } else {
                    r.0 < w.0
                };
                if worse {
                    worst = Some(r);
                }
            }
        }
    }
    let Some((_, verdict, cand)) = worst else {
        return Ok(EvalOutcome {
            confidence: true,
            verdict: Some("pending".into()),
            worst: None,
            detail: fs.prefix,
            computed: None,
            completeness: None,
        });
    };

    // detail 组装（展示口径与 JS 一致）
    let mut detail = format!(
        "{}{}={} vs {}",
        fs.prefix, cand.row, cand.value_str, fs.limit_desc
    );
    if missing_n > 0 {
        // 完备性缺口 → JDM 已判 pending，此处补展示
        detail = format!(
            "{}；完备性缺口：{} 未测",
            detail,
            fs.missing
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("、")
        );
    }

    let mut computed = fs.computed.clone();
    if let Some(obj) = computed.as_object_mut() {
        obj.insert("worst_value".into(), json!(cand.value));
    }

    Ok(EvalOutcome {
        confidence: true,
        verdict: Some(verdict.clone()),
        worst: Some(json!({ "row": cand.row, "value": cand.value_str })),
        detail,
        computed: Some(computed),
        completeness: (!fs.missing.is_empty()).then(|| json!({ "missing": fs.missing })),
    })
}

/// Tauri 命令：执行 zen 规则判定（jdm 缺失时按 spec 现场编译）。
/// zen 求值在 spawn_blocking 线程内同步完成（Decision 为 !Send）。
/// Tauri 命令：编译 CheckSpec → JDM（模板生成 / 运行时缓存用）
/// 供 DB 层（模板生成/回填）直接调用的同步编译入口
pub fn compile_jdm(spec: &Value) -> Result<String, String> {
    compile_check_spec(spec)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/rules/evaluate.rs → impl）----
pub fn compile_check_spec_cmd_impl(
    _db: &crate::db::DbState,
    spec: Value,
) -> Result<String, String> {
    compile_check_spec(&spec)
}
