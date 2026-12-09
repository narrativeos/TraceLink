// ============================================================================
// 数值复核（P5-C2d，确定性代码层，纯函数）
// ----------------------------------------------------------------------------
// 移植自前端 llm/verify.js verifyCheck（语义逐行对齐，镜像 tests/test-verify.mjs）。
// LLM 做数值比较会产生算术错误（假红/漏红）。本模块在「有把握」时
// （单值、算子明确、单位一致）用代码重算 实测值 vs 限值，否则静默不介入。
// 介入原则——绝不直接断言红/绿，只把不确定判定降级为待核验：
//   LLM fail 但代码判未超/临界 → 降级 pending（黄灯「待核验」，去假红）
//   LLM pass 但代码判超        → 保留 pass 但标 numeric_warning（矩阵黄灯「待复核」，防漏红）
//   LLM borderline 但代码判明确合规 → 恢复 pass（去假黄）
// 复核说明写入 note（随 check_results 持久化，UI 校验明细可见）。
// ============================================================================
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

/// 算子识别（按「不/应/得」否定式优先，避免「不应大于」被「大于」抢先匹配）
static OPERATORS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(r"不应大于|不应超过|不得超过|不超过|不大于|不高于|≤|<=|＜=|＜＝").unwrap(),
            "<=",
        ),
        (
            Regex::new(r"不应小于|不应低于|不得低于|不低于|不小于|不得小于|≥|>=|＞=|＞＝").unwrap(),
            ">=",
        ),
        (Regex::new(r"大于|超过|高于|超出|＞|>").unwrap(), ">"),
        (Regex::new(r"小于|低于|＜|<").unwrap(), "<"),
    ]
});

static NUMBER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-?\d+(?:\.\d+)?").unwrap());
static UNIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-?\d+(?:\.\d+)?\s*([A-Za-z%Ω℃°]*)").unwrap());

fn match_operator(s: &str) -> Option<&'static str> {
    for (re, op) in OPERATORS.iter() {
        if re.is_match(s) {
            return Some(op);
        }
    }
    None
}

fn count_numbers(s: &str) -> usize {
    NUMBER_RE.find_iter(s).count()
}

fn first_number(s: &str) -> Option<f64> {
    NUMBER_RE
        .find(s)
        .and_then(|m| m.as_str().parse::<f64>().ok())
}

/// 数字后的单位（一致性校验用）：「2%」→ "%"、「10000MΩ」→ "MΩ"、「65K」→ "K"、「1.8」→ ""
fn unit_after_number(s: &str) -> String {
    UNIT_RE
        .captures(s)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

/// JS `String(v)` 语义（measured 值字符串化；对象/数组按 JS 默认转换）
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_string(),
        Value::Object(_) => "[object Object]".to_string(),
        Value::Array(arr) => arr.iter().map(js_string).collect::<Vec<_>>().join(","),
    }
}

/// JS `String(check.limit || "")` 语义（falsy：null/undefined/0/""/false → ""）
fn limit_to_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => {
            if n.as_f64() == Some(0.0) {
                String::new()
            } else {
                n.to_string()
            }
        }
        Some(Value::Bool(b)) => {
            if *b {
                "true".to_string()
            } else {
                String::new()
            }
        }
        Some(other) => js_string(other),
    }
}

/// 从 measured（{参数: 值} 记录）中挑出参与判定的值：
/// 单值直接取；多值时取「单位与限值一致且为单数值」的唯一候选，否则放弃复核
fn pick_measured_value(measured: Option<&Value>, limit_unit: &str) -> Option<String> {
    let obj = measured?;
    let entries: Vec<&Value> = match obj {
        Value::Object(m) => m.values().collect(),
        Value::Array(a) => a.iter().collect(),
        _ => return None,
    };
    let values: Vec<String> = entries
        .iter()
        .map(|v| js_string(v))
        .filter(|s| !s.is_empty())
        .collect();
    if values.len() == 1 {
        return Some(values[0].clone());
    }
    let cands: Vec<&String> = values
        .iter()
        .filter(|v| count_numbers(v) == 1 && unit_after_number(v) == limit_unit)
        .collect();
    if cands.len() == 1 {
        Some(cands[0].clone())
    } else {
        None
    }
}

