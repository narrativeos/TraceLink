// ============================================================================
// 数据异常检测（P5-C4c，纯函数，移植自前端 llm/dataAnomaly.js）
// ----------------------------------------------------------------------------
// grid 表格确定性异常算法：空值/负值/统计离群(z>3)/IQR/极值比/相次一致性。
// 产出异常列表 → 转为 executor='code' 的 check（0 LLM 调用）。
// ============================================================================
use serde_json::{json, Value};

/// 转数值：去非数字字符后解析；空/无效 → None
fn to_num(v: &Value) -> Option<f64> {
    let s = v.as_str()?;
    let cleaned: String = s
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E'))
        .collect();
    if cleaned.is_empty() || cleaned == "-" || cleaned == "." || cleaned == "-." {
        return None;
    }
    let n: f64 = cleaned.parse().ok()?;
    if n.is_finite() {
        Some(n)
    } else {
        None
    }
}

/// 百分位数（线性插值法）
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (p / 100.0) * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo as f64)
    }
}

/// 检测列名中的相/次分组 → [(label, cols)]
fn detect_phase_groups(headers: &[String]) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    // 相分组：前缀 + A/B/C + 相/φ/Φ
    let mut phase: std::collections::HashMap<String, std::collections::HashMap<char, usize>> =
        std::collections::HashMap::new();
    for (c, h) in headers.iter().enumerate() {
        if let Some((prefix, phase_char)) = parse_phase_header(h) {
            phase.entry(prefix).or_default().insert(phase_char, c);
        }
    }
    for (prefix, cols) in phase {
        let col_arr: Vec<usize> = cols.values().cloned().collect();
        if col_arr.len() >= 2 {
            groups.push((format!("{}（各相）", prefix), col_arr));
        }
    }
    // 次分组：前缀 + 数字 + 次/遍/回
    let mut trial: std::collections::HashMap<String, std::collections::HashMap<String, usize>> =
        std::collections::HashMap::new();
    for (c, h) in headers.iter().enumerate() {
        if let Some((prefix, num)) = parse_trial_header(h) {
            trial.entry(prefix).or_default().insert(num, c);
        }
    }
    for (prefix, cols) in trial {
        let col_arr: Vec<usize> = cols.values().cloned().collect();
        if col_arr.len() >= 2 {
            groups.push((format!("{}（各次）", prefix), col_arr));
        }
    }
    groups
}

/// 解析相表头："A相" / "A-相" / "Aφ" → (prefix, phase_char)
fn parse_phase_header(h: &str) -> Option<(String, char)> {
    let upper = h.to_uppercase();
    for phase_char in ['A', 'B', 'C'] {
        for suffix in ["相", "φ", "Φ"] {
            let pat = format!("{}{}", phase_char, suffix);
            if let Some(pos) = upper.find(&pat) {
                let prefix = h[..pos]
                    .trim()
                    .trim_matches(['-', '_', ' ', '—'])
                    .to_string();
                return Some((prefix, phase_char));
            }
        }
    }
    None
}

/// 解析次表头："第1次" / "1遍" / "1回" → (prefix, num)
fn parse_trial_header(h: &str) -> Option<(String, String)> {
    let chars: Vec<char> = h.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if c.is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            let num: String = chars[i..j].iter().collect();
            if j < chars.len() && matches!(chars[j], '次' | '遍' | '回') {
                let prefix = h[..i].trim().to_string();
                return Some((prefix, num));
            }
        }
    }
    None
}

