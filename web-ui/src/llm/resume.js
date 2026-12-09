// ============================================================================
// 会话恢复：输入加载（恢复执行统一走 alignmentLifecycle）
// ----------------------------------------------------------------------------
// 恢复入口：会话历史面板 / 矩阵底部进度行（useSessionResume）。
// 数据全部取自 DB（报告 + 关联标准），无需重新选择文件。
// 断点续跑判定在 Rust 引擎内部（checkpoint 表：有 alignment 检查点续跑，
// 无检查点清残留从头重跑），前端不再预读检查点。
// ============================================================================
import { db } from "../persistence";

/**
 * 加载会话输入（报告 + 关联标准，全部来自 DB）
 * @returns {Promise<{standards: Array, report: object}>}
 */
export async function loadSessionInputs(sessionId) {
  const full = await db.getSessionFull(sessionId);
  if (!full) throw new Error("未找到会话数据");
  const report = full.report_id ? await db.getReport(full.report_id) : null;
  if (!report) throw new Error("未找到报告数据（可能已从数据资料库删除）");
  const standards = [];
  for (const sid of full.standard_ids || []) {
    const std = await db.getStandard(sid);
    if (std) standards.push(std);
  }
  if (!standards.length) throw new Error("未找到关联标准数据（可能已从数据资料库删除）");
  return { standards, report };
}
