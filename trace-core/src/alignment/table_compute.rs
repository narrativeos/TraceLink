// ============================================================================
// 表格计算层（P5-C2d，纯函数查询 / 统计 / 派生量 / 阈值判定）
// ----------------------------------------------------------------------------
// 移植自前端 utils/tableCompute.js（语义逐行对齐）。
// 输入：tableParse.parse_poco_table 输出的标准化表格（StandardTable）：
//   columns[]   —— { key, role: "dim"|"measure", group, unit, phase }
//   dimKeys[]   —— 维度列 key
//   measureKeys[] —— 测量列 key
//   rows[]      —— { dims: {col: string}, values: {col: number|null} }
// 纯函数，无副作用，无 LLM 依赖。
// ============================================================================
use serde_json::Value;
use std::collections::HashMap;

/// 临界判定：距限值 ≤10%（与 verify.js codeJudge 同口径）
pub const BORDERLINE_MARGIN: f64 = 0.1;

/// 4 位小数（与前端 round4 一致）
pub fn round4(n: f64) -> f64 {
    (n * 1e4).round() / 1e4
}

/// 单值 vs 限值 → "pass" | "fail" | "borderline"
pub fn compare(op: &str, val: f64, limit: f64) -> &'static str {
    let pass_by_op = match op {
        "<=" => val <= limit,
        ">=" => val >= limit,
        // "range" 由调用方处理，这里不应到达
        _ => val > limit && val < limit,
    };
    if !pass_by_op {
        return "fail";
    }
    let margin = if limit != 0.0 {
        (val - limit).abs() / limit.abs()
    } else {
        f64::INFINITY
    };
    if margin <= BORDERLINE_MARGIN {
        "borderline"
    } else {
        "pass"
    }
}

/// 区间判定 [min, max]
pub fn compare_range(val: f64, min: f64, max: f64) -> &'static str {
    if val < min || val > max {
        return "fail";
    }
    let edge = if val - min <= max - val { min } else { max };
    let margin = if edge != 0.0 {
        (val - edge).abs() / edge.abs()
    } else {
        f64::INFINITY
    };
    if margin <= BORDERLINE_MARGIN {
        "borderline"
    } else {
        "pass"
    }
}

/// 按维度值过滤行（精确匹配或列表匹配）
#[allow(clippy::cmp_owned, clippy::collapsible_else_if)]
pub fn filter_rows(table: &Value, dim_filters: Option<&Value>) -> Vec<Value> {
    let rows = table["rows"].as_array().cloned().unwrap_or_default();
    let Some(filters) = dim_filters.and_then(|v| v.as_object()) else {
        return rows;
    };
    if filters.is_empty() {
        return rows;
    }
    rows.into_iter()
        .filter(|row| {
            filters.iter().all(|(key, expected)| {
                let actual = row["dims"]
                    .get(key)
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                if let Some(arr) = expected.as_array() {
                    arr.iter().any(|v| v.to_string() == actual)
                } else {
                    expected.to_string() == actual
                }
            })
        })
        .collect()
}

/// 获取某测量列的全部数值（可选维度过滤）
pub fn get_values(table: &Value, measure_key: &str, dim_filters: Option<&Value>) -> Vec<f64> {
    filter_rows(table, dim_filters)
        .iter()
        .filter_map(|r| r["values"].get(measure_key).and_then(|v| v.as_f64()))
        .collect()
}

/// 按某维度分组：维度值 → 行列表（保持插入序）
pub fn group_rows(
    table: &Value,
    group_by_dim: &str,
    dim_filters: Option<&Value>,
) -> Vec<(String, Vec<Value>)> {
    let mut map: HashMap<String, Vec<Value>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for row in filter_rows(table, dim_filters) {
        let key = row["dims"]
            .get(group_by_dim)
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        if !map.contains_key(&key) {
            order.push(key.clone());
            map.insert(key.clone(), Vec::new());
        }
        map.get_mut(&key).unwrap().push(row);
    }
    order
        .into_iter()
        .map(|k| {
            let v = map.remove(&k).unwrap();
            (k, v)
        })
        .collect()
}

/// 计算某测量列的统计量（可选维度过滤）；无有效值 → None
pub fn compute_stats(
    table: &Value,
    measure_key: &str,
    dim_filters: Option<&Value>,
) -> Option<Value> {
    let rows = filter_rows(table, dim_filters);
    let all: Vec<Option<f64>> = rows
        .iter()
        .map(|r| r["values"].get(measure_key).and_then(|v| v.as_f64()))
        .collect();
    let vals: Vec<f64> = all.iter().flatten().copied().collect();
    let missing = all.len() - vals.len();
    if vals.is_empty() {
        return None;
    }
    let sum: f64 = vals.iter().sum();
    let mean = sum / vals.len() as f64;
    let variance = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64;
    Some(serde_json::json!({
        "min": vals.iter().cloned().fold(f64::INFINITY, f64::min),
        "max": vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        "mean": mean,
        "std": variance.sqrt(),
        "count": vals.len(),
        "missing": missing
    }))
}

