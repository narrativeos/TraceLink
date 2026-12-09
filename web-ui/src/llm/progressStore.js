// ============================================================================
// 全局流水线进度 store：对齐进度在对话框关闭后仍可查看
// ----------------------------------------------------------------------------
// 流水线是异步函数，不受组件卸载影响；AlignStep 的回调层直接写入本 store，
// 右下角悬浮卡（PipelineProgressCard）订阅展示。
// token 防止并发流水线（前一次未结束又发起新对齐）的回调互相串扰。
// ============================================================================
import { useSyncExternalStore } from "react";
import { call as invoke } from "../persistence/transport.js";
import { isTauri } from "../persistence";
import { CancelToken } from "./cancelToken";
import { resetCostTracker, syncCostFromRust } from "./costTracker.js";

let state = null; // { token, label, running, cancelling, startedAt, stages: [], cancelToken }
let seq = 0;
const listeners = new Set();
const emit = () => listeners.forEach((l) => l());

// ---- LLM 用量轮询（完善统计）----
// Rust 流水线只持有 LlmSettings，usage 进全局缓冲；前端轮询 llm_usage_stats
// 即惰性落库 + 取累计总量。流水线启动时记基线，进度卡/状态栏显示「本次运行」增量
// （与 resetCostTracker 语义一致）。
let _usageBaseline = null;
let _usageTimer = null;

async function pollUsage() {
  try {
    const res = await invoke("llm_usage_stats");
    const t = res?.totals || {};
    if (_usageBaseline === null) _usageBaseline = t; // 首次（或竞态下）补基线
    syncCostFromRust({
      calls: Math.max(0, (t.calls || 0) - (_usageBaseline.calls || 0)),
      promptTokens: Math.max(0, (t.promptTokens || 0) - (_usageBaseline.promptTokens || 0)),
      completionTokens: Math.max(
        0,
        (t.completionTokens || 0) - (_usageBaseline.completionTokens || 0)
      ),
      totalTokens: Math.max(0, (t.totalTokens || 0) - (_usageBaseline.totalTokens || 0)),
      durationMs: Math.max(0, (t.durationMs || 0) - (_usageBaseline.durationMs || 0)),
    });
  } catch (e) {
    console.debug("[progress] llm_usage_stats 轮询失败（旧后端无此命令？）:", e);
  }
}

function startUsagePolling() {
  if (!isTauri || _usageTimer) return;
  _usageBaseline = null;
  invoke("llm_usage_stats")
    .then((res) => {
      _usageBaseline = res?.totals || {};
    })
    .catch(() => {
      _usageBaseline = {};
    });
  _usageTimer = setInterval(pollUsage, 2000);
}

function stopUsagePolling() {
  if (_usageTimer) {
    clearInterval(_usageTimer);
    _usageTimer = null;
  }
  pollUsage(); // 收尾补一次：把最后一段缓冲落库并同步终值
}

// 返回 token，后续更新/结束需携带同一 token
// sessionId：关联的对齐会话 id（供 UI 判断「该会话页面 vs 非该会话页面」决定进度展示位置）
export function startPipelineProgress(label, sessionId) {
  seq += 1;
  resetCostTracker(); // P2.2：每次流水线启动归零成本计数，进度卡展示「本次运行」成本
  startUsagePolling(); // 完善统计：以 Rust 累计总量为基线，轮询同步本次增量
  state = {
    token: seq,
    label,
    sessionId,
    running: true,
    cancelling: false,
    startedAt: Date.now(),
    stages: [],
    cancelToken: new CancelToken(),
  };
  emit();
  return seq;
}

// 请求取消：标记 cancelling（卡片显示「取消中…」），流水线在下一个边界停止
export function cancelPipelineProgress(token) {
  if (!state || state.token !== token) return;
  state.cancelToken.cancel();
  // Rust 引擎（P5 阶段 D 唯一引擎）：同步通知后端取消（AtomicBool）
  if (isTauri && state.sessionId) {
    invoke("cancel_alignment", { alignmentId: state.sessionId }).catch((e) => {
      console.warn("[progress] 后端取消请求失败（流水线可能在下一边界自行停止）:", e);
    });
  }
  state = { ...state, cancelling: true };
  emit();
}

export function pushPipelineStage(s, token) {
  if (!state || state.token !== token) return;
  const i = state.stages.findIndex((x) => x.key === s.key);
  const stages =
    i >= 0
      ? state.stages.map((x, j) =>
          j === i ? { ...x, ...s, startedAt: s.status === "running" ? Date.now() : x.startedAt } : x
        )
      : [...state.stages, { ...s, startedAt: s.status === "running" ? Date.now() : undefined }];
  state = { ...state, stages };
  emit();
}

export function finishPipelineProgress(token) {
  if (state && state.token === token) {
    state = null;
    stopUsagePolling(); // 收尾：最后一次落库 + 同步终值
    emit();
  }
}

export function usePipelineProgress() {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => state
  );
}
