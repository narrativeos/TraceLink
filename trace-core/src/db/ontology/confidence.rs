// ============================================================================
// 概念关系边置信度模型（WP-2：全自动本体维护，无人在环 → 置信度即质量门禁）
// ----------------------------------------------------------------------------
// 纯函数、零 DB / 零 LLM，供：
//   - db/ontology/relations.rs（多源佐证重算 + 剪枝判定）
//   - import/ontology_mine.rs（WP-3 挖掘赋分）
// 复用。
//
// 三个安全机制（替代被移除的人工确认队列）：
//   1. 来源分级：manual > review > llm > mined，基础置信度递减
//   2. 多源佐证：N 个独立来源佐证同一边 → 线性提升，封顶 0.95（manual 独占 1.0）
//   3. 时间衰减：越久未再确认，有效置信度越低（manual 不衰减）
// 有效置信度低于 PRUNE_THRESHOLD 的非 manual 边被剪枝（status='pruned'，召回时排除）。
// ============================================================================

/// 剪枝阈值：非 manual 边**有效**置信度（时间衰减后）低于此值 → status='pruned'
pub const PRUNE_THRESHOLD: f64 = 0.3;
/// 每个额外独立来源的置信度增量
pub const CORROBORATION_BOOST: f64 = 0.1;
/// 非 manual 边置信度封顶（永不达 1.0，保留人工确认的独占性）
pub const NON_MANUAL_CAP: f64 = 0.95;
/// 时间衰减速率（每天衰减比例）
pub const DECAY_RATE: f64 = 0.01;
/// 时间衰减乘子下限（最多衰减到 50%）
pub const DECAY_FLOOR: f64 = 0.5;
/// 自动生效门槛：mined（自动挖掘）边需 ≥ 此独立来源数才自动 active；
/// 单源 mined 边进 status='pending'（待人工复核，召回时排除），多源佐证达门槛或人工 accept 才转 active。
/// manual/review/llm 边不受此限（人工确认 / 导入期 LLM 提取，既有可信路径）。
pub const AUTO_ACTIVATE_MIN_CORROBORATIONS: i64 = 2;

/// 来源类型 → 基础置信度
pub fn base_confidence(source: &str) -> f64 {
    match source {
        "manual" => 1.0,
        "review" => 0.9,
        "llm" => 0.7,
        "mined" => 0.5,
        _ => 0.5,
    }
}

/// 来源优先级（越大越可信）：多来源佐证时取最高优先级来源作为边的 source
pub fn source_priority(source: &str) -> i32 {
    match source {
        "manual" => 4,
        "review" => 3,
        "llm" => 2,
        "mined" => 1,
        _ => 0,
    }
}

/// 多源佐证：N 个独立来源佐证同一边 → 提升置信度。
/// 模型：base + (N-1) * BOOST，封顶（manual=1.0，其余 NON_MANUAL_CAP）。
pub fn combine_confidence(source: &str, corroborations: i64) -> f64 {
    let base = base_confidence(source);
    let n = corroborations.max(1) as f64;
    let cap = if source == "manual" {
        1.0
    } else {
        NON_MANUAL_CAP
    };
    (base + (n - 1.0) * CORROBORATION_BOOST).min(cap)
}

/// 是否应剪枝：manual 永不剪；其余低于阈值剪（等于阈值不剪）。
pub fn should_prune(source: &str, confidence: f64) -> bool {
    if source == "manual" {
        return false;
    }
    confidence < PRUNE_THRESHOLD
}

/// 是否可自动生效（无需人工确认即参与召回）：
///   - manual / review：人工确认，恒 active
///   - llm：导入期 LLM 提取（既有路径），保持 active
///   - mined（及其它自动来源）：需 ≥ AUTO_ACTIVATE_MIN_CORROBORATIONS 独立来源佐证才 active，
///     否则 pending 待人工复核 —— 单源挖掘边不直接进召回，防「挖出错关系比没更糟」。
pub fn should_auto_activate(source: &str, corroborations: i64) -> bool {
    match source {
        "manual" | "review" | "llm" => true,
        _ => corroborations >= AUTO_ACTIVATE_MIN_CORROBORATIONS,
    }
}

