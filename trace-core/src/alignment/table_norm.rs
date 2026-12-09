// ============================================================================
// 表格归一化（P5-C2d，L1 数据画像）：measured_values [{param, unit, value}] → 结构化表格
// ----------------------------------------------------------------------------
// 移植自前端 utils/tableNorm.js（语义逐行对齐）：
//   - 单位归一（toBase）：Ω/V/A/mm²/μL/L/s 六大基准体系，无法识别 → None（不介入）
//   - param 维度解析（parseParam）：自由文本 → dims{side,tap,time,phase,kv} + label + derived
//   - normalizeTable：整表归一 + 维度汇总 + rule/flat 判定（可解析行 ≥50% → rule）
// 保守原则：解析失败退化为 flat（dims 全空）——code 执行器不介入，不劣化。
// ============================================================================
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// 单位 → (base, factor)；无法识别 → None（与前端 UNIT_TABLE 一致）
fn unit_table(u: &str) -> Option<(&'static str, f64)> {
    Some(match u {
        "" => ("", 1.0),
        "%" => ("%", 1.0),
        "℃" => ("℃", 1.0),
        "°C" => ("℃", 1.0),
        "Ω" => ("Ω", 1.0),
        "μΩ" => ("Ω", 1e-6),
        "mΩ" => ("Ω", 1e-3),
        "kΩ" => ("Ω", 1e3),
        "MΩ" => ("Ω", 1e6),
        "GΩ" => ("Ω", 1e9),
        "V" => ("V", 1.0),
        "mV" => ("V", 1e-3),
        "kV" => ("V", 1e3),
        "MV" => ("V", 1e6),
        "A" => ("A", 1.0),
        "mA" => ("A", 1e-3),
        "kA" => ("A", 1e3),
        "mm²" => ("mm²", 1.0),
        "cm²" => ("mm²", 100.0),
        "μL/L" => ("μL/L", 1.0),
        "ppm" => ("μL/L", 1.0),
        "s" => ("s", 1.0),
        "min" => ("s", 60.0),
        _ => return None,
    })
}

/// 单位 → { base, factor }；无法识别返回 None。兼容 μ 的两种 Unicode 变体（U+03BC / U+00B5）
pub fn normalize_unit(unit: &str) -> Option<Value> {
    let u = unit.replace('\u{00B5}', "\u{03BC}").trim().to_string();
    let (base, factor) = unit_table(&u)?;
    Some(serde_json::json!({ "base": base, "factor": factor }))
}

/// JS parseFloat 语义：取前导数值（"12.5kV"→12.5，"/"→None，""→None）
fn parse_float_js(s: &str) -> Option<f64> {
    let t = s.trim_start();
    if t.is_empty() {
        return None;
    }
    let bytes = t.as_bytes();
    let mut i = 0;
    if bytes[0] == b'+' || bytes[0] == b'-' {
        i = 1;
    }
    let start = i;
    let mut dot = false;
    while i < bytes.len() {
        match bytes[i] {
            b'0'..=b'9' => i += 1,
            b'.' if !dot => {
                dot = true;
                i += 1;
            }
            _ => break,
        }
    }
    if i == start {
        return None;
    }
    t[..i].parse::<f64>().ok()
}

/// 值+单位 → 基准单位数值；单位无法识别或值非数值 → None
pub fn to_base(value: &Value, unit: &Value) -> Option<Value> {
    let n = match value {
        Value::Number(x) => x.as_f64()?,
        Value::String(s) => parse_float_js(s)?,
        _ => return None,
    };
    if !n.is_finite() {
        return None;
    }
    let u = normalize_unit(unit.as_str().unwrap_or(""))?;
    Some(serde_json::json!({
        "base": u["base"],
        "factor": u["factor"],
        "value": n * u["factor"].as_f64().unwrap_or(1.0)
    }))
}

// ---- param 维度解析（与前端 tableNorm.js 正则逐条对齐）----

