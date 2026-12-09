// ============================================================================
// 本体适用性匹配（P5-C4c，纯函数，移植自前端 ontology/match.js + ontology.js 的 parseRange/propertyMatches）
// ----------------------------------------------------------------------------
// 概念树匹配（matchConcepts）+ 属性匹配（propertyMatches）判定标准是否适用于报告。
// 保守原则：标准/报告缺一侧标引 → gated=false（放行）；仅「明确不匹配」时门控。
// ============================================================================
use serde_json::{json, Value};
use std::collections::HashMap;

/// 全角转半角
fn to_halfwidth(c: char) -> char {
    let cp = c as u32;
    if (0xFF01..=0xFF5E).contains(&cp) {
        char::from_u32(cp - 0xFEE0).unwrap_or(c)
    } else {
        c
    }
}

/// 提取字符串中所有数字（无单位模式）
fn extract_all_numbers(t: &str) -> Vec<f64> {
    let chars: Vec<char> = t.chars().collect();
    let n = chars.len();
    let mut nums = Vec::new();
    let mut i = 0;
    while i < n {
        if chars[i].is_ascii_digit()
            || (chars[i] == '.' && i + 1 < n && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            while i < n && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            if let Ok(v) = s.parse::<f64>() {
                nums.push(v);
            }
        } else {
            i += 1;
        }
    }
    nums
}

/// 提取「数字 + 单位」模式的数字（有单位模式）
fn extract_numbers_with_unit(t: &str, unit: &str) -> Vec<f64> {
    let chars: Vec<char> = t.chars().collect();
    let n = chars.len();
    let unit_chars: Vec<char> = unit.chars().collect();
    let mut nums = Vec::new();
    let mut i = 0;
    while i < n {
        if chars[i].is_ascii_digit()
            || (chars[i] == '.' && i + 1 < n && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            while i < n && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num_str: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            if j + unit_chars.len() <= n && chars[j..j + unit_chars.len()] == unit_chars[..] {
                if let Ok(v) = num_str.parse::<f64>() {
                    nums.push(v);
                }
                i = j + unit_chars.len();
            }
        } else {
            i += 1;
        }
    }
    nums
}

/// 解析范围值 → (min, max)；无法解析 → None（与前端 parseRange 一致）
pub fn parse_range(value: &str, unit: &str) -> Option<(f64, f64)> {
    if value.is_empty() {
        return None;
    }
    let t: String = value.to_lowercase().chars().map(to_halfwidth).collect();
    let u = unit.to_lowercase();
    let nums = if u.is_empty() {
        extract_all_numbers(&t)
    } else {
        extract_numbers_with_unit(&t, &u)
    };
    if nums.is_empty() {
        return None;
    }
    let below = t.contains("及以下") || t.contains("以下") || t.contains('≤') || t.contains("<=");
    let above = t.contains("及以上") || t.contains("以上") || t.contains('≥') || t.contains(">=");
    if nums.len() >= 2 {
        let min = nums.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = nums.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        return Some((min, max));
    }
    let v = nums[0];
    if below {
        return Some((0.0, v));
    }
    if above {
        return Some((v, f64::INFINITY));
    }
    Some((v, v))
}

fn ranges_overlap(a: &(f64, f64), b: &(f64, f64)) -> bool {
    !(b.0 > a.1 || a.0 > b.1)
}

fn format_num(x: f64) -> String {
    if x.is_finite() && x == x.trunc() {
        format!("{}", x as i64)
    } else {
        format!("{}", x)
    }
}

