// ============================================================================
// P2.2 成本观测 headless 实测：真实 Ollama LLM → costTracker 累积
// ----------------------------------------------------------------------------
// 验证：
//   1. P2.3 阈值配置化：loadSettings() 用 {...DEFAULTS, ...raw} 合并
//      （DB 旧配置无新字段 → vectorTopK/vectorMinScore/trackUsage 取 DEFAULTS）
//   2. structuredCall 走 Rust llm_structured_call（P5 阶段 A 后端化）
//   3. structuredCall 测耗时 → costTracker 累积（token 数由 Rust 侧记录，前端暂记 0）
// 运行：npx vite-node --config tests/mock/vite.config.mjs tests/mock/run-cost-observability.mjs
// ============================================================================
import "./setup-window.js";
import { z } from "zod";
import { initSettings, loadSettings } from "../../src/llm/settings.js";
import { structuredCall } from "../../src/llm/client.js";
import { resetCostTracker, getCostStats, formatCostStats } from "../../src/llm/costTracker.js";

let pass = 0, fail = 0;
const t = (name, cond) => {
  if (cond) { pass++; console.log(`  ✓ ${name}`); }
  else { fail++; console.error(`  ✗ ${name}`); }
};

const replySchema = z.object({ reply: z.string() });

console.log("=== 1. 加载设置（验证 P2.2 trackUsage + P2.3 阈值合并 DEFAULTS）===");
await initSettings();
const s = loadSettings();
console.log(`  model=${s.model}  trackUsage=${s.trackUsage}  vectorTopK=${s.vectorTopK}  vectorMinScore=${s.vectorMinScore}`);
t("trackUsage=true（DEFAULTS 合并）", s.trackUsage === true);
t("vectorTopK=10（DEFAULTS 合并）", s.vectorTopK === 10);
t("vectorMinScore=0.5（DEFAULTS 合并）", s.vectorMinScore === 0.5);

console.log("\n=== 2. 发真实 LLM 请求（走 structuredCall → Rust llm_structured_call → costTracker）===");
resetCostTracker();

const t0 = Date.now();
const r1 = await structuredCall(replySchema, ["只回复一个词：ok，放在 reply 字段"]);
console.log(`  请求1 完成（${Date.now() - t0}ms）reply=${JSON.stringify(r1.reply)}`);

const t1 = Date.now();
const r2 = await structuredCall(replySchema, ["用一句话介绍变压器，放在 reply 字段"]);
console.log(`  请求2 完成（${Date.now() - t1}ms）reply=${JSON.stringify(String(r2.reply).slice(0, 40))}`);

console.log("\n=== 3. costTracker 累积结果 ===");
const stats = getCostStats();
console.log("  " + JSON.stringify(stats));
console.log(`  展示文案: ${formatCostStats(stats)}`);

console.log("\n=== 4. 断言 ===");
t("调用次数 = 2", stats.calls === 2);
t("耗时 > 0", stats.durationMs > 0);
// P5 阶段 A：token usage 由 Rust 侧记录（blog 日志），前端暂记 0
t("tokens 前端记 0（usage 由 Rust 记录）", stats.totalTokens === 0 && stats.hasUsage === false);
t("展示文案省略 tokens（无 usage）", !formatCostStats(stats).includes("tokens"));

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);