/// 复核单条 check，返回（可能修改过的）check。无法有把握复核时原样返回。
/// 修改语义对齐 JS 对象展开 `{ ...check, ... }`：已有键原位更新、新键追加末尾（preserve_order）。
pub fn verify_check(check: &Value) -> Value {
    if check.get("check_type").and_then(|v| v.as_str()) != Some("限值比对") {
        return check.clone();
    }
    let result = check.get("result").and_then(|v| v.as_str()).unwrap_or("");
    if !matches!(result, "pass" | "fail" | "borderline") {
        return check.clone();
    }

    let limit_str = limit_to_string(check.get("limit"));
    let Some(op) = match_operator(&limit_str) else {
        return check.clone();
    };
    if count_numbers(&limit_str) != 1 {
        return check.clone();
    }
    let Some(limit_val) = first_number(&limit_str) else {
        return check.clone();
    };
    if !limit_val.is_finite() {
        return check.clone();
    }

    let limit_unit = unit_after_number(&limit_str);
    let Some(measured_str) = pick_measured_value(check.get("measured"), &limit_unit) else {
        return check.clone();
    };
    if count_numbers(&measured_str) != 1 {
        return check.clone();
    }
    let Some(measured_val) = first_number(&measured_str) else {
        return check.clone();
    };
    if !measured_val.is_finite() {
        return check.clone();
    }
    if unit_after_number(&measured_str) != limit_unit {
        return check.clone(); // 单位不一致 → 不复核
    }

    let code_result = code_judge(op, measured_val, limit_val);
    let desc = format!("实测 {} vs 限值「{}」", measured_str, limit_str);
    let orig = check.get("note").and_then(|v| v.as_str()).unwrap_or("");

    let mut out = check.clone();
    if result == "fail" && code_result != "fail" {
        // 假红拦截：LLM 判超标但代码重算未超（或仅临界）→ 降级待核验，人工确认
        out["result"] = json!("pending");
        out["borderline"] = json!(code_result == "borderline");
        out["note"] = json!(format!(
            "代码复核判{}（{}），与 LLM 判定不一致，已降级待核验。{}",
            if code_result == "borderline" {
                "接近限值（距限值≤10%）"
            } else {
                "未超限"
            },
            desc,
            orig
        ));
    } else if result == "pass" && code_result == "fail" {
        // 漏红拦截：LLM 判合规但代码重算超限（可能涉及折算/口径差异）→ 标复核，不直接判红
        out["numeric_warning"] = json!(true);
        out["note"] = json!(format!(
            "代码复核：{}，直接比对疑似超限（可能涉及折算/口径差异），建议人工复核。{}",
            desc, orig
        ));
    } else if result == "borderline" && code_result == "pass" {
        // 假黄拦截：LLM 判临界但代码重算余量充足 → 恢复合规
        out["result"] = json!("pass");
        out["borderline"] = json!(false);
        out["note"] = json!(format!(
            "代码复核：{}，距限值余量 >10%，判合规。{}",
            desc, orig
        ));
    }
    out
}

