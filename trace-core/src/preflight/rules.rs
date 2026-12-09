use super::*;

/// 跑单条规则（zen）。返回 (status, detail)；zen 失败抛 Err 由调用方回退。
pub fn run_rule_zen(rule: &str, features: &str) -> Result<(String, String), String> {
    match rule {
        "completeness" => zen_verdict(PREFLIGHT_COMPLETENESS_JDM, "worst_missing", features),
        "format" => zen_verdict(PREFLIGHT_FORMAT_JDM, "issue", features),
        "timeliness" => zen_verdict(PREFLIGHT_TIMELINESS_JDM, "worst", features),
        "consistency" => zen_verdict(PREFLIGHT_CONSISTENCY_JDM, "worst", features),
        "rounding" => zen_verdict(PREFLIGHT_ROUNDING_JDM, "worst", features),
        "timelogic" => zen_verdict(PREFLIGHT_TIMELOGIC_JDM, "worst", features),
        "delta" => zen_verdict(PREFLIGHT_DELTA_JDM, "worst", features),
        "cross_indicator" => zen_verdict(PREFLIGHT_CROSS_INDICATOR_JDM, "worst", features),
        other => Err(format!("未知预检规则: {}", other)),
    }
}

/// 规则固处置（severity）
pub fn rule_severity(rule: &str) -> &'static str {
    match rule {
        "completeness" | "timeliness" | "consistency" | "rounding" | "timelogic" | "delta"
        | "cross_indicator" => "block",
        "format" => "warn",
        _ => "warn",
    }
}

/// 规则审计依据来源（标准号+章节号+条款号），满足审计可解释要求。
pub fn rule_source(rule: &str) -> &'static str {
    match rule {
        "completeness" => "GB/T 27025-2019 §7.2（检测报告内容要求）",
        "format" => "GB 3100~3102（单位制）",
        "timeliness" => "标准引用有效性（通用要求）",
        "consistency" => "GB/T 27025-2019 §7.5（数据准确性）",
        "rounding" => "GB/T 8170-2013 §6（数值修约）",
        "timelogic" => "GB/T 27025-2019 §7.8（时间记录）",
        "delta" => "GB/T 27025-2019 §7.6（数据可比性）",
        "cross_indicator" => "域模板（domain_logic_rules）",
        _ => "—",
    }
}

// ---------------------------------------------------------------------------
// 整报告预检
// ---------------------------------------------------------------------------

pub const P1_RULES: [&str; 8] = [
    "completeness",
    "format",
    "timeliness",
    "consistency",
    "rounding",
    "timelogic",
    "delta",
    "cross_indicator",
];
