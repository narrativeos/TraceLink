// ============================================================================
// 标准自动匹配：判断标准库中哪些标准与报告相关（发起对齐对话框预勾选）
// ----------------------------------------------------------------------------
// 两个信号（任一命中即视为自动匹配）：
//   declared   — 报告声明执行的标准（declared_standards）与标准号匹配（强信号）
//   applicable — 至少一条可检条款适用于报告 subject（与匹配预筛 isApplicable 同口径）
// 纯函数、无副作用，便于单测。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/AlignmentWorkspace.jsx, src/components/DeclaredStandardsCheck.jsx, src/components/PrintReportSections.jsx, src/components/ReportDetailDialog.jsx, src/components/StandardDetailDialog.jsx, src/components/SummaryBand.jsx, src/components/import/AlignStep.jsx

import { isApplicable } from "./metadata.js";
import { normalizeAppliesTo } from "../data/annotation.js";
import { checkStandardApplicability } from "./standardApplicability.js";

// 标准号归一化：小写 + 全角转半角 + 仅保留字母/数字/汉字
// 处理空格、连字符、全角等写法差异："GB 50150-2016" / "ＧＢ５０１５０－２０１６" → "gb501502016"
export function normalizeStandardNo(s) {
  return String(s || "")
    .toLowerCase()
    .replace(/[\uFF01-\uFF5E]/g, (ch) => String.fromCharCode(ch.charCodeAt(0) - 0xfee0))
    .replace(/[^a-z0-9\u4e00-\u9fa5]/g, "");
}

// 提取标准号「部分」号：「Q/GDW 11651.1—2017」→ "1"；无部分（如「GB 50150-2016」）→ null
// 用于防多部分标准跨部分误配（报告声明第 1 部分，却导入/匹配到第 2 部分）
export function extractPart(s) {
  const m = String(s || "")
    .replace(/[\uFF01-\uFF5E]/g, (ch) => String.fromCharCode(ch.charCodeAt(0) - 0xfee0))
    .match(/(\d+)\.(\d+)\s*[—\-－]?\s*\d{4}\s*$/);
  return m ? m[2] : null;
}

// 声明标准号是否命中库内标准号：归一化后相等，或前缀匹配（短侧 ≥6 字符，防短码误中）
// 部分级校验：两侧都有部分号且不同 → 不同部分，不视为同一标准
function noHit(declaredNo, libNo) {
  const a = normalizeStandardNo(declaredNo);
  const b = normalizeStandardNo(libNo);
  if (!a || !b) return false;
  const pa = extractPart(declaredNo);
  const pb = extractPart(libNo);
  if (pa && pb && pa !== pb) return false;
  if (a === b) return true;
  const [short, long] = a.length <= b.length ? [a, b] : [b, a];
  return short.length >= 6 && long.startsWith(short);
}

// 自动匹配：standards: [{ standard_id, standard_no, clauses, scope_metadata? }]
// 返回 Map<standard_id, { declared, declaredHit, applicable, scopeApplicable }>（仅含命中的标准）
// applicable = 条款级适用 && 标准级 scope 适用（scope 为保守门控：明确不覆盖才拦，防稀疏/错误条款标注造成假阳性）
export function autoMatchStandards(report, standards) {
  const declared = (report?.declared_standards || []).filter(Boolean);
  const subject = normalizeAppliesTo(report?.subject || {});
  // 报告无 subject 时适用性信号无意义（避免「通用」条款通配造成全库误匹配）
  const hasSubject = Object.keys(subject).length > 0;
  const result = new Map();
  for (const s of standards) {
    const declaredHit = declared.find((d) => noHit(d, s.standard_no)) || null;
    let clauseApplicable = false;
    if (hasSubject) {
      clauseApplicable = (s.clauses || []).some(
        (c) =>
          c.is_testable_item &&
          c.applies_to &&
          isApplicable(normalizeAppliesTo(c.applies_to), subject)
      );
    }
    // 标准级 scope 门控（确定性，无 LLM）：无 scope_metadata 时放行（scopeApplicable=true，不改变原行为）
    const scope = checkStandardApplicability(s, report);
    const scopeApplicable = scope.verdict !== "not_applicable";
    const applicable = clauseApplicable && scopeApplicable;
    if (declaredHit || applicable) {
      result.set(s.standard_id, {
        declared: !!declaredHit,
        declaredHit,
        applicable,
        scopeApplicable,
      });
    }
  }
  return result;
}