/// 代码判定：pass / borderline（距限值 ≤10%）/ fail
fn code_judge(op: &str, measured_val: f64, limit_val: f64) -> &'static str {
    let pass_by_op = match op {
        "<=" => measured_val <= limit_val,
        ">=" => measured_val >= limit_val,
        ">" => measured_val > limit_val,
        _ => measured_val < limit_val,
    };
    if !pass_by_op {
        return "fail";
    }
    let margin = if limit_val != 0.0 {
        (measured_val - limit_val).abs() / limit_val.abs()
    } else {
        f64::INFINITY
    };
    if margin <= 0.1 {
        "borderline"
    } else {
        "pass"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Value {
        json!({ "check_type": "限值比对", "result": "pass", "borderline": false, "measured": {}, "limit": null, "note": null })
    }

    /// 假红拦截：LLM fail 但代码判未超 → 降级 pending
    #[test]
    fn false_red_to_pending() {
        let r = verify_check(&json!({
            "check_type": "限值比对", "result": "fail", "borderline": false,
            "measured": { "绕组电阻差比": "1.5%" }, "limit": "不应大于 2%", "note": "LLM 判超标"
        }));
        assert_eq!(r["result"], "pending");
        let note = r["note"].as_str().unwrap();
        assert!(
            note.contains("代码复核判未超限") && note.contains("LLM 判超标"),
            "note: {}",
            note
        );
    }

    /// 假红拦截（临界）：LLM fail 但代码判 borderline → pending + borderline
    #[test]
    fn false_red_borderline() {
        let r = verify_check(&json!({
            "check_type": "限值比对", "result": "fail", "borderline": false,
            "measured": { "差比": "1.9%" }, "limit": "不应大于 2%", "note": null
        }));
        assert_eq!(r["result"], "pending");
        assert_eq!(r["borderline"], true);
    }

    /// 漏红拦截：LLM pass 但代码判超 → numeric_warning（保留 pass）
    #[test]
    fn missed_red_warning() {
        let r = verify_check(&json!({
            "check_type": "限值比对", "result": "pass", "borderline": false,
            "measured": { "差比": "2.5%" }, "limit": "不应大于 2%", "note": null
        }));
        assert_eq!(r["numeric_warning"], true);
        assert_eq!(r["result"], "pass");
        assert!(r["note"].as_str().unwrap().contains("疑似超限"));
    }

    /// 假黄拦截：LLM borderline 但代码判明确合规 → pass
    #[test]
    fn false_yellow_to_pass() {
        let r = verify_check(&json!({
            "check_type": "限值比对", "result": "borderline", "borderline": true,
            "measured": { "差比": "1.0%" }, "limit": "不应大于 2%", "note": null
        }));
        assert_eq!(r["result"], "pass");
        assert_eq!(r["borderline"], false);
    }

    /// 一致：LLM fail 且代码判超 → 不变
    #[test]
    fn true_red_unchanged() {
        let r = verify_check(&json!({
            "check_type": "限值比对", "result": "fail", "borderline": false,
            "measured": { "差比": "2.5%" }, "limit": "不应大于 2%", "note": "超标"
        }));
        assert_eq!(r["result"], "fail");
        assert_eq!(r["note"], "超标");
    }

    /// 一致：LLM pass 且代码判合规 → 不变
    #[test]
    fn true_green_unchanged() {
        let r = verify_check(&json!({
            "check_type": "限值比对", "result": "pass", "borderline": false,
            "measured": { "差比": "1.0%" }, "limit": "不应大于 2%", "note": null
        }));
        assert_eq!(r["result"], "pass");
        assert!(r.get("numeric_warning").is_none());
    }

    /// 不介入场景：单位不一致 / 多值 / 无算子 / 定性限值 / 非限值比对 / pending / measured 缺失
    #[test]
    fn no_intervention_cases() {
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": { "电阻": "1.8Ω" }, "limit": "不应大于 2%", "note": null })
            )["result"],
            "fail",
            "单位不一致不介入"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": { "A相": "1.8%", "B相": "2.5%" }, "limit": "不应大于 2%", "note": null })
            )["result"],
            "fail",
            "多值不介入"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": { "差比": "1.8%", "温度": "20℃" }, "limit": "不应大于 2%", "note": null })
            )["result"],
            "pending",
            "多值但唯一单位匹配→介入"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": { "x": "1.8" }, "limit": "2%", "note": null })
            )["result"],
            "fail",
            "无算子不介入"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": { "x": "合格" }, "limit": "外观应完好无损", "note": null })
            )["result"],
            "fail",
            "限值为定性不介入"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "方法检查", "result": "fail", "borderline": false,
                "measured": { "x": "1.8%" }, "limit": "不应大于 2%", "note": null })
            )["result"],
            "fail",
            "非限值比对不介入"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "pending", "borderline": false,
                "measured": { "x": "1.8%" }, "limit": "不应大于 2%", "note": null })
            )["result"],
            "pending",
            "pending 不介入"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": {}, "limit": "不应大于 2%", "note": null })
            )["result"],
            "fail",
            "measured 缺失不介入"
        );
    }

    /// 其他算子：不低于（>=）/ 温升 K 单位 / 无单位数值
    #[test]
    fn other_operators() {
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "pass", "borderline": false,
                "measured": { "绝缘电阻": "8000MΩ" }, "limit": "不低于 10000MΩ", "note": null })
            )["numeric_warning"],
            true,
            "不低于：低于→warning"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "pass", "borderline": false,
                "measured": { "绝缘电阻": "12000MΩ" }, "limit": "不低于 10000MΩ", "note": null })
            )["result"],
            "pass",
            "不低于：满足→不变"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": { "绝缘电阻": "8000MΩ" }, "limit": "不低于 10000MΩ", "note": null })
            )["result"],
            "fail",
            "不低于：低于→fail 保持"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": { "温升": "58K" }, "limit": "温升不应超过 65K", "note": null })
            )["result"],
            "pending",
            "温升K单位"
        );
        assert_eq!(
            verify_check(
                &json!({ "check_type": "限值比对", "result": "fail", "borderline": false,
                "measured": { "接地电流": "0.2" }, "limit": "不应大于 0.5", "note": null })
            )["result"],
            "pending",
            "无单位数值"
        );
    }

    /// 无 limit 不介入，原样返回（键序保持）
    #[test]
    fn null_limit_unchanged() {
        let b = base();
        let r = verify_check(&b);
        assert_eq!(r, b, "无 limit 不介入，原样返回");
    }
}