fn re_derived() -> Regex {
    Regex::new(r"吸收比|极化指数").unwrap()
}
fn re_ratio_expr() -> Regex {
    Regex::new(r"(?i)R\s*\d+\s*(?:s|min)\s*/\s*R?\s*\d+\s*(?:s|min)").unwrap()
}
fn re_side() -> Regex {
    Regex::new(r"(高压侧|低压侧|中压侧)").unwrap()
}
fn re_tap() -> Regex {
    Regex::new(r"(?i)分接\s*(\d+)|tap\s*(\d+)").unwrap()
}
fn re_time() -> Regex {
    Regex::new(r"(?i)(\d+)\s*(min|分钟|s|秒)").unwrap()
}
fn re_phase_pair() -> Regex {
    Regex::new(r"\b([A-C])[A-C]\s*/\s*([a-c])[a-c]\b").unwrap()
}
fn re_phase_low() -> Regex {
    Regex::new(r"\b([a-c])\s*-\s*([a-c])\b").unwrap()
}
fn re_phase_single() -> Regex {
    Regex::new(r"\b([A-C])\s*(?:-\d+)?\b").unwrap()
}
fn re_tap_pos() -> Regex {
    Regex::new(r"(高压侧|低压侧|中压侧)\s*(\d+)\s*(?:[A-C]\s*-\d*|[a-c]\s*-\s*[a-c])").unwrap()
}
fn re_kv() -> Regex {
    Regex::new(r"(?i)(\d+(?:\.\d+)?)\s*kV").unwrap()
}
/// label 清理：位置式分接号（侧已删）
fn re_label_tap_pos() -> Regex {
    Regex::new(r"\b\d+\s*(?:[A-C]\s*-\d*|[a-c]\s*-\s*[a-c])\b").unwrap()
}
/// label 清理：相-数字
fn re_label_phase_num() -> Regex {
    Regex::new(r"\b[A-C]\s*-\d+\b").unwrap()
}
/// label 清理：分隔符归一
fn re_label_sep() -> Regex {
    Regex::new(r"[\s·、,，;；()（）:：]+").unwrap()
}

/// 解析单个 param → { dims, label, derived }
/// dims: { side?, tap?, time?, phase?, kv? }（time 归一为 "15s"/"10min"）
/// label: 去掉维度 token 后剩余的「测的是什么」
pub fn parse_param(param: &str) -> Value {
    let s = param.trim().to_string();
    let mut dims = Map::new();
    let derived = re_derived().is_match(&s);

    if let Some(m) = re_side().captures(&s) {
        dims.insert("side".into(), Value::String(m[1].to_string()));
    }

    // 分接号：显式「分接N/tapN」优先，位置式（「高压侧 1 A-0」）兜底
    let mut tap: Option<i64> = None;
    if let Some(m) = re_tap().captures(&s) {
        tap = m
            .get(1)
            .or_else(|| m.get(2))
            .and_then(|g| g.as_str().parse::<i64>().ok());
    } else if let Some(m) = re_tap_pos().captures(&s) {
        tap = m.get(2).and_then(|g| g.as_str().parse::<i64>().ok());
    }
    if let Some(t) = tap {
        dims.insert("tap".into(), Value::from(t));
    }

    // 时间点：派生量行（吸收比 R60s/R15s）不提取 time（避免双时间点歧义）
    if !derived {
        if let Some(m) = re_time().captures(&s) {
            let unit_is_min = m[2].eq_ignore_ascii_case("min") || m[2].to_string() == "分钟";
            let time = if unit_is_min {
                format!("{}min", &m[1])
            } else {
                format!("{}s", &m[1])
            };
            dims.insert("time".into(), Value::String(time));
        }
    }

    // 相：AB/ab（相-相）→ a-b（小写相-相）→ A（单相）
    if let Some(m) = re_phase_pair().captures(&s) {
        dims.insert("phase".into(), Value::String(m[0].replace(' ', "")));
    } else if let Some(m) = re_phase_low().captures(&s) {
        dims.insert("phase".into(), Value::String(m[0].replace(' ', "")));
    } else if let Some(m) = re_phase_single().captures(&s) {
        dims.insert("phase".into(), Value::String(m[1].to_string()));
    }

    if let Some(m) = re_kv().captures(&s) {
        dims.insert("kv".into(), Value::from(m[1].parse::<f64>().unwrap_or(0.0)));
    }

    // label：依次去掉维度 token（与前端替换链一致）
    let mut label = s.clone();
    label = re_ratio_expr().replace_all(&label, "").to_string();
    label = re_side().replace_all(&label, "").to_string();
    label = re_tap().replace_all(&label, "").to_string();
    label = re_label_tap_pos().replace_all(&label, "").to_string();
    label = re_phase_pair().replace_all(&label, "").to_string();
    label = re_phase_low().replace_all(&label, "").to_string();
    label = re_label_phase_num().replace_all(&label, "").to_string();
    label = re_time().replace_all(&label, "").to_string();
    label = re_kv().replace_all(&label, "").to_string();
    label = re_label_sep().replace_all(&label, " ").to_string();
    let label = label.trim().to_string();

    serde_json::json!({ "dims": Value::Object(dims), "label": label, "derived": derived })
}

