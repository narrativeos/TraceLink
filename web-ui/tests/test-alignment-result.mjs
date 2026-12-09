// ============================================================================
// Rust 对齐引擎结果解析（P5-C5）：parseAlignmentResult 纯函数单测
// ----------------------------------------------------------------------------
// run_alignment 命令返回结构化 { status, session?, error? }；前端据此区分
// 完成 / 取消 / 失败。本测试验证三种分支的行为（纯 Node，无 Tauri/DB/LLM）。
// ============================================================================
import { parseAlignmentResult } from "../src/llm/alignmentResult.js";
import { CancelledError } from "../src/llm/cancelToken.js";

let pass = 0, fail = 0;
function t(name, cond) { if (cond) pass++; else { fail++; console.log("  ✗ FAIL:", name); } }

const standards = [{ standard_id: "s1", standard_no: "GB/T 1" }];
const report = { report_id: "r1", report_no: "R1" };
const innerSession = { alignment_session: { alignment_id: "a1", status: "completed" }, mapping_layer: { mappings: [] } };
// Rust build_session_result 输出：{ standards, report, session }（内层 session 才是会话数据）
const rustResult = { standards: [{ standard_id: "s1" }], report: { report_no: "R1" }, session: innerSession };

// 1. 完成：返回 { standards, report, session }（standards/report 用前端传入，session 取内层）
try {
  const r = parseAlignmentResult({ status: "completed", session: rustResult }, { standards, report });
  t("completed：返回前端 standards", r.standards === standards);
  t("completed：返回前端 report", r.report === report);
  t("completed：返回内层 session", r.session === innerSession);
} catch (e) {
  t("completed：不应抛错（" + e.message + "）", false);
}

// 2. 取消：抛 CancelledError
try {
  parseAlignmentResult({ status: "cancelled" }, { standards, report });
  t("cancelled：应抛 CancelledError", false);
} catch (e) {
  t("cancelled：抛 CancelledError", e instanceof CancelledError);
}

// 3. 失败（带诊断）：抛 Error，消息为后端诊断
try {
  parseAlignmentResult({ status: "failed", error: "LLM 超时" }, { standards, report });
  t("failed：应抛 Error", false);
} catch (e) {
  t("failed：抛 Error（非 CancelledError）", !(e instanceof CancelledError) && e instanceof Error);
  t("failed：消息为后端诊断", e.message === "LLM 超时");
}

// 4. 失败（无诊断）：抛 Error，消息为默认文案
try {
  parseAlignmentResult({ status: "failed" }, { standards, report });
  t("failed(无诊断)：应抛 Error", false);
} catch (e) {
  t("failed(无诊断)：默认消息", e.message === "对齐失败");
}

console.log(`\nRust 引擎结果解析（parseAlignmentResult）: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
