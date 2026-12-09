// ============================================================================
// 表格解析（P5-C2d）：popo table 节点 → 标准化表格
// ----------------------------------------------------------------------------
// 移植自前端 utils/tableParse.js（语义逐行对齐）：
//   - HTML 行解析（<tr>/<td>，含 colspan/rowspan 属性）
//   - 列定义构建（group/unit 非空 → measure，否则 dim；group 内嵌单位提取）
//   - 元数据行识别（试验频率/试验环境/备注/规程要求/试验人员）
//   - 双源校验（HTML 行数 × structured rows 抽样一致性）
// 纯规则算法，无 LLM 依赖。
// ============================================================================
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// 元数据行识别规则（首列文本锚定匹配，与前端 META_RULES 一致）
fn classify_meta(first_text: &str) -> Option<&'static str> {
    let s = first_text.trim();
    if s.is_empty() {
        return None;
    }
    let rules: [(&str, &str); 5] = [
        (r"^试验频率", "frequency"),
        (r"^试验环境|^环境温度", "environment"),
        (r"^备注", "note"),
        (r"^规程要求|^规程", "note"),
        (r"^试验人员|^试验日期", "discard"),
    ];
    for (pat, ty) in rules {
        if Regex::new(pat).unwrap().is_match(s) {
            return Some(ty);
        }
    }
    None
}

/// 解析 group 字符串中的单位：「高压侧测量值(pC)」→ { group, unit }（兼容全角/半角括号）
fn parse_group_unit(group_str: &str) -> (Option<String>, Option<String>) {
    if group_str.is_empty() {
        return (None, None);
    }
    if let Some(m) = Regex::new(r"^(.+?)[（(](.+?)[)）]$")
        .unwrap()
        .captures(group_str)
    {
        let group = m[1].trim().to_string();
        let unit = m[2].trim().to_string();
        (
            if group.is_empty() { None } else { Some(group) },
            if unit.is_empty() { None } else { Some(unit) },
        )
    } else {
        let g = group_str.trim().to_string();
        (if g.is_empty() { None } else { Some(g) }, None)
    }
}

/// 列名是否为单相标识（A / B / C）
fn detect_phase(name: &str) -> Option<String> {
    let s = name.trim();
    // 单字母: A / B / C
    if s.len() == 1 {
        if let Some(c) = s.chars().next() {
            if matches!(c, 'A'..='C' | 'a'..='c') {
                return Some(c.to_ascii_uppercase().to_string());
            }
        }
    }
    // 后缀模式: Ua / Ub / Uc / 相电压Ua
    if let Some(m) = Regex::new(r"[Uu]([A-Ca-c])$").unwrap().captures(s) {
        return Some(m[1].to_uppercase());
    }
    // 前缀模式: A相 / B相 / C相
    if let Some(m) = Regex::new(r"^([A-Ca-c])相").unwrap().captures(s) {
        return Some(m[1].to_uppercase());
    }
    None
}