/// 属性匹配：按 valueType 分派；任一侧无法解析 → 放行（保守，不阻塞）
/// 返回 (ok, reason)
pub fn property_matches(prop: &Value, std_value: &str, rep_value: &str) -> (bool, Option<String>) {
    if std_value.is_empty() {
        return (true, None);
    }
    let vt = prop
        .get("valueType")
        .and_then(|v| v.as_str())
        .unwrap_or("text");
    let unit = prop.get("unit").and_then(|v| v.as_str()).unwrap_or("");
    let name = prop.get("name").and_then(|v| v.as_str()).unwrap_or("");
    if vt == "ordered_enum" || vt == "range" {
        let Some(s) = parse_range(std_value, unit) else {
            return (true, None);
        };
        if rep_value.is_empty() {
            return (true, None);
        }
        let Some(r) = parse_range(rep_value, unit) else {
            return (true, None);
        };
        if !ranges_overlap(&s, &r) {
            let fmt = |x: (f64, f64)| {
                if x.0 == x.1 {
                    format_num(x.0)
                } else {
                    format!(
                        "{}~{}",
                        format_num(x.0),
                        if x.1 == f64::INFINITY {
                            "∞".to_string()
                        } else {
                            format_num(x.1)
                        }
                    )
                }
            };
            return (
                false,
                Some(format!("{} {} 超出标准范围 {}", name, fmt(r), fmt(s))),
            );
        }
        return (true, None);
    }
    if vt == "enum" {
        let split = |v: &str| {
            v.split([',', '，', '、', '/'])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        };
        let s_set = split(std_value);
        let r_set = split(rep_value);
        if r_set.is_empty() {
            return (true, None);
        }
        if !r_set.iter().any(|x| s_set.contains(x)) {
            return (
                false,
                Some(format!("{} {} 不在标准范围 {}", name, rep_value, std_value)),
            );
        }
        return (true, None);
    }
    // text / 未知：相等或包含
    let s = std_value.trim();
    let r = rep_value.trim();
    if r.is_empty() {
        return (true, None);
    }
    if s == r
        || (s.chars().count() >= 2 && r.chars().count() >= 2 && (s.contains(r) || r.contains(s)))
    {
        return (true, None);
    }
    (false, Some(format!("{} {} 与标准 {} 不符", name, r, s)))
}

fn has_property_id(e: &Value) -> bool {
    e.get("propertyId")
        .and_then(|v| v.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false)
}

