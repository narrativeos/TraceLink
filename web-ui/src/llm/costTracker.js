// ============================================================================
// LLM 成本观测（P2.2）：追踪 LLM 调用次数 / tokens / 耗时
// ----------------------------------------------------------------------------
// 纯逻辑模块（无 React 依赖，可纯 Node 单测）。所有 LLM 调用经 client.js 的
// structuredCall 汇聚（P5 阶段 A 后走 Rust llm_structured_call），在那里测量
// 耗时后调用 recordLLMCall 累积。
// 每次流水线启动（progressStore.startPipelineProgress）调用 resetCostTracker
// 归零，使进度卡展示「本次运行」的成本。
//
// 设计取舍：
// - 调用次数 + 耗时：始终可用（与端点无关，零风险）。
// - tokens：P5 阶段 A 后由 Rust 侧记录（blog 日志），前端暂记 0；
//   hasUsage 标记是否拿到过 token 数（后续阶段由 Rust 回传 usage 后恢复）。
// ============================================================================

const EMPTY = () => ({
  calls: 0,
  promptTokens: 0,
  completionTokens: 0,
  totalTokens: 0,
  durationMs: 0,
  startedAt: null,
  hasUsage: false,
});

let state = EMPTY();
const listeners = new Set();
const emit = () => listeners.forEach((l) => l());

// 归零（流水线启动时调用）
export function resetCostTracker() {
  state = EMPTY();
  emit();
}

// 用 Rust 侧真值覆盖（P2.2 完善统计：tokens 由 llm_usage_stats 回传）。
// 流水线启动时以 Rust 累计总量为基线，之后每次轮询传入「相对基线的增量」。
export function syncCostFromRust({
  calls = 0,
  promptTokens = 0,
  completionTokens = 0,
  totalTokens = 0,
  durationMs = 0,
} = {}) {
  const hasUsage = totalTokens > 0 || promptTokens > 0 || completionTokens > 0;
  state = {
    ...state,
    calls: Math.max(state.calls, calls),
    promptTokens,
    completionTokens,
    totalTokens,
    durationMs,
    startedAt: state.startedAt || Date.now(),
    hasUsage: state.hasUsage || hasUsage,
  };
  emit();
}

// 累积一次 LLM 调用。prompt/completion/total 缺省 0（端点未回传 usage 时）。
// hasUsage 为粘性：只要有一次拿到 token 数即置 true（部分端点/部分调用回传）。
export function recordLLMCall({ prompt = 0, completion = 0, total = 0, durationMs = 0 } = {}) {
  const hasUsage = total > 0 || prompt > 0 || completion > 0;
  state = {
    calls: state.calls + 1,
    promptTokens: state.promptTokens + prompt,
    completionTokens: state.completionTokens + completion,
    totalTokens: state.totalTokens + total,
    durationMs: state.durationMs + durationMs,
    startedAt: state.startedAt || Date.now(),
    hasUsage: state.hasUsage || hasUsage,
  };
  emit();
}

// 同步读取当前统计（供 React getSnapshot / 非 React 调用方）
export function getCostStats() {
  return state;
}

// 订阅变更（useSyncExternalStore 的 subscribe；返回取消函数）
export function subscribeCost(cb) {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

// 时长格式化（与 ImportStages.fmtElapsed 一致：<60s→Xs，<60m→Xm Ys，否则 Xh Ym）
export function fmtDuration(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return s + "s";
  const m = Math.floor(s / 60);
  if (m < 60) return m + "m " + (s % 60) + "s";
  return Math.floor(m / 60) + "h " + (m % 60) + "m";
}

// 展示文案：N 次调用 · X tokens · 耗时 Y（无 usage 时省略 tokens；0 次调用返回空串）
export function formatCostStats(stats) {
  if (!stats || !stats.calls) return "";
  const parts = [stats.calls + " 次调用"];
  if (stats.hasUsage) parts.push(stats.totalTokens.toLocaleString() + " tokens");
  parts.push("耗时 " + fmtDuration(stats.durationMs));
  return parts.join(" · ");
}
