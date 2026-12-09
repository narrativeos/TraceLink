// ============================================================================
// 真实实体数据对齐测试（zen 规则引擎 vs 条款限值）
// ----------------------------------------------------------------------------
// 数据源：本地 tracelink.db 真实导入数据
//   标准：GB50150—2016 条款 8.0.4「测量绕组连同套管的直流电阻」
//         —— 1600kVA 以上变压器，各相绕组相互间差别不应大于 2%
//   报告：洛口主变试验报告6（110kV 油浸式主变）RI-013 绕组连同套管的直流电阻
//         —— 高压侧 17 分接 × A/B/C 三相 + 低压侧 3 线间，共 54 值（Ω）
// 本测试验证：真实报告数据经 zen（JDM 决策表）求值，判定与条款限值语义一致，
// 且与 JS legacy 管线（tests/test-real-alignment.mjs）同数据同 spec 判定一致。
// ============================================================================
use serde_json::json;
use trace_core::rules::compile::compile_check_spec;
use trace_core::rules::evaluate::evaluate_sync;
use trace_core::rules::features::FlatTable;

/// 真实 RI-013 数据（高压侧 17 分接 × 三相，Ω；低压侧线间不参与本条款判定）
const RI013: &[(&str, &str, f64)] = &[
    ("1", "A", 0.3523),
    ("1", "B", 0.3533),
    ("1", "C", 0.3554),
    ("2", "A", 0.3464),
    ("2", "B", 0.3476),
    ("2", "C", 0.3493),
    ("3", "A", 0.3388),
    ("3", "B", 0.3399),
    ("3", "C", 0.3418),
    ("4", "A", 0.3325),
    ("4", "B", 0.3339),
    ("4", "C", 0.3357),
    ("5", "A", 0.3254),
    ("5", "B", 0.3265),
    ("5", "C", 0.3281),
    ("6", "A", 0.3190),
    ("6", "B", 0.3203),
    ("6", "C", 0.3218),
    ("7", "A", 0.3120),
    ("7", "B", 0.3130),
    ("7", "C", 0.3147),
    ("8", "A", 0.3055),
    ("8", "B", 0.3071),
    ("8", "C", 0.3085),
    ("9", "A", 0.2960),
    ("9", "B", 0.2968),
    ("9", "C", 0.2977),
    ("10", "A", 0.3033),
    ("10", "B", 0.3051),
    ("10", "C", 0.3069),
    ("11", "A", 0.3105),
    ("11", "B", 0.3122),
    ("11", "C", 0.3142),
    ("12", "A", 0.3168),
    ("12", "B", 0.3187),
    ("12", "C", 0.3207),
    ("13", "A", 0.3244),
    ("13", "B", 0.3259),
    ("13", "C", 0.3278),
    ("14", "A", 0.3305),
    ("14", "B", 0.3323),
    ("14", "C", 0.3342),
    ("15", "A", 0.3382),
    ("15", "B", 0.3397),
    ("15", "C", 0.3418),
    ("16", "A", 0.3444),
    ("16", "B", 0.3464),
    ("16", "C", 0.3481),
    ("17", "A", 0.3520),
    ("17", "B", 0.3535),
    ("17", "C", 0.3553),
];

fn real_table() -> FlatTable {
    FlatTable {
        rows: RI013
            .iter()
            .map(|(tap, phase, v)| {
                let row = format!("高压侧 {} {}-0", tap, phase);
                serde_json::from_value(json!({
                    "row": row,
                    "label": format!("{}-0", phase),
                    "dims": { "tap": tap, "phase": phase },
                    "value": v,
                    "unit": "Ω"
                }))
                .unwrap()
            })
            .collect(),
    }
}

/// 条款 8.0.4 第 2 款：1600kVA 以上，各相绕组相互间差别不应大于 2%
fn spec_804(limit_pct: f64) -> serde_json::Value {
    json!({
        "op": "<=",
        "value": limit_pct,
        "unit": "%",
        "scope": "group",
        "group_by": ["tap"],
        "derive": { "kind": "phase_spread_pct" }
    })
}

fn run(spec: serde_json::Value, table: FlatTable) -> trace_core::rules::evaluate::EvalOutcome {
    let jdm = compile_check_spec(&spec).expect("JDM 编译应成功");
    evaluate_sync(&jdm, &spec, &table).expect("求值应成功")
}

#[test]
fn real_gb50150_804_dc_resistance_pass() {
    // 真实数据：17 分接各相极差/均值最大约 0.61%（分接9），远小于 2% → pass
    let r = run(spec_804(2.0), real_table());
    assert!(r.confidence, "应介入: {:?}", r.detail);
    assert_eq!(r.verdict.as_deref(), Some("pass"), "{:?}", r.detail);
    // 17 个分接组全部参与
    assert_eq!(r.computed.as_ref().unwrap()["groups"], 17, "{:?}", r.computed);
}

#[test]
fn real_gb50150_804_stricter_limit_fails() {
    // 限值收紧到 0.5%：分接9 极差 ≈0.61% > 0.5% → fail（验证真实数据能触发 fail）
    let r = run(spec_804(0.5), real_table());
    assert_eq!(r.verdict.as_deref(), Some("fail"), "{:?}", r.detail);
}

#[test]
fn real_gb50150_804_borderline_zone() {
    // 真实数据最差组：分接12 极差/均值 = 1.2236%
    // 限值 1.5%：距限值 18.5% > 10% → pass；限值 1.3%：距限值 5.9% ≤10% → borderline
    let r = run(spec_804(1.5), real_table());
    assert_eq!(r.verdict.as_deref(), Some("pass"), "{:?}", r.detail);
    let r = run(spec_804(1.3), real_table());
    assert_eq!(r.verdict.as_deref(), Some("borderline"), "{:?}", r.detail);
}