/// 本体适用性匹配（与前端 checkOntologyApplicability 一致）
/// 返回 { verdict, reasons, confidence, gated, dimension }
pub fn check_ontology_applicability(
    snapshot: &Value,
    std_entries: &[Value],
    rep_entries: &[Value],
) -> Value {
    let concepts = snapshot
        .get("concepts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let properties = snapshot
        .get("properties")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let index = super::ontology_index::build_concept_index(&concepts, &[]);
    let prop_index: HashMap<String, &Value> = properties
        .iter()
        .filter_map(|p| {
            p.get("id")
                .and_then(|v| v.as_str())
                .map(|id| (id.to_string(), p))
        })
        .collect();

    let std_concept_ids: Vec<String> = std_entries
        .iter()
        .filter(|e| !has_property_id(e))
        .filter_map(|e| {
            e.get("conceptId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .collect();
    let rep_concept_ids: Vec<String> = rep_entries
        .iter()
        .filter(|e| !has_property_id(e))
        .filter_map(|e| {
            e.get("conceptId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .collect();
    let std_props: Vec<&Value> = std_entries.iter().filter(|e| has_property_id(e)).collect();
    let rep_props: Vec<&Value> = rep_entries.iter().filter(|e| has_property_id(e)).collect();

    let std_has = !std_concept_ids.is_empty() || !std_props.is_empty();
    let rep_has = !rep_concept_ids.is_empty() || !rep_props.is_empty();
    if !std_has || !rep_has {
        return json!({
            "verdict": "applies",
            "reasons": ["本体标引不完整（标准/报告缺一侧），跳过本体门控"],
            "confidence": "low",
            "gated": false,
            "dimension": null
        });
    }

    let mut reasons: Vec<String> = Vec::new();
    if !std_concept_ids.is_empty() && !rep_concept_ids.is_empty() {
        let (matched, pairs) =
            super::ontology_index::match_concepts(&index, &std_concept_ids, &rep_concept_ids);
        if !matched {
            let name = |ids: &[String]| {
                ids.iter()
                    .filter_map(|id| {
                        index
                            .by_id
                            .get(id)
                            .and_then(|c| c.get("name").and_then(|v| v.as_str()))
                    })
                    .collect::<Vec<_>>()
                    .join("/")
            };
            return json!({
                "verdict": "not_applicable",
                "reasons": [format!("本体概念不匹配：标准覆盖「{}」，报告涉及「{}」", name(&std_concept_ids), name(&rep_concept_ids))],
                "confidence": "high",
                "gated": true,
                "dimension": "concept"
            });
        }
        reasons.push(format!(
            "本体概念匹配（{}）",
            pairs.iter().map(|p| p.2).collect::<Vec<_>>().join("/")
        ));
    } else {
        reasons.push("本体概念：单侧无概念标引，概念维度放行".to_string());
    }

    for sp in &std_props {
        let pid = sp.get("propertyId").and_then(|v| v.as_str()).unwrap_or("");
        let Some(prop) = prop_index.get(pid) else {
            continue;
        };
        let std_val = sp
            .get("propertyValue")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let rep_val = rep_props
            .iter()
            .find(|e| e.get("propertyId").and_then(|v| v.as_str()).unwrap_or("") == pid)
            .map(|e| {
                e.get("propertyValue")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
            })
            .unwrap_or("");
        let (ok, reason) = property_matches(prop, std_val, rep_val);
        if !ok {
            let mut rs = reasons.clone();
            if let Some(r) = &reason {
                rs.push(r.clone());
            }
            return json!({
                "verdict": "not_applicable",
                "reasons": rs,
                "confidence": "medium",
                "gated": true,
                "dimension": "property"
            });
        }
    }

    json!({
        "verdict": "applies",
        "reasons": reasons,
        "confidence": "high",
        "gated": true,
        "dimension": null
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_range_variants() {
        assert_eq!(parse_range("1000MΩ", "mΩ"), Some((1000.0, 1000.0)));
        assert_eq!(parse_range("≥1000", ""), Some((1000.0, f64::INFINITY)));
        assert_eq!(parse_range("≤100", ""), Some((0.0, 100.0)));
        assert_eq!(parse_range("10~20", ""), Some((10.0, 20.0)));
        assert_eq!(parse_range("无数字", ""), None);
    }

    #[test]
    fn property_matches_range() {
        // 无单位：10~20 vs 15 → 重叠
        let prop = json!({"name": "电压", "valueType": "range"});
        assert!(property_matches(&prop, "10~20", "15").0);
        assert!(!property_matches(&prop, "10~20", "50").0);
        // 有单位：每个数字需紧跟单位（与 JS 一致）
        let uprop = json!({"name": "电压", "valueType": "range", "unit": "kv"});
        assert!(property_matches(&uprop, "10kv~20kv", "15kv").0);
        assert!(!property_matches(&uprop, "10kv~20kv", "50kv").0);
        // 报告侧无值 → 放行
        assert!(property_matches(&prop, "10~20", "").0);
    }

    #[test]
    fn property_matches_enum_and_text() {
        let prop = json!({"name": "类型", "valueType": "enum"});
        assert!(property_matches(&prop, "油浸式,干式", "油浸式").0);
        assert!(!property_matches(&prop, "油浸式,干式", "充气式").0);
        let tprop = json!({"name": "介质", "valueType": "text"});
        assert!(property_matches(&tprop, "油浸式变压器", "油浸式").0); // 包含（两侧 ≥2 字符）
        assert!(property_matches(&tprop, "变压器油", "变压器油").0); // 相等
    }

    #[test]
    fn ontology_applicability_missing_side_not_gated() {
        let snapshot = json!({"concepts": [], "properties": []});
        let r = check_ontology_applicability(&snapshot, &[], &[]);
        assert_eq!(r["gated"], false);
        assert_eq!(r["verdict"], "applies");
    }

    #[test]
    fn ontology_applicability_concept_mismatch_gated() {
        let snapshot = json!({
            "concepts": [
                {"id": "c1", "name": "变压器", "parentId": ""},
                {"id": "c2", "name": "断路器", "parentId": ""}
            ],
            "properties": []
        });
        let std_entries = vec![json!({"conceptId": "c1"})];
        let rep_entries = vec![json!({"conceptId": "c2"})];
        let r = check_ontology_applicability(&snapshot, &std_entries, &rep_entries);
        assert_eq!(r["verdict"], "not_applicable");
        assert_eq!(r["dimension"], "concept");
    }
}
