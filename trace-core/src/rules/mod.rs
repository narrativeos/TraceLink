// ============================================================================
// 规则内核（Zen Engine / gorules-zen）
// ----------------------------------------------------------------------------
// 检验判定规则以 JDM（JSON Decision Model）决策表存储与求值：
//   - unit.rs      单位归一化（移植 tableNorm.js UNIT_TABLE）
//   - features.rs  输入特征预计算（选行/分组/派生/完备性，移植 tableCheck.js）
//   - compile.rs   CheckSpec → JDM 决策表编译
//   - evaluate.rs  求值编排 + Tauri 命令（evaluate_check_rules / compile_check_spec_cmd）
// 设计原则：ZEN 表达式只做「特征值 vs 限值」决策；表格运算在 features 预计算。
// 保守原则：无法解析/定位歧义/单位不可比 → pending 或不介入，绝不硬判。
// ============================================================================
pub mod compile;
pub mod evaluate;
pub mod features;
pub mod unit;

#[cfg(test)]
mod tests {
    use super::compile::compile_check_spec;
    use super::evaluate::evaluate_sync;
    use super::features::FlatTable;
    use serde_json::json;

    fn run(spec: serde_json::Value, table: FlatTable) -> super::evaluate::EvalOutcome {
        let jdm = compile_check_spec(&spec).expect("JDM 编译应成功");
        evaluate_sync(&jdm, &spec, &table).expect("求值应成功")
    }

    // ---- 编译 ----

    #[test]
    fn compile_le_spec_produces_valid_jdm() {
        let spec = json!({ "op": "<=", "value": 2, "unit": "%", "scope": "group" });
        let jdm = compile_check_spec(&spec).unwrap();
        let v: serde_json::Value = serde_json::from_str(&jdm).unwrap();
        assert_eq!(v["nodes"][1]["type"], "decisionTableNode");
        let rules = v["nodes"][1]["content"]["rules"].as_array().unwrap();
        // pending×3 + fail + borderline + pass
        assert_eq!(rules.len(), 6);
        assert_eq!(rules[3]["out_verdict"], "\"fail\"");
        assert_eq!(rules[4]["out_verdict"], "\"borderline\"");
        assert_eq!(rules[5]["out_verdict"], "\"pass\"");
    }

    #[test]
    fn compile_rejects_bad_op() {
        assert!(compile_check_spec(&json!({ "op": "==" })).is_err());
        assert!(compile_check_spec(&json!({ "op": "<=" })).is_err()); // 缺 value
    }

