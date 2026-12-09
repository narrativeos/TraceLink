// ============================================================================
// 全局后台任务 store：前端后台任务（scope/本体标引补全等）的可视化
// ----------------------------------------------------------------------------
// 前端后台任务是异步 fire-and-forget（不受组件卸载影响），用户无法感知
// 是否启动 / 进行中 / 结果。本 store 记录任务状态，数据资料库面板的
// 「后台任务」区订阅展示（与 Rust 侧 import_jobs 的「导入任务」区互补）。
// ============================================================================
import { useSyncExternalStore } from "react";

let tasks = []; // [{ id, label, status: running|done|error, detail, error, startedAt, finishedAt }]
let seq = 0;
const listeners = new Set();
const emit = () => listeners.forEach((l) => l());
const MAX_TASKS = 20; // 只保留最近 20 条，避免无限增长

// 登记一个后台任务，返回任务 id。
// 幂等：同 id 任务仍在进行中时直接返回已有 id（防 StrictMode 双跑 effect / 重复触发产生重复记录）。
export function startBackgroundTask({ id, label, detail = "" }) {
  const key = id || "task-" + (seq += 1);
  const existing = tasks.find((t) => t.id === key && t.status === "running");
  if (existing) return existing.id;
  const task = {
    id: key,
    label,
    status: "running",
    detail,
    error: null,
    startedAt: Date.now(),
    finishedAt: null,
  };
  tasks = [task, ...tasks].slice(0, MAX_TASKS);
  emit();
  return task.id;
}

// 更新进行中任务的进展文案（如 "1/3：Q/GDW 11447—2024"）
export function updateBackgroundTask(id, { detail }) {
  tasks = tasks.map((t) =>
    t.id === id && t.status === "running" ? { ...t, detail: detail ?? t.detail } : t
  );
  emit();
}

// 结束任务：status = done | error
export function finishBackgroundTask(id, { status = "done", detail, error = null }) {
  tasks = tasks.map((t) =>
    t.id === id && t.status === "running"
      ? { ...t, status, detail: detail ?? t.detail, error, finishedAt: Date.now() }
      : t
  );
  emit();
}

// 清除已结束的（保留进行中的）
export function clearFinishedBackgroundTasks() {
  if (!tasks.some((t) => t.status !== "running")) return;
  tasks = tasks.filter((t) => t.status === "running");
  emit();
}

export function useBackgroundTasks() {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => tasks
  );
}
