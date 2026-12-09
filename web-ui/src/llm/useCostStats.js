// ============================================================================
// React 订阅钩子：useSyncExternalStore 桥接 costTracker 的纯逻辑
// 组件调用 useCostStats() 即可响应式拿到 { calls, totalTokens, durationMs, ... }
// ============================================================================
import { useSyncExternalStore } from "react";
import { subscribeCost, getCostStats } from "./costTracker.js";

export function useCostStats() {
  return useSyncExternalStore(subscribeCost, getCostStats);
}