/// 检测 grid 表格中的数据异常（与前端 detectGridAnomalies 一致）
/// 返回 [{type, severity, description, cells}]
#[allow(clippy::needless_range_loop)]
pub fn detect_grid_anomalies(table_data: &Value) -> Vec<Value> {
    let Some(headers) = table_data.get("headers").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let Some(rows) = table_data.get("rows").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    if rows.is_empty() {
        return Vec::new();
    }
    let headers: Vec<String> = headers
        .iter()
        .filter_map(|h| h.as_str().map(|s| s.to_string()))
        .collect();
    let mut anomalies: Vec<Value> = Vec::new();

    // 识别数值列（≥2 个非空数值）
    let mut numeric_cols: Vec<(usize, String, Vec<Option<f64>>)> = Vec::new();
    for c in 0..headers.len() {
        let values: Vec<Option<f64>> = rows.iter().map(|r| r.get(c).and_then(to_num)).collect();
        let non_null = values.iter().filter(|v| v.is_some()).count();
        if non_null >= 2 {
            numeric_cols.push((c, headers[c].clone(), values));
        }
    }

    // 1. 空值检测
    for (col, header, values) in &numeric_cols {
        let empty_rows: Vec<usize> = values
            .iter()
            .enumerate()
            .filter(|(_, v)| v.is_none())
            .map(|(r, _)| r)
            .collect();
        if !empty_rows.is_empty() && empty_rows.len() < values.len() {
            let cells: Vec<Value> = empty_rows
                .iter()
                .map(|r| json!({"row": r, "col": col, "value": rows[*r].get(*col).and_then(|v| v.as_str()).unwrap_or("")}))
                .collect();
            anomalies.push(json!({
                "type": "missing_value", "severity": "warning",
                "description": format!("列「{}」有 {}/{} 个空值", header, empty_rows.len(), values.len()),
                "cells": cells
            }));
        }
    }

    // 2. 负值检测
    for (col, header, values) in &numeric_cols {
        let neg: Vec<Value> = values
            .iter()
            .enumerate()
            .filter(|(_, v)| v.map(|x| x < 0.0).unwrap_or(false))
            .map(|(r, v)| json!({"row": r, "col": col, "value": v}))
            .collect();
        if !neg.is_empty() {
            anomalies.push(json!({
                "type": "negative_value", "severity": "error",
                "description": format!("列「{}」存在 {} 个负值", header, neg.len()),
                "cells": neg
            }));
        }
    }

    // 3. 统计离群（z-score > 3）
    for (col, header, values) in &numeric_cols {
        let valid: Vec<f64> = values.iter().filter_map(|v| *v).collect();
        if valid.len() < 4 {
            continue;
        }
        let mean = valid.iter().sum::<f64>() / valid.len() as f64;
        let std = (valid.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / valid.len() as f64)
            .sqrt();
        if std == 0.0 {
            continue;
        }
        let outliers: Vec<Value> = values
            .iter()
            .enumerate()
            .filter_map(|(r, v)| {
                let v = (*v)?;
                let z = ((v - mean) / std).abs();
                if z > 3.0 {
                    Some(
                        json!({"row": r, "col": col, "value": v, "z": (z * 100.0).round() / 100.0}),
                    )
                } else {
                    None
                }
            })
            .collect();
        if !outliers.is_empty() {
            anomalies.push(json!({
                "type": "statistical_outlier", "severity": "warning",
                "description": format!("列「{}」有 {} 个统计离群值（z>3，均值={:.2}）", header, outliers.len(), mean),
                "cells": outliers
            }));
        }
    }

    // 3b. IQR 箱线图异常（≥5 个有效值）
    for (col, header, values) in &numeric_cols {
        let mut valid: Vec<f64> = values.iter().filter_map(|v| *v).collect();
        valid.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        if valid.len() < 5 {
            continue;
        }
        let q1 = percentile(&valid, 25.0);
        let q3 = percentile(&valid, 75.0);
        let iqr = q3 - q1;
        if iqr == 0.0 {
            continue;
        }
        let lower = q1 - 1.5 * iqr;
        let upper = q3 + 1.5 * iqr;
        let iqr_outliers: Vec<Value> = values
            .iter()
            .enumerate()
            .filter_map(|(r, v)| {
                let v = (*v)?;
                if v < lower || v > upper {
                    Some(json!({"row": r, "col": col, "value": v, "bound": if v < lower { "below" } else { "above" }}))
                } else {
                    None
                }
            })
            .collect();
        if !iqr_outliers.is_empty() {
            anomalies.push(json!({
                "type": "iqr_outlier", "severity": "warning",
                "description": format!("列「{}」有 {} 个 IQR 离群值（Q1={:.2}, Q3={:.2}, 范围=[{:.2}, {:.2}]）", header, iqr_outliers.len(), q1, q3, lower, upper),
                "cells": iqr_outliers
            }));
        }
    }

    // 4. 极值比异常（max/min > 100x）
    for (col, header, values) in &numeric_cols {
        let valid: Vec<f64> = values
            .iter()
            .filter_map(|v| *v)
            .filter(|v| *v > 0.0)
            .collect();
        if valid.len() < 2 {
            continue;
        }
        let max = valid.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min = valid.iter().cloned().fold(f64::INFINITY, f64::min);
        if min > 0.0 && max / min > 100.0 {
            let max_row = values.iter().position(|v| *v == Some(max)).unwrap_or(0);
            let min_row = values.iter().position(|v| *v == Some(min)).unwrap_or(0);
            anomalies.push(json!({
                "type": "extreme_ratio", "severity": "warning",
                "description": format!("列「{}」极值比 {:.0}x（>100x）", header, max / min),
                "cells": [json!({"row": max_row, "col": col, "value": max}), json!({"row": min_row, "col": col, "value": min})]
            }));
        }
    }

    // 5. 重复测量一致性（各相/各次偏差 > 10%）
    for (label, cols) in detect_phase_groups(&headers) {
        for r in 0..rows.len() {
            let vals: Vec<f64> = cols
                .iter()
                .filter_map(|c| rows[r].get(*c).and_then(to_num))
                .collect();
            if vals.len() < 2 {
                continue;
            }
            let mean = vals.iter().sum::<f64>() / vals.len() as f64;
            if mean == 0.0 {
                continue;
            }
            let max_dev = vals
                .iter()
                .map(|v| ((v - mean) / mean).abs())
                .fold(0.0f64, f64::max);
            if max_dev > 0.1 {
                let cells: Vec<Value> = cols
                    .iter()
                    .map(|c| json!({"row": r, "col": c, "value": rows[r].get(*c).and_then(to_num)}))
                    .collect();
                anomalies.push(json!({
                    "type": "phase_inconsistency",
                    "severity": if max_dev > 0.3 { "error" } else { "warning" },
                    "description": format!("行{}「{}」偏差 {:.1}%（均值={:.2}）", r + 1, label, max_dev * 100.0, mean),
                    "cells": cells
                }));
            }
        }
    }

    anomalies
}

