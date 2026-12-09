// ============================================================================
// 输入特征预计算（移植自前端 tableCheck.js / tableCompute.js 的选行/分组/派生逻辑）
// ----------------------------------------------------------------------------
// 设计：ZEN 表达式只做「特征值 vs 限值」决策，不做复杂表格运算。
// 本模块把统一扁平表格 + CheckSpec 结构参数（filter/group_by/derive/expect）
// 计算为候选判定值列表（candidates），每个候选携带展示行信息；
// 候选值逐个喂给 JDM 决策表求 verdict，再按最差原则选行（与 JS 口径一致）。
//
// 统一扁平行格式（JS 侧把新旧两条表格管线都归一到该格式后传入）：
//   { row: "高压侧 分接1 A", label: "绝缘电阻", dims: {"side":"高压侧","tap":"1"},
//     value: 11.34, unit: "GΩ" }
// ============================================================================
use serde::Deserialize;
use serde_json::{json, Value};

use super::unit::to_base;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlatRow {
    #[serde(default)]
    pub row: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub dims: Option<Value>,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FlatTable {
    #[serde(default)]
    pub rows: Vec<FlatRow>,
}

/// 候选判定值：参与 JDM 求值的一个数值 + 展示信息
#[derive(Debug, Clone)]
pub struct Cand {
    pub value: f64,
    pub row: String,
    pub value_str: String,
    pub unit: Option<String>,
}

/// 特征计算结果
#[derive(Debug)]
pub struct FeatureSet {
    /// false = 执行器不介入（定位歧义 / 单位不可比 / 缺结构参数），JS 侧降级处理
    pub confidence: bool,
    /// 候选判定值（single=1 个；all_rows=每行 1 个；group=每组 1 个；derived=1 个）
    pub candidates: Vec<Cand>,
    /// 完备性缺口（spec.expect 要求覆盖但表格缺失的维度值）
    pub missing: Vec<Value>,
    /// 展示前缀（detail 组装用，如「54 行逐一比对，」）
    pub prefix: String,
    /// 计算信息（computed 字段）
    pub computed: Value,
    /// 限值描述（detail 组装用，如「<= 2%」）
    pub limit_desc: String,
}

fn dim_str(dims: &Option<Value>, key: &str) -> Option<String> {
    dims.as_ref()?
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 派生量（移植 deriveGroup：max/min/avg/phase_spread_pct）
fn derive_group(kind: &str, vals: &[f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    match kind {
        "max" => Some(vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max)),
        "min" => Some(vals.iter().cloned().fold(f64::INFINITY, f64::min)),
        "avg" => Some(vals.iter().sum::<f64>() / vals.len() as f64),
        "phase_spread_pct" => {
            let avg = vals.iter().sum::<f64>() / vals.len() as f64;
            if avg == 0.0 {
                return None;
            }
            let mx = vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let mn = vals.iter().cloned().fold(f64::INFINITY, f64::min);
            Some(((mx - mn) / avg) * 100.0)
        }
        _ => None,
    }
}

/// 行定位（移植 tableNorm.js findRow：label 精确+time 优先，其次 label 包含）
fn find_row<'a>(rows: &'a [FlatRow], label: &str, time: Option<&str>) -> Option<&'a FlatRow> {
    let ok = |r: &FlatRow| {
        (time.is_none() || dim_str(&r.dims, "time").as_deref() == time)
            && (label.is_empty()
                || r.label
                    .as_deref()
                    .is_some_and(|l| l == label || l.contains(label)))
    };
    rows.iter()
        .find(|r| {
            ok(r)
                && !label.is_empty()
                && r.label.as_deref() == Some(label)
                && (time.is_none() || dim_str(&r.dims, "time").as_deref() == time)
        })
        .or_else(|| rows.iter().find(|r| ok(r)))
}

