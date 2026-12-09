// ============================================================================
// 检查点面板纯函数单测（utils/checkpointRules）
// ============================================================================
import {
  buildCheckpointCatalog,
  checkStatus,
  checkTypeLabel,
  clauseIdFromRef,
  executorLabel,
  filterPlansForStandard,
  formatSpecHuman,
  joinCheckResult,
  planConfidenceBadge,
} from "../src/utils/checkpointRules.js";

let pass = 0,
  fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++;
  else
    console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
}

// ---- spec 人话化 ----
t("range", formatSpecHuman({ op: "range", min: 0.5, max: 1.5, unit: "MΩ" }), "∈ [0.5, 1.5] MΩ");
t("le 单值", formatSpecHuman({ op: "le", value: 1.0, unit: "" }), "≤ 1");
t(
  "ge 带 scope",
  formatSpecHuman({ op: "ge", value: 300, unit: "MΩ", scope: "绕组" }),
  "≥ 300 MΩ · 适用 绕组"
);
t("eq", formatSpecHuman({ op: "eq", value: 2 }), "= 2");
t("无 spec → null", formatSpecHuman(null), null);
t("空对象 → null", formatSpecHuman({}), null);

// ---- 标签 ----
t("类型译名 limit", checkTypeLabel("limit"), "限值比对");
t("类型中文原样", checkTypeLabel("方法检查"), "方法检查");
t("执行器 zen", executorLabel("zen"), "规则引擎");
t("置信 high", planConfidenceBadge({ plan_confidence: "high" }), {
  label: "高·模板",
  cls: "pass",
  needsReview: false,
});
t("置信 low 需核对", planConfidenceBadge({ plan_confidence: "low" }), {
  label: "低·兜底",
  cls: "fail",
  needsReview: true,
});

// ---- 状态 ----
t("pass", checkStatus({ result: "pass" }).label, "通过");
t("pass+borderline", checkStatus({ result: "pass", borderline: true }).label, "临界通过");
t("fail", checkStatus({ result: "fail" }).cls, "fail");
t("pending", checkStatus({ result: "pending" }).label, "无法执行");
t("无结果", checkStatus(null).label, "未执行");

// ---- standard_ref 拆解与过滤 ----
t("拆 clause", clauseIdFromRef("GB501502016", "GB501502016 8.0.1"), "8.0.1");
t("无标准号前缀取尾段", clauseIdFromRef("GB501502016", "GB/T 1234 8.0.2"), "8.0.2");
t("过滤他标准", filterPlansForStandard([{ standard_ref: "GBA 1.1" }], "GBB").length, 0);

// ---- 结果联接 ----
const plan = { mapping_key: "STD1#8.0.1", standard_ref: "GB1 8.0.1" };
t(
  "check_id 精确对位",
  joinCheckResult({ id: "CK-02" }, plan, [
    { mapping_key: "STD1#8.0.1", check_id: "CK-01", result: "pass" },
    { mapping_key: "STD1#8.0.1", check_id: "CK-02", result: "fail" },
  ]).result,
  "fail"
);
t(
  "唯一结果回退",
  joinCheckResult({ id: "CK-01" }, plan, [{ mapping_key: "STD1#8.0.1", result: "pass" }]).result,
  "pass"
);
t(
  "对不上 → null",
  joinCheckResult({ id: "CK-09" }, plan, [{ mapping_key: "OTHER", check_id: "CK-09" }]),
  null
);

// ---- 目录 + 覆盖度 ----
const clauses = [
  { clause_id: "8.0.1", title: "绕组直流电阻", is_testable_item: true },
  { clause_id: "8.0.2", title: "变比", is_testable_item: true },
  { clause_id: "1.0", title: "总则", is_testable_item: false },
];
const plans = [
  {
    mapping_key: "STD1#8.0.1",
    standard_ref: "GB1 8.0.1",
    plan_confidence: "low",
    checks: [{ id: "CK-01", check_type: "limit", spec: { op: "le", value: 2, unit: "%" } }],
  },
];
const checks = [{ mapping_key: "STD1#8.0.1", check_id: "CK-01", result: "pass" }];
const { groups, coverage } = buildCheckpointCatalog({
  clauses,
  plans: [...plans, { mapping_key: "STD2#9.9", standard_ref: "GB2 9.9", checks: [] }],
  checks,
  standardNo: "GB1",
});
t("分组数（他标准被滤）", groups.length, 1);
t("组内状态已联接", groups[0].rows[0].result.result, "pass");
t("组标题", groups[0].title, "绕组直流电阻");
t("覆盖度", coverage, {
  testableTotal: 2,
  coveredClauses: 1,
  totalChecks: 1,
  lowPlans: 1,
  certifiedCount: 0,
  gaps: ["8.0.2"],
});

// ---- 认证修正叠加（切片 4：已认证条目优先于模板与 LLM 解读）----
const edits = [
  {
    checkpointId: "8.0.1#CK-01",
    limit_text: "不应大于1.5%（人工修正）",
    spec: { op: "le", value: 1.5, unit: "%" },
    certified: true,
    certified_at: "2026-12-01T00:00:00+00:00",
    certified_by: "张工",
    createdAt: "2026-12-01 00:00:00",
  },
];
const withEdits = buildCheckpointCatalog({ clauses, plans, checks, standardNo: "GB1", edits });
const row0 = withEdits.groups[0].rows[0];
t("认证行标记", row0.certified, true);
t("认证覆盖 limit_text", row0.check.limit_text, "不应大于1.5%（人工修正）");
t("认证覆盖 spec", row0.check.spec.value, 1.5);
t("认证元信息", [row0.check.certified_by, row0.check.certified_at], ["张工", "2026-12-01T00:00:00+00:00"]);
t("人话化用新 spec", formatSpecHuman(row0.check.spec), "≤ 1.5 %");
t("覆盖度计入认证数", withEdits.coverage.certifiedCount, 1);
t("未命中条目不受影响", withEdits.coverage.certifiedCount, 1);

console.log(`\ncheckpoint-rules: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
