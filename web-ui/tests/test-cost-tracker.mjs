// ============================================================================
// P2.2 成本观测单测：costTracker（纯逻辑，无 React 依赖）
//   resetCostTracker / recordLLMCall / getCostStats / subscribeCost
//   + fmtDuration / formatCostStats
// ============================================================================
import {
  resetCostTracker,
  recordLLMCall,
  getCostStats,
  subscribeCost,
  fmtDuration,
  formatCostStats
} from "../src/llm/costTracker.js";

let pass = 0, fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++;
  else { fail++; console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`); }
}
function tTrue(name, cond) {
  if (cond) pass++;
  else { fail++; console.error(`FAIL ${name}: expected truthy`); }
}

// ---- resetCostTracker：归零 ----
resetCostTracker();
t("reset 后 calls=0", getCostStats().calls, 0);
t("reset 后 totalTokens=0", getCostStats().totalTokens, 0);
t("reset 后 durationMs=0", getCostStats().durationMs, 0);
t("reset 后 hasUsage=false", getCostStats().hasUsage, false);
t("reset 后 startedAt=null", getCostStats().startedAt, null);

// ---- recordLLMCall：带 usage 累积 ----
resetCostTracker();
recordLLMCall({ prompt: 100, completion: 50, total: 150, durationMs: 1200 });
let s = getCostStats();
t("1 次调用", s.calls, 1);
t("promptTokens 累积", s.promptTokens, 100);
t("completionTokens 累积", s.completionTokens, 50);
t("totalTokens 累积", s.totalTokens, 150);
t("durationMs 累积", s.durationMs, 1200);
t("有 usage → hasUsage=true", s.hasUsage, true);
tTrue("startedAt 被设置", typeof s.startedAt === "number");

// ---- recordLLMCall：多次累积 ----
recordLLMCall({ prompt: 200, completion: 100, total: 300, durationMs: 800 });
s = getCostStats();
t("2 次调用", s.calls, 2);
t("promptTokens 累加 300", s.promptTokens, 300);
t("totalTokens 累加 450", s.totalTokens, 450);
t("durationMs 累加 2000", s.durationMs, 2000);

// ---- recordLLMCall：无 usage（端点未回传）----
resetCostTracker();
recordLLMCall({ durationMs: 500 });
s = getCostStats();
t("无 usage 仍计调用", s.calls, 1);
t("无 usage tokens=0", s.totalTokens, 0);
t("无 usage → hasUsage=false", s.hasUsage, false);
t("无 usage 仍计耗时", s.durationMs, 500);

// ---- hasUsage 粘性：先有后无仍为 true ----
resetCostTracker();
recordLLMCall({ prompt: 10, completion: 5, total: 15, durationMs: 100 });
recordLLMCall({ durationMs: 100 }); // 第二次无 usage
s = getCostStats();
t("hasUsage 粘性=true", s.hasUsage, true);
t("混合后 totalTokens=15", s.totalTokens, 15);
t("混合后 calls=2", s.calls, 2);

// ---- recordLLMCall：缺省参数 ----
resetCostTracker();
recordLLMCall();
s = getCostStats();
t("缺省调用 calls=1", s.calls, 1);
t("缺省调用 tokens=0", s.totalTokens, 0);
t("缺省调用 durationMs=0", s.durationMs, 0);

// ---- subscribeCost：变更触发回调 ----
resetCostTracker();
let notified = 0;
const unsub = subscribeCost(() => { notified += 1; });
recordLLMCall({ prompt: 1, completion: 1, total: 2, durationMs: 10 });
tTrue("record 触发订阅回调", notified >= 1);
unsub();
const before = notified;
recordLLMCall({ durationMs: 10 });
t("取消订阅后不再触发", notified, before);

// ---- fmtDuration：时长格式化（与 ImportStages.fmtElapsed 一致）----
t("fmtDuration <60s", fmtDuration(5000), "5s");
t("fmtDuration 0ms", fmtDuration(0), "0s");
t("fmtDuration 负值→0s", fmtDuration(-100), "0s");
t("fmtDuration 分秒", fmtDuration(90 * 1000), "1m 30s");
t("fmtDuration 整分", fmtDuration(120 * 1000), "2m 0s");
t("fmtDuration 时分", fmtDuration(3600 * 1000), "1h 0m");
t("fmtDuration 时分混合", fmtDuration((61 * 60 + 5) * 1000), "1h 1m");
t("fmtDuration 未达整时仍分秒", fmtDuration((37 * 60 + 5) * 1000), "37m 5s");

// ---- formatCostStats：展示文案 ----
t("0 次调用→空串", formatCostStats({ calls: 0, hasUsage: false, totalTokens: 0, durationMs: 0 }), "");
t("null→空串", formatCostStats(null), "");
t("无 usage 文案", formatCostStats({ calls: 3, hasUsage: false, totalTokens: 0, durationMs: 5000 }), "3 次调用 · 耗时 5s");
t("有 usage 文案", formatCostStats({ calls: 12, hasUsage: true, totalTokens: 45230, durationMs: 200000 }), "12 次调用 · 45,230 tokens · 耗时 3m 20s");

console.log(`\ncost-tracker: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);