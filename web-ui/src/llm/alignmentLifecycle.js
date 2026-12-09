// ============================================================================
// 对齐生命周期：「标记 running → 跑 ③④ → 持久化 → 终态」的唯一实现
// ----------------------------------------------------------------------------
// 发起对齐（AlignStep）与会话恢复（useSessionResume）共用，保证：
//   - 持久化（persistPipelineResult）不遗漏（旧版 resumePipeline 缺失 → DB 空壳）
//   - 失败/取消 → DB + 内存一致标记终态（避免残留 running）
//   - 失败诊断统一写入 settings（tracelink.last_alignment_error）
// 调用方负责：准备数据（standards/report）、全局进度 token（startPipelineProgress）、
// UI 反馈（toast）；会话记录创建（db.saveSession）与部分会话注册也在调用方。
//
// 对齐两阶段（UI 重设计 §5.3 阶段 D）：
//   runMatchingStage（mode=matching_only）→ 用户确认匹配（confirmMatch）
//   → runVerificationStage（mode=full，phase=match_confirmed 跳过匹配直接验证）
// 会话恢复按检查点 phase 分流：match_confirmed 直接续检验，其余走完整流水线。
// ============================================================================
import { call as invoke } from "../persistence/transport.js";
import { db, isTauri } from "../persistence";
import { registerSession, setSessionStatus, updateSessionProgress } from "../data";
import { SESSION_STATUS } from "../data/sessionStatus";
import { closeAlignmentProgress, onAlignmentProgress } from "./alignmentProgress.js";
import { pushPipelineStage } from "./progressStore.js";
import { CancelledError } from "./cancelToken.js";
import { parseAlignmentResult, parseMatchingResult } from "./alignmentResult.js";

/**
 * Rust 后台引擎（P5-C5）：invoke("run_alignment") 由后端完成
 * 输入加载（DB）→ resume 判定 → ③ 匹配 → ④ 验证 → 会话组装 → 持久化。
 * 进度经 alignment://progress 事件披露（调用方已订阅）；DB 终态 + 诊断由后端写入。
 * 返回 { standards, report, session }（与 JS 引擎同形，供 registerSession 复用）。
 */
async function runAlignmentRust({ id, standards, report, mode }) {
  const res = await invoke("run_alignment", { alignmentId: id, mode: mode || "full" });
  return mode === "matching_only"
    ? parseMatchingResult(res, { standards, report })
    : parseAlignmentResult(res, { standards, report });
}

/**
 * 对齐进度订阅（发起 / 恢复 / 确认后续检验共用）：
 * 进度事件 → 会话实时披露（updateSessionProgress）+ 全局进度卡阶段行（pushPipelineStage）。
 * 调用方在事件处理器里 startPipelineProgress 拿 token，结束时 stop() + finishPipelineProgress(token)。
 * @returns {function} 取消订阅
 */
export function subscribeAlignmentProgress(id, token) {
  return onAlignmentProgress(id, (p) => {
    updateSessionProgress(id, p);
    if (p && p.stage && p.status) {
      pushPipelineStage(
        { key: p.stage, label: p.label, status: p.status, detail: p.detail },
        token
      );
    }
  });
}

// 公共前置：引擎可用性检查 + 标记 running（Header 呼吸灯 / 状态展示基于此；幂等）
async function beginStage(id) {
  // 引擎（P5 阶段 D）：Rust 后台流水线为唯一引擎（前端 JS 流水线已移除）。
  // Rust 引擎依赖 Tauri 后端（run_alignment 命令）；浏览器开发模式不可用 → 明确报错。
  if (!isTauri) {
    throw new Error(
      "对齐流水线需要 Tauri 桌面环境（Rust 后端 run_alignment）；浏览器开发模式不可用"
    );
  }
  setSessionStatus(id, SESSION_STATUS.RUNNING);
  await db.updateSessionStatus(id, SESSION_STATUS.RUNNING);
}

