import { computeMatchQuality, mappingRateTier } from "../src/utils/matchQuality.js";

let pass = 0,
  fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++;
  else {
    fail++;
    console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}

// ---- 空输入 ----
t("空 mappings", computeMatchQuality([], { standard_clauses_without_match: [] }), {
  total: 0,
  matched: 0,
  stdUnmatched: 0,
  mappingRate: 0,
  simBuckets: { high: 0, mid: 0, low: 0, none: 0 },
  matchTypeDist: {},
  confidenceDist: {},
});
t("unmatched 缺省", computeMatchQuality([], null).stdUnmatched, 0);

// ---- 匹配率口径（与后端 build_session_result 一致）----
const mappings = [
  { match_type: "exact", similarity_score: 0.95, confidence: "high" },
  { match_type: "semantic", similarity_score: 0.7, confidence: "medium" },
  { match_type: "semantic", similarity_score: 0.3, confidence: "low" },
  { match_type: "exact", similarity_score: null, confidence: "high" },
];
const unmatched = { standard_clauses_without_match: [{ clause_id: "9.9" }] };
const q = computeMatchQuality(mappings, unmatched);
t("matched", q.matched, 4);
t("stdUnmatched", q.stdUnmatched, 1);
t("total", q.total, 5);
t("mappingRate", Math.round(q.mappingRate * 1000) / 1000, 0.8);

// ---- 相似度分桶（阈值 0.8 / 0.5）----
t("sim high(>=0.8)", q.simBuckets.high, 1); // 0.95
t("sim mid(0.5~0.8)", q.simBuckets.mid, 1); // 0.7
t("sim low(<0.5)", q.simBuckets.low, 1); // 0.3
t("sim none(null)", q.simBuckets.none, 1); // null

// ---- 匹配方式分布 ----
t("matchType exact", q.matchTypeDist.exact, 2);
t("matchType semantic", q.matchTypeDist.semantic, 2);

// ---- 置信度分布 ----
t("confidence high", q.confidenceDist.high, 2);
t("confidence medium", q.confidenceDist.medium, 1);
t("confidence low", q.confidenceDist.low, 1);

// ---- 相似度边界 ----
t("sim 0.8 归 high", computeMatchQuality([{ similarity_score: 0.8 }]).simBuckets.high, 1);
t("sim 0.5 归 mid", computeMatchQuality([{ similarity_score: 0.5 }]).simBuckets.mid, 1);
t("sim 缺省归 none", computeMatchQuality([{}]).simBuckets.none, 1);

// ---- 匹配率档位（与后端 B2 门控 <10% degraded 对齐）----
t("tier good(>=0.8)", mappingRateTier(0.9), "good");
t("tier fair(0.5~0.8)", mappingRateTier(0.6), "fair");
t("tier poor(0.1~0.5)", mappingRateTier(0.3), "poor");
t("tier degraded(<0.1)", mappingRateTier(0.05), "degraded");
t("tier 边界 0.1", mappingRateTier(0.1), "poor");
t("tier 边界 0.0", mappingRateTier(0), "degraded");

console.log(`\nmatchQuality: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