fn loc(loc: &Option<Value>) -> (String, Option<String>) {
    let label = loc
        .as_ref()
        .and_then(|v| v.get("label"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let time = loc
        .as_ref()
        .and_then(|v| v.get("time"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    (label, time)
}

/// 数值格式化（展示用）：整数不带小数点
pub fn fmt_num(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{}", v)
    }
}

/// 限值描述（detail 用）
fn limit_desc(spec: &Value) -> String {
    let unit = spec.get("unit").and_then(|v| v.as_str()).unwrap_or("");
    match spec.get("op").and_then(|v| v.as_str()).unwrap_or("") {
        "range" => format!(
            "[{}, {}]{}",
            fmt_num(spec.get("min").and_then(|v| v.as_f64()).unwrap_or(0.0)),
            fmt_num(spec.get("max").and_then(|v| v.as_f64()).unwrap_or(0.0)),
            unit
        ),
        op if !op.is_empty() => {
            format!(
                "{} {}{}",
                op,
                fmt_num(spec.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0)),
                unit
            )
        }
        _ => String::new(),
    }
}

/// 按 spec.filter 选行（移植 applyFilter：dim+in / dim+value / labelIncludes / label）
fn apply_filter<'a>(rows: &[&'a FlatRow], filter: &Option<Value>) -> Vec<&'a FlatRow> {
    let Some(f) = filter else {
        return rows.to_vec();
    };
    let dim = f.get("dim").and_then(|v| v.as_str());
    let in_list = f.get("in").and_then(|v| v.as_array());
    let label_includes = f.get("labelIncludes").and_then(|v| v.as_str());
    let label = f.get("label").and_then(|v| v.as_str());
    rows.iter()
        .filter(|r| {
            if let (Some(d), Some(list)) = (dim, in_list) {
                let vals: Vec<String> = list
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect();
                return dim_str(&r.dims, d)
                    .as_deref()
                    .is_some_and(|actual| vals.iter().any(|v| v == actual));
            }
            if let (Some(d), Some(v)) = (dim, f.get("value").and_then(|x| x.as_str())) {
                return dim_str(&r.dims, d).as_deref() == Some(v);
            }
            if let Some(li) = label_includes {
                return r.label.as_deref().is_some_and(|l| l.contains(li));
            }
            if let Some(l) = label {
                return r.label.as_deref() == Some(l);
            }
            true
        })
        .copied()
        .collect()
}

