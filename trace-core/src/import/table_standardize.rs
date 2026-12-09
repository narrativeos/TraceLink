// ============================================================================
// 表格标准化（popo table 节点 → StandardTable，纯规则无 LLM）
// ----------------------------------------------------------------------------
// 从前端 tableParse.js 移植（P4b P0：标准化前移到导入阶段）。
// 双源校验：HTML 完整性 × structured rows 类型信息。
// ============================================================================
use regex::Regex;
use serde_json::{json, Value};

const META_RULES: &[(&str, &str)] = &[
    (r"^试验频率", "frequency"),
    (r"^试验环境|^环境温度", "environment"),
    (r"^备注", "note"),
    (r"^规程要求|^规程", "note"),
    (r"^试验人员|^试验日期", "discard"),
];

fn parse_group_unit(group_str: &str) -> (Option<String>, Option<String>) {
    if group_str.is_empty() {
        return (None, None);
    }
    let re = Regex::new(r"^(.+?)[（(](.+?)[)）]$").unwrap();
    if let Some(caps) = re.captures(group_str) {
        (
            Some(caps[1].trim().to_string()),
            Some(caps[2].trim().to_string()),
        )
    } else {
        (Some(group_str.trim().to_string()), None)
    }
}

fn detect_phase(name: &str) -> Option<String> {
    let s = name.trim();
    if s.len() == 1 {
        let c = s.chars().next().unwrap().to_ascii_uppercase();
        if c == 'A' || c == 'B' || c == 'C' {
            return Some(c.to_string());
        }
    }
    if s.len() >= 2 {
        let last = s.chars().last().unwrap().to_ascii_uppercase();
        let prev = s.chars().rev().nth(1).unwrap_or(' ');
        if (last == 'A' || last == 'B' || last == 'C') && prev.eq_ignore_ascii_case(&'u') {
            return Some(last.to_string());
        }
    }
    if s.ends_with('相') && s.len() >= 2 {
        let c = s.chars().next().unwrap().to_ascii_uppercase();
        if c == 'A' || c == 'B' || c == 'C' {
            return Some(c.to_string());
        }
    }
    None
}