/// 计算派生量：max | min | avg | phase_spread_pct | ratio
/// opts: { dimFilters?, groupBy?, num?: {dims}, den?: {dims} }
pub fn derive(table: &Value, kind: &str, measure_key: &str, opts: &Value) -> Option<f64> {
    let dim_filters = opts.get("dimFilters");
    let group_by = opts.get("groupBy").and_then(|v| v.as_str());
    let num = opts.get("num");
    let den = opts.get("den");

    if kind == "ratio" {
        let (Some(num), Some(den)) = (num, den) else {
            return None;
        };
        let num_rows = filter_rows(table, num.get("dims"));
        let den_rows = filter_rows(table, den.get("dims"));
        let num_row = num_rows.iter().find(|r| {
            r["values"]
                .get(measure_key)
                .and_then(|v| v.as_f64())
                .is_some()
        })?;
        let den_row = den_rows.iter().find(|r| {
            r["values"]
                .get(measure_key)
                .and_then(|v| v.as_f64())
                .is_some()
        })?;
        let d = den_row["values"]
            .get(measure_key)
            .and_then(|v| v.as_f64())?;
        if d == 0.0 {
            return None;
        }
        return Some(num_row["values"][measure_key].as_f64()? / d);
    }

    if kind == "phase_spread_pct" {
        let group_by = group_by?;
        let mut worst: Option<f64> = None;
        for (_key, grows) in group_rows(table, group_by, dim_filters) {
            let vals: Vec<f64> = grows
                .iter()
                .filter_map(|r| r["values"].get(measure_key).and_then(|v| v.as_f64()))
                .collect();
            if vals.len() < 2 {
                continue;
            }
            let avg = vals.iter().sum::<f64>() / vals.len() as f64;
            if avg == 0.0 {
                continue;
            }
            let spread = (vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
                - vals.iter().cloned().fold(f64::INFINITY, f64::min))
                / avg
                * 100.0;
            worst = Some(match worst {
                Some(w) => w.max(spread),
                None => spread,
            });
        }
        return worst;
    }

    let vals = get_values(table, measure_key, dim_filters);
    if vals.is_empty() {
        return None;
    }
    match kind {
        "max" => Some(vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max)),
        "min" => Some(vals.iter().cloned().fold(f64::INFINITY, f64::min)),
        "avg" => Some(vals.iter().sum::<f64>() / vals.len() as f64),
        _ => None,
    }
}

/// 阈值判定：对某测量列（可选维度过滤）执行限值检查
/// spec: { op: "<="|">="|"range", value?, min?, max? }
#[allow(clippy::collapsible_else_if)]
pub fn check_threshold(
    table: &Value,
    measure_key: &str,
    spec: &Value,
    dim_filters: Option<&Value>,
) -> Value {
    let rows = filter_rows(table, dim_filters);
    let entries: Vec<(Value, f64)> = rows
        .iter()
        .filter_map(|r| {
            r["values"]
                .get(measure_key)
                .and_then(|v| v.as_f64())
                .map(|v| (r["dims"].clone(), v))
        })
        .collect();

    if entries.is_empty() {
        return serde_json::json!({
            "confidence": true,
            "verdict": "pending",
            "computed": Value::Null,
            "worst": Value::Null,
            "detail": "无可用数据"
        });
    }

    let op = spec["op"].as_str().unwrap_or("");
    let mut worst: Option<(String, f64, Value, f64)> = None; // (verdict, margin, dims, value)
    for (dims, value) in &entries {
        let (verdict, margin) = if op == "range" {
            let min = spec["min"].as_f64().unwrap_or(0.0);
            let max = spec["max"].as_f64().unwrap_or(0.0);
            let v = compare_range(*value, min, max);
            let edge = if value - min <= max - value { min } else { max };
            let m = if edge != 0.0 {
                (value - edge).abs() / edge.abs()
            } else {
                f64::INFINITY
            };
            (v, m)
        } else {
            let limit = spec["value"].as_f64().unwrap_or(0.0);
            let v = compare(op, *value, limit);
            let m = if limit != 0.0 {
                (value - limit).abs() / limit.abs()
            } else {
                f64::INFINITY
            };
            (v, m)
        };
        // 选最差：fail 优先；fail 取超最多；pass 取最贴近限值
        let replace = match &worst {
            None => true,
            Some((wv, wm, _, _)) => {
                if verdict == "fail" && wv != "fail" {
                    true
                } else if verdict != "fail" && wv == "fail" {
                    false
                } else {
                    if verdict == "fail" {
                        margin > *wm
                    } else {
                        margin < *wm
                    }
                }
            }
        };
        if replace {
            worst = Some((verdict.to_string(), margin, dims.clone(), *value));
        }
    }

    let (verdict, margin, dims, value) = worst.unwrap();
    let _ = margin;
    let limit_desc = if op == "range" {
        format!("[{}, {}]", spec["min"], spec["max"])
    } else {
        format!("{op} {}", spec["value"])
    };
    serde_json::json!({
        "confidence": true,
        "verdict": verdict,
        "computed": {
            "value": round4(value),
            "limit": if op == "range" {
                serde_json::json!([spec["min"], spec["max"]])
            } else {
                spec["value"].clone()
            },
            "op": op
        },
        "worst": { "dims": dims, "value": value },
        "detail": format!("{} 值检查，最差 {}={} vs {}", entries.len(), serde_json::to_string(&dims).unwrap_or_default(), round4(value), limit_desc)
    })
}