/// 将异常列表转为 check 对象（executor='code'，确定性执行）
pub fn anomalies_to_checks(anomalies: &[Value]) -> Vec<Value> {
    anomalies
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let cells = a
                .get("cells")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let row_refs: Vec<Value> = cells.iter().filter_map(|c| c.get("row").cloned()).collect();
            json!({
                "id": format!("AN-{:02}", i + 1),
                "check_type": "数据异常",
                "limit_text": a.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                "spec": {
                    "type": "anomaly",
                    "anomaly_type": a.get("type").cloned().unwrap_or(Value::Null),
                    "severity": a.get("severity").cloned().unwrap_or(Value::Null),
                    "cells": cells
                },
                "executor": "code",
                "row_refs": row_refs
            })
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::approx_constant)] // 测试值 3.14 是字面量解析用例，非 PI 近似
mod tests {
    use super::*;

    #[test]
    fn to_num_variants() {
        assert_eq!(to_num(&json!("1000MΩ")), Some(1000.0));
        assert_eq!(to_num(&json!("3.14")), Some(3.14));
        assert_eq!(to_num(&json!("-5")), Some(-5.0));
        assert_eq!(to_num(&json!("")), None);
        assert_eq!(to_num(&json!("合格")), None);
    }

    #[test]
    fn detect_negative_and_missing() {
        // B相列 ≥2 非空值且含负值；A相列含空值
        let td = json!({
            "headers": ["项目", "A相", "B相"],
            "rows": [
                ["绝缘", "1000", "-5"],
                ["绝缘", "2000", "-3"],
                ["绝缘", "", "10"]
            ]
        });
        let anomalies = detect_grid_anomalies(&td);
        assert!(anomalies.iter().any(|a| a["type"] == "negative_value"));
        assert!(anomalies.iter().any(|a| a["type"] == "missing_value"));
    }

    #[test]
    fn detect_phase_inconsistency() {
        // A/B 相偏差 > 10%
        let td = json!({
            "headers": ["电阻A相", "电阻B相"],
            "rows": [["100", "200"]]
        });
        let anomalies = detect_grid_anomalies(&td);
        assert!(anomalies.iter().any(|a| a["type"] == "phase_inconsistency"));
    }

    #[test]
    fn anomalies_to_checks_code_executor() {
        let anomalies = vec![
            json!({"type": "negative_value", "severity": "error", "description": "负值", "cells": [{"row": 0, "col": 1, "value": -5}]}),
        ];
        let checks = anomalies_to_checks(&anomalies);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0]["executor"], "code");
        assert_eq!(checks[0]["check_type"], "数据异常");
        assert_eq!(checks[0]["id"], "AN-01");
    }

    #[test]
    fn no_anomaly_on_clean_data() {
        let td = json!({
            "headers": ["A相", "B相"],
            "rows": [["100", "101"], ["102", "100"], ["99", "101"]]
        });
        let anomalies = detect_grid_anomalies(&td);
        assert!(anomalies.is_empty());
    }
}
