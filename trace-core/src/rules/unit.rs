// ============================================================================
// 单位归一化（移植自前端 src/utils/tableNorm.js 的 UNIT_TABLE / toBase）
// ----------------------------------------------------------------------------
// base → 基准单位；factor → 换算到基准的乘数。无法识别 → None（该 check 不介入）。
// 兼容 μ 的两种 Unicode 变体（U+03BC GREEK SMALL LETTER MU / U+00B5 MICRO SIGN）。
// ============================================================================

/// 单位 → (基准单位, 换算乘数)；无法识别返回 None
pub fn normalize_unit(unit: &str) -> Option<(&'static str, f64)> {
    let u = unit.trim().replace('\u{00B5}', "\u{03BC}");
    Some(match u.as_str() {
        "" => ("", 1.0),
        "%" => ("%", 1.0),
        "℃" | "°C" => ("℃", 1.0),
        "Ω" => ("Ω", 1.0),
        "\u{03BC}Ω" => ("Ω", 1e-6),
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
        "\u{03BC}L/L" => ("\u{03BC}L/L", 1.0),
        "ppm" => ("\u{03BC}L/L", 1.0),
        "s" => ("s", 1.0),
        "min" => ("s", 60.0),
        _ => return None,
    })
}

/// 值+单位 → (基准单位, 基准单位数值)；单位无法识别或值非有限数返回 None
pub fn to_base(value: f64, unit: &str) -> Option<(String, f64)> {
    if !value.is_finite() {
        return None;
    }
    let (base, factor) = normalize_unit(unit)?;
    Some((base.to_string(), value * factor))
}

/// 行单位集合与限值单位是否可比（移植 tableCheck.js unitCompatible）：
/// 全部行单位归一到同一基准；spec_unit 有值时基准须一致；spec_unit 为空时要求行单位基准一致
pub fn unit_compatible(row_units: &[Option<String>], spec_unit: Option<&str>) -> bool {
    let targets: Vec<(String, f64)> = row_units
        .iter()
        .filter_map(|u| u.as_deref().and_then(|u| to_base(1.0, u)))
        .collect();
    if targets.is_empty() {
        return false;
    }
    let bases: std::collections::HashSet<&str> = targets.iter().map(|(b, _)| b.as_str()).collect();
    if bases.len() > 1 {
        return false; // 行内单位混用且不可归一
    }
    match spec_unit {
        Some(su) => to_base(1.0, su)
            .map(|spec| bases.contains(spec.0.as_str()))
            .unwrap_or(false),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_table_full_coverage() {
        // 与前端 UNIT_TABLE 全量条目一致
        assert_eq!(normalize_unit(""), Some(("", 1.0)));
        assert_eq!(normalize_unit("%"), Some(("%", 1.0)));
        assert_eq!(normalize_unit("℃"), Some(("℃", 1.0)));
        assert_eq!(normalize_unit("°C"), Some(("℃", 1.0)));
        assert_eq!(normalize_unit("Ω"), Some(("Ω", 1.0)));
        assert_eq!(normalize_unit("\u{03BC}Ω"), Some(("Ω", 1e-6)));
        assert_eq!(normalize_unit("\u{00B5}Ω"), Some(("Ω", 1e-6))); // MICRO SIGN 变体
        assert_eq!(normalize_unit("mΩ"), Some(("Ω", 1e-3)));
        assert_eq!(normalize_unit("kΩ"), Some(("Ω", 1e3)));
        assert_eq!(normalize_unit("MΩ"), Some(("Ω", 1e6)));
        assert_eq!(normalize_unit("GΩ"), Some(("Ω", 1e9)));
        assert_eq!(normalize_unit("V"), Some(("V", 1.0)));
        assert_eq!(normalize_unit("mV"), Some(("V", 1e-3)));
        assert_eq!(normalize_unit("kV"), Some(("V", 1e3)));
        assert_eq!(normalize_unit("MV"), Some(("V", 1e6)));
        assert_eq!(normalize_unit("A"), Some(("A", 1.0)));
        assert_eq!(normalize_unit("mA"), Some(("A", 1e-3)));
        assert_eq!(normalize_unit("kA"), Some(("A", 1e3)));
        assert_eq!(normalize_unit("mm²"), Some(("mm²", 1.0)));
        assert_eq!(normalize_unit("cm²"), Some(("mm²", 100.0)));
        assert_eq!(normalize_unit("\u{03BC}L/L"), Some(("\u{03BC}L/L", 1.0)));
        assert_eq!(normalize_unit("ppm"), Some(("\u{03BC}L/L", 1.0)));
        assert_eq!(normalize_unit("s"), Some(("s", 1.0)));
        assert_eq!(normalize_unit("min"), Some(("s", 60.0)));
        assert_eq!(normalize_unit("xyz"), None);
    }

    #[test]
    fn to_base_conversion() {
        assert_eq!(to_base(11.34, "GΩ"), Some(("Ω".into(), 11.34e9)));
        assert_eq!(to_base(2.0, "%"), Some(("%".into(), 2.0)));
        assert_eq!(to_base(1.5, "unknown"), None);
        assert_eq!(to_base(f64::NAN, "%"), None);
    }

    #[test]
    fn unit_compatible_rules() {
        let u = |s: &str| Some(s.to_string());
        // 同基准可比
        assert!(unit_compatible(&[u("kΩ"), u("MΩ")], Some("Ω")));
        // 基准不一致不可比
        assert!(!unit_compatible(&[u("kV")], Some("Ω")));
        // spec 无单位：行单位基准一致即可
        assert!(unit_compatible(&[u("kΩ"), u("MΩ")], None));
        // 行内混用不可归一
        assert!(!unit_compatible(&[u("kV"), u("kΩ")], None));
        // 空单位集合
        assert!(!unit_compatible(&[], None));
    }
}
