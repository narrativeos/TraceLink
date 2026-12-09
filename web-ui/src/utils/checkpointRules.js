// ============================================================================
// 检查点面板纯函数（CHECKPOINT_PANEL_DESIGN 切片 1+2）
// ----------------------------------------------------------------------------
// 「条款 → 检查点」目录的派生计算：spec 人话化、置信/类型/状态标签、
// 按条款分组与覆盖度统计（可测条款 / 有检查点 / 兜底数 / 覆盖缺口）。
// 数据来源全部是已落库的会话产物：check_plans（阶段②）与
// verification.report_to_standard.checks（阶段③），无新提取。
// 纯函数、无副作用，便于单测（tests/test-checkpoint-rules.mjs）。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/StandardCheckpointsTab.jsx, src/components/TraceSection.jsx

import { compareClauseIds } from "./clauseOrder.js";

// op → 人类可读比较符（spec.op=le → "≤ value unit"）
const OP_SYMBOL = { le: "≤", lt: "<", ge: "≥", gt: ">", eq: "=" };

// check_type 译名固定（设计 §4）；未知值原样透出
export function checkTypeLabel(checkType) {
  const map = { limit: "限值比对", method: "方法检查", anomaly: "数据异常" };
  return map[checkType] || checkType || "";
}

// executor → 执行列标签
export function executorLabel(executor) {
  const map = { zen: "规则引擎", code: "代码执行", llm: "LLM" };
  return map[executor] || executor || "";
}

// 置信 chip 带来源（设计 §2.2）：高·模板 / 中·LLM解读 / 低·兜底（需人工核对）
export function planConfidenceBadge(plan) {
  const c = plan && plan.plan_confidence;
  if (c === "high") return { label: "高·模板", cls: "pass", needsReview: false };
  if (c === "medium") return { label: "中·LLM解读", cls: "warn", needsReview: false };
  return { label: "低·兜底", cls: "fail", needsReview: true };
}

// 判定规则人话化：range → "∈ [min, max] unit"；le/ge/eq 等同理。
// 与 StandardTemplatesTab.formatSpecTemplate 同语序，但补比较符与 scope。
export function formatSpecHuman(spec) {
  if (!spec || typeof spec !== "object") return null;
  const parts = [];
  const unit = spec.unit ? ` ${spec.unit}` : "";
  if (spec.op === "range" || (spec.min != null && spec.max != null)) {
    parts.push(`∈ [${spec.min}, ${spec.max}]${unit}`);
  } else if (spec.op && spec.value != null) {
    parts.push(`${OP_SYMBOL[spec.op] || spec.op} ${spec.value}${unit}`);
  }
  if (spec.expect) parts.push(`期望 ${spec.expect}`);
  if (spec.derive) parts.push(`派生 ${spec.derive}`);
  if (spec.scope) parts.push(`适用 ${spec.scope}`);
  return parts.length ? parts.join(" · ") : null;
}

// 阶段③ check 结果 → 状态列（pass/borderline/fail/pending/na/未执行）
export function checkStatus(result) {
  if (!result) return { icon: "·", label: "未执行", cls: "gray" };
  const r = result.result;
  if (r === "pass")
    return result.borderline
      ? { icon: "⚠", label: "临界通过", cls: "warn" }
      : { icon: "✔", label: "通过", cls: "pass" };
  if (r === "fail") return { icon: "❌", label: "不通过", cls: "fail" };
  if (r === "borderline") return { icon: "⚠", label: "临界", cls: "warn" };
  if (r === "na" || r === "n/a") return { icon: "—", label: "不适用", cls: "gray" };
  return { icon: "⏸", label: "无法执行", cls: "gray" };
}

// standard_ref（"{standard_no} {clause_id}"）→ clause_id
export function clauseIdFromRef(standardNo, standardRef) {
  const ref = String(standardRef || "").trim();
  const no = String(standardNo || "").trim();
  if (!ref) return "";
  if (no && ref.startsWith(no)) return ref.slice(no.length).trim();
  const parts = ref.split(/\s+/);
  return parts.length > 1 ? parts[parts.length - 1] : "";
}