// ============================================================================
// 声明标准就位检查：报告声明的标准 vs 标准库
// ----------------------------------------------------------------------------
// 方法论：发起对齐时，首先看报告有没有声明的标准，检查这些标准是否就位（在库中），
// 缺失时显式告警（而非静默忽略），确保用户知道对齐结果可能不完整。
// 纯函数、无副作用，便于单测。
// ============================================================================

/**
 * 检查报告声明的标准是否在标准库中就位
 * @param {object} report - 报告对象（需含 declared_standards: string[]）
 * @param {Array<{standard_id: string, standard_no: string}>} standards - 标准库
 * @returns {{
 *   matched: Array<{ declared_no: string, standard_id: string, standard_no: string }>,
 *   missing: string[]
 * }}
 */
export function checkDeclaredStandards(report, standards) {
  const declared = (report?.declared_standards || []).filter(Boolean);
  const matched = [];
  const missing = [];
  for (const d of declared) {
    const hit = standards.find((s) => noHit(d, s.standard_no));
    if (hit) {
      matched.push({ declared_no: d, standard_id: hit.standard_id, standard_no: hit.standard_no });
    } else {
      missing.push(d);
    }
  }
  return { matched, missing };
}

// ============================================================================
// 标准标引就位检查（方法论 Phase ① 后置检查）
// ----------------------------------------------------------------------------
// 标引完成后评估标准是否"可用"：可检测条款数 / 标引失败数 / scope 存在性。
// 类比"声明标准就位检查"——标准标引声明了 N 个可检测条款，
// 检查这些条款是否就位（标引成功、有 applies_to），缺失时告知用户。
// 纯函数、无副作用，便于单测。
// ============================================================================

/**
 * 检查标准标引质量（纯函数，无副作用）
 * @param {object} standard - 标引后的标准对象（含 clauses[]、chapters[]）
 * @returns {{
 *   totalClauses: number,
 *   testableCount: number,
 *   failedCount: number,
 *   hasScope: boolean,
 *   allGeneric: boolean,
 *   chapterStats: Array<{chapterId: string, title: string, clauseCount: number, testableCount: number}>,
 *   issues: Array<{level: string, msg: string}>
 * }}
 */