/// 计算候选判定值（spec 结构参数 × 扁平表格）。
/// 单位换算口径与 JS 一致：single/all_rows 行值归一基准单位；group/derived 用原始值。
pub fn compute_features(spec: &Value, table: &FlatTable) -> FeatureSet {
    let scope = spec
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or("single");
    let filter = spec.get("filter").cloned();
    let ldesc = limit_desc(spec);
    let no_data = |prefix: &str| FeatureSet {
        confidence: true,
        candidates: vec![],
        missing: vec![],
        prefix: prefix.to_string(),
        computed: json!({}),
        limit_desc: ldesc.clone(),
    };

    // 完备性（expect：标准要求覆盖的维度值）——基于全表（与 JS 一致）
    let mut missing: Vec<Value> = vec![];
    if let Some(expect) = spec.get("expect") {
        if let (Some(dim), Some(values)) = (
            expect.get("dim").and_then(|v| v.as_str()),
            expect.get("values").and_then(|v| v.as_array()),
        ) {
            let found: std::collections::HashSet<String> = table
                .rows
                .iter()
                .filter_map(|r| dim_str(&r.dims, dim))
                .collect();
            missing = values
                .iter()
                .filter(|v| {
                    let s = v.as_str().map(|s| s.to_string()).unwrap_or_else(|| {
                        // 非字符串（如数字）→ 去引号的 JSON 字面量
                        v.to_string().trim_matches('"').to_string()
                    });
                    !found.contains(&s)
                })
                .cloned()
                .collect();
        }
    }

    let valid: Vec<&FlatRow> = table
        .rows
        .iter()
        .filter(|r| r.value.is_some() && r.value.map(|v| v.is_finite()).unwrap_or(false))
        .collect();

    match scope {
        "single" => {
            let rows = apply_filter(&valid, &filter);
            if rows.len() != 1 {
                return FeatureSet {
                    confidence: false,
                    candidates: vec![],
                    missing,
                    prefix: String::new(),
                    computed: json!({}),
                    limit_desc: ldesc,
                };
            }
            let r = rows[0];
            let unit_ok = super::unit::unit_compatible(
                std::slice::from_ref(&r.unit),
                spec.get("unit").and_then(|v| v.as_str()),
            );
            // 候选值按【行单位】归一基准单位（与 JDM 阈值同口径：compile.rs 限值也归基准单位）；
            // spec 无单位时同样按行单位归一（基准一致即可比）
            let Some(v) = to_base(r.value.unwrap(), r.unit.as_deref().unwrap_or("")) else {
                return FeatureSet {
                    confidence: false,
                    candidates: vec![],
                    missing,
                    prefix: String::new(),
                    computed: json!({}),
                    limit_desc: ldesc,
                };
            };
            FeatureSet {
                confidence: unit_ok,
                candidates: vec![Cand {
                    value: v.1,
                    row: r
                        .row
                        .clone()
                        .unwrap_or_else(|| r.label.clone().unwrap_or_default()),
                    value_str: fmt_num(r.value.unwrap()),
                    unit: r.unit.clone(),
                }],
                missing,
                prefix: String::new(),
                computed: json!({ "value": v.1, "base": v.0 }),
                limit_desc: ldesc.clone(),
            }
        }
        "all_rows" => {
            let rows = apply_filter(&valid, &filter);
            if rows.is_empty() {
                return no_data("filter 后无可用数据行");
            }
            let units: Vec<Option<String>> = rows.iter().map(|r| r.unit.clone()).collect();
            if !super::unit::unit_compatible(&units, spec.get("unit").and_then(|v| v.as_str())) {
                return FeatureSet {
                    confidence: false,
                    candidates: vec![],
                    missing,
                    prefix: String::new(),
                    computed: json!({}),
                    limit_desc: ldesc,
                };
            }
            let cands: Vec<Cand> = rows
                .iter()
                .filter_map(|r| {
                    // 候选值按【行单位】归一基准单位（与 JDM 阈值同口径）
                    to_base(r.value.unwrap(), r.unit.as_deref().unwrap_or("")).map(|v| Cand {
                        value: v.1,
                        row: r
                            .row
                            .clone()
                            .unwrap_or_else(|| r.label.clone().unwrap_or_default()),
                        value_str: fmt_num(r.value.unwrap()),
                        unit: r.unit.clone(),
                    })
                })
                .collect();
            if cands.is_empty() {
                return no_data("无有效数值行");
            }
            FeatureSet {
                confidence: true,
                candidates: cands,
                missing,
                prefix: format!("{} 行逐一比对，", rows.len()),
                computed: json!({ "rows_checked": rows.len() }),
                limit_desc: ldesc.clone(),
            }
        }
        "group" => {
            let group_by: Vec<String> = spec
                .get("group_by")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let kind = spec
                .get("derive")
                .and_then(|d| d.get("kind"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if group_by.is_empty() || kind.is_empty() {
                return FeatureSet {
                    confidence: false,
                    candidates: vec![],
                    missing,
                    prefix: String::new(),
                    computed: json!({}),
                    limit_desc: ldesc,
                };
            }
            let rows = apply_filter(&valid, &filter);
            let mut groups: Vec<(String, Vec<&FlatRow>)> = vec![];
            for r in rows {
                let key = group_by
                    .iter()
                    .map(|d| dim_str(&r.dims, d).unwrap_or_else(|| "?".into()))
                    .collect::<Vec<_>>()
                    .join("/");
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, v)) => v.push(r),
                    None => groups.push((key, vec![r])),
                }
            }
            if groups.is_empty() {
                return no_data("filter 后无可用数据行");
            }
            let mut cands = vec![];
            for (key, grows) in &groups {
                let vals: Vec<f64> = grows.iter().filter_map(|r| r.value).collect();
                let Some(val) = derive_group(kind, &vals) else {
                    continue;
                };
                // 组内最大原始值行作展示行（与 JS worstRow 选择一致）
                let worst_row = grows
                    .iter()
                    .max_by(|a, b| a.value.unwrap().total_cmp(&b.value.unwrap()))
                    .unwrap();
                cands.push(Cand {
                    value: val,
                    row: key.clone(),
                    value_str: fmt_num(val),
                    unit: worst_row.unit.clone(),
                });
            }
            if cands.is_empty() {
                return no_data("各组均无法计算派生量");
            }
            let gc = cands.len();
            FeatureSet {
                confidence: true,
                candidates: cands,
                missing,
                prefix: format!("{} 组逐一计算（{}），", gc, kind),
                computed: json!({ "groups": gc }),
                limit_desc: ldesc.clone(),
            }
        }
        "derived" => {
            let kind = spec
                .get("derive")
                .and_then(|d| d.get("kind"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if kind.is_empty() {
                return FeatureSet {
                    confidence: false,
                    candidates: vec![],
                    missing,
                    prefix: String::new(),
                    computed: json!({}),
                    limit_desc: ldesc,
                };
            }
            if kind == "ratio" {
                let num_loc = spec.get("derive").and_then(|d| d.get("num")).cloned();
                let den_loc = spec.get("derive").and_then(|d| d.get("den")).cloned();
                let (nl, nt) = loc(&num_loc);
                let (dl, dt) = loc(&den_loc);
                let all: Vec<FlatRow> = table.rows.clone();
                let (Some(num), Some(den)) = (
                    find_row(&all, &nl, nt.as_deref()),
                    find_row(&all, &dl, dt.as_deref()),
                ) else {
                    return no_data("派生量行定位失败");
                };
                let (Some(nv), Some(dv)) = (num.value, den.value) else {
                    return no_data("派生量行无有效数值");
                };
                if dv == 0.0 {
                    return no_data("派生量分母为 0");
                }
                let ratio = nv / dv;
                FeatureSet {
                    confidence: true,
                    candidates: vec![Cand {
                        value: ratio,
                        row: num
                            .row
                            .clone()
                            .unwrap_or_else(|| num.label.clone().unwrap_or_default()),
                        value_str: fmt_num(ratio),
                        unit: num.unit.clone(),
                    }],
                    missing,
                    prefix: format!(
                        "{}={} ÷ {}={} = {} vs ",
                        num.row.clone().unwrap_or_default(),
                        fmt_num(nv),
                        den.row.clone().unwrap_or_default(),
                        fmt_num(dv),
                        fmt_num(ratio)
                    ),
                    computed: json!({ "value": ratio }),
                    limit_desc: ldesc,
                }
            } else {
                if valid.is_empty() {
                    return no_data("无可用数据行");
                }
                let vals: Vec<f64> = valid.iter().filter_map(|r| r.value).collect();
                let Some(val) = derive_group(kind, &vals) else {
                    return FeatureSet {
                        confidence: false,
                        candidates: vec![],
                        missing,
                        prefix: String::new(),
                        computed: json!({}),
                        limit_desc: ldesc,
                    };
                };
                let worst_row = valid
                    .iter()
                    .max_by(|a, b| a.value.unwrap().total_cmp(&b.value.unwrap()))
                    .unwrap();
                FeatureSet {
                    confidence: true,
                    candidates: vec![Cand {
                        value: val,
                        row: worst_row
                            .row
                            .clone()
                            .unwrap_or_else(|| worst_row.label.clone().unwrap_or_default()),
                        value_str: fmt_num(val),
                        unit: worst_row.unit.clone(),
                    }],
                    missing,
                    prefix: format!("{} 行计算 {}=", valid.len(), kind),
                    computed: json!({ "value": val }),
                    limit_desc: ldesc,
                }
            }
        }
        _ => FeatureSet {
            confidence: false,
            candidates: vec![],
            missing,
            prefix: String::new(),
            computed: json!({}),
            limit_desc: ldesc,
        },
    }
}
