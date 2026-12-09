// ============================================================================
// 标准自动匹配 / 声明标准就位检查（P5-C4c，纯函数，移植自前端 utils/standardMatch.js）
// ----------------------------------------------------------------------------
// 声明标准号 vs 标准库：归一化后相等或前缀匹配（短侧 ≥6 字符）+ 部分号校验。
// 零 LLM、零 DB、零副作用。
// ============================================================================
use serde_json::{json, Value};

/// 标准号归一化：小写 + 全角转半角 + 仅保留字母/数字/汉字（与 standardMatch.js 一致）
/// "GB 50150-2016" / "ＧＢ５０１５０－２０１６" → "gb501502016"
pub fn normalize_standard_no(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| {
            let cp = c as u32;
            if (0xFF01..=0xFF5E).contains(&cp) {
                char::from_u32(cp - 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .filter(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || ('\u{4e00}'..='\u{9fa5}').contains(c)
        })
        .collect()
}

/// 声明标准号是否命中库内标准号：归一化后相等，或前缀匹配（短侧 ≥6 字符）；
/// 部分级校验：两侧都有部分号且不同 → 不视为同一标准
/// `pub(crate)`：预检的时效性规则（preflight/features.rs）也用它 —— 「报告声明了 X」
/// 这句话在对齐侧与预检侧必须是同一个判据（WP-09，B1 第三份副本收敛）。
pub(crate) fn no_hit(declared_no: &str, lib_no: &str) -> bool {
    let a = normalize_standard_no(declared_no);
    let b = normalize_standard_no(lib_no);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let pa = crate::import::scope::extract_part(declared_no);
    let pb = crate::import::scope::extract_part(lib_no);
    if let (Some(pa), Some(pb)) = (&pa, &pb) {
        if pa != pb {
            return false;
        }
    }
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    short.chars().count() >= 6 && long.starts_with(short)
}

/// 检查报告声明的标准是否在标准库中就位（与前端 checkDeclaredStandards 一致）
/// 返回 (matched: [{declared_no, standard_id, standard_no}], missing: [declared_no])
pub fn check_declared_standards(report: &Value, standards: &[Value]) -> (Vec<Value>, Vec<String>) {
    let declared: Vec<String> = report
        .get("declared_standards")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mut matched = Vec::new();
    let mut missing = Vec::new();
    for d in &declared {
        let hit = standards.iter().find(|s| {
            no_hit(
                d,
                s.get("standard_no").and_then(|v| v.as_str()).unwrap_or(""),
            )
        });
        match hit {
            Some(s) => matched.push(json!({
                "declared_no": d,
                "standard_id": s.get("standard_id").cloned().unwrap_or(Value::Null),
                "standard_no": s.get("standard_no").cloned().unwrap_or(Value::Null),
            })),
            None => missing.push(d.clone()),
        }
    }
    (matched, missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_fullwidth_and_symbols() {
        assert_eq!(normalize_standard_no("GB 50150-2016"), "gb501502016");
        assert_eq!(
            normalize_standard_no("ＧＢ５０１５０－２０１６"),
            "gb501502016"
        );
        assert_eq!(normalize_standard_no("GB/T 1094.1"), "gbt10941");
    }

    #[test]
    fn no_hit_equal_and_prefix() {
        assert!(no_hit("GB 50150-2016", "GB 50150-2016"));
        assert!(no_hit("GB50150", "GB 50150-2016")); // 前缀（短侧 7 字符）
        assert!(!no_hit("GB5", "GB 50150-2016")); // 短侧 <6 字符，防短码误中
    }

    #[test]
    fn no_hit_part_mismatch() {
        // 报告声明第 1 部分，库内是第 2 部分 → 不命中
        assert!(!no_hit("Q/GDW 11651.1—2017", "Q/GDW 11651.2—2017"));
        assert!(no_hit("Q/GDW 11651.1—2017", "Q/GDW 11651.1—2017"));
    }

    #[test]
    fn check_declared_matched_and_missing() {
        let report = json!({"declared_standards": ["GB 50150-2016", "DL/T 596-2021"]});
        let standards = vec![
            json!({"standard_id": "s1", "standard_no": "GB 50150-2016"}),
            json!({"standard_id": "s2", "standard_no": "GB/T 1094.1"}),
        ];
        let (matched, missing) = check_declared_standards(&report, &standards);
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0]["standard_id"], "s1");
        assert_eq!(missing, vec!["DL/T 596-2021".to_string()]);
    }

    // ---- 跨语言契约（WP-09 · B1）----
    // 与前端 src/utils/standardMatch.js 共用 tests/fixtures/standard_match.json：
    // 同一份用例，两侧必须给出同一结果。改任一侧而另一侧没跟上，这一组即红。
    // 比对器自身由 Node 侧的反向探针（tests/test-standard-match-contract.mjs）钉住。
    fn contract() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../web-ui/tests/fixtures/standard_match.json"
        );
        let raw = std::fs::read_to_string(path).expect("契约 fixture 缺失，见 WP-09/B1");
        serde_json::from_str(&raw).expect("契约 fixture 必须是合法 JSON")
    }

    #[test]
    fn contract_normalize_all_match() {
        let binding = contract();
        let rows = binding["normalize"].as_array().unwrap();
        assert!(rows.len() >= 12, "fixture normalize 段太少：{}", rows.len());
        let bad: Vec<&str> = rows
            .iter()
            .filter(|r| normalize_standard_no(r["input"].as_str().unwrap()) != r["expect"])
            .map(|r| r["input"].as_str().unwrap())
            .collect();
        assert_eq!(bad, Vec::<&str>::new(), "normalize 与 JS 侧分叉");
    }

    #[test]
    fn contract_extract_part_all_match() {
        let binding = contract();
        let rows = binding["extract_part"].as_array().unwrap();
        assert!(rows.len() >= 8);
        let bad: Vec<String> = rows
            .iter()
            .filter_map(|r| {
                let input = r["input"].as_str().unwrap();
                let got = crate::import::scope::extract_part(input);
                let want = r["expect"].as_str();
                if got.as_deref() == want {
                    None
                } else {
                    Some(format!("{input} => {got:?}, want {want:?}"))
                }
            })
            .collect();
        assert!(bad.is_empty(), "extract_part 与 JS 侧分叉：{bad:?}");
    }

    #[test]
    fn contract_declared_all_match() {
        let binding = contract();
        let cases = binding["declared"].as_array().unwrap();
        assert!(cases.len() >= 10);
        let mut bad: Vec<String> = Vec::new();
        for c in cases {
            let standards: Vec<Value> = c["standards"].as_array().unwrap().clone();
            let (matched, missing) = check_declared_standards(&c["report"], &standards);
            if Value::Array(matched) != c["expect_matched"] {
                bad.push(format!("{} matched", c["name"].as_str().unwrap()));
            }
            if Value::Array(missing.iter().map(|s| json!(s)).collect::<Vec<_>>())
                != c["expect_missing"]
            {
                bad.push(format!("{} missing", c["name"].as_str().unwrap()));
            }
        }
        assert!(
            bad.is_empty(),
            "check_declared_standards 与 JS 侧分叉：{bad:?}"
        );
    }

    /// no_hit 是「一条判据、多处消费」的那个「一条」：预检侧必须复用它，
    /// 不得再自带一份标准号归一化（features.rs 曾有自己的 to_uppercase + GBT→GB/T 版）。
    #[test]
    fn preflight_does_not_carry_its_own_normalizer() {
        let src = include_str!("../preflight/features.rs");
        assert!(
            !src.contains("fn normalize_standard_no"),
            "preflight/features.rs 又长出第二份标准号归一化 —— 应复用 standard_match::no_hit"
        );
        assert!(
            src.contains("no_hit"),
            "preflight/features.rs 未复用共享判据 no_hit（第二份副本会以别的名义回来）"
        );
    }
}
