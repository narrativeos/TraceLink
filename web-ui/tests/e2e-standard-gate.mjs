// 标准级门控 E2E：对真实标准库验证设备/电压门控
// 环境前置条件（库里有电力标准，且场景 C 需要 Q/GDW 11447）由 helpers/real-data.mjs 判定
import { checkStandardApplicability } from "../src/utils/standardApplicability.js";
import { query, requireRealData } from "./helpers/real-data.mjs";

const q = query;
// 排除非电力标准（图书/纹样类团体标准）：其 covers 为科技图书/纹样/文化基因库，
// 对电力设备报告门控（not_applicable）是正确行为，但非本测试目标（本测试验证电力标准门控）
const isBookStd = (s) =>
  /科技图书|纹样|文化基因库|图书/.test(s.standard_name || "") ||
  (s.scope_metadata?.covers || []).some((c) => /科技图书|纹样|文化基因库/.test(c));

requireRealData("电力标准（场景 C 需 Q/GDW 11447）", () => {
  const rows = q("SELECT standard_no, standard_name, scope_metadata FROM standards;").map((s) => ({
    ...s,
    scope_metadata: s.scope_metadata ? JSON.parse(s.scope_metadata) : null,
  }));
  const power = rows.filter((s) => !isBookStd(s));
  return power.length > 0 && power.some((s) => /11447/.test(s.standard_no));
});

// 真实标准（含 scope_metadata）
const allStandards = q(
  "SELECT standard_id, standard_no, standard_name, scope_metadata FROM standards;"
).map((s) => ({
  ...s,
  scope_metadata: s.scope_metadata ? JSON.parse(s.scope_metadata) : null,
  clauses: [],
}));
const standards = allStandards.filter((s) => !isBookStd(s));
console.log("电力标准（本测试目标）:", standards.map((s) => s.standard_no).join(", "));
const skipped = allStandards.filter((s) => isBookStd(s));
if (skipped.length)
  console.log("（已排除非电力标准:", skipped.map((s) => s.standard_no).join(", "), "）");

let pass = 0,
  fail = 0;
function t(name, cond) {
  if (cond) pass++;
  else {
    fail++;
    console.log("  ✗ FAIL:", name);
  }
}

// 场景 A：主变报告（真实报告）→ 3 个标准都应放行
const repMain = {
  subject: { 适用对象: ["主变"] },
  voltage_class: "(110±8×1.25%)/10.5",
  declared_standards: [],
};
console.log("\n== 场景 A：主变报告（110kV 变压器）==");
for (const s of standards) {
  const r = checkStandardApplicability(s, repMain);
  console.log(`  ${s.standard_no}: ${r.verdict} [${r.confidence}] ${r.reasons.join("；")}`);
  t(`${s.standard_no} 放行`, r.verdict === "applies");
}

// 场景 B：断路器报告 → 变压器专标(QGDW11651.1)应门控，通用标准放行
const repBreaker = {
  subject: { 适用对象: ["断路器"] },
  voltage_class: "12kV",
  declared_standards: [],
};
console.log("\n== 场景 B：断路器报告（12kV）==");
for (const s of standards) {
  const r = checkStandardApplicability(s, repBreaker);
  const isTransformerStd = /11651|10228/.test(s.standard_no);
  console.log(`  ${s.standard_no}: ${r.verdict} [${r.confidence}] ${r.reasons.join("；")}`);
  if (isTransformerStd)
    t(`${s.standard_no} 门控（断路器∉变压器/电抗器）`, r.verdict === "not_applicable");
  else t(`${s.standard_no} 放行（通用类别）`, r.verdict === "applies");
}

// 场景 C：500kV 报告 vs QGDW11447(10kV～500kV) → 边界放行；750kV → 门控
console.log("\n== 场景 C：电压边界（QGDW11447: 10kV～500kV）==");
const s11447 = standards.find((s) => /11447/.test(s.standard_no));
const r500 = checkStandardApplicability(s11447, {
  subject: { 适用对象: ["输变电设备"] },
  voltage_class: "500kV",
});
console.log(`  500kV: ${r500.verdict} ${r500.reasons.join("；")}`);
t("500kV 边界放行", r500.verdict === "applies");
const r750 = checkStandardApplicability(s11447, {
  subject: { 适用对象: ["输变电设备"] },
  voltage_class: "750kV",
});
console.log(`  750kV: ${r750.verdict} ${r750.reasons.join("；")}`);
t("750kV 超范围门控", r750.verdict === "not_applicable");

console.log(`\nE2E standard-gate: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