/// 检查维度组合完备性：哪些维度组合缺失数据
pub fn completeness(table: &Value, dim_keys: Option<&[String]>) -> Value {
    let keys: Vec<String> = dim_keys
        .map(|k| k.to_vec())
        .or_else(|| {
            table["dimKeys"].as_array().map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
        })
        .unwrap_or_default();
    if keys.is_empty() {
        return serde_json::json!({ "complete": true, "total": 0, "present": 0, "missing": [] });
    }
    let rows = table["rows"].as_array().cloned().unwrap_or_default();

    // 收集各维度的全部取值（保持插入序）
    let mut dim_values: Vec<Vec<String>> = Vec::new();
    for k in &keys {
        let mut set: Vec<String> = Vec::new();
        for row in &rows {
            if let Some(v) = row["dims"].get(k) {
                let s = v.to_string();
                if !s.is_empty() && !set.contains(&s) {
                    set.push(s);
                }
            }
        }
        dim_values.push(set);
    }

    // 笛卡尔积 = 期望组合数
    let total: usize = dim_values.iter().map(|v| v.len()).product();
    if total == 0 {
        return serde_json::json!({ "complete": true, "total": 0, "present": 0, "missing": [] });
    }

    // 实际存在的组合
    let mut present: std::collections::HashSet<String> = std::collections::HashSet::new();
    for row in &rows {
        let combo: String = keys
            .iter()
            .map(|k| {
                row["dims"]
                    .get(k)
                    .map(|v| v.to_string())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join("\u{0}");
        present.insert(combo);
    }

    // 缺失组合（笛卡尔遍历）
    let mut missing: Vec<Value> = Vec::new();
    let mut current: Vec<String> = Vec::with_capacity(keys.len());
    fn walk(
        idx: usize,
        current: &mut Vec<String>,
        keys: &[String],
        dim_values: &[Vec<String>],
        present: &std::collections::HashSet<String>,
        missing: &mut Vec<Value>,
    ) {
        if idx == keys.len() {
            let combo = current.join("\u{0}");
            if !present.contains(&combo) {
                let mut obj = serde_json::Map::new();
                for (i, k) in keys.iter().enumerate() {
                    obj.insert(k.clone(), Value::String(current[i].clone()));
                }
                missing.push(Value::Object(obj));
            }
            return;
        }
        for v in &dim_values[idx] {
            current.push(v.clone());
            walk(idx + 1, current, keys, dim_values, present, missing);
            current.pop();
        }
    }
    walk(0, &mut current, &keys, &dim_values, &present, &mut missing);

    serde_json::json!({
        "complete": missing.is_empty(),
        "total": total,
        "present": present.len(),
        "missing": missing
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table() -> Value {
        json!({
            "dimKeys": ["电压"],
            "measureKeys": ["误差"],
            "columns": [
                { "key": "电压", "role": "dim" },
                { "key": "误差", "role": "measure", "unit": "%" }
            ],
            "rows": [
                { "dims": { "电压": "1.0" }, "values": { "误差": 1.2 } },
                { "dims": { "电压": "1.05" }, "values": { "误差": 1.9 } },
                { "dims": { "电压": "1.1" }, "values": { "误差": null } }
            ]
        })
    }

    /// 过滤 + 取值 + 统计
    #[test]
    fn filter_get_stats() {
        let t = table();
        let vals = get_values(&t, "误差", None);
        assert_eq!(vals.len(), 2);
        let f = json!({ "电压": "1.0" });
        let vals = get_values(&t, "误差", Some(&f));
        assert_eq!(vals, vec![1.2]);
        // 列表匹配
        let f = json!({ "电压": ["1.0", "1.05"] });
        assert_eq!(get_values(&t, "误差", Some(&f)).len(), 2);
        let st = compute_stats(&t, "误差", None).unwrap();
        assert_eq!(st["count"], 2);
        assert_eq!(st["missing"], 1);
        assert!((st["mean"].as_f64().unwrap() - 1.55).abs() < 1e-9);
    }

    /// 派生量：max/min/avg/ratio/phase_spread_pct
    #[test]
    fn derive_kinds() {
        let t = table();
        assert_eq!(derive(&t, "max", "误差", &json!({})).unwrap(), 1.9);
        assert_eq!(derive(&t, "min", "误差", &json!({})).unwrap(), 1.2);
        assert!((derive(&t, "avg", "误差", &json!({})).unwrap() - 1.55).abs() < 1e-9);
        // ratio
        let rt = json!({
            "rows": [
                { "dims": { "t": "60s" }, "values": { "R": 60.0 } },
                { "dims": { "t": "15s" }, "values": { "R": 20.0 } }
            ]
        });
        let r = derive(
            &rt,
            "ratio",
            "R",
            &json!({ "num": { "dims": { "t": "60s" } }, "den": { "dims": { "t": "15s" } } }),
        )
        .unwrap();
        assert!((r - 3.0).abs() < 1e-9);
        // 分母为 0 → None
        let rt2 = json!({ "rows": [
            { "dims": { "t": "60s" }, "values": { "R": 60.0 } },
            { "dims": { "t": "15s" }, "values": { "R": 0.0 } }
        ]});
        assert!(derive(
            &rt2,
            "ratio",
            "R",
            &json!({ "num": { "dims": { "t": "60s" } }, "den": { "dims": { "t": "15s" } } })
        )
        .is_none());
        // phase_spread_pct
        let pt = json!({
            "rows": [
                { "dims": { "g": "1", "ph": "A" }, "values": { "R": 100.0 } },
                { "dims": { "g": "1", "ph": "B" }, "values": { "R": 110.0 } },
                { "dims": { "g": "1", "ph": "C" }, "values": { "R": 105.0 } }
            ]
        });
        let s = derive(&pt, "phase_spread_pct", "R", &json!({ "groupBy": "g" })).unwrap();
        // (110-100)/105*100 ≈ 9.5238
        assert!((s - 10.0 / 105.0 * 100.0).abs() < 1e-9);
    }

    /// 阈值判定：pass/borderline/fail + 最差行选择
    #[test]
    fn check_threshold_verdicts() {
        let t = table();
        // 1.9 <= 2.0 → borderline（距限值 5%）
        let r = check_threshold(&t, "误差", &json!({ "op": "<=", "value": 2.0 }), None);
        assert_eq!(r["verdict"], "borderline");
        assert_eq!(r["worst"]["value"], 1.9);
        // 1.9 <= 1.5 → fail
        let r = check_threshold(&t, "误差", &json!({ "op": "<=", "value": 1.5 }), None);
        assert_eq!(r["verdict"], "fail");
        // range
        let r = check_threshold(
            &t,
            "误差",
            &json!({ "op": "range", "min": 1.0, "max": 1.5 }),
            None,
        );
        assert_eq!(r["verdict"], "fail");
        // 无数据 → pending
        let f = json!({ "电压": "1.1" });
        let r = check_threshold(&t, "误差", &json!({ "op": "<=", "value": 2.0 }), Some(&f));
        assert_eq!(r["verdict"], "pending");
    }

    /// 完备性：缺失组合检测
    #[test]
    fn completeness_missing() {
        let t = json!({
            "dimKeys": ["a", "b"],
            "rows": [
                { "dims": { "a": "1", "b": "x" } },
                { "dims": { "a": "1", "b": "y" } }
            ]
        });
        let r = completeness(&t, None);
        assert_eq!(r["total"], 2);
        assert_eq!(r["present"], 2);
        assert_eq!(r["complete"], true);
        // 加入 a=2 的取值 → 期望 4 组合，缺 2 个
        let t2 = json!({
            "dimKeys": ["a", "b"],
            "rows": [
                { "dims": { "a": "1", "b": "x" } },
                { "dims": { "a": "1", "b": "y" } },
                { "dims": { "a": "2", "b": "x" } }
            ]
        });
        let r = completeness(&t2, None);
        assert_eq!(r["total"], 4);
        assert_eq!(r["missing"].as_array().unwrap().len(), 1);
        assert_eq!(r["complete"], false);
    }
}