/// 解析 HTML 表格为行列表：[[{text, colspan, rowspan}]]
fn parse_html_rows(html: &str) -> Vec<Vec<Value>> {
    let tr_re = Regex::new(r"(?s)<tr[^>]*>(.*?)</tr>").unwrap();
    let td_re = Regex::new(r"(?s)<td([^>]*)>(.*?)</td>").unwrap();
    let tag_re = Regex::new(r"<[^>]*>").unwrap();
    let colspan_re = Regex::new(r#"colspan=\"(\d+)\""#).unwrap();
    let rowspan_re = Regex::new(r#"rowspan=\"(\d+)\""#).unwrap();
    let mut rows = Vec::new();
    for tm in tr_re.captures_iter(html) {
        let mut cells = Vec::new();
        for cm in td_re.captures_iter(&tm[1]) {
            let text = tag_re.replace_all(&cm[2], "").trim().to_string();
            let colspan = colspan_re
                .captures(&cm[1])
                .and_then(|m| m[1].parse::<i64>().ok())
                .unwrap_or(1);
            let rowspan = rowspan_re
                .captures(&cm[1])
                .and_then(|m| m[1].parse::<i64>().ok())
                .unwrap_or(1);
            cells.push(serde_json::json!({ "text": text, "colspan": colspan, "rowspan": rowspan }));
        }
        rows.push(cells);
    }
    rows
}

/// 从 popo headers 构建列定义（group 或 unit 非空 → measure；否则 dim）
fn build_columns(headers: &[Value]) -> Vec<Value> {
    headers
        .iter()
        .map(|h| {
            let group_raw = h.get("group").and_then(|v| v.as_str()).unwrap_or("");
            let (group, group_unit) = parse_group_unit(group_raw);
            let unit = h
                .get("unit")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or(group_unit);
            let role = if h
                .get("group")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .is_some()
                || h.get("unit")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .is_some()
            {
                "measure"
            } else {
                "dim"
            };
            let name = h.get("name").and_then(|v| v.as_str()).unwrap_or("");
            serde_json::json!({
                "key": name,
                "role": role,
                "group": group,
                "unit": unit,
                "phase": detect_phase(name)
            })
        })
        .collect()
}

/// 将原始文本/类型化值转为 number | null（优先 typed value；"/" "—" 空 → null）
fn to_number(raw_text: &str, typed_value: Option<&Value>) -> Option<Value> {
    if let Some(Value::Number(n)) = typed_value {
        // 保留原始整数/浮点形态
        return Some(Value::from(n.clone()));
    }
    let text = raw_text.trim();
    if text.is_empty() || text == "/" || text == "—" || text == "-" {
        return None;
    }
    // JS parseFloat 语义：取前导数值
    let t = text.trim_start();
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
    let n: f64 = t[..i].parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    // JS Number 语义：整数形式保持整数（50 而非 50.0）
    if n.fract() == 0.0 && !t[..i].contains('.') && n.abs() <= i64::MAX as f64 {
        return Some(Value::from(n as i64));
    }
    Some(Value::from(n))
}

/// 取 structured row 某列的原始文本（raw 优先，回退 value 的字符串形态）
fn srow_cell_raw(sr: &Value, key: &str) -> String {
    let cell = sr.get("cells").and_then(|c| c.get(key));
    cell.and_then(|c| c.get("raw"))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        })
        .or_else(|| {
            cell.and_then(|c| c.get("value"))
                .filter(|v| !v.is_null())
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
        })
        .unwrap_or_default()
}

/// 从 structured row 或 HTML cells 构建标准化数据行 { dims, values }
fn build_data_row(s_row: Option<&Value>, html_cells: Option<&[Value]>, columns: &[Value]) -> Value {
    let mut dims = Map::new();
    let mut values = Map::new();
    for (i, col) in columns.iter().enumerate() {
        let key = col["key"].as_str().unwrap_or("").to_string();
        let (raw, typed): (String, Option<Value>) = if let Some(sr) = s_row {
            (
                srow_cell_raw(sr, &key),
                sr.get("cells")
                    .and_then(|c| c.get(&key))
                    .and_then(|c| c.get("value"))
                    .cloned()
                    .filter(|v| !v.is_null()),
            )
        } else if let Some(cells) = html_cells {
            if let Some(c) = cells.get(i) {
                (c["text"].as_str().unwrap_or("").to_string(), None)
            } else {
                (String::new(), None)
            }
        } else {
            (String::new(), None)
        };
        if col["role"] == "dim" {
            dims.insert(key, Value::String(raw));
        } else {
            values.insert(key, to_number(&raw, typed.as_ref()).unwrap_or(Value::Null));
        }
    }
    serde_json::json!({ "dims": Value::Object(dims), "values": Value::Object(values) })
}

