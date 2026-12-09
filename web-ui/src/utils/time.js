// ============================================================================
// 时间格式化工具：把存储的 UTC 时间戳转换为本地时区展示
// ============================================================================

/**
 * 把存储的 UTC 时间字符串格式化为本地时区时间。
 *
 * 兼容两种来源（均为 UTC，仅格式不同）：
 *  - SQLite `datetime('now')`：`YYYY-MM-DD HH:MM:SS`（空格分隔、无时区标记，实为 UTC）
 *  - 前端 `new Date().toISOString()`：`YYYY-MM-DDTHH:MM:SS.sssZ`（带 Z）
 *
 * 之前直接用字符串 slice 展示，导致 UI 显示的是 UTC 时间（比本地慢 N 小时）。
 * 这里统一按 UTC 解析后再用本地时区格式化。
 *
 * @param {string} value 原始时间字符串
 * @param {{ withYear?: boolean }} [opts] withYear=true 输出 `YYYY-MM-DD HH:mm`，否则 `MM-DD HH:mm`
 * @returns {string} 本地时区时间字符串；无法解析时返回空串
 */
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/Header.jsx, src/components/PrintReportSections.jsx, src/components/ReportSessionsTab.jsx, src/components/SessionHistoryPanel.jsx, src/components/SignOffDialog.jsx, src/components/StandardProvenanceTab.jsx, src/components/import/RevisionTimeline.jsx

export function formatLocalTime(value, { withYear = false } = {}) {
  if (!value) return "";
  let s = String(value).trim().replace(" ", "T");
  // 无时区标记时按 UTC 解释（datetime('now') 与 toISOString 均为 UTC）
  if (!/[zZ]$/.test(s) && !/[+-]\d{2}:?\d{2}$/.test(s)) s += "Z";
  const d = new Date(s);
  if (Number.isNaN(d.getTime())) return "";
  const p = (n) => String(n).padStart(2, "0");
  const date = withYear
    ? `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
    : `${p(d.getMonth() + 1)}-${p(d.getDate())}`;
  return `${date} ${p(d.getHours())}:${p(d.getMinutes())}`;
}
