use std::collections::BTreeSet;

use crate::alignment::standard_match::no_hit;
// ---------------------------------------------------------------------------
// 特征提取（代码）
// ---------------------------------------------------------------------------

/// 解析 measured_values JSON → 数值列表（宽松解析，与 tableCheck 口径一致）。
#[derive(Debug, Clone)]
pub struct Measured {
    pub param: String,
    pub unit: String,
    pub value: Option<f64>,
}

pub fn parse_measured(json: &str) -> Vec<Measured> {
    let arr: Vec<serde_json::Value> = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(_) => return vec![],
    };
    arr.iter()
        .filter_map(|v| {
            let obj = v.as_object()?;
            let param = obj.get("param")?.as_str().unwrap_or("").to_string();
            let unit = obj.get("unit")?.as_str().unwrap_or("").to_string();
            let raw = obj.get("value")?.as_str().unwrap_or("");
            let value = raw.trim().parse::<f64>().ok();
            Some(Measured { param, unit, value })
        })
        .collect()
}

/// 完整性特征：worst_missing = 最严重缺失字段（sample > standard > values > signature）。
/// 单值输出便于 JDM 精确匹配（逗号串无法用 == 匹配子串）。
/// signature_ok：前端从 PDF 文本识别的签字状态（None=未提供，跳过签字特征，保守不判 block）。
pub fn completeness_features(
    conn: &rusqlite::Connection,
    report_id: &str,
    signature_ok: Option<bool>,
) -> Result<(String, String), String> {
    let row: (String, String) = conn
        .query_row(
            "SELECT COALESCE(product_name,''), COALESCE(declared_standards,'')
             FROM reports WHERE report_id=?1",
            [report_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;

    let mut missing: BTreeSet<String> = BTreeSet::new();
    if row.0.trim().is_empty() {
        missing.insert("sample".to_string());
    }
    let declared: Vec<String> = serde_json::from_str(&row.1).unwrap_or_default();
    if declared.iter().all(|s| s.trim().is_empty()) {
        missing.insert("standard".to_string());
    }

    // 检测值：任一 item 有可解析数值即视为齐全
    let has_values: bool = {
        let mut stmt = conn
            .prepare("SELECT COALESCE(measured_values,'') FROM report_items WHERE report_id=?1")
            .map_err(|e| e.to_string())?;
        let mvs: Vec<String> = stmt
            .query_map([report_id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        mvs.iter()
            .any(|mv| parse_measured(mv).iter().any(|v| v.value.is_some()))
    };
    if !has_values {
        missing.insert("values".to_string());
    }

    // 签字：前端从 PDF 文本识别（签字/签章/审查/批准）；未提供则跳过（保守：不判 block）
    let mut note = String::new();
    match signature_ok {
        Some(true) => {}
        Some(false) => {
            missing.insert("signature".to_string());
        }
        None => note = "签字未校验（PDF 文本未提供）".to_string(),
    }

    // 最严重缺失字段（优先级：sample > standard > values > signature）
    let worst_missing = ["sample", "standard", "values", "signature"]
        .into_iter()
        .find(|f| missing.contains(*f))
        .unwrap_or("");

    let missing_list = if missing.is_empty() {
        "无".to_string()
    } else {
        missing.iter().cloned().collect::<Vec<_>>().join(",")
    };
    let mut detail = format!("缺失: {}", missing_list);
    if !note.is_empty() {
        detail.push('；');
        detail.push_str(&note);
    }
    Ok((worst_missing.to_string(), detail))
}

/// 格式特征：issue = 最差问题类型（non_numeric > unit_space > 无）。
pub fn format_features(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<(String, String), String> {
    let mut stmt = conn
        .prepare("SELECT COALESCE(measured_values,'') FROM report_items WHERE report_id=?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([report_id], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;

    let mut unit_space = 0u32;
    let mut non_numeric = 0u32;
    for row in rows {
        let mv = match row {
            Ok(s) => s,
            Err(_) => continue,
        };
        for m in parse_measured(&mv) {
            // 单位尾随/前导空格（"mg/kg " 类问题）
            if m.unit != m.unit.trim() && !m.unit.trim().is_empty() {
                unit_space += 1;
            }
            // 有原始值但解析失败（非数值）
            if !m.param.is_empty() && m.value.is_none() {
                non_numeric += 1;
            }
        }
    }

    let issue = if non_numeric > 0 {
        "non_numeric"
    } else if unit_space > 0 {
        "unit_space"
    } else {
        ""
    };
    let detail = format!("非数值 {} 处，单位空格 {} 处", non_numeric, unit_space);
    Ok((issue.to_string(), detail))
}

/// 时效性特征：worst = 声明标准的最差状态。
/// 匹配口径**复用** `alignment::standard_match::no_hit`（WP-09 / B1）：本函数原自带一份
/// 归一化（去空白 + 大写 + GBT→GB/T + 仅全等），注释却自称「与 standardMatch.js 口径一致」。
/// 差异在写法不同的声明上：对齐侧认得前缀与全角、预检侧不认得 ⇒ 已替代的标准被判成
/// `missing`（"不在库"）而不是 `superseded`，把真正要拦的那条漏掉。同一句话只能有一个判据。
pub fn timeliness_features(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<(String, String), String> {
    let declared_json: String = conn
        .query_row(
            "SELECT COALESCE(declared_standards,'') FROM reports WHERE report_id=?1",
            [report_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let declared: Vec<String> = serde_json::from_str(&declared_json).unwrap_or_default();
    if declared.iter().all(|s| s.trim().is_empty()) {
        // 无声明标准：完整性规则负责拦截，时效性不参与
        return Ok((
            "ok".to_string(),
            "无声明标准（由完整性规则覆盖）".to_string(),
        ));
    }

    // 标准库：standard_no → (version_status, supersedes, transition_end_date)
    let lib: Vec<(String, String, String, String)> = {
        let mut stmt = conn
            .prepare("SELECT standard_no, COALESCE(version_status,''), COALESCE(supersedes,''), COALESCE(transition_end_date,'') FROM standards")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    // 今天日期（YYYY-MM-DD），用于过渡期截止日比较
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();

    let mut worst = "ok".to_string();
    let mut detail = String::new();
    for d in &declared {
        if d.trim().is_empty() {
            continue;
        }
        match lib.iter().find(|(no, _, _, _)| no_hit(d, no)) {
            Some((no, status, supersedes, transition_end)) => {
                let s = status.trim();
                if !supersedes.trim().is_empty() || s == "废止" || s == "已替代" {
                    // 被替代：检查是否仍在过渡期内
                    if !transition_end.trim().is_empty() && transition_end.trim() > today.as_str() {
                        if worst != "superseded" {
                            worst = "transitional".to_string();
                            detail = format!(
                                "{} 已被替代（{}），过渡期至 {}",
                                no,
                                supersedes.trim(),
                                transition_end.trim()
                            );
                        }
                    } else {
                        worst = "superseded".to_string();
                        detail = format!("{} 已被替代（{}）", no, supersedes.trim());
                    }
                } else if (s == "过渡期" || s == "即将替代") && worst != "superseded" {
                    worst = "transitional".to_string();
                    detail = format!("{} 处于{}", no, s);
                }
            }
            None => {
                worst = "missing".to_string();
                detail = format!("{} 不在标准库", d);
            }
        }
    }
    if detail.is_empty() {
        detail = format!("{} 项声明标准均现行有效", declared.len());
    }
    Ok((worst, detail))
}

/// 逻辑一致性特征：检查结论与实测值是否矛盾。
/// 返回 (contradiction_count, detail)。
/// 矛盾类型：
///   - "未检出/ND/未测出/低于检出限" 但实测值 > 0
///   - "合格/符合" 但无实测值
pub fn consistency_features(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<(String, String), String> {
    let mut stmt = conn
        .prepare(
            "SELECT COALESCE(item_conclusion,''), COALESCE(measured_values,'')
             FROM report_items WHERE report_id=?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([report_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;

    let nd_keywords = ["未检出", "ND", "未测出", "低于检出限", "未测得"];
    let pass_keywords = ["合格", "符合", "满足要求"];

    let mut count: u32 = 0;
    let mut detail = String::new();

    for row in rows {
        let (conclusion, mv_json) = match row {
            Ok(v) => v,
            Err(_) => continue,
        };
        if conclusion.trim().is_empty() {
            continue;
        }
        let c = conclusion.trim();

        // 解析实测值
        let values: Vec<f64> = parse_measured(&mv_json)
            .iter()
            .filter_map(|m| m.value)
            .collect();

        // 矛盾1：结论含"未检出"类关键词，但存在 > 0 的实测值
        let is_nd = nd_keywords.iter().any(|k| c.contains(k));
        if is_nd && values.iter().any(|v| *v > 0.0) {
            count += 1;
            if detail.is_empty() {
                detail = format!("\"{}\" 但实测值>0", c);
            }
        }

        // 矛盾2：结论含"合格"类关键词，但无实测值
        let is_pass = pass_keywords.iter().any(|k| c.contains(k));
        if is_pass && values.is_empty() && mv_json.trim().is_empty() {
            count += 1;
            if detail.is_empty() {
                detail = format!("\"{}\" 但无实测值", c);
            }
        }
    }

    let worst = if count > 0 { "contradiction" } else { "ok" };
    if count == 0 {
        detail = "结论与实测值一致（或无结论字段）".to_string();
    }
    Ok((worst.to_string(), detail))
}

// ---------------------------------------------------------------------------
// 规则 5：数值修约校验（block）
// ---------------------------------------------------------------------------

/// GB/T 8170"四舍六入五成双"修约。
pub fn round_gb8170(value: f64, decimals: u32) -> f64 {
    if decimals == 0 {
        let floor = value.floor();
        let frac = value - floor;
        if frac < 0.5 {
            floor
        } else if frac > 0.5 {
            floor + 1.0
        } else if (floor as i64) % 2 == 0 {
            floor
        } else {
            floor + 1.0
        }
    } else {
        let factor = 10f64.powi(decimals as i32);
        let scaled = value * factor;
        let floor = scaled.floor();
        let frac = scaled - floor;
        let rounded = if frac < 0.5 {
            floor
        } else if frac > 0.5 {
            floor + 1.0
        } else if (floor as i64) % 2 == 0 {
            floor
        } else {
            floor + 1.0
        };
        rounded / factor
    }
}

/// 提取纯数值字符串的小数位数。非纯数值返回 None。
fn decimal_places(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
    {
        return None;
    }
    if !s.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    match s.find('.') {
        Some(dot) => Some((s.len() - dot - 1) as u32),
        None => Some(0),
    }
}

/// 规则 5 特征：同一 item 内同单位的纯数值修约位数应一致。
pub fn rounding_features(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<(String, String), String> {
    let mut stmt = conn.prepare(
        "SELECT name, measured_values FROM report_items WHERE report_id=?1 AND measured_values != '' AND measured_values != '[]'"
    ).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([report_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;

    let mut issues: Vec<String> = Vec::new();
    for row in rows {
        let (name, mv_json) = row.map_err(|e| e.to_string())?;
        let arr: Vec<serde_json::Value> = match serde_json::from_str(&mv_json) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let mut by_unit: std::collections::BTreeMap<String, Vec<(String, u32)>> =
            std::collections::BTreeMap::new();
        for obj in &arr {
            let unit = obj
                .get("unit")
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .to_string();
            let val = obj.get("value").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(dp) = decimal_places(val) {
                by_unit.entry(unit).or_default().push((val.to_string(), dp));
            }
        }
        for (unit, vals) in &by_unit {
            if vals.len() < 2 {
                continue;
            }
            // 只比较同量级（max/min < 10）的值，避免不同数量级误报
            let parsed: Vec<(f64, u32)> = vals
                .iter()
                .filter_map(|(v, dp)| v.parse::<f64>().ok().map(|n| (n, *dp)))
                .collect();
            if parsed.len() < 2 {
                continue;
            }
            // 按量级分组：值在 [x, 10x) 范围内视为同量级
            let mut flagged = false;
            for i in 0..parsed.len() {
                for j in (i + 1)..parsed.len() {
                    let (a, dp_a) = (parsed[i].0.abs(), parsed[i].1);
                    let (b, dp_b) = (parsed[j].0.abs(), parsed[j].1);
                    if a == 0.0 || b == 0.0 {
                        continue;
                    }
                    let ratio = a.max(b) / a.min(b);
                    if ratio < 10.0 && dp_a != dp_b {
                        if !flagged {
                            let detail_str: Vec<String> = vals
                                .iter()
                                .map(|(v, dp)| format!("{}({}位)", v, dp))
                                .collect();
                            issues.push(format!(
                                "{}[{}]: 同量级修约位数不一致 {}",
                                name,
                                if unit.is_empty() {
                                    "无单位"
                                } else {
                                    unit.as_str()
                                },
                                detail_str.join(", ")
                            ));
                            flagged = true;
                        }
                        break;
                    }
                }
                if flagged {
                    break;
                }
            }
        }
    }
    if issues.is_empty() {
        Ok(("ok".to_string(), "修约位数一致（或无可检数值）".to_string()))
    } else {
        Ok((
            "inconsistent".to_string(),
            format!("{} 处修约位数不一致：{}", issues.len(), issues.join("；")),
        ))
    }
}

// ---------------------------------------------------------------------------
// 规则 9：时间逻辑校验（block）
// ---------------------------------------------------------------------------

/// 规则 9 特征：检测日≥接收日、报告日≥检测日。
/// 返回 (worst, detail)。worst: "ok" / "violation"。
pub fn time_logic_features(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<(String, String), String> {
    let (test_date, received_date, report_date): (Option<String>, Option<String>, Option<String>) =
        conn.query_row(
            "SELECT test_date, received_date, report_date FROM reports WHERE report_id=?1",
            [report_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| e.to_string())?;

    let mut issues: Vec<String> = Vec::new();

    // 检测日 ≥ 接收日
    if let (Some(td), Some(rd)) = (&test_date, &received_date) {
        if !td.is_empty() && !rd.is_empty() && td < rd {
            issues.push(format!("检测日({}) 早于接收日({})", td, rd));
        }
    }
    // 报告日 ≥ 检测日
    if let (Some(rd), Some(td)) = (&report_date, &test_date) {
        if !rd.is_empty() && !td.is_empty() && rd < td {
            issues.push(format!("报告日({}) 早于检测日({})", rd, td));
        }
    }

    if issues.is_empty() {
        Ok((
            "ok".to_string(),
            "日期逻辑正常（或缺少日期字段）".to_string(),
        ))
    } else {
        Ok(("violation".to_string(), issues.join("；")))
    }
}

// ---------------------------------------------------------------------------
// 规则 10：差值检查 Delta（block）
// ---------------------------------------------------------------------------

const DELTA_THRESHOLD: f64 = 20.0;

pub fn delta_features(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<(String, String), String> {
    let (product_name, product_model): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT product_name, product_model FROM reports WHERE report_id=?1",
            [report_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;

    let mut hist_ids: Vec<String> = Vec::new();
    if let (Some(pn), Some(pm)) = (&product_name, &product_model) {
        if !pn.is_empty() && !pm.is_empty() {
            let mut stmt = conn.prepare(
                "SELECT report_id FROM reports WHERE product_name=?1 AND product_model=?2 AND report_id != ?3"
            ).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([pn, pm, report_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            for row in rows {
                hist_ids.push(row.map_err(|e| e.to_string())?);
            }
        }
    }
    if hist_ids.is_empty() {
        return Ok(("ok".to_string(), "无同产品历史报告可比较".to_string()));
    }

    let mut stmt_cur = conn.prepare(
        "SELECT name, measured_values FROM report_items WHERE report_id=?1 AND measured_values != '' AND measured_values != '[]'"
    ).map_err(|e| e.to_string())?;
    let cur_items = stmt_cur
        .query_map([report_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect::<Vec<(String, String)>>();

    let placeholders: Vec<String> = hist_ids
        .iter()
        .enumerate()
        .map(|(i, _)| format!("?{}", i + 1))
        .collect();
    let sql = format!(
        "SELECT name, measured_values FROM report_items WHERE report_id IN ({})",
        placeholders.join(",")
    );
    let mut stmt_hist = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let params: Vec<&dyn rusqlite::ToSql> =
        hist_ids.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
    let hist_items = stmt_hist
        .query_map(params.as_slice(), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect::<Vec<(String, String)>>();

    let mut issues: Vec<String> = Vec::new();
    for (cur_name, cur_mv) in &cur_items {
        let cur_arr: Vec<serde_json::Value> = match serde_json::from_str(cur_mv) {
            Ok(v) => v,
            Err(_) => continue,
        };
        for obj in &cur_arr {
            let param = obj.get("param").and_then(|p| p.as_str()).unwrap_or("");
            let cur_val_str = obj.get("value").and_then(|v| v.as_str()).unwrap_or("");
            let cur_val: Option<f64> = cur_val_str.trim().parse().ok();
            let cur_val = match cur_val {
                Some(v) if v != 0.0 => v,
                _ => continue,
            };

            for (hist_name, hist_mv) in &hist_items {
                if hist_name != cur_name {
                    continue;
                }
                let hist_arr: Vec<serde_json::Value> = match serde_json::from_str(hist_mv) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                for hobj in &hist_arr {
                    let hparam = hobj.get("param").and_then(|p| p.as_str()).unwrap_or("");
                    if hparam != param {
                        continue;
                    }
                    let hval_str = hobj.get("value").and_then(|v| v.as_str()).unwrap_or("");
                    let hval: f64 = match hval_str.trim().parse() {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    if hval == 0.0 {
                        continue;
                    }
                    let delta_pct = ((cur_val - hval).abs() / hval.abs()) * 100.0;
                    if delta_pct > DELTA_THRESHOLD {
                        issues.push(format!(
                            "{}[{}]: 当前 {} vs 历史 {} (偏差 {:.1}%)",
                            cur_name, param, cur_val_str, hval_str, delta_pct
                        ));
                    }
                }
            }
        }
    }

    if issues.is_empty() {
        Ok(("ok".to_string(), "与历史报告值一致或无可比数值".to_string()))
    } else {
        let detail = format!(
            "{} 处波动超 {:.0}%：{}",
            issues.len(),
            DELTA_THRESHOLD,
            issues.join("；")
        );
        Ok(("delta".to_string(), detail))
    }
}

// ---------------------------------------------------------------------------
// 规则 11：跨指标逻辑校验（block）— P3 域模板
// ---------------------------------------------------------------------------

/// 通配符匹配（支持 * 通配，如 "*绝缘*"）。
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return text == pattern;
    }
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            if !text.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if i == parts.len() - 1 {
            if !text.ends_with(part) {
                return false;
            }
        } else {
            match text[pos..].find(part) {
                Some(offset) => pos += offset + part.len(),
                None => return false,
            }
        }
    }
    true
}

/// 从 measured_values 中按 param 名提取数值。
fn extract_param_value(arr: &[serde_json::Value], param: &str) -> Option<f64> {
    for obj in arr {
        let p = obj.get("param").and_then(|v| v.as_str()).unwrap_or("");
        if p == param {
            let v = obj.get("value").and_then(|v| v.as_str()).unwrap_or("");
            return v.trim().parse::<f64>().ok();
        }
    }
    None
}

/// 规则 11 特征：按域模板执行跨指标逻辑校验。
pub fn cross_indicator_features(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<(String, String), String> {
    let domain_id: Option<String> = conn
        .query_row(
            "SELECT domain_id FROM reports WHERE report_id=?1",
            [report_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let domain_id = match domain_id {
        Some(d) if !d.is_empty() => d,
        _ => return Ok(("ok".to_string(), "报告无所属域，跳过跨指标校验".to_string())),
    };
    let rules_sql = format!(
        "SELECT rule_name, check_type, check_config, COALESCE(source,'') FROM domain_logic_rules WHERE domain_id='{}'",
        domain_id.replace('\'', "''")
    );
    let rules: Vec<(String, String, String, String)> = match conn.prepare(&rules_sql) {
        Ok(mut stmt) => {
            match stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))) {
                Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
                Err(e) => return Ok(("ok".to_string(), format!("域规则查询失败: {e}"))),
            }
        }
        Err(e) => return Ok(("ok".to_string(), format!("域规则表不存在: {e}"))),
    };
    if rules.is_empty() {
        return Ok(("ok".to_string(), "域无跨指标规则模板".to_string()));
    }
    let mut stmt_items = conn.prepare(
        "SELECT name, measured_values FROM report_items WHERE report_id=?1 AND measured_values != '' AND measured_values != '[]'"
    ).map_err(|e| e.to_string())?;
    let items: Vec<(String, String)> = stmt_items
        .query_map([report_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    let mut issues: Vec<String> = Vec::new();
    for (_rule_name, check_type, check_config, _source) in &rules {
        let cfg: serde_json::Value = match serde_json::from_str(check_config) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let item_pattern = cfg
            .get("item_pattern")
            .and_then(|v| v.as_str())
            .unwrap_or("*");
        match check_type.as_str() {
            "ratio_consistency" => {
                let num_param = cfg
                    .get("numerator_param")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let den_param = cfg
                    .get("denominator_param")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let ratio_param = cfg
                    .get("ratio_param")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let tolerance = cfg
                    .get("tolerance")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.05);
                for (name, mv_json) in &items {
                    if !wildcard_match(item_pattern, name) {
                        continue;
                    }
                    let arr: Vec<serde_json::Value> = match serde_json::from_str(mv_json) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    let num = match extract_param_value(&arr, num_param) {
                        Some(v) => v,
                        None => continue,
                    };
                    let den = match extract_param_value(&arr, den_param) {
                        Some(v) if v != 0.0 => v,
                        _ => continue,
                    };
                    let stated = match extract_param_value(&arr, ratio_param) {
                        Some(v) => v,
                        None => continue,
                    };
                    let computed = num / den;
                    if (computed - stated).abs() > tolerance {
                        issues.push(format!(
                            "{}[{}]: 报告值 {} vs 计算值 {:.3}（容差±{}）",
                            name, ratio_param, stated, computed, tolerance
                        ));
                    }
                }
            }
            "inequality" => {
                let param = cfg.get("param").and_then(|v| v.as_str()).unwrap_or("");
                let operator = cfg.get("operator").and_then(|v| v.as_str()).unwrap_or(">=");
                let threshold = cfg.get("threshold").and_then(|v| v.as_f64()).unwrap_or(0.0);
                for (name, mv_json) in &items {
                    if !wildcard_match(item_pattern, name) {
                        continue;
                    }
                    let arr: Vec<serde_json::Value> = match serde_json::from_str(mv_json) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    let val = match extract_param_value(&arr, param) {
                        Some(v) => v,
                        None => continue,
                    };
                    let violated = match operator {
                        ">=" => val < threshold,
                        "<=" => val > threshold,
                        ">" => val <= threshold,
                        "<" => val >= threshold,
                        _ => false,
                    };
                    if violated {
                        issues.push(format!(
                            "{}[{}]: 值 {} 不满足 {} {}",
                            name, param, val, operator, threshold
                        ));
                    }
                }
            }
            "balance" => {
                let threshold_pct = cfg
                    .get("threshold_pct")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(2.0);
                for (name, mv_json) in &items {
                    if !wildcard_match(item_pattern, name) {
                        continue;
                    }
                    let arr: Vec<serde_json::Value> = match serde_json::from_str(mv_json) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    let mut by_group: std::collections::BTreeMap<String, Vec<f64>> =
                        std::collections::BTreeMap::new();
                    for obj in &arr {
                        let p = obj.get("param").and_then(|v| v.as_str()).unwrap_or("");
                        let v = obj.get("value").and_then(|v| v.as_str()).unwrap_or("");
                        let val: f64 = match v.trim().parse() {
                            Ok(x) => x,
                            Err(_) => continue,
                        };
                        let group = if let Some(idx) = p.rfind(' ') {
                            &p[..idx + 1]
                        } else {
                            p
                        };
                        by_group.entry(group.to_string()).or_default().push(val);
                    }
                    for (group, vals) in &by_group {
                        if vals.len() < 3 {
                            continue;
                        }
                        let max_v = vals.iter().cloned().fold(f64::MIN, f64::max);
                        let min_v = vals.iter().cloned().fold(f64::MAX, f64::min);
                        if max_v == 0.0 {
                            continue;
                        }
                        let deviation_pct = ((max_v - min_v) / max_v) * 100.0;
                        if deviation_pct > threshold_pct {
                            issues.push(format!(
                                "{}[{}]: 三相偏差 {:.2}% > {:.1}%",
                                name,
                                group.trim(),
                                deviation_pct,
                                threshold_pct
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if issues.is_empty() {
        Ok((
            "ok".to_string(),
            "跨指标逻辑一致（或无适用规则）".to_string(),
        ))
    } else {
        let detail = format!("{} 处跨指标逻辑矛盾：{}", issues.len(), issues.join("；"));
        Ok(("violation".to_string(), detail))
    }
}

// ---------------------------------------------------------------------------
// 执行器：zen 求值（失败返回 Err，由调用方回退 legacy）
// ---------------------------------------------------------------------------

pub fn zen_verdict(
    jdm: &str,
    input_name: &str,
    input_value: &str,
) -> Result<(String, String), String> {
    use serde_json::json;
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
    let ctx = json!({ input_name: input_value });
    let resp = rt
        .block_on(decision.evaluate(ctx.into()))
        .map_err(|e| format!("JDM 求值失败: {e:?}"))?;
    let out = resp.result.to_value();
    let get = |name: &str| -> String {
        out.get(name)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    Ok((get("verdict"), get("detail")))
}