/// 从元数据行提取 conditions / notes
fn extract_meta(
    s_row: Option<&Value>,
    html_cells: Option<&[Value]>,
    columns: &[Value],
    meta_type: &str,
    conditions: &mut Map<String, Value>,
    notes: &mut Vec<String>,
) {
    if meta_type == "discard" {
        return;
    }
    let get_cell = |i: usize| -> String {
        if let Some(sr) = s_row {
            let key = columns.get(i).and_then(|c| c["key"].as_str()).unwrap_or("");
            srow_cell_raw(sr, key)
        } else {
            html_cells
                .and_then(|c| c.get(i))
                .and_then(|c| c["text"].as_str())
                .unwrap_or("")
                .to_string()
        }
    };
    if meta_type == "frequency" {
        let mut freq = Map::new();
        for (i, col) in columns.iter().enumerate() {
            if col["role"] == "measure" {
                if let Some(v) = to_number(&get_cell(i), None) {
                    freq.insert(col["key"].as_str().unwrap_or("").to_string(), v);
                }
            }
        }
        let unit = columns
            .iter()
            .find(|c| c["role"] == "measure")
            .and_then(|c| c["unit"].as_str())
            .unwrap_or("Hz")
            .to_string();
        let mut obj = Map::new();
        obj.insert("unit".into(), Value::String(unit));
        for (k, v) in freq {
            obj.insert(k, v);
        }
        conditions.insert("frequency".into(), Value::Object(obj));
    } else if meta_type == "environment" {
        let text: String = columns
            .iter()
            .enumerate()
            .map(|(i, _)| get_cell(i))
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(m) = Regex::new(r"温度[:：]?\s*(\d+(?:\.\d+)?)\s*℃?")
            .unwrap()
            .captures(&text)
        {
            conditions.insert(
                "temperature".into(),
                serde_json::json!({ "value": m[1].parse::<f64>().unwrap_or(0.0), "unit": "℃" }),
            );
        }
    } else if meta_type == "note" {
        let text: String = columns
            .iter()
            .enumerate()
            .map(|(i, _)| get_cell(i))
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .to_string();
        if !text.is_empty() {
            notes.push(text);
        }
    }
}

/// 双源校验：对比 HTML 行与 structured rows，报告差异
fn validate(
    html_rows: &[Vec<Value>],
    structured_rows: &[Value],
    header_count: usize,
    data_rows: &[Value],
) -> Value {
    let mut warnings: Vec<String> = Vec::new();
    let html_total = html_rows.len();
    let struct_total = structured_rows.len();
    let html_data_region = html_total.saturating_sub(header_count);
    if html_data_region != struct_total {
        let diff = html_data_region as i64 - struct_total as i64;
        warnings.push(if diff > 0 {
            format!("HTML 数据区 {html_data_region} 行 > structured {struct_total} 行（{diff} 行仅在 HTML 中）")
        } else {
            format!("structured {struct_total} 行 > HTML 数据区 {html_data_region} 行（异常）")
        });
    }
    // 抽样校验：首行 + 末行值一致性
    let mut samples: Vec<&Value> = Vec::new();
    if let Some(first) = structured_rows.first() {
        samples.push(first);
    }
    if let Some(last) = structured_rows.last() {
        if !samples.contains(&last) {
            samples.push(last);
        }
    }
    for sr in samples {
        let row_index = sr["row_index"].as_u64().unwrap_or(u64::MAX) as usize;
        let Some(html_row) = html_rows.get(row_index) else {
            warnings.push(format!("row_index {} 在 HTML 中未找到", sr["row_index"]));
            continue;
        };
        let first_key = sr
            .get("cells")
            .and_then(|c| c.as_object())
            .and_then(|o| o.keys().next())
            .cloned();
        if let Some(fk) = first_key {
            let sv = srow_cell_raw(sr, &fk);
            let hv = html_row
                .first()
                .and_then(|c| c["text"].as_str())
                .unwrap_or("");
            if !sv.is_empty() && !hv.is_empty() && sv != hv {
                warnings.push(format!(
                    "row_index {} 首列不一致: structured=\"{sv}\" html=\"{hv}\"",
                    sr["row_index"]
                ));
            }
        }
    }
    serde_json::json!({
        "htmlRowCount": html_total,
        "structuredRowCount": struct_total,
        "parsedDataRows": data_rows.len(),
        "warnings": warnings
    })
}