/// 时间衰减：越久未再确认，有效置信度越低（manual 不衰减）。
/// 模型：confidence * max(DECAY_FLOOR, 1 - DECAY_RATE * age_days)。
pub fn decay(source: &str, confidence: f64, age_days: f64) -> f64 {
    if source == "manual" || age_days <= 0.0 {
        return confidence;
    }
    let multiplier = (1.0 - DECAY_RATE * age_days).max(DECAY_FLOOR);
    confidence * multiplier
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_confidence_by_source() {
        assert_eq!(base_confidence("manual"), 1.0);
        assert_eq!(base_confidence("review"), 0.9);
        assert_eq!(base_confidence("llm"), 0.7);
        assert_eq!(base_confidence("mined"), 0.5);
        assert_eq!(base_confidence("unknown"), 0.5);
    }

    #[test]
    fn source_priority_ordering() {
        assert!(source_priority("manual") > source_priority("review"));
        assert!(source_priority("review") > source_priority("llm"));
        assert!(source_priority("llm") > source_priority("mined"));
        assert!(source_priority("mined") > source_priority("unknown"));
    }

    #[test]
    fn combine_confidence_single_source() {
        assert!((combine_confidence("llm", 1) - 0.7).abs() < 1e-9);
        assert_eq!(combine_confidence("manual", 1), 1.0);
        // 佐证数 <1 视为 1
        assert!((combine_confidence("llm", 0) - 0.7).abs() < 1e-9);
    }

    #[test]
    fn combine_confidence_boosts_with_corroboration() {
        // llm 3 个独立来源：0.7 + 2*0.1 = 0.9
        assert!((combine_confidence("llm", 3) - 0.9).abs() < 1e-9);
        // mined 5 个：0.5 + 4*0.1 = 0.9
        assert!((combine_confidence("mined", 5) - 0.9).abs() < 1e-9);
    }

    #[test]
    fn combine_confidence_capped() {
        // 非 manual 封顶 0.95
        assert!((combine_confidence("llm", 10) - 0.95).abs() < 1e-9);
        assert!((combine_confidence("mined", 10) - 0.95).abs() < 1e-9);
        // manual 封顶 1.0
        assert_eq!(combine_confidence("manual", 10), 1.0);
    }

    #[test]
    fn should_prune_threshold() {
        assert!(!should_prune("manual", 0.0)); // manual 永不剪
        assert!(should_prune("llm", 0.2));
        assert!(!should_prune("llm", 0.3)); // 等于阈值不剪
        assert!(!should_prune("llm", 0.7));
    }

    #[test]
    fn auto_activate_human_and_llm_always() {
        assert!(should_auto_activate("manual", 1));
        assert!(should_auto_activate("review", 1));
        assert!(should_auto_activate("llm", 1));
    }

    #[test]
    fn auto_activate_mined_needs_corroboration() {
        assert!(!should_auto_activate("mined", 1)); // 单源 → pending
        assert!(should_auto_activate("mined", 2)); // 达门槛 → active
        assert!(should_auto_activate("mined", 5));
    }

    #[test]
    fn decay_manual_never_decays() {
        assert_eq!(decay("manual", 1.0, 1000.0), 1.0);
    }

    #[test]
    fn decay_reduces_over_time() {
        // llm 0.7，30 天：0.7 * (1 - 0.01*30) = 0.7 * 0.7 = 0.49
        assert!((decay("llm", 0.7, 30.0) - 0.49).abs() < 1e-9);
    }

    #[test]
    fn decay_floored() {
        // 100 天：1 - 0.01*100 = 0 → 用 floor 0.5 → 0.7 * 0.5 = 0.35
        assert!((decay("llm", 0.7, 100.0) - 0.35).abs() < 1e-9);
    }

    #[test]
    fn decay_zero_age_noop() {
        assert_eq!(decay("llm", 0.7, 0.0), 0.7);
    }
}