// 属于该标准的方案（standard_ref 以标准号开头）
export function filterPlansForStandard(plans, standardNo) {
  const no = String(standardNo || "").trim();
  return (plans || []).filter((p) => !no || String(p.standard_ref || "").startsWith(no));
}

// 检查点 × 阶段③结果联接：优先 check_id 精确对位，
// 该方案仅一条结果时回退唯一项（LLM 执行路径可能缺 check_id）。
export function joinCheckResult(planCheck, plan, execChecks) {
  const pool = (execChecks || []).filter(
    (e) => e.mapping_key && e.mapping_key === plan.mapping_key
  );
  const usePool = pool.length
    ? pool
    : (execChecks || []).filter((e) => !e.mapping_key && e.standard_ref === plan.standard_ref);
  return (
    usePool.find((e) => e.check_id === planCheck.id) || (usePool.length === 1 ? usePool[0] : null)
  );
}

// 「条款 → 检查点」目录 + 覆盖度统计（设计 §2.2 / §2.3）
// 返回 { groups: [{clauseId, title, rows: [{check, plan, result}]}],
//        coverage: { testableTotal, coveredClauses, totalChecks, lowPlans, gaps: [clause_id] } }
export function buildCheckpointCatalog({
  clauses = [],
  plans = [],
  checks = [],
  standardNo = "",
  edits = [],
}) {
  // 认证修正表（list_checkpoint_edits 返回）：key = "{clause_id}#{check_id}"
  const editByKey = new Map();
  for (const e of edits || []) {
    if (e && e.checkpointId) editByKey.set(e.checkpointId, e);
  }
  const owned = filterPlansForStandard(plans, standardNo);
  const byClause = new Map();
  const covered = new Set();
  let totalChecks = 0;
  let lowPlans = 0;
  let certifiedCount = 0;
  for (const p of owned) {
    const cid = clauseIdFromRef(standardNo, p.standard_ref);
    covered.add(cid);
    totalChecks += (p.checks || []).length;
    if (p.plan_confidence === "low") lowPlans += 1;
    const rows = (p.checks || []).map((c) => {
      const base = { check: c, plan: p, result: joinCheckResult(c, p, checks), certified: false };
      const ed = editByKey.get(`${cid}#${c.id}`);
      if (!ed) return base;
      // 已认证条目优先于模板与 LLM 解读（面板展示层合并，与 verification 实例化叠加一致）
      certifiedCount += 1;
      return {
        ...base,
        certified: true,
        check: {
          ...c,
          ...(ed.limit_text != null ? { limit_text: ed.limit_text } : {}),
          ...(ed.spec != null ? { spec: ed.spec } : {}),
          ...(ed.check_type != null ? { check_type: ed.check_type } : {}),
          certified: true,
          certified_at: ed.certified_at || ed.createdAt || null,
          certified_by: ed.certified_by || null,
        },
      };
    });
    if (!byClause.has(cid)) byClause.set(cid, []);
    byClause.get(cid).push(...rows);
  }
  const groups = [...byClause.entries()]
    .sort((a, b) => compareClauseIds(a[0], b[0]))
    .map(([clauseId, rows]) => ({
      clauseId,
      title: (clauses.find((c) => c.clause_id === clauseId) || {}).title || "",
      rows,
    }));
  // 覆盖度：可测条款里有多少产出了检查点；缺口 = 可测但无检查点
  const testable = clauses.filter((c) => c.is_testable_item);
  const gaps = testable.filter((c) => !covered.has(c.clause_id)).map((c) => c.clause_id);
  const coverage = {
    testableTotal: testable.length,
    coveredClauses: testable.filter((c) => covered.has(c.clause_id)).length,
    totalChecks,
    lowPlans,
    certifiedCount,
    gaps,
  };
  return { groups, coverage };
}