/// 归一化整表（与前端 normalizeTable 一致）
/// measured_values: [{param, unit, value}]
pub fn normalize_table(measured_values: &Value) -> Value {
    let arr = measured_values.as_array().cloned().unwrap_or_default();
    let mut rows: Vec<Value> = Vec::with_capacity(arr.len());
    for v in &arr {
        let param = v.get("param").and_then(|x| x.as_str()).unwrap_or("");
        let parsed = parse_param(param);
        // JS String(v.value ?? "")：数字直接 toString（无引号）
        let value_str = match v.get("value") {
            Some(Value::Null) | None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
        };
        let value_str = value_str.trim().to_string();
        let value = parse_float_js(&value_str).filter(|x| x.is_finite());
        let value_str_out = if value_str.is_empty() || value_str == "/" {
            None
        } else {
            Some(value_str.clone())
        };
        let unit = v
            .get("unit")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        rows.push(serde_json::json!({
            "raw": v.get("param").and_then(|x| x.as_str()).unwrap_or(""),
            "label": parsed["label"],
            "dims": parsed["dims"],
            "value": value,
            "valueStr": value_str_out,
            "unit": unit,
            "derived": parsed["derived"]
        }));
    }

    // 维度汇总（保持插入序）
    let mut dim_map: HashMap<String, Vec<Value>> = HashMap::new();
    let mut dim_order: Vec<String> = Vec::new();
    for r in &rows {
        if let Some(obj) = r["dims"].as_object() {
            for (k, val) in obj {
                if !dim_map.contains_key(k) {
                    dim_order.push(k.clone());
                    dim_map.insert(k.clone(), Vec::new());
                }
                let list = dim_map.get_mut(k).unwrap();
                if !list.contains(val) {
                    list.push(val.clone());
                }
            }
        }
    }
    let dims: Vec<Value> = dim_order
        .iter()
        .map(|k| {
            let mut values = dim_map.get(k).cloned().unwrap_or_default();
            values.sort_by(|a, b| match (a, b) {
                (Value::Number(x), Value::Number(y)) => x
                    .as_f64()
                    .unwrap_or(0.0)
                    .partial_cmp(&y.as_f64().unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal),
                _ => a.to_string().cmp(&b.to_string()),
            });
            serde_json::json!({ "key": k, "values": values })
        })
        .collect();

    let mut units: Vec<String> = Vec::new();
    for r in &rows {
        if let Some(u) = r["unit"].as_str() {
            if !u.is_empty() && !units.contains(&u.to_string()) {
                units.push(u.to_string());
            }
        }
    }
    let missing: Vec<String> = rows
        .iter()
        .filter(|r| r["value"].is_null())
        .filter_map(|r| r["raw"].as_str().map(|s| s.to_string()))
        .collect();

    // 可解析行占比 ≥50% 视为 rule，否则 flat
    let structured = rows
        .iter()
        .filter(|r| {
            !r["dims"].as_object().map(|o| o.is_empty()).unwrap_or(true)
                || r["derived"].as_bool() == Some(true)
        })
        .count();
    let parse = if !rows.is_empty() && structured * 2 >= rows.len() {
        "rule"
    } else {
        "flat"
    };

    serde_json::json!({ "parse": parse, "rows": rows, "dims": dims, "units": units, "missing": missing })
}

/// 按 { label, time? } 找行（派生比值 num/den 定位用）
/// 精确 label 优先，其次 includes；time 指定时必须匹配 dims.time
pub fn find_row(rows: &[Value], label: Option<&str>, time: Option<&str>) -> Option<Value> {
    let ok = |r: &Value| -> bool {
        if r["derived"].as_bool() == Some(true) {
            return false;
        }
        if let Some(t) = time {
            if r["dims"]["time"].as_str() != Some(t) {
                return false;
            }
        }
        if let Some(l) = label {
            let rl = r["label"].as_str().unwrap_or("");
            if rl != l && !rl.contains(l) {
                return false;
            }
        }
        true
    };
    // 精确 label 优先
    if let Some(l) = label {
        if let Some(r) = rows.iter().find(|r| {
            ok(r)
                && r["label"].as_str() == Some(l)
                && (time
                    .map(|t| r["dims"]["time"].as_str() == Some(t))
                    .unwrap_or(true))
        }) {
            return Some(r.clone());
        }
    }
    rows.iter().find(|r| ok(r)).cloned()
}

