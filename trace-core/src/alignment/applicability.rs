// ============================================================================
// 通用对查核心：适用性判定 + 词表归一（P5-C2b）
// ----------------------------------------------------------------------------
// 移植自前端 utils/metadata.js（领域无关核心）+ data/annotation.js（电气领域
// 词表归一 EQUIPMENT_CANON）。语义逐行对齐：
//   - applies_to = { [维度名]: 值 | 值[] | "通用" }；subject = { [维度名]: 值 | 值[] }
//   - 适用性 = 报告 subject 与条款有效元数据的通用 key-value 匹配（无打分、无领域词）
//   - 归一：维度名（设备类型→适用对象、丢弃设备型式）+ 设备词（长词优先）
// ============================================================================
use regex::Regex;
use serde_json::{Map, Value};

/// is_testable_item 真值判定（兼容 DB bool 与 0/1 数字两种形态；与 JS truthy 语义一致）
/// 注意：db/standards.rs 的 get_standard_impl 返回 bool（`row.get::<_, i32>(11)? != 0`），
/// 仅按 i64 读取会在真实数据上恒为 false（章节收窄/候选生成静默失效）。
pub fn is_testable(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

/// 条款是否可检（读 is_testable_item 字段；与 JS `c.is_testable_item` truthy 一致）
pub fn clause_is_testable(c: &Value) -> bool {
    is_testable(c.get("is_testable_item").unwrap_or(&Value::Null))
}

/// 单值匹配：相等 或 包含（双向，两侧均 ≥2 字）
/// 包含关系吸收 LLM 自由文本词表差异（预筛偏召回，假阳性由匹配 LLM 过滤）
fn single_value_match(v: &Value, s: &Value) -> bool {
    if v == s {
        return true;
    }
    if let (Some(vs), Some(ss)) = (v.as_str(), s.as_str()) {
        if vs.chars().count() >= 2 && ss.chars().count() >= 2 {
            return vs.contains(ss) || ss.contains(vs);
        }
    }
    false
}

/// 值匹配：条款值（标量/数组/"通用"）vs 报告值（标量/数组），取交集非空
/// 「通用」通配：兼容字符串 "通用" 与数组 ["通用"] 两种 LLM 输出形式
fn value_matches(clause_val: &Value, subj_val: &Value) -> bool {
    let a: Vec<&Value> = match clause_val {
        Value::Array(arr) => arr.iter().collect(),
        other => vec![other],
    };
    let b: Vec<&Value> = match subj_val {
        Value::Array(arr) => arr.iter().collect(),
        other => vec![other],
    };
    if a.iter().any(|v| **v == Value::String("通用".into())) {
        return true;
    }
    a.iter().any(|v| b.iter().any(|s| single_value_match(v, s)))
}

/// 通用匹配：对条款约束的每个维度，报告须匹配；"通用"=通配；报告缺该维度=不适用
pub fn is_applicable(applies_to: &Value, subject: &Value) -> bool {
    let Some(obj) = applies_to.as_object() else {
        return true;
    };
    for (dim, clause_val) in obj {
        if clause_val == &Value::String("通用".into()) {
            continue;
        }
        let Some(subj_obj) = subject.as_object() else {
            return false;
        };
        let Some(subj_val) = subj_obj.get(dim) else {
            return false;
        };
        if !value_matches(clause_val, subj_val) {
            return false;
        }
    }
    true
}

/// 值是否「通用」（通配）：字符串 "通用" 或全元素为 "通用" 的数组
fn is_generic_value(v: &Value) -> bool {
    if v == &Value::String("通用".into()) {
        return true;
    }
    if let Value::Array(arr) = v {
        return !arr.is_empty() && arr.iter().all(|x| x == &Value::String("通用".into()));
    }
    false
}

/// 三层继承合并（纯）：文档级 ← 章级 ← 条款级，下层覆盖上层同名维度
/// 「通用」= 该层无约束，不覆盖上层（维度顺序：doc → ch → cl 首现序，与 JS Set 一致）
pub fn merge_applies_to(doc: &Value, ch: &Value, cl: &Value) -> Value {
    let mut out = Map::new();
    let mut dims: Vec<String> = Vec::new();
    for tier in [doc, ch, cl] {
        if let Some(obj) = tier.as_object() {
            for k in obj.keys() {
                if !dims.contains(k) {
                    dims.push(k.clone());
                }
            }
        }
    }
    for dim in dims {
        for tier in [cl, ch, doc] {
            let Some(v) = tier.as_object().and_then(|o| o.get(&dim)) else {
                continue;
            };
            if is_generic_value(v) {
                continue;
            }
            out.insert(dim, v.clone());
            break;
        }
    }
    Value::Object(out)
}

// ============================================================================
// 适用对象归一化（电气领域词表，移植自 data/annotation.js）
// ----------------------------------------------------------------------------
// 条款标「电力变压器/油浸式变压器」、报告 subject「主变」——字符串相等/包含都
// 命中不了。归一到规范基础词后两侧可比。规则按「长词优先」排列（接地电阻器 先于
// 接地；发电机 先于 电机）。无规则命中时原样返回，交给包含匹配兜底。
// ============================================================================
const EQUIPMENT_CANON: [(&str, &str); 20] = [
    (r"主变|变压器", "变压器"),
    (r"电抗器", "电抗器"),
    (r"互感器", "互感器"),
    (r"组合电器", "组合电器"),
    (r"断路器", "断路器"),
    (r"套管", "套管"),
    (r"绝缘子", "绝缘子"),
    (r"电缆", "电力电缆"),
    (r"电容器", "电容器"),
    (r"避雷器", "避雷器"),
    (r"接地电阻器", "接地电阻器"),
    (r"接地", "接地装置"),
    (r"发电机", "发电机"),
    (r"电机|电动机", "电机"),
    (r"二次回路", "二次回路"),
    (r"绝缘油", "绝缘油"),
    (r"架空", "架空线路"),
    (r"电除尘", "电除尘器"),
    (r"配电", "配电装置"),
    (r"低压电器", "低压电器"),
];

fn canon_regexes() -> Vec<(Regex, &'static str)> {
    EQUIPMENT_CANON
        .iter()
        .map(|(re, canon)| (Regex::new(re).unwrap(), *canon))
        .collect()
}

/// 单值归一：自由文本 → 规范基础词（"通用" 与非设备词原样返回）
pub fn canonical_equipment_term(v: &str) -> String {
    if v == "通用" {
        return "通用".to_string();
    }
    for (re, canon) in canon_regexes() {
        if re.is_match(v) {
            return canon.to_string();
        }
    }
    v.to_string()
}

/// 章标题含的所有设备词（去重）：「变压器和电抗器」→["变压器","电抗器"]；无设备词→[]
/// 用于章节级收窄：判断章节是否覆盖报告设备（需全部匹配词，非仅首个）
pub fn equipment_terms_from_title(title: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (re, canon) in canon_regexes() {
        if re.is_match(title) && !found.iter().any(|c| c == canon) {
            found.push(canon.to_string());
        }
    }
    found
}

/// 归一化 applies_to / subject 对象的所有维度值（标量/数组），非设备词原样通过
fn normalize_applies_to_values(obj: &Value) -> Value {
    let Some(map) = obj.as_object() else {
        return obj.clone();
    };
    let mut out = Map::new();
    for (dim, val) in map {
        out.insert(
            dim.clone(),
            match val {
                Value::Array(arr) => Value::Array(
                    arr.iter()
                        .map(|v| Value::String(canonical_equipment_term(v.as_str().unwrap_or(""))))
                        .collect(),
                ),
                other => Value::String(canonical_equipment_term(other.as_str().unwrap_or(""))),
            },
        );
    }
    Value::Object(out)
}

/// 维度名归一（修 LLM 标注不一致）：
///   - legacy「设备类型」→「适用对象」（同一概念，报告 subject 用「适用对象」）
///   - 丢弃「设备型式」（油浸式/干式）：报告 subject 无此维度，保留会造成假阴性
///   - 丢弃 null 维度（标注失败残留）；同名维度合并（数组并集去重，保序）
fn normalize_applies_to_dimensions(at: &Value) -> Value {
    let mut out = Map::new();
    if let Some(map) = at.as_object() {
        for (dim, val) in map {
            if val.is_null() {
                continue;
            }
            if dim == "设备型式" {
                continue;
            }
            let new_dim = if dim == "设备类型" {
                "适用对象"
            } else {
                dim.as_str()
            };
            match out.get_mut(new_dim) {
                None => {
                    out.insert(new_dim.to_string(), val.clone());
                }
                Some(existing) => {
                    let a: Vec<Value> = match &*existing {
                        Value::Array(arr) => arr.clone(),
                        other => vec![other.clone()],
                    };
                    let b: Vec<Value> = match val {
                        Value::Array(arr) => arr.clone(),
                        other => vec![other.clone()],
                    };
                    let mut merged = a;
                    for v in b {
                        if !merged.contains(&v) {
                            merged.push(v);
                        }
                    }
                    *existing = Value::Array(merged);
                }
            }
        }
    }
    Value::Object(out)
}

/// applies_to 完整归一：维度名 + 值（设备词）。匹配前对 applies_to / subject 统一调用
/// 非对象输入原样返回（与 JS `if (!at || typeof at !== "object") return at` 一致）
pub fn normalize_applies_to(at: &Value) -> Value {
    if !at.is_object() {
        return at.clone();
    }
    normalize_applies_to_values(&normalize_applies_to_dimensions(at))
}

/// 适用依据：列出报告命中的维度值（人类可读）；无命中 → "通用"
pub fn applicability_reason(applies_to: &Value, subject: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(obj) = applies_to.as_object() {
        let subj_obj = subject.as_object();
        for (dim, clause_val) in obj {
            if clause_val == &Value::String("通用".into()) {
                continue;
            }
            let Some(subj_val) = subj_obj.and_then(|o| o.get(dim)) else {
                continue;
            };
            let a: Vec<&Value> = match clause_val {
                Value::Array(arr) => arr.iter().collect(),
                other => vec![other],
            };
            let b: Vec<&Value> = match subj_val {
                Value::Array(arr) => arr.iter().collect(),
                other => vec![other],
            };
            let matched: Vec<&str> = a
                .iter()
                .filter(|v| b.iter().any(|s| ***v == **s))
                .filter_map(|v| v.as_str())
                .collect();
            if !matched.is_empty() {
                parts.push(matched.join("/"));
            }
        }
    }
    if parts.is_empty() {
        "通用".to_string()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 相等命中
    #[test]
    fn equal_match() {
        assert!(is_applicable(
            &json!({"适用对象": "变压器"}),
            &json!({"适用对象": "变压器"})
        ));
    }

    /// 包含命中（双向，≥2 字）：条款「变压器」vs 报告「主变压器」
    #[test]
    fn contains_match() {
        assert!(is_applicable(
            &json!({"适用对象": "变压器"}),
            &json!({"适用对象": "主变压器"})
        ));
        assert!(is_applicable(
            &json!({"适用对象": "主变压器"}),
            &json!({"适用对象": "变压器"})
        ));
    }

    /// 单字不参与包含匹配（防误命中）
    #[test]
    fn single_char_no_contains() {
        assert!(!is_applicable(
            &json!({"适用对象": "油"}),
            &json!({"适用对象": "绝缘油"})
        ));
    }

    /// 「通用」通配（字符串与数组两种形式）
    #[test]
    fn generic_wildcard() {
        assert!(is_applicable(
            &json!({"适用对象": "通用"}),
            &json!({"适用对象": "断路器"})
        ));
        assert!(is_applicable(
            &json!({"适用对象": ["通用"]}),
            &json!({"适用对象": "断路器"})
        ));
    }

    /// 报告缺维度 = 不适用
    #[test]
    fn missing_dimension_not_applicable() {
        assert!(!is_applicable(&json!({"适用对象": "变压器"}), &json!({})));
    }

    /// 数组交集
    #[test]
    fn array_intersection() {
        assert!(is_applicable(
            &json!({"适用对象": ["变压器", "电抗器"]}),
            &json!({"适用对象": ["电抗器", "互感器"]})
        ));
        assert!(!is_applicable(
            &json!({"适用对象": ["变压器"]}),
            &json!({"适用对象": ["互感器"]})
        ));
    }

    /// 空约束 = 适用（appliesTo 为空对象 / null）
    #[test]
    fn empty_constraint_applicable() {
        assert!(is_applicable(&json!({}), &json!({})));
        assert!(is_applicable(&Value::Null, &json!({})));
    }

    /// 三层合并：下层覆盖上层；「通用」不覆盖上层
    #[test]
    fn merge_three_tiers() {
        let doc = json!({"适用对象": "变压器"});
        let ch = json!({"适用对象": "通用"});
        let cl = json!({"电压等级": "110kV"});
        let merged = merge_applies_to(&doc, &ch, &cl);
        assert_eq!(merged["适用对象"], "变压器", "章级「通用」不覆盖文档级");
        assert_eq!(merged["电压等级"], "110kV");
    }

    /// 适用依据：命中维度值以「 · 」连接；无命中 → 「通用」
    #[test]
    fn reason_string() {
        assert_eq!(
            applicability_reason(
                &json!({"适用对象": "变压器", "电压等级": "110kV"}),
                &json!({"适用对象": "变压器", "电压等级": "220kV"})
            ),
            "变压器"
        );
        assert_eq!(
            applicability_reason(
                &json!({"适用对象": ["变压器", "电抗器"]}),
                &json!({"适用对象": "变压器"})
            ),
            "变压器"
        );
        assert_eq!(applicability_reason(&json!({}), &json!({})), "通用");
    }

    /// 词表归一：长词优先（接地电阻器 先于 接地；发电机 先于 电机）
    #[test]
    fn canonical_terms() {
        assert_eq!(canonical_equipment_term("主变"), "变压器");
        assert_eq!(canonical_equipment_term("电力变压器"), "变压器");
        assert_eq!(canonical_equipment_term("接地电阻器"), "接地电阻器");
        assert_eq!(canonical_equipment_term("接地网"), "接地装置");
        assert_eq!(canonical_equipment_term("发电机"), "发电机");
        assert_eq!(canonical_equipment_term("电动机"), "电机");
        assert_eq!(canonical_equipment_term("通用"), "通用");
        assert_eq!(canonical_equipment_term("未知设备"), "未知设备");
    }

    /// normalize_applies_to：维度名归一 + 值归一 + null 丢弃 + 设备型式丢弃
    #[test]
    fn normalize_full() {
        let at = json!({
            "设备类型": "电力变压器",
            "设备型式": "油浸式",
            "备注": null,
            "电压等级": "110kV"
        });
        let out = normalize_applies_to(&at);
        assert_eq!(out["适用对象"], "变压器");
        assert!(out.get("设备类型").is_none());
        assert!(out.get("设备型式").is_none());
        assert!(out.get("备注").is_none());
        assert_eq!(out["电压等级"], "110kV");
    }

    /// 归一后匹配：条款「电力变压器」vs 报告「主变」→ 均归一「变压器」命中
    #[test]
    fn normalize_enables_match() {
        let clause = normalize_applies_to(&json!({"适用对象": "电力变压器"}));
        let subject = normalize_applies_to(&json!({"适用对象": "主变"}));
        assert!(is_applicable(&clause, &subject));
    }
}