    #[test]
    fn compile_range_spec() {
        let spec =
            json!({ "op": "range", "min": 0.5, "max": 110, "unit": "kV", "scope": "all_rows" });
        let jdm = compile_check_spec(&spec).unwrap();
        let v: serde_json::Value = serde_json::from_str(&jdm).unwrap();
        let rules = v["nodes"][1]["content"]["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 6);
        // kV → V 换算：0.5kV=500V, 110kV=110000V
        assert!(rules[3]["in_val"].as_str().unwrap().contains("500"));
        assert!(rules[3]["in_val"].as_str().unwrap().contains("110000"));
    }

    // ---- 求值：single ----

    #[test]
    fn single_pass_fail_borderline() {
        let mk = |v: f64| FlatTable {
            rows: vec![super::features::FlatRow {
                row: Some("高压侧 分接1".into()),
                label: Some("误差".into()),
                dims: Some(json!({})),
                value: Some(v),
                unit: Some("%".into()),
            }],
        };
        let spec = json!({ "op": "<=", "value": 2, "unit": "%", "scope": "single" });
        assert_eq!(run(spec.clone(), mk(1.0)).verdict.as_deref(), Some("pass"));
        assert_eq!(
            run(spec.clone(), mk(1.85)).verdict.as_deref(),
            Some("borderline")
        ); // 距限值 7.5%
        assert_eq!(run(spec.clone(), mk(2.5)).verdict.as_deref(), Some("fail"));
    }

    #[test]
    fn single_unit_mismatch_not_confident() {
        let table = FlatTable {
            rows: vec![super::features::FlatRow {
                row: Some("r".into()),
                label: Some("绝缘电阻".into()),
                dims: Some(json!({})),
                value: Some(11.34),
                unit: Some("GΩ".into()),
            }],
        };
        // 限值单位 % 与行单位 GΩ 基准不一致 → 不介入
        let spec = json!({ "op": "<=", "value": 2, "unit": "%", "scope": "single" });
        let r = run(spec, table);
        assert!(!r.confidence);
    }

    #[test]
    fn single_unit_conversion() {
        // 行 11.34 GΩ = 1.134e10 Ω；限值 1000 MΩ = 1e9 Ω → 1.134e10 ≥ 1e9 → pass
        // （JS runSingle 口径：候选值按行单位归基准，限值按 spec 单位归基准）
        let table = FlatTable {
            rows: vec![super::features::FlatRow {
                row: Some("r".into()),
                label: Some("绝缘电阻".into()),
                dims: Some(json!({})),
                value: Some(11.34),
                unit: Some("GΩ".into()),
            }],
        };
        let spec = json!({ "op": ">=", "value": 1000, "unit": "MΩ", "scope": "single" });
        assert_eq!(run(spec, table.clone()).verdict.as_deref(), Some("pass"));
        // 反向：限值 20000 MΩ = 2e10 Ω → 1.134e10 < 2e10 → fail
        let spec = json!({ "op": ">=", "value": 20000, "unit": "MΩ", "scope": "single" });
        assert_eq!(run(spec, table).verdict.as_deref(), Some("fail"));
    }

    #[test]
    fn single_ambiguity_not_confident() {
        let table = FlatTable {
            rows: vec![
                super::features::FlatRow {
                    row: Some("a".into()),
                    label: Some("x".into()),
                    dims: Some(json!({})),
                    value: Some(1.0),
                    unit: Some("%".into()),
                },
                super::features::FlatRow {
                    row: Some("b".into()),
                    label: Some("x".into()),
                    dims: Some(json!({})),
                    value: Some(2.0),
                    unit: Some("%".into()),
                },
            ],
        };
        let spec = json!({ "op": "<=", "value": 2, "unit": "%", "scope": "single" });
        assert!(!run(spec, table).confidence);
    }

    // ---- 求值：all_rows 最差行选择 ----

    #[test]
    fn all_rows_worst_selection() {
        let table = FlatTable {
            rows: (0..3)
                .map(|i| super::features::FlatRow {
                    row: Some(format!("row{i}")),
                    label: Some("误差".into()),
                    dims: Some(json!({})),
                    value: Some([1.0, 2.5, 0.5][i]),
                    unit: Some("%".into()),
                })
                .collect(),
        };
        let spec = json!({ "op": "<=", "value": 2, "unit": "%", "scope": "all_rows" });
        let r = run(spec, table);
        assert_eq!(r.verdict.as_deref(), Some("fail"));
        assert_eq!(r.worst.as_ref().unwrap()["row"], "row1"); // 2.5 超限最多
    }

    // ---- 求值：group + phase_spread_pct ----

    #[test]
    fn group_phase_spread() {
        // 分接1: 100/100.5/101 → spread ≈ 0.995% ≤ 2 → pass
        // 分接2: 100/103/101 → spread ≈ 2.96% > 2 → fail（最差组）
        let mk = |tap: &str, v: f64| super::features::FlatRow {
            row: Some(format!("分接{tap}")),
            label: Some("电压".into()),
            dims: Some(json!({ "tap": tap })),
            value: Some(v),
            unit: Some("kV".into()),
        };
        let table = FlatTable {
            rows: vec![
                mk("1", 100.0),
                mk("1", 100.5),
                mk("1", 101.0),
                mk("2", 100.0),
                mk("2", 103.0),
                mk("2", 101.0),
            ],
        };
        let spec = json!({
            "op": "<=", "value": 2, "unit": "%", "scope": "group",
            "group_by": ["tap"], "derive": { "kind": "phase_spread_pct" }
        });
        let r = run(spec, table);
        assert_eq!(r.verdict.as_deref(), Some("fail"));
        assert_eq!(r.worst.as_ref().unwrap()["row"], "2");
    }

    // ---- 求值：derived ratio ----

    #[test]
    fn derived_ratio() {
        let table = FlatTable {
            rows: vec![
                super::features::FlatRow {
                    row: Some("60s 值".into()),
                    label: Some("R60".into()),
                    dims: Some(json!({ "time": "60s" })),
                    value: Some(8.0),
                    unit: None,
                },
                super::features::FlatRow {
                    row: Some("15s 值".into()),
                    label: Some("R15".into()),
                    dims: Some(json!({ "time": "15s" })),
                    value: Some(4.0),
                    unit: None,
                },
            ],
        };
        let spec = json!({
            "op": ">=", "value": 1.5, "unit": null, "scope": "derived",
            "derive": { "kind": "ratio", "num": { "label": "R60" }, "den": { "label": "R15" } }
        });
        let r = run(spec, table);
        // 8/4 = 2.0 ≥ 1.5，margin = 0.5/1.5 ≈ 33% > 10% → pass
        assert_eq!(r.verdict.as_deref(), Some("pass"));
    }

    // ---- 求值：完备性缺口 → pending ----

    #[test]
    fn completeness_gap_downgrades_to_pending() {
        let table = FlatTable {
            rows: vec![super::features::FlatRow {
                row: Some("r".into()),
                label: Some("误差".into()),
                dims: Some(json!({ "tap": "1" })),
                value: Some(1.0),
                unit: Some("%".into()),
            }],
        };
        let spec = json!({
            "op": "<=", "value": 2, "unit": "%", "scope": "all_rows",
            "expect": { "dim": "tap", "values": ["1", "2", "3"] }
        });
        let r = run(spec, table);
        let arr = r.completeness.as_ref().unwrap()["missing"]
            .as_array()
            .unwrap();
        assert_eq!(r.verdict.as_deref(), Some("pending"));
        assert_eq!(arr[0].as_str(), Some("2"));
        assert_eq!(arr[1].as_str(), Some("3"));
    }

    // ---- 求值：无数据 → pending ----

    #[test]
    fn no_data_pending() {
        let table = FlatTable { rows: vec![] };
        let spec = json!({ "op": "<=", "value": 2, "unit": "%", "scope": "all_rows" });
        let r = run(spec, table);
        assert!(r.confidence);
        assert_eq!(r.verdict.as_deref(), Some("pending"));
    }

    // ---- 求值：range ----

    #[test]
    fn range_verdicts() {
        let mk = |v: f64| FlatTable {
            rows: vec![super::features::FlatRow {
                row: Some("r".into()),
                label: Some("电压".into()),
                dims: Some(json!({})),
                value: Some(v),
                unit: Some("kV".into()),
            }],
        };
        let spec =
            json!({ "op": "range", "min": 100, "max": 110, "unit": "kV", "scope": "single" });
        // 105：距下限 5/100 = 5% ≤ 10% → borderline（checkThreshold 口径）
        assert_eq!(
            run(spec.clone(), mk(105.0)).verdict.as_deref(),
            Some("borderline")
        );
        // 106：距下限 6/100 = 6%... 仍 ≤10% → borderline；取 108：8% → borderline；109：9% → borderline
        // 取明显合规值 105.5 之外：100~110 中距两边都 >10% 的区间为空（区间宽度 10 < 2×10%×边值），
        // 故用更宽区间验证 pass：
        let spec_wide =
            json!({ "op": "range", "min": 100, "max": 200, "unit": "kV", "scope": "single" });
        assert_eq!(
            run(spec_wide.clone(), mk(150.0)).verdict.as_deref(),
            Some("pass")
        );
        assert_eq!(
            run(spec_wide.clone(), mk(95.0)).verdict.as_deref(),
            Some("fail")
        );
        assert_eq!(
            run(spec_wide.clone(), mk(215.0)).verdict.as_deref(),
            Some("fail")
        );
        assert_eq!(run(spec.clone(), mk(95.0)).verdict.as_deref(), Some("fail"));
        assert_eq!(
            run(spec.clone(), mk(115.0)).verdict.as_deref(),
            Some("fail")
        );
        // 109.5：距上限 0.5/110 ≈ 4.5% ≤ 10% → borderline
        assert_eq!(
            run(spec.clone(), mk(109.5)).verdict.as_deref(),
            Some("borderline")
        );
    }

    // ========================================================================
    // golden 用例：固定数据、固定 spec、固定期望判定（zen 求值口径回归）
    // 数据：变压器相电压表（50/100/150Hz，Ua 列，kV）
    // ========================================================================
    fn transformer_table() -> FlatTable {
        FlatTable {
            rows: vec![
                super::features::FlatRow {
                    row: Some("50Hz".into()),
                    label: Some("相电压Ua".into()),
                    dims: Some(json!({ "频率": "50Hz" })),
                    value: Some(62.5),
                    unit: Some("kV".into()),
                },
                super::features::FlatRow {
                    row: Some("100Hz".into()),
                    label: Some("相电压Ua".into()),
                    dims: Some(json!({ "频率": "100Hz" })),
                    value: Some(62.3),
                    unit: Some("kV".into()),
                },
                super::features::FlatRow {
                    row: Some("150Hz".into()),
                    label: Some("相电压Ua".into()),
                    dims: Some(json!({ "频率": "150Hz" })),
                    value: Some(62.4),
                    unit: Some("kV".into()),
                },
            ],
        }
    }

    #[test]
    fn parity_all_rows_borderline() {
        // JS r1 — 相电压Ua ≤ 63.5kV → borderline（62.5 距 63.5 仅 1.6%）
        let spec = json!({ "op": "<=", "value": 63.5, "unit": "kV", "scope": "all_rows", "measure": "相电压Ua" });
        let r = run(spec, transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("borderline"), "{:?}", r.detail);
    }

    #[test]
    fn parity_all_rows_pass_and_fail() {
        // JS r1b — ≤ 70.0kV → pass（10.7% margin > 10%）
        let spec = json!({ "op": "<=", "value": 70.0, "unit": "kV", "scope": "all_rows", "measure": "相电压Ua" });
        let r = run(spec.clone(), transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("pass"), "{:?}", r.detail);
        // JS r2 — ≤ 62.0kV → fail
        let spec = json!({ "op": "<=", "value": 62.0, "unit": "kV", "scope": "all_rows", "measure": "相电压Ua" });
        let r = run(spec, transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("fail"), "{:?}", r.detail);
    }

    #[test]
    fn parity_single_filter() {
        // JS r3 — 50Hz 时 Ua ≤ 70 → pass；r4 — ≤ 62.0 → fail
        let spec = json!({ "op": "<=", "value": 70, "unit": "kV", "scope": "single",
            "filter": { "dim": "频率", "value": "50Hz" }, "measure": "相电压Ua" });
        let r = run(spec.clone(), transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("pass"), "{:?}", r.detail);
        let spec = json!({ "op": "<=", "value": 62.0, "unit": "kV", "scope": "single",
            "filter": { "dim": "频率", "value": "50Hz" }, "measure": "相电压Ua" });
        let r = run(spec, transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("fail"), "{:?}", r.detail);
    }

    #[test]
    fn parity_derived_phase_spread() {
        // JS r5 — 三相不平衡度 ≤ 2% → pass；r6 — ≤ 0.1% → fail
        // 注：JS 侧 derive 用整表三列（62.3~62.6 → 0.48%）；zen 侧扁平行只含
        // measure 列（62.3~62.5 → 0.32%），两例判定一致（parity 成立）
        let spec = json!({ "op": "<=", "value": 2, "unit": "%", "scope": "derived",
            "derive": { "kind": "phase_spread_pct", "group_by": "频率" }, "measure": "相电压Ua" });
        let r = run(spec.clone(), transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("pass"), "{:?}", r.detail);
        let spec = json!({ "op": "<=", "value": 0.1, "unit": "%", "scope": "derived",
            "derive": { "kind": "phase_spread_pct", "group_by": "频率" }, "measure": "相电压Ua" });
        let r = run(spec, transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("fail"), "{:?}", r.detail);
    }

    #[test]
    fn parity_group_by() {
        // JS r7 — 按频率分组 Ua ≤ 70 → pass
        // 注：新管线 runGroup 要求 derive.kind（JS tableCheck.js:199），取 max
        let spec = json!({ "op": "<=", "value": 70, "unit": "kV", "scope": "group",
            "group_by": ["频率"], "derive": { "kind": "max" }, "measure": "相电压Ua" });
        let r = run(spec, transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("pass"), "{:?}", r.detail);
    }

    #[test]
    fn parity_completeness_missing() {
        // JS r8 — expect 频率覆盖 [50,100,150,200Hz]，200Hz 缺失 → pending
        let spec = json!({ "op": "<=", "value": 70.0, "unit": "kV", "scope": "all_rows",
            "measure": "相电压Ua",
            "expect": { "dim": "频率", "values": ["50Hz", "100Hz", "150Hz", "200Hz"] } });
        let r = run(spec, transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("pending"), "{:?}", r.detail);
        assert!(r.detail.contains("200Hz"), "{:?}", r.detail);
    }

    #[test]
    fn parity_unit_conversion() {
        // 单位换算：spec 限值 62000 V，行值 62.5 kV → 归一后 62500 > 62000 → fail
        let spec = json!({ "op": "<=", "value": 62000, "unit": "V", "scope": "all_rows", "measure": "相电压Ua" });
        let r = run(spec, transformer_table());
        assert_eq!(r.verdict.as_deref(), Some("fail"), "{:?}", r.detail);
    }
}
