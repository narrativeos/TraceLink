// 状态判定与展示常量
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/AlignmentWorkspace.jsx, src/components/MatchQualityPanel.jsx, src/components/PageSnapshot.jsx, src/components/PdfPage.jsx, src/components/PrintReportSections.jsx, src/components/SummaryBand.jsx, src/components/TraceDrawer.jsx, src/components/TraceOverlay.jsx, src/components/TraceSection.jsx

import { S } from "../data";

// 与 styles.css :root 令牌同值（武大品牌配色）；文字场景请用 CSS 变量 --yellow-text 等
export const COLOR = { green: "#115740", yellow: "#ffa300", red: "#e10800", gray: "#c1c6c8" };
export const LIGHT_BG = { green: "#e2efe9", yellow: "#fff3dc", red: "#fde7e7", gray: "#f1ede1" };
export const REQ_LABEL = { mandatory: "必选", optional: "可选", conditional: "条件触发" };

export function clauseStatus(key) {
  const e = S.matrixByKey[key];
  return e ? e.status : "gray";
}

export function itemStatus(iid) {
  const chs = S.checksByItem[iid] || [];
  if (!chs.length) return "gray";
  if (chs.some((c) => c.result === "fail")) return "red";
  if (chs.some((c) => c.borderline)) return "yellow";
  if (chs.some((c) => c.numeric_warning)) return "yellow"; // 数值复核提示疑似超限 → 待复核
  return "green";
}

export function ghostInfo(key) {
  const e = S.matrixByKey[key];
  const st = clauseStatus(key);
  if (st === "red") return { label: "缺失", color: COLOR.red };
  if (e && e.reason.indexOf("待人工确认") >= 0) return { label: "待确认", color: COLOR.yellow };
  return { label: "未触发", color: COLOR.gray };
}

// 由选中项（条款或报告项）推导双向配对
export function pairFrom(target) {
  if (target.kind === "clause") {
    const m = S.mapByClause[target.key];
    return { clauseKey: target.key, itemId: m ? m.report_ref.item_id : null };
  }
  const m = S.mapByItem[target.id];
  return {
    clauseKey: m ? m.standard_ref.standard_id + "#" + m.standard_ref.clause_id : null,
    itemId: target.id,
  };
}

export function truncate(s, n) {
  s = String(s);
  return s.length > n ? s.slice(0, n - 1) + "…" : s;
}

// 简易确定性伪随机（模拟版面文字行）
export function lcg(seed) {
  let s = seed % 2147483647;
  if (s <= 0) s += 2147483646;
  return function () {
    s = (s * 16807) % 2147483647;
    return (s - 1) / 2147483646;
  };
}

// ============================================================================
// P0 判定语义结构化：category 是「为什么是这个灯」的结构化枚举（后端 matrix.rs 生成）。
// 面向机器（评测/统计/分类），reason 保持中文自由文本（面向用户）。
// 旧数据（v61 前）category 为 NULL，回退正则解析 reason 前缀 —— reason 前缀是代码生成的
// 稳定常量（非 LLM 自由文本），与后端 matrix.rs 的前缀一一对应。
// ============================================================================
export const VERDICT_CATEGORY = {
  over_limit: "over_limit", // 超标/方法错误（red）
  pending_verify: "pending_verify", // 待核验：无实测值（yellow）
  borderline: "borderline", // 临界（yellow）
  needs_review: "needs_review", // 待复核（yellow）
  compliant: "compliant", // 已检且合规（green）
  data_anomaly: "data_anomaly", // 数据异常（red/yellow）
  verifying: "verifying", // 校验中/待限值比对（gray）
  not_applicable: "not_applicable", // 不适用/引用覆盖（gray）
  unmatched: "unmatched", // 未匹配/必检缺失（red/yellow/gray）
  rejected: "rejected", // 人工驳回（按 requirement_type 定色）
};

// 从 matrix row 解析判定类别：优先用后端结构化 category 字段；
// 旧数据（category 为 NULL/空）回退正则解析 reason 前缀（顺序对齐后端 matrix.rs）。
export function resolveCategory(row) {
  if (row && row.category) return row.category;
  const reason = (row && row.reason) || "";
  if (/人工驳回/.test(reason)) return VERDICT_CATEGORY.rejected;
  if (/校验中|待限值比对/.test(reason)) return VERDICT_CATEGORY.verifying;
  if (/待核验/.test(reason)) return VERDICT_CATEGORY.pending_verify;
  if (/待复核/.test(reason)) return VERDICT_CATEGORY.needs_review;
  if (/数据异常/.test(reason)) return VERDICT_CATEGORY.data_anomaly;
  if (/超标|方法错误/.test(reason)) return VERDICT_CATEGORY.over_limit;
  if (/临界/.test(reason)) return VERDICT_CATEGORY.borderline;
  if (/已检且合规/.test(reason)) return VERDICT_CATEGORY.compliant;
  if (/不适用/.test(reason)) return VERDICT_CATEGORY.not_applicable;
  if (/必检项缺失|未匹配/.test(reason)) return VERDICT_CATEGORY.unmatched;
  return null;
}