export function checkStandardReadiness(standard) {
  const clauses = standard?.clauses || [];
  const chapters = standard?.chapters || [];
  const testable = clauses.filter((c) => c.is_testable_item);
  const failed = clauses.filter((c) => c._annotation_status === "failed");
  const scope = standard?.scope_metadata;
  const hasScope = !!(
    scope &&
    (scope.concepts?.length ||
      scope.applicable_equipment?.length ||
      scope.applicable_scope?.length ||
      scope.applicable_industry?.length)
  );

  // applies_to 特异性：所有可检测条款的 applies_to 是否全为"通用"
  const specificValues = testable.flatMap((c) => {
    const at = c.applies_to;
    if (!at || typeof at !== "object") return [];
    return Object.values(at).filter((v) => v && v !== "通用");
  });
  const allGeneric = testable.length > 0 && specificValues.length === 0;

  // 按章节统计覆盖率（v18 章节实体）
  const chapterStats = chapters.map((ch) => ({
    chapterId: ch.chapterId,
    title: ch.title || "",
    clauseCount: ch.clause_count || 0,
    testableCount: ch.testable_count || 0,
    testMode: ch.test_mode || "clause",
  }));
  // v19: test_mode='chapter' 的章节整体可检，不视为"无可检测条款"
  const emptyChapters = chapterStats.filter(
    (c) => c.clauseCount > 0 && c.testableCount === 0 && c.testMode !== "chapter"
  );

  const issues = [];
  if (testable.length === 0) {
    issues.push({
      level: "error",
      msg: "无可用检测条款（is_testable_item 均为 false），无法用于对齐",
    });
  }
  if (failed.length > 0) {
    issues.push({ level: "warn", msg: `${failed.length} 条条款标引失败（已降级为 conditional）` });
  }
  if (!hasScope) {
    issues.push({ level: "warn", msg: "无 scope_metadata，对齐时 scope 门控将跳过（全量匹配）" });
  }
  if (allGeneric) {
    issues.push({ level: "info", msg: "所有条款 applies_to 均为「通用」，适配性判断将依赖 LLM" });
  }
  if (emptyChapters.length > 0) {
    const names = emptyChapters
      .slice(0, 3)
      .map((c) => c.title || c.chapterId)
      .join("、");
    const more = emptyChapters.length > 3 ? ` 等 ${emptyChapters.length} 章` : "";
    issues.push({
      level: "warn",
      msg: `${emptyChapters.length} 个章节无可检测条款：${names}${more}`,
    });
  }

  return {
    totalClauses: clauses.length,
    testableCount: testable.length,
    failedCount: failed.length,
    hasScope,
    allGeneric,
    chapterStats,
    issues,
  };
}

// ============================================================================
// 报告数据就绪检查：检测项数据完整度（发起对齐前预检）
// ----------------------------------------------------------------------------
// 方法论：类比"声明标准就位检查"——报告声明了 N 个检测项，
// 检查这些项的数据是否就位（有实测值/方法/结论），缺失时预告知用户。
// 纯函数、无副作用，便于单测。
// ============================================================================

/**
 * 检查报告检测项的数据完整度
 * @param {object} report - 报告对象（需含 test_items: Array）
 * @returns {{
 *   total: number,
 *   withMeasured: number,
 *   withMethod: number,
 *   withConclusion: number,
 *   missingMeasured: Array<{ item_id: string, name: string }>
 * }}
 */
export function checkReportReadiness(report) {
  const items = report?.test_items || [];
  const withMeasured = items.filter((it) => (it.measured_values || []).length > 0);
  const withMethod = items.filter((it) => it.test_method);
  const withConclusion = items.filter((it) => it.item_conclusion);
  const missingMeasured = items
    .filter((it) => (it.measured_values || []).length === 0)
    .map((it) => ({ item_id: it.item_id, name: it.name }));
  return {
    total: items.length,
    withMeasured: withMeasured.length,
    withMethod: withMethod.length,
    withConclusion: withConclusion.length,
    missingMeasured,
  };
}

// ---- 标准来源三分（对齐对话框 chip / 会话页标准侧筛选）----
//   declared    — 报告声明（报告声明执行的标准命中，强信号）
//   recommended — 系统推荐（适用报告 subject，与匹配预筛同口径）
//   selected    — 用户自选（无自动匹配信号，手动勾选进入会话）
// 优先级：declared > recommended > selected（一个标准只归一类）
export const STD_SOURCE_LABEL = { declared: "声明", recommended: "推荐", selected: "自选" };
export const STD_SOURCE_RANK = { declared: 2, recommended: 1, selected: 0 };

// standards: [{ standard_id, standard_no, clauses }]（会话 standard_side.standards 同形状）
// 返回 { standard_id: "declared" | "recommended" | "selected" }
export function classifyStandardSources(report, standards) {
  const matchInfo = autoMatchStandards(report, standards);
  const sources = {};
  for (const s of standards) {
    const m = matchInfo.get(s.standard_id);
    sources[s.standard_id] = m?.declared ? "declared" : m?.applicable ? "recommended" : "selected";
  }
  return sources;
}