// 失败/取消：内存标记终态（DB 终态 + 诊断由 Rust 后端写入，避免重复/覆盖）
function markTerminal(id, err) {
  const status = err instanceof CancelledError ? SESSION_STATUS.CANCELLED : SESSION_STATUS.FAILED;
  setSessionStatus(id, status);
  throw err;
}

// 注册内存（完整数据覆盖部分会话）
function registerResult(id, result) {
  registerSession(id, {
    label: result.report.report_no,
    standards: result.standards,
    report: result.report,
    session: result.session,
  });
}

/**
 * 阶段一：匹配（mode=matching_only）
 * 跑完 ③ 匹配后暂停：检查点 phase=match_confirmed + 部分会话持久化（映射 + 未匹配项），
 * 会话状态 → awaiting_confirm（Rust 侧写入）。等用户在匹配确认视图确认后调
 * confirmMatch + runVerificationStage。
 * @returns {Promise<{result: object, persistError: Error|null}>}
 */
export async function runMatchingStage({ id, standards, report }) {
  await beginStage(id);
  let result;
  try {
    result = await runAlignmentRust({ id, standards, report, mode: "matching_only" });
  } catch (err) {
    markTerminal(id, err);
  } finally {
    // 关闭进度事件通道（Rust 侧节流条目清理；验证阶段会重新创建）
    closeAlignmentProgress(id);
  }
  registerResult(id, result);
  // 匹配完成 → 待确认（DB 状态由 Rust 写入 awaiting_confirm，内存同步）
  setSessionStatus(id, SESSION_STATUS.AWAITING_CONFIRM);
  return { result, persistError: null, status: SESSION_STATUS.AWAITING_CONFIRM };
}

/**
 * 阶段二：检验（mode=full，检查点 phase=match_confirmed ⇒ Rust 跳过匹配直接验证）
 * 会话恢复（match_confirmed 断点）与「确认匹配」后续跑共用。
 * @returns {Promise<{result: object, persistError: Error|null, status: string}>}
 */
export async function runVerificationStage({ id, standards, report }) {
  await beginStage(id);
  let result;
  try {
    result = await runAlignmentRust({ id, standards, report, mode: "full" });
  } catch (err) {
    markTerminal(id, err);
  } finally {
    closeAlignmentProgress(id);
  }
  registerResult(id, result);
  return { result, persistError: null, status: result.status || "completed" };
}

/**
 * 确认匹配（UI 重设计 §5.3 阶段 D）：检查点写确认时间戳 + 审计留痕 + 状态 awaiting_confirm。
 * 由匹配确认视图「确认匹配，开始检验」按钮调用（先于 runVerificationStage）。
 */
export async function confirmMatch(id) {
  if (!isTauri) return null;
  const res = await db.confirmMatch(id);
  setSessionStatus(id, SESSION_STATUS.AWAITING_CONFIRM);
  return res;
}

/**
 * 执行完整对齐流水线并管理会话生命周期（匹配 + 检验一口气跑完）。
 * 会话恢复（非 match_confirmed 断点）走这里；断点续跑 / 取消 / 进度披露均由
 * Rust 引擎内部处理（checkpoint 表 / cancel_alignment 命令 / alignment://progress 事件）。
 * @returns {Promise<{result: object, persistError: Error|null}>}
 */
export async function runAlignmentLifecycle({ id, standards, report }) {
  await beginStage(id);
  let result;
  try {
    result = await runAlignmentRust({ id, standards, report, mode: "full" });
  } catch (err) {
    markTerminal(id, err);
  } finally {
    closeAlignmentProgress(id);
  }
  registerResult(id, result);
  // twoStage 检查点续跑：匹配完成后 Rust 再次暂停（awaiting_confirm）→ 内存状态同步
  const status = result.status || "completed";
  if (status === SESSION_STATUS.AWAITING_CONFIRM) {
    setSessionStatus(id, SESSION_STATUS.AWAITING_CONFIRM);
  }
  // 持久化：Rust 引擎后端已持久化（persist_pipeline_result_impl），前端不再重复写入。
  // persistError 恒为 null（保留返回形状以兼容调用方的 toast 分支）。
  return { result, persistError: null, status };
}