/// 按 spec.filter 选行（checkPlan row_refs 解析用）
pub fn apply_filter(rows: &[Value], filter: Option<&Value>) -> Vec<Value> {
    let Some(f) = filter else {
        return rows.to_vec();
    };
    let dim = f.get("dim").and_then(|v| v.as_str());
    let in_list = f.get("in").and_then(|v| v.as_array());
    if let (Some(d), Some(arr)) = (dim, in_list) {
        return rows
            .iter()
            .filter(|r| {
                arr.iter()
                    .any(|v| r["dims"].get(d).map(|x| x.to_string()) == Some(v.to_string()))
            })
            .cloned()
            .collect();
    }
    if let Some(li) = f.get("labelIncludes").and_then(|v| v.as_str()) {
        return rows
            .iter()
            .filter(|r| r["label"].as_str().unwrap_or("").contains(li))
            .cloned()
            .collect();
    }
    if let Some(l) = f.get("label").and_then(|v| v.as_str()) {
        return rows
            .iter()
            .filter(|r| r["label"].as_str() == Some(l))
            .cloned()
            .collect();
    }
    rows.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 单位归一：基准/换算/无法识别
    #[test]
    fn unit_conversion() {
        let v = to_base(&json!(1.5), &json!("mΩ")).unwrap();
        assert_eq!(v["base"], "Ω");
        assert!((v["value"].as_f64().unwrap() - 1.5e-3).abs() < 1e-15);
        let v = to_base(&json!(100), &json!("kV")).unwrap();
        assert_eq!(v["base"], "V");
        assert_eq!(v["value"].as_f64().unwrap(), 100_000.0);
        // μ 的两种 Unicode 变体
        assert!(normalize_unit("\u{00B5}Ω").is_some());
        assert!(normalize_unit("\u{03BC}Ω").is_some());
        // 无法识别 → None（不介入）
        assert!(to_base(&json!(1), &json!("pC")).is_none());
        assert!(to_base(&json!("abc"), &json!("%")).is_none());
        // 空单位 = 无单位基准
        assert!(to_base(&json!(2), &json!(null)).is_some());
    }

    /// param 维度解析：侧/分接/时间/相/电压
    #[test]
    fn parse_param_dims() {
        let p = parse_param("高压侧 1 A-0 绝缘电阻");
        assert_eq!(p["dims"]["side"], "高压侧");
        assert_eq!(p["dims"]["tap"], 1);
        assert_eq!(p["dims"]["phase"], "A");
        assert!(p["label"].as_str().unwrap().contains("绝缘电阻"));

        let p = parse_param("分接5 误差");
        assert_eq!(p["dims"]["tap"], 5);
        assert_eq!(p["label"], "误差");

        let p = parse_param("10min 直流电阻");
        assert_eq!(p["dims"]["time"], "10min");

        let p = parse_param("15s 绝缘电阻");
        assert_eq!(p["dims"]["time"], "15s");

        let p = parse_param("AB/ab 电压");
        assert_eq!(p["dims"]["phase"], "AB/ab");

        let p = parse_param("110kV 变比");
        assert_eq!(p["dims"]["kv"], 110.0);
    }

    /// 派生量行：吸收比不提取 time
    #[test]
    fn parse_param_derived() {
        let p = parse_param("吸收比 R60s/R15s");
        assert_eq!(p["derived"], true);
        assert!(p["dims"].get("time").is_none());
    }

    /// normalizeTable：rule/flat 判定 + 缺失值
    #[test]
    fn normalize_table_parse_mode() {
        let t = normalize_table(&json!([
            { "param": "高压侧 误差", "value": "1.2", "unit": "%" },
            { "param": "低压侧 误差", "value": "/", "unit": "%" }
        ]));
        assert_eq!(t["parse"], "rule");
        assert_eq!(t["rows"].as_array().unwrap().len(), 2);
        assert_eq!(t["missing"].as_array().unwrap().len(), 1);
        assert_eq!(t["dims"].as_array().unwrap()[0]["key"], "side");

        // 全自由文本 → flat
        let t = normalize_table(&json!([
            { "param": "外观检查", "value": "合格" },
            { "param": "铭牌核对", "value": "一致" }
        ]));
        assert_eq!(t["parse"], "flat");
    }

    /// findRow：精确 label 优先 + time 过滤
    #[test]
    fn find_row_priority() {
        let t = normalize_table(&json!([
            { "param": "15s 绝缘电阻", "value": "100" },
            { "param": "10min 绝缘电阻", "value": "200" },
            { "param": "绝缘电阻比", "value": "2.1" }
        ]));
        let rows = t["rows"].as_array().unwrap();
        let r = find_row(rows, Some("绝缘电阻"), Some("10min")).unwrap();
        assert_eq!(r["value"], 200.0);
        let r = find_row(rows, Some("绝缘电阻"), None).unwrap();
        assert_eq!(r["value"], 100.0);
        assert!(find_row(rows, Some("不存在"), None).is_none());
    }
}
