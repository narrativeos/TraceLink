// ============================================================================
// 全局后端日志 store：把后端 blog::log 的 log://backend 事件汇聚成可见日志流
// ----------------------------------------------------------------------------
// 外部 store（useSyncExternalStore）：新日志只重渲染订阅它的 BackendLogPanel，
// 不重渲染整个 App。环形缓冲上限 MAX_LINES 行，防止长时间运行内存无限增长。
// 后端 blog::log 同时 eprintln! 到终端（调试）+ emit 到本 store（UI 展示）。
// ============================================================================
import { useSyncExternalStore } from "react";

const MAX_LINES = 1000;
let lines = []; // { id, t, msg }
let seq = 0;
const listeners = new Set();
const emit = () => listeners.forEach((l) => l());

export function pushBackendLog(msg) {
  seq += 1;
  lines = [...lines, { id: seq, t: Date.now(), msg }];
  if (lines.length > MAX_LINES) lines = lines.slice(lines.length - MAX_LINES);
  emit();
}

export function clearBackendLogs() {
  lines = [];
  emit();
}

export function useBackendLogs() {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => lines
  );
}