fn parse_html_rows(html: &str) -> Vec<Vec<(String, i32, i32)>> {
    let mut rows = Vec::new();
    let tr_re = Regex::new(r"<tr[^>]*>(.*?)</tr>").unwrap();
    let td_re = Regex::new(r"<td([^>]*)>(.*?)</td>").unwrap();
    let colspan_re = Regex::new(r#"colspan="(\d+)""#).unwrap();
    let rowspan_re = Regex::new(r#"rowspan="(\d+)""#).unwrap();
    let tag_re = Regex::new(r"<[^>]*>").unwrap();
    for tr_caps in tr_re.captures_iter(html) {
        let row_html = &tr_caps[1];
        let mut cells = Vec::new();
        for td_caps in td_re.captures_iter(row_html) {
            let attrs = &td_caps[1];
            let text = tag_re.replace_all(&td_caps[2], "").trim().to_string();
            let colspan = colspan_re
                .captures(attrs)
                .and_then(|c| c[1].parse::<i32>().ok())
                .unwrap_or(1);
            let rowspan = rowspan_re
                .captures(attrs)
                .and_then(|c| c[1].parse::<i32>().ok())
                .unwrap_or(1);
            cells.push((text, colspan, rowspan));
        }
        rows.push(cells);
    }
    rows
}

fn build_columns(headers: &[Value]) -> Vec<Value> {
    headers
        .iter()
        .map(|h| {
            let name = h.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let group_raw = h.get("group").and_then(|v| v.as_str()).unwrap_or("");
            let unit_raw = h.get("unit").and_then(|v| v.as_str()).unwrap_or("");
            let (group, group_unit) = parse_group_unit(group_raw);
            let unit = if !unit_raw.is_empty() {
                Some(unit_raw.to_string())
            } else {
                group_unit
            };
            let role = if !group_raw.is_empty() || !unit_raw.is_empty() {
                "measure"
            } else {
                "dim"
            };
            let phase = detect_phase(name);
            json!({ "key": name, "role": role, "group": group, "unit": unit, "phase": phase })
        })
        .collect()
}

fn classify_meta(first_text: &str) -> Option<&'static str> {
    let s = first_text.trim();
    if s.is_empty() {
        return None;
    }
    for (pattern, meta_type) in META_RULES {
        if let Ok(re) = Regex::new(pattern) {
            if re.is_match(s) {
                return Some(meta_type);
            }
        }
    }
    None
}

fn to_number(raw_text: &str, typed_value: Option<&Value>) -> Option<f64> {
    if let Some(tv) = typed_value {
        if let Some(n) = tv.as_f64() {
            return Some(n);
        }
    }
    let text = raw_text.trim();
    if text.is_empty() || text == "/" || text == "—" || text == "-" {
        return None;
    }
    text.parse::<f64>().ok()
}

fn build_data_row(
    s_row: Option<&Value>,
    html_cells: Option<&Vec<(String, i32, i32)>>,
    columns: &[Value],
) -> Value {
    let mut dims = serde_json::Map::new();
    let mut values = serde_json::Map::new();
    for (i, col) in columns.iter().enumerate() {
        let key = col.get("key").and_then(|v| v.as_str()).unwrap_or("");
        let role = col.get("role").and_then(|v| v.as_str()).unwrap_or("dim");
        let (raw, typed) = if let Some(sr) = s_row {
            let cell = sr.get("cells").and_then(|c| c.get(key));
            let raw = cell
                .and_then(|c| c.get("raw"))
                .and_then(|v| v.as_str())
                .map(String::from)
                .or_else(|| {
                    cell.and_then(|c| c.get("value"))
                        .and_then(|v| v.as_str())
                        .map(String::from)
                })
                .unwrap_or_default();
            let typed = cell.and_then(|c| c.get("value"));
            (raw, typed)
        } else if let Some(cells) = html_cells {
            if i < cells.len() {
                (cells[i].0.clone(), None)
            } else {
                (String::new(), None)
            }
        } else {
            (String::new(), None)
        };
        if role == "dim" {
            dims.insert(key.to_string(), json!(raw));
        } else {
            values.insert(key.to_string(), json!(to_number(&raw, typed)));
        }
    }
    json!({ "dims": dims, "values": values })
}

fn extract_meta(
    s_row: Option<&Value>,
    html_cells: Option<&Vec<(String, i32, i32)>>,
    columns: &[Value],
    meta_type: &str,
    conditions: &mut serde_json::Map<String, Value>,
    notes: &mut Vec<String>,
) {
    if meta_type == "discard" {
        return;
    }
    let get_cell = |i: usize| -> String {
        if let Some(sr) = s_row {
            let key = columns
                .get(i)
                .and_then(|c| c.get("key"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            sr.get("cells")
                .and_then(|c| c.get(key))
                .and_then(|c| c.get("raw"))
                .and_then(|v| v.as_str())
                .map(String::from)
                .or_else(|| {
                    sr.get("cells")
                        .and_then(|c| c.get(key))
                        .and_then(|c| c.get("value"))
                        .and_then(|v| v.as_str())
                        .map(String::from)
                })
                .unwrap_or_default()
        } else {
            html_cells
                .and_then(|cells| cells.get(i))
                .map(|c| c.0.clone())
                .unwrap_or_default()
        }
    };
    if meta_type == "frequency" {
        let mut freq = serde_json::Map::new();
        for (i, col) in columns.iter().enumerate() {
            if col.get("role").and_then(|v| v.as_str()) == Some("measure") {
                let key = col.get("key").and_then(|v| v.as_str()).unwrap_or("");
                if let Some(v) = to_number(&get_cell(i), None) {
                    freq.insert(key.to_string(), json!(v));
                }
            }
        }
        let unit = columns
            .iter()
            .find(|c| c.get("role").and_then(|v| v.as_str()) == Some("measure"))
            .and_then(|c| c.get("unit"))
            .and_then(|v| v.as_str())
            .unwrap_or("Hz")
            .to_string();
        freq.insert("unit".into(), json!(unit));
        conditions.insert("frequency".into(), Value::Object(freq));
    } else if meta_type == "environment" {
        let text: String = (0..columns.len())
            .map(&get_cell)
            .collect::<Vec<_>>()
            .join(" ");
        if let Ok(re) = Regex::new(r"温度[:：]?\s*(\d+(?:\.\d+)?)\s*℃?") {
            if let Some(caps) = re.captures(&text) {
                if let Ok(val) = caps[1].parse::<f64>() {
                    conditions.insert("temperature".into(), json!({ "value": val, "unit": "℃" }));
                }
            }
        }
    } else if meta_type == "note" {
        let text: String = (0..columns.len())
            .map(get_cell)
            .collect::<Vec<_>>()
            .join(" ");
        if !text.trim().is_empty() {
            notes.push(text.trim().to_string());
        }
    }
}

fn validate(
    html_rows: &[Vec<(String, i32, i32)>],
    structured_rows: &[Value],
    header_count: usize,
    data_rows: &[Value],
) -> Value {
    let mut warnings: Vec<String> = Vec::new();
    let html_total = html_rows.len();
    let struct_total = structured_rows.len();
    let html_data_region = html_total.saturating_sub(header_count);
    if html_data_region != struct_total {
        let diff = html_data_region as i32 - struct_total as i32;
        warnings.push(if diff > 0 {
            format!(
                "HTML 数据区 {} 行 > structured {} 行（{} 行仅在 HTML 中）",
                html_data_region, struct_total, diff
            )
        } else {
            format!(
                "structured {} 行 > HTML 数据区 {} 行（异常）",
                struct_total, html_data_region
            )
        });
    }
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
        let row_idx = sr.get("row_index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if row_idx < html_rows.len() {
            let html_row = &html_rows[row_idx];
            if let Some(cells_obj) = sr.get("cells").and_then(|c| c.as_object()) {
                if let Some((_, first_cell)) = cells_obj.iter().next() {
                    let sv = first_cell.get("raw").and_then(|v| v.as_str()).unwrap_or("");
                    let hv = html_row.first().map(|c| c.0.as_str()).unwrap_or("");
                    if !sv.is_empty() && !hv.is_empty() && sv != hv {
                        warnings.push(format!(
                            "row_index {} 首列不一致: structured=\"{}\" html=\"{}\"",
                            row_idx, sv, hv
                        ));
                    }
                }
            }
        } else {
            warnings.push(format!("row_index {} 在 HTML 中未找到", row_idx));
        }
    }
    json!({ "htmlRowCount": html_total, "structuredRowCount": struct_total, "parsedDataRows": data_rows.len(), "warnings": warnings })
}

/// 列角色标注（规则词表优先，P4b §5.5 Step 1a）
/// 返回每个 header 的角色：item / standard / measured / unit / conclusion / dim
pub fn annotate_column_roles(headers: &[Value]) -> Vec<Value> {
    headers
        .iter()
        .map(|h| {
            let name = h.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let role = detect_column_role(name);
            json!({ "name": name, "role": role })
        })
        .collect()
}

/// 规则词表判定列角色
fn detect_column_role(name: &str) -> &'static str {
    let s = name.trim();
    // item: 检测项目/试验项目/项目/名称
    if s.contains("检测项目") || s.contains("试验项目") || s == "项目" || s.contains("名称")
    {
        return "item";
    }
    // standard: 标准值/标准/限值/要求
    if s.contains("标准值") || s == "标准" || s.contains("限值") || s.contains("要求") {
        return "standard";
    }
    // measured: 实测值/实测/测量值/结果
    if s.contains("实测值") || s == "实测" || s.contains("测量值") || s == "结果" {
        return "measured";
    }
    // unit: 单位
    if s == "单位" || s.contains("单位") {
        return "unit";
    }
    // conclusion: 结论/判定/是否合格
    if s.contains("结论") || s.contains("判定") || s.contains("是否合格") {
        return "conclusion";
    }
    // dim: 分接/相/侧/时间/电压等级
    if s.contains("分接")
        || s == "相"
        || s.contains("侧")
        || s.contains("时间")
        || s.contains("电压等级")
    {
        return "dim";
    }
    // 默认：有 group/unit 的列在 build_columns 中已标为 measure，这里标为 dim
    "dim"
}

/// 行粒度判定（P4b §5.5 Step 1b Level 1：规则确定，不调 LLM）
pub fn determine_row_granularity(columns: &[Value], rows: &[Value]) -> Value {
    let col_roles: Vec<&str> = columns
        .iter()
        .filter_map(|c| c.get("role").and_then(|v| v.as_str()))
        .collect();
    let has_item = col_roles.contains(&"item");
    let has_dim = col_roles.contains(&"dim");
    if !has_item {
        return json!({ "granularity": "llm_fallback", "reason": "无 item 列" });
    }
    let item_key = columns
        .iter()
        .find(|c| c.get("role").and_then(|v| v.as_str()) == Some("item"))
        .and_then(|c| c.get("key"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut unique_items: std::collections::HashSet<String> = std::collections::HashSet::new();
    for row in rows {
        if let Some(val) = row
            .get("dims")
            .and_then(|d| d.get(item_key))
            .and_then(|v| v.as_str())
        {
            if !val.is_empty() {
                unique_items.insert(val.to_string());
            }
        }
    }
    if has_dim {
        json!({ "granularity": "item_with_dims", "group_key": item_key, "reason": "有 item 列 + dim 列" })
    } else if unique_items.len() <= 1 && rows.len() > 1 {
        json!({ "granularity": "merged_item", "group_key": item_key, "reason": "item 值重复/单值多行" })
    } else {
        json!({ "granularity": "row_per_item", "group_key": item_key, "reason": "item 唯一无 dim" })
    }
}

/// 行→检测项提取（P4b §5.5 Step 1c，按粒度）
pub fn extract_items_from_table(std_table: &Value, granularity: &Value) -> Vec<Value> {
    let rows = match std_table.get("rows").and_then(|v| v.as_array()) {
        Some(r) => r,
        None => return vec![],
    };
    let columns = std_table
        .get("columns")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let title = std_table
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let gran = granularity
        .get("granularity")
        .and_then(|v| v.as_str())
        .unwrap_or("row_per_item");
    let group_key = granularity
        .get("group_key")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let get_col = |role: &str| -> Option<String> {
        columns
            .iter()
            .find(|c| c.get("role").and_then(|v| v.as_str()) == Some(role))
            .and_then(|c| c.get("key"))
            .and_then(|v| v.as_str())
            .map(String::from)
    };
    let _item_col = get_col("item");
    let standard_col = get_col("standard");
    let measured_col = get_col("measured");
    let unit_col = get_col("unit");
    let conclusion_col = get_col("conclusion");
    let mut items: Vec<Value> = Vec::new();
    match gran {
        "row_per_item" => {
            for row in rows {
                let name = row
                    .get("dims")
                    .and_then(|d| d.get(group_key))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                let measured = measured_col
                    .as_ref()
                    .and_then(|mc| row.get("values").and_then(|v| v.get(mc)))
                    .and_then(|v| v.as_f64());
                let standard = standard_col
                    .as_ref()
                    .and_then(|sc| row.get("values").and_then(|v| v.get(sc)))
                    .and_then(|v| v.as_f64());
                let unit = unit_col
                    .as_ref()
                    .and_then(|uc| {
                        row.get("dims")
                            .and_then(|d| d.get(uc))
                            .and_then(|v| v.as_str())
                    })
                    .map(String::from);
                let conclusion = conclusion_col
                    .as_ref()
                    .and_then(|cc| {
                        row.get("dims")
                            .and_then(|d| d.get(cc))
                            .and_then(|v| v.as_str())
                    })
                    .map(String::from);
                items.push(json!({
                    "name": name,
                    "measured_values": measured.map(|m| vec![json!({ "value": m, "unit": unit })]).unwrap_or_default(),
                    "standard_value": standard,
                    "item_conclusion": conclusion,
                    "source": "table",
                    "table_title": title,
                }));
            }
        }
        "item_with_dims" | "merged_item" => {
            let mut groups: std::collections::HashMap<String, Vec<&Value>> =
                std::collections::HashMap::new();
            for row in rows {
                let name = row
                    .get("dims")
                    .and_then(|d| d.get(group_key))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !name.is_empty() {
                    groups.entry(name.to_string()).or_default().push(row);
                }
            }
            for (name, group_rows) in &groups {
                let mut measured_values: Vec<Value> = Vec::new();
                for row in group_rows {
                    if let Some(mc) = &measured_col {
                        if let Some(val) = row
                            .get("values")
                            .and_then(|v| v.get(mc))
                            .and_then(|v| v.as_f64())
                        {
                            let param: String = row
                                .get("dims")
                                .and_then(|d| d.as_object())
                                .and_then(|obj| {
                                    obj.iter().find(|(k, _)| *k != group_key).map(|(k, v)| {
                                        format!("{}: {}", k, v.as_str().unwrap_or(""))
                                    })
                                })
                                .unwrap_or_default();
                            let unit = unit_col
                                .as_ref()
                                .and_then(|uc| {
                                    row.get("dims")
                                        .and_then(|d| d.get(uc))
                                        .and_then(|v| v.as_str())
                                })
                                .map(String::from);
                            measured_values
                                .push(json!({ "param": param, "value": val, "unit": unit }));
                        }
                    }
                }
                let standard = standard_col
                    .as_ref()
                    .and_then(|sc| {
                        group_rows
                            .first()
                            .and_then(|r| r.get("values").and_then(|v| v.get(sc.as_str())))
                    })
                    .and_then(|v| v.as_f64());
                let conclusion = conclusion_col
                    .as_ref()
                    .and_then(|cc| {
                        group_rows.first().and_then(|r| {
                            r.get("dims")
                                .and_then(|d| d.get(cc.as_str()))
                                .and_then(|v| v.as_str())
                        })
                    })
                    .map(String::from);
                items.push(json!({
                    "name": name,
                    "measured_values": measured_values,
                    "standard_value": standard,
                    "item_conclusion": conclusion,
                    "source": "table",
                    "table_title": title,
                }));
            }
        }
        _ => {}
    }
    items
}

#[allow(clippy::needless_range_loop)]
pub fn parse_popo_table(table_node: &Value) -> Option<Value> {
    let html = table_node
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let children = table_node.get("children").and_then(|v| v.as_array())?;
    let td = children
        .iter()
        .find(|c| c.get("type").and_then(|v| v.as_str()) == Some("table_data"))?;
    let headers = td.get("headers").and_then(|v| v.as_array())?.clone();
    let s_rows = td
        .get("rows")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if headers.is_empty() {
        return None;
    }

    let html_rows = parse_html_rows(html);
    let first_row_idx = s_rows
        .first()
        .and_then(|r| r.get("row_index").and_then(|v| v.as_u64()))
        .map(|v| v as usize)
        .unwrap_or(html_rows.len());
    let header_count = first_row_idx.min(html_rows.len());

    let columns = build_columns(&headers);
    let dim_keys: Vec<String> = columns
        .iter()
        .filter(|c| c.get("role").and_then(|v| v.as_str()) == Some("dim"))
        .filter_map(|c| c.get("key").and_then(|v| v.as_str()).map(String::from))
        .collect();
    let measure_keys: Vec<String> = columns
        .iter()
        .filter(|c| c.get("role").and_then(|v| v.as_str()) == Some("measure"))
        .filter_map(|c| c.get("key").and_then(|v| v.as_str()).map(String::from))
        .collect();

    let mut rows: Vec<Value> = Vec::new();
    let mut conditions = serde_json::Map::new();
    let mut notes: Vec<String> = Vec::new();
    let mut struct_row_map: std::collections::HashMap<usize, &Value> =
        std::collections::HashMap::new();
    for sr in &s_rows {
        if let Some(idx) = sr.get("row_index").and_then(|v| v.as_u64()) {
            struct_row_map.insert(idx as usize, sr);
        }
    }

    for i in header_count..html_rows.len() {
        let html_cells = &html_rows[i];
        let s_row = struct_row_map.get(&i);
        let first_text = if let Some(sr) = s_row {
            if !dim_keys.is_empty() {
                sr.get("cells")
                    .and_then(|c| c.get(&dim_keys[0]))
                    .and_then(|c| c.get("raw"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            } else {
                sr.get("cells")
                    .and_then(|c| c.as_object())
                    .and_then(|obj| obj.values().next())
                    .and_then(|c| c.get("raw"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            }
        } else {
            html_cells.first().map(|c| c.0.clone()).unwrap_or_default()
        };
        if let Some(meta_type) = classify_meta(&first_text) {
            extract_meta(
                s_row.copied(),
                Some(html_cells),
                &columns,
                meta_type,
                &mut conditions,
                &mut notes,
            );
            continue;
        }
        rows.push(build_data_row(s_row.copied(), Some(html_cells), &columns));
    }

    let covered: std::collections::HashSet<usize> = (header_count..html_rows.len()).collect();
    for sr in &s_rows {
        let idx = sr.get("row_index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if !covered.contains(&idx) {
            let ft = if !dim_keys.is_empty() {
                sr.get("cells")
                    .and_then(|c| c.get(&dim_keys[0]))
                    .and_then(|c| c.get("raw"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            } else {
                String::new()
            };
            if classify_meta(&ft).is_none() {
                rows.push(build_data_row(Some(sr), None, &columns));
            }
        }
    }

    let validation = validate(&html_rows, &s_rows, header_count, &rows);
    let page = s_rows.first().and_then(|r| r.get("page"));

    Some(json!({
        "title": td.get("title").and_then(|v| v.as_str()).unwrap_or(""),
        "page": page,
        "columns": columns,
        "dimKeys": dim_keys,
        "measureKeys": measure_keys,
        "rows": rows,
        "conditions": Value::Object(conditions),
        "notes": notes,
        "validation": validation,
        "raw": { "headers": headers, "rows": s_rows },
    }))
}

#[cfg(test)]
#[allow(clippy::approx_constant)] // 测试值 3.14 是字面量解析用例，非 PI 近似
mod tests {
    use super::*;

    #[test]
    fn test_parse_group_unit() {
        assert_eq!(
            parse_group_unit("高压侧测量值(pC)"),
            (Some("高压侧测量值".into()), Some("pC".into()))
        );
        assert_eq!(
            parse_group_unit("高压侧测量值（pC）"),
            (Some("高压侧测量值".into()), Some("pC".into()))
        );
        assert_eq!(
            parse_group_unit("检测项目"),
            (Some("检测项目".into()), None)
        );
        assert_eq!(parse_group_unit(""), (None, None));
    }

    #[test]
    fn test_detect_phase() {
        assert_eq!(detect_phase("A"), Some("A".into()));
        assert_eq!(detect_phase("B"), Some("B".into()));
        assert_eq!(detect_phase("Ua"), Some("A".into()));
        assert_eq!(detect_phase("A相"), Some("A".into()));
        assert_eq!(detect_phase("检测项目"), None);
    }

    #[test]
    fn test_classify_meta() {
        assert_eq!(classify_meta("试验频率"), Some("frequency"));
        assert_eq!(classify_meta("备注"), Some("note"));
        assert_eq!(classify_meta("绕组电阻"), None);
    }

    #[test]
    fn test_to_number() {
        assert_eq!(to_number("3.14", None), Some(3.14));
        assert_eq!(to_number("/", None), None);
        assert_eq!(to_number("—", None), None);
        assert_eq!(to_number("", None), None);
        assert_eq!(to_number("abc", None), None);
    }

    #[test]
    fn test_parse_popo_table_basic() {
        let node = json!({
            "content": "<table><tr><td>项目</td><td>标准值</td></tr><tr><td>绕组电阻</td><td>100</td></tr></table>",
            "children": [{
                "type": "table_data",
                "title": "测试表",
                "headers": [
                    {"name": "项目", "group": null, "unit": null},
                    {"name": "标准值", "group": "标准值", "unit": "Ω"}
                ],
                "rows": [
                    {"row_index": 1, "page": 5, "cells": {"项目": {"raw": "绕组电阻"}, "标准值": {"raw": "100", "value": 100.0}}}
                ]
            }]
        });
        let result = parse_popo_table(&node).unwrap();
        assert_eq!(result["title"], "测试表");
        assert_eq!(result["columns"].as_array().unwrap().len(), 2);
        assert_eq!(result["rows"].as_array().unwrap().len(), 1);
        assert_eq!(result["dimKeys"].as_array().unwrap()[0], "项目");
        assert_eq!(result["measureKeys"].as_array().unwrap()[0], "标准值");
    }

    #[test]
    fn test_detect_column_role() {
        assert_eq!(detect_column_role("检测项目"), "item");
        assert_eq!(detect_column_role("试验项目"), "item");
        assert_eq!(detect_column_role("项目"), "item");
        assert_eq!(detect_column_role("标准值"), "standard");
        assert_eq!(detect_column_role("限值"), "standard");
        assert_eq!(detect_column_role("实测值"), "measured");
        assert_eq!(detect_column_role("测量值"), "measured");
        assert_eq!(detect_column_role("单位"), "unit");
        assert_eq!(detect_column_role("结论"), "conclusion");
        assert_eq!(detect_column_role("是否合格"), "conclusion");
        assert_eq!(detect_column_role("分接"), "dim");
        assert_eq!(detect_column_role("电压等级"), "dim");
        assert_eq!(detect_column_role("其他列"), "dim");
    }

    #[test]
    fn test_annotate_column_roles() {
        let headers = vec![
            json!({"name": "检测项目", "group": null, "unit": null}),
            json!({"name": "标准值", "group": "标准值", "unit": "Ω"}),
            json!({"name": "实测值", "group": "实测值", "unit": "Ω"}),
            json!({"name": "结论", "group": null, "unit": null}),
        ];
        let roles = annotate_column_roles(&headers);
        assert_eq!(roles[0]["role"], "item");
        assert_eq!(roles[1]["role"], "standard");
        assert_eq!(roles[2]["role"], "measured");
        assert_eq!(roles[3]["role"], "conclusion");
    }
}
