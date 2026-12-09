// ============================================================================
// Rust 对齐引擎结果解析（P5-C5）
// ----------------------------------------------------------------------------
// 解析 run_alignment 命令的结构化返回 → 结果或抛错。
// 纯函数（仅依赖 CancelledError），便于单测；由 alignmentLifecycle 的 Rust 路径调用。
// ============================================================================
import { CancelledError } from "./cancelToken.js";

/**
 * 解析 Rust run_alignment 结构化返回 → 结果或抛错。
 * res = { status: "completed"|"awaiting_confirm"|"cancelled"|"failed", session?, error? }
 * 其中 res.session = { standards, report, session }（Rust build_session_result 输出），
 * 内层 session = { alignment_session, mapping_layer, verification, check_plans, output }。
 * 取消 → 抛 CancelledError；失败 → 抛 Error（消息为后端诊断）；
 * 完成/暂停 → { standards, report, session, status }（standards/report 用前端传入，
 * session 取内层；status 为 awaiting_confirm 表示 twoStage 检查点续跑后匹配完成、
 * 再次暂停等人工确认）。
 */
export function parseAlignmentResult(res, { standards, report }) {
  if (res.status === "cancelled") throw new CancelledError();
  if (res.status === "failed") throw new Error(res.error || "对齐失败");
  return { standards, report, session: res.session.session, status: res.status };
}

/**
 * 解析 matching_only 模式返回（UI 重设计 §5.3 阶段 D）：
 * 成功终态是 awaiting_confirm（匹配完成待人工确认，非 completed）；
 * 取消/失败语义与 parseAlignmentResult 一致。
 */
export function parseMatchingResult(res, { standards, report }) {
  if (res.status === "cancelled") throw new CancelledError();
  if (res.status === "failed") throw new Error(res.error || "匹配失败");
  if (res.status !== "awaiting_confirm") {
    throw new Error("匹配阶段返回了意外状态：" + res.status);
  }
  return { standards, report, session: res.session.session };
}