/// 解析 popo table 节点为标准化表格（与前端 parsePopoTable 一致）
/// table_node: { content: HTML, children: [{type: "table_data", title, headers, rows}] }
/// 无 table_data 子节点 / 无表头 → None
#[allow(clippy::needless_range_loop)]
pub fn parse_poco_table(table_node: Option<&Value>) -> Option<Value> {
    let node = table_node?;
    let html = node.get("content").and_then(|v| v.as_str()).unwrap_or("");
    let td = node
        .get("children")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.iter().find(|c| c["type"] == "table_data"))?;
    let headers = td
        .get("headers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let s_rows = td
        .get("rows")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if headers.is_empty() {
        return None;
    }

    // Step 1: 解析 HTML
    let html_rows = parse_html_rows(html);

    // Step 2: 确定表头行数（首个 structured data row 的 row_index 之前的行）
    let first_row_idx = s_rows
        .first()
        .and_then(|r| r["row_index"].as_u64())
        .map(|v| v as usize)
        .unwrap_or(html_rows.len());
    let header_count = first_row_idx.min(html_rows.len());

    // Step 3: 构建列定义
    let columns = build_columns(&headers);
    let dim_keys: Vec<String> = columns
        .iter()
        .filter(|c| c["role"] == "dim")
        .map(|c| c["key"].as_str().unwrap_or("").to_string())
        .collect();
    let measure_keys: Vec<String> = columns
        .iter()
        .filter(|c| c["role"] == "measure")
        .map(|c| c["key"].as_str().unwrap_or("").to_string())
        .collect();

    // Step 4: 逐行处理（跳过表头行）
    let mut rows: Vec<Value> = Vec::new();
    let mut conditions = Map::new();
    let mut notes: Vec<String> = Vec::new();
    let struct_row_map: HashMap<u64, &Value> = s_rows
        .iter()
        .filter_map(|r| r["row_index"].as_u64().map(|i| (i, r)))
        .collect();

    for i in header_count..html_rows.len() {
        let html_cells = &html_rows[i];
        let s_row = struct_row_map.get(&(i as u64)).copied();
        // 获取首列文本（用于元数据判定）
        let first_text = if let Some(sr) = s_row {
            if !dim_keys.is_empty() {
                srow_cell_raw(sr, &dim_keys[0])
            } else {
                sr.get("cells")
                    .and_then(|c| c.as_object())
                    .and_then(|o| o.values().next())
                    .and_then(|v| v.get("raw"))
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default()
            }
        } else {
            html_cells
                .first()
                .and_then(|c| c["text"].as_str())
                .unwrap_or("")
                .to_string()
        };
        if let Some(meta) = classify_meta(&first_text) {
            extract_meta(
                s_row,
                Some(html_cells),
                &columns,
                meta,
                &mut conditions,
                &mut notes,
            );
            continue;
        }
        rows.push(build_data_row(s_row, Some(html_cells), &columns));
    }

    // 补充：structured rows 中有但 HTML 遍历未覆盖的行（防御性处理）
    let mut covered: std::collections::HashSet<u64> =
        (header_count..html_rows.len()).map(|i| i as u64).collect();
    for sr in &s_rows {
        let idx = sr["row_index"].as_u64()?;
        if covered.remove(&idx) {
            continue;
        }
        let ft = if !dim_keys.is_empty() {
            srow_cell_raw(sr, &dim_keys[0])
        } else {
            String::new()
        };
        if classify_meta(&ft).is_none() {
            rows.push(build_data_row(Some(sr), None, &columns));
        }
    }

    // Step 5: 双源校验
    let validation = validate(&html_rows, &s_rows, header_count, &rows);
    let page = s_rows.first().and_then(|r| r.get("page")).cloned();

    Some(serde_json::json!({
        "title": td.get("title").and_then(|v| v.as_str()).unwrap_or(""),
        "page": page,
        "columns": columns,
        "dimKeys": dim_keys,
        "measureKeys": measure_keys,
        "rows": rows,
        "conditions": Value::Object(conditions),
        "notes": notes,
        "validation": validation,
        "raw": { "headers": headers, "rows": s_rows }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table_node() -> Value {
        json!({
            "content": "<table><tr><td>项目</td><td>测量值(%)</td></tr><tr><td>项目</td><td>测量值(%)</td></tr><tr><td>试验频率</td><td>50</td></tr><tr><td>误差</td><td>1.2</td></tr><tr><td>变比</td><td>2.0</td></tr></table>",
            "children": [{
                "type": "table_data",
                "title": "变比测试",
                "headers": [
                    { "name": "项目", "group": null, "unit": null },
                    { "name": "测量值", "group": "测量值(%)", "unit": null }
                ],
                "rows": [
                    { "row_index": 2, "page": 3, "cells": { "项目": { "raw": "试验频率", "value": "试验频率" }, "测量值": { "raw": "50", "value": 50 } } },
                    { "row_index": 3, "page": 3, "cells": { "项目": { "raw": "误差", "value": "误差" }, "测量值": { "raw": "1.2", "value": 1.2 } } },
                    { "row_index": 4, "page": 3, "cells": { "项目": { "raw": "变比", "value": "变比" }, "测量值": { "raw": "2.0", "value": 2.0 } } }
                ]
            }]
        })
    }

    /// 完整解析：列定义 + 元数据行 + 数据行 + 双源校验
    #[test]
    fn parse_full_table() {
        let t = table_node();
        let out = parse_poco_table(Some(&t)).unwrap();
        assert_eq!(out["title"], "变比测试");
        assert_eq!(out["page"], 3);
        assert_eq!(out["dimKeys"], json!(["项目"]));
        assert_eq!(out["measureKeys"], json!(["测量值"]));
        assert_eq!(out["columns"][1]["unit"], "%");
        // 试验频率行 → conditions（元数据，不进数据行）
        assert_eq!(out["conditions"]["frequency"]["测量值"], 50);
        assert_eq!(out["conditions"]["frequency"]["unit"], "%");
        // 2 条数据行
        assert_eq!(out["rows"].as_array().unwrap().len(), 2);
        assert_eq!(out["rows"][0]["dims"]["项目"], "误差");
        assert_eq!(out["rows"][0]["values"]["测量值"], 1.2);
        // 双源校验：HTML 数据区 3 行 = structured 3 行
        assert_eq!(out["validation"]["warnings"].as_array().unwrap().len(), 0);
    }

    /// 无 table_data / 无表头 → None
    #[test]
    fn parse_missing_table_data() {
        assert!(parse_poco_table(None).is_none());
        assert!(parse_poco_table(Some(&json!({ "content": "<table></table>" }))).is_none());
        assert!(parse_poco_table(Some(&json!({
            "content": "<table></table>",
            "children": [{ "type": "table_data", "headers": [] }]
        })))
        .is_none());
    }

    /// 备注行 → notes；首列不一致 → warnings
    #[test]
    fn parse_notes_and_warnings() {
        let t = json!({
            "content": "<table><tr><td>项目</td><td>值</td></tr><tr><td>备注</td><td>按规程</td></tr><tr><td>误差X</td><td>1</td></tr></table>",
            "children": [{
                "type": "table_data",
                "headers": [
                    { "name": "项目" },
                    { "name": "值", "unit": "%" }
                ],
                "rows": [
                    { "row_index": 1, "cells": { "项目": { "raw": "备注" }, "值": { "raw": "按规程" } } },
                    { "row_index": 2, "cells": { "项目": { "raw": "误差" }, "值": { "raw": "1", "value": 1 } } }
                ]
            }]
        });
        let out = parse_poco_table(Some(&t)).unwrap();
        assert_eq!(out["notes"], json!(["备注 按规程"]));
        // structured 首列「误差」vs HTML「误差X」→ 首列不一致告警
        assert!(out["validation"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("首列不一致")));
    }
}
