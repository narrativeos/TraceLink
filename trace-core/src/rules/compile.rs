// ============================================================================
// 规则编译：CheckSpec → JDM 决策表（zen 规则引擎，gorules/zen）
// ----------------------------------------------------------------------------
// 判定规则从私有 CheckSpec 解释执行升级为 JDM（JSON Decision Model）决策表：
//   - 规则可读（决策表：条件行 → 判定），可审计、可移植、可人工审阅
//   - 求值确定性（zen 引擎微秒级，各平台行为一致）
// 决策表输入（预计算特征，见 features.rs）：
//   val     判定值（number|null）—— 候选值逐个求值
//   unit_ok 单位可比（boolean）
//   missing 完备性缺口数（number）
// 输出：verdict ∈ pass / fail / borderline / pending
// 规则行顺序（hitPolicy=first，首条命中生效）：
//   1. unit_ok == false      → pending（单位不可比，保守不判）
//   2. val == null           → pending（无有效数据）
//   3. missing > 0           → pending（完备性缺口）
//   4. 超限条件              → fail
//   5. 临界条件（距限值≤10%）→ borderline（与 verify.js / tableCheck.js 同口径）
//   6. 兜底                  → pass
// ============================================================================
use serde_json::{json, Value};

use super::features::fmt_num;
use super::unit::to_base;

/// 临界余量（距限值 ≤10% 判 borderline，与前端 BORDERLINE_MARGIN 一致）
const BORDERLINE_MARGIN: f64 = 0.1;

/// 编译 CheckSpec 为 JDM 决策表 JSON 字符串。
/// 失败（op 非法 / 限值缺失 / 表达式编译失败）返回 Err，调用方保留旧路径。
pub fn compile_check_spec(spec: &Value) -> Result<String, String> {
    let op = spec.get("op").and_then(|v| v.as_str()).unwrap_or("");
    let scope = spec
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or("single");
    let unit = spec.get("unit").and_then(|v| v.as_str()).unwrap_or("");

    // 限值：single/all_rows 归一基准单位（features.rs 候选值同归基准单位，口径一致）；
    // group/derived 用原始值（与 JS 一致：这两类 scope 的派生量不做单位换算）
    let convert = matches!(scope, "single" | "all_rows");
    let (fail_expr, border_expr): (Option<String>, Option<String>) = match op {
        "<=" | ">=" => {
            let raw = spec
                .get("value")
                .and_then(|v| v.as_f64())
                .ok_or("spec.value 缺失")?;
            let limit = if convert {
                to_base(raw, unit).map(|v| v.1).ok_or("限值单位无法解析")?
            } else {
                raw
            };
            let fail = if op == "<=" {
                format!("> {}", fmt_num(limit))
            } else {
                format!("< {}", fmt_num(limit))
            };
            // 临界阈值：<= 时 val >= limit - 0.1*|limit|；>= 时 val <= limit + 0.1*|limit|
            // limit == 0 时 JS 口径 margin=Infinity（永不临界）→ 省略临界行
            let border = if limit == 0.0 {
                None
            } else if op == "<=" {
                Some(format!(
                    ">= {}",
                    fmt_num(limit - BORDERLINE_MARGIN * limit.abs())
                ))
            } else {
                Some(format!(
                    "<= {}",
                    fmt_num(limit + BORDERLINE_MARGIN * limit.abs())
                ))
            };
            (Some(fail), border)
        }
        _ => {
            if op != "range" {
                return Err(format!("不支持的 op: {op}"));
            }
            let min_raw = spec
                .get("min")
                .and_then(|v| v.as_f64())
                .ok_or("spec.min 缺失")?;
            let max_raw = spec
                .get("max")
                .and_then(|v| v.as_f64())
                .ok_or("spec.max 缺失")?;
            let (lo, hi) = if convert {
                (
                    to_base(min_raw, unit)
                        .map(|v| v.1)
                        .ok_or("区间下限单位无法解析")?,
                    to_base(max_raw, unit)
                        .map(|v| v.1)
                        .ok_or("区间上限单位无法解析")?,
                )
            } else {
                (min_raw, max_raw)
            };
            // 注意：ZEN 一元表达式用 and/or 关键字（||/&& 在 unary 模式不生效）
            let fail = format!("$ < {} or $ > {}", fmt_num(lo), fmt_num(hi));
            // 临界：靠近哪条边就用哪条边的 10% 余量；边为 0 时该边不产生临界（JS 口径）
            let mut parts = vec![];
            if lo != 0.0 {
                parts.push(format!(
                    "$ - {} <= {} - $ and $ - {} <= {}",
                    fmt_num(lo),
                    fmt_num(hi),
                    fmt_num(lo),
                    fmt_num(BORDERLINE_MARGIN * lo.abs())
                ));
            }
            if hi != 0.0 {
                parts.push(format!(
                    "$ - {} > {} - $ and {} - $ <= {}",
                    fmt_num(lo),
                    fmt_num(hi),
                    fmt_num(hi),
                    fmt_num(BORDERLINE_MARGIN * hi.abs())
                ));
            }
            let border = if parts.is_empty() {
                None
            } else {
                Some(parts.join(" or "))
            };
            (Some(fail), border)
        }
    };

    let mut rules = vec![
        json!({ "_id": "r-unit", "in_unit": "== false", "out_verdict": "\"pending\"" }),
        json!({ "_id": "r-null", "in_val": "== null", "out_verdict": "\"pending\"" }),
        json!({ "_id": "r-miss", "in_miss": "> 0", "out_verdict": "\"pending\"" }),
    ];
    if let Some(f) = fail_expr {
        rules.push(json!({ "_id": "r-fail", "in_val": f, "out_verdict": "\"fail\"" }));
    }
    if let Some(b) = border_expr {
        rules.push(json!({ "_id": "r-border", "in_val": b, "out_verdict": "\"borderline\"" }));
    }
    rules.push(json!({ "_id": "r-pass", "in_val": "", "out_verdict": "\"pass\"" }));

    let jdm = json!({
        "nodes": [
            { "id": "input", "type": "inputNode", "name": "Input" },
            {
                "id": "table",
                "type": "decisionTableNode",
                "name": "限值判定",
                "content": {
                    "hitPolicy": "first",
                    "inputs": [
                        { "id": "in_val", "name": "判定值", "field": "val" },
                        { "id": "in_unit", "name": "单位可比", "field": "unit_ok" },
                        { "id": "in_miss", "name": "完备性缺口数", "field": "missing" }
                    ],
                    "outputs": [
                        { "id": "out_verdict", "name": "判定", "field": "verdict" }
                    ],
                    "rules": rules
                }
            },
            { "id": "output", "type": "outputNode", "name": "Output" }
        ],
        "edges": [
            { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
            { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
        ]
    });

    // 合法性校验：解析 DecisionContent（结构错误在此暴露；规则表达式在首次求值时编译，
    // 求值失败由 evaluate 侧降级处理）
    let _content: zen_engine::model::DecisionContent =
        serde_json::from_value(jdm.clone()).map_err(|e| format!("JDM 结构非法: {e}"))?;

    serde_json::to_string(&jdm).map_err(|e| e.to_string())
}
