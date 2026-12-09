// ============================================================================
// 对齐进度事件通道（P5 阶段 B）：Rust → 前端 `alignment://progress`
// ----------------------------------------------------------------------------
// 节流在 Rust 侧（src-tauri/src/alignment/progress.rs，250ms trailing + flush）；
// 进度由 Rust 编排直接发射，前端只负责订阅（listen）与关闭（invoke），UI 由进度事件驱动。
// 非 Tauri（浏览器开发 / 测试）：进程内事件总线兜底（对齐流水线在浏览器模式不可用，
// 订阅不会收到事件，仅保证调用不报错）。
// ============================================================================
import { onEvent, call as invoke } from "../persistence/transport.js";
import { isTauri } from "../persistence";

export const ALIGNMENT_PROGRESS_EVENT = "alignment://progress";

// 非 Tauri 进程内总线：alignmentId -> Set<handler>
const localListeners = new Map();

/**
 * 订阅会话进度事件
 * @param {string} alignmentId
 * @param {function} handler - (payload: object) => void
 * @returns {function} 取消订阅
 */
export function onAlignmentProgress(alignmentId, handler) {
  if (isTauri) {
    let unlisten = null;
    let disposed = false;
    onEvent(ALIGNMENT_PROGRESS_EVENT, (payload) => {
      if (payload?.alignment_id === alignmentId) handler(payload.payload);
    })
      .then((u) => {
        if (disposed) u();
        else unlisten = u;
      })
      .catch((e) => {
        console.warn("[alignment-progress] 进度事件订阅失败:", e);
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }
  // 非 Tauri：进程内总线
  let set = localListeners.get(alignmentId);
  if (!set) {
    set = new Set();
    localListeners.set(alignmentId, set);
  }
  set.add(handler);
  return () => {
    set.delete(handler);
    if (!set.size) localListeners.delete(alignmentId);
  };
}

/**
 * 关闭会话进度通道（流水线结束/失败/取消后调用；清理 Rust 侧节流条目并 flush 尾部 pending）
 * @param {string} alignmentId
 */
export function closeAlignmentProgress(alignmentId) {
  if (!isTauri) return;
  invoke("close_alignment_progress", { alignmentId }).catch((e) => {
    console.debug("[alignment-progress] 进度通道关闭失败（Rust 侧条目将在流水线结束时清理）:", e);
  });
}
