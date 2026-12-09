// ============================================================================
// 匹配质量聚合指标（P1 匹配质量可视化）
// ----------------------------------------------------------------------------
// 输入：mappings 数组 + unmatched 对象（来自 sess.data.mapping_layer）。
// 每条 mapping 的质量字段（后端 assemble.rs 产出）：
//   match_type       "exact" | "semantic"
//   similarity_score 0~1 浮点（可能为 null / 缺省）
//   confidence       "high" | "medium" | "low"
// 输出：聚合指标，供 MatchQualityPanel 展示（匹配率 / 相似度分布 / 匹配方式分布 /
// 置信度分布 / 未匹配数）。纯函数，无副作用，可单测。
// ============================================================================

// 相似度分桶阈值（0~1）：high ≥ 0.8，mid ≥ 0.5，low < 0.5，none = 无有效分数
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/MatchQualityPanel.jsx

const SIM_HIGH = 0.8;
const SIM_MID = 0.5;

// 从 mappings + unmatched 计算匹配质量聚合指标。
// 匹配率口径与后端 build_session_result 一致：matched / (matched + 标准侧未匹配条款)。
export function computeMatchQuality(mappings, unmatched) {
  const list = Array.isArray(mappings) ? mappings : [];
  const matched = list.length;
  const stdUnmatched = Array.isArray(unmatched?.standard_clauses_without_match)
    ? unmatched.standard_clauses_without_match.length
    : 0;
  const total = matched + stdUnmatched;
  const mappingRate = total > 0 ? matched / total : 0;

  const simBuckets = { high: 0, mid: 0, low: 0, none: 0 };
  const matchTypeDist = {};
  const confidenceDist = {};

  for (const m of list) {
    const sim = m?.similarity_score;
    if (typeof sim === "number" && Number.isFinite(sim)) {
      if (sim >= SIM_HIGH) simBuckets.high++;
      else if (sim >= SIM_MID) simBuckets.mid++;
      else simBuckets.low++;
    } else {
      simBuckets.none++;
    }
    const mt = m?.match_type || "unknown";
    matchTypeDist[mt] = (matchTypeDist[mt] || 0) + 1;
    const cf = m?.confidence || "unknown";
    confidenceDist[cf] = (confidenceDist[cf] || 0) + 1;
  }

  return {
    total,
    matched,
    stdUnmatched,
    mappingRate,
    simBuckets,
    matchTypeDist,
    confidenceDist,
  };
}

// 匹配率 → 展示档位（供面板配色 / 文案）。阈值与后端 B2 质量门控（<10% degraded）对齐。
export function mappingRateTier(rate) {
  if (rate >= 0.8) return "good";
  if (rate >= 0.5) return "fair";
  if (rate >= 0.1) return "poor";
  return "degraded";
}
