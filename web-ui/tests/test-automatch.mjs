// autoMatchStandards 集成测试：scope 精炼 + 无 scope_metadata 时行为不变
import { autoMatchStandards } from "../src/utils/standardMatch.js";

let pass = 0, fail = 0;
function t(name, cond) { if (cond) pass++; else { fail++; console.log("  ✗ FAIL:", name); } }

// 场景 1：无 scope_metadata（原行为不变）——条款适用即选中
const stdsNoScope = [
  { standard_id: "A", standard_no: "GB 50150-2016", clauses: [{ is_testable_item: true, applies_to: { 适用对象: ["变压器"] } }], scope_metadata: null }
];
const rep = { subject: { 适用对象: ["主变"] }, declared_standards: [] };
let r = autoMatchStandards(rep, stdsNoScope);
t("无 scope：条款适用 → 选中", r.has("A") && r.get("A").applicable === true);
t("无 scope：scopeApplicable=true", r.get("A").scopeApplicable === true);

// 场景 2：scope 明确不覆盖（断路器标准 vs 变压器报告）→ 精炼掉 applicable
const stdsBreaker = [
  { standard_id: "B", standard_no: "GB/T 11022", clauses: [{ is_testable_item: true, applies_to: { 适用对象: ["断路器"] } }],
    scope_metadata: { scope_text: "适用于断路器", covers: ["断路器"], voltage_class: null } }
];
r = autoMatchStandards(rep, stdsBreaker);
t("scope 不覆盖：条款适用但 scope 门控 → 不选中", !r.has("B"));

// 场景 3：scope 覆盖（变压器标准 vs 变压器报告）→ 选中
const stdsTransformer = [
  { standard_id: "C", standard_no: "Q/GDW 11651.1", clauses: [{ is_testable_item: true, applies_to: { 适用对象: ["变压器"] } }],
    scope_metadata: { scope_text: "适用于油浸式变压器", covers: ["变压器"], voltage_class: null } }
];
r = autoMatchStandards(rep, stdsTransformer);
t("scope 覆盖：选中且 scopeApplicable=true", r.has("C") && r.get("C").applicable === true && r.get("C").scopeApplicable === true);

// 场景 4：声明标准（declared）优先，即使 scope 不覆盖也选中
const stdsDeclared = [
  { standard_id: "D", standard_no: "GB/T 11022", clauses: [], scope_metadata: { scope_text: "适用于断路器", covers: ["断路器"], voltage_class: null } }
];
r = autoMatchStandards({ subject: { 适用对象: ["主变"] }, declared_standards: ["GB/T 11022"] }, stdsDeclared);
t("声明标准：即使 scope 不覆盖也选中", r.has("D") && r.get("D").declared === true);

console.log(`\nautoMatchStandards: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);