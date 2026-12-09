// checkDeclaredStandards + checkReportReadiness 测试
import { checkDeclaredStandards, checkReportReadiness, checkStandardReadiness } from "../src/utils/standardMatch.js";

let pass = 0, fail = 0;
function t(name, cond) { if (cond) pass++; else { fail++; console.log("  ✗ FAIL:", name); } }

// 场景 1：无声明标准 → 空结果
let r = checkDeclaredStandards({ declared_standards: [] }, []);
t("无声明：matched 为空", r.matched.length === 0);
t("无声明：missing 为空", r.missing.length === 0);

// 场景 2：declared_standards 为 null / undefined → 不报错
r = checkDeclaredStandards({}, [{ standard_id: "A", standard_no: "GB 50150-2016" }]);
t("无 declared_standards 字段：不报错", r.matched.length === 0 && r.missing.length === 0);

// 场景 3：声明标准全部就位
const stds = [
  { standard_id: "A", standard_no: "GB 50150-2016" },
  { standard_id: "B", standard_no: "DL/T 596-2021" },
];
r = checkDeclaredStandards(
  { declared_standards: ["GB 50150-2016", "DL/T 596-2021"] },
  stds
);
t("全部就位：matched=2", r.matched.length === 2);
t("全部就位：missing=0", r.missing.length === 0);
t("全部就位：matched[0].standard_id=A", r.matched[0].standard_id === "A");
t("全部就位：matched[1].standard_id=B", r.matched[1].standard_id === "B");

// 场景 4：部分声明标准缺失
r = checkDeclaredStandards(
  { declared_standards: ["GB 50150-2016", "GB/T 7252-2000"] },
  stds
);
t("部分缺失：matched=1", r.matched.length === 1);
t("部分缺失：missing=1", r.missing.length === 1);
t("部分缺失：missing[0]=GB/T 7252-2000", r.missing[0] === "GB/T 7252-2000");

// 场景 5：全部缺失
r = checkDeclaredStandards(
  { declared_standards: ["GB/T 7252-2000", "Q/GDW 11651.1"] },
  stds
);
t("全部缺失：matched=0", r.matched.length === 0);
t("全部缺失：missing=2", r.missing.length === 2);

// 场景 6：标准号归一化匹配（全角/空格/连字符差异）
r = checkDeclaredStandards(
  { declared_standards: ["ＧＢ５０１５０－２０１６"] },
  [{ standard_id: "A", standard_no: "GB 50150-2016" }]
);
t("全角归一化：匹配成功", r.matched.length === 1 && r.missing.length === 0);

// 场景 7：部分级校验（声明第 1 部分，库中是第 2 部分 → 不匹配）
r = checkDeclaredStandards(
  { declared_standards: ["Q/GDW 11651.1-2017"] },
  [{ standard_id: "C", standard_no: "Q/GDW 11651.2-2017" }]
);
t("部分级校验：不同部分不匹配", r.matched.length === 0 && r.missing.length === 1);

// 场景 8：declared_standards 含空字符串 → 过滤掉
r = checkDeclaredStandards(
  { declared_standards: ["", null, "GB 50150-2016"] },
  stds
);
t("空值过滤：matched=1", r.matched.length === 1);
t("空值过滤：missing=0", r.missing.length === 0);

// 场景 9：空标准库 → 全部缺失
r = checkDeclaredStandards(
  { declared_standards: ["GB 50150-2016"] },
  []
);
t("空库：missing=1", r.missing.length === 1);
t("空库：matched=0", r.matched.length === 0);

console.log(`\ncheckDeclaredStandards: ${pass} passed, ${fail} failed`);

// ---- checkReportReadiness 测试 ----
let p2 = 0, f2 = 0;
function t2(name, cond) { if (cond) p2++; else { f2++; console.log("  ✗ FAIL:", name); } }

// 场景 1：无检测项
let r2 = checkReportReadiness({ test_items: [] });
t2("空报告：total=0", r2.total === 0);
t2("空报告：missingMeasured 为空", r2.missingMeasured.length === 0);

// 场景 2：全部有实测值
r2 = checkReportReadiness({
  test_items: [
    { item_id: "RI-001", name: "绝缘电阻", measured_values: [{ param: "R", value: "10000", unit: "MΩ" }], test_method: "直流法", item_conclusion: "合格" },
    { item_id: "RI-002", name: "绕组变形", measured_values: [{ param: "频响", value: "一致" }], test_method: "频响法", item_conclusion: "合格" }
  ]
});
t2("全就位：total=2", r2.total === 2);
t2("全就位：withMeasured=2", r2.withMeasured === 2);
t2("全就位：withMethod=2", r2.withMethod === 2);
t2("全就位：withConclusion=2", r2.withConclusion === 2);
t2("全就位：missingMeasured=0", r2.missingMeasured.length === 0);

// 场景 3：部分缺实测值
r2 = checkReportReadiness({
  test_items: [
    { item_id: "RI-001", name: "绝缘电阻", measured_values: [{ param: "R", value: "10000", unit: "MΩ" }], test_method: "直流法", item_conclusion: "合格" },
    { item_id: "RI-002", name: "绕组变形", measured_values: [], test_method: null, item_conclusion: null },
    { item_id: "RI-003", name: "油中溶解气体", measured_values: [], test_method: "气相色谱法", item_conclusion: "合格" }
  ]
});
t2("部分缺失：total=3", r2.total === 3);
t2("部分缺失：withMeasured=1", r2.withMeasured === 1);
t2("部分缺失：withMethod=2", r2.withMethod === 2);
t2("部分缺失：withConclusion=2", r2.withConclusion === 2);
t2("部分缺失：missingMeasured=2", r2.missingMeasured.length === 2);
t2("部分缺失：missingMeasured[0].name=绕组变形", r2.missingMeasured[0].name === "绕组变形");
t2("部分缺失：missingMeasured[1].name=油中溶解气体", r2.missingMeasured[1].name === "油中溶解气体");

// 场景 4：test_items 为 null / undefined
r2 = checkReportReadiness({});
t2("无 test_items：total=0", r2.total === 0);
r2 = checkReportReadiness(null);
t2("null 报告：total=0", r2.total === 0);

// 场景 5：measured_values 为 null（非空数组）
r2 = checkReportReadiness({
  test_items: [
    { item_id: "RI-001", name: "测试A", measured_values: null, test_method: null, item_conclusion: null }
  ]
});
t2("measured_values=null：计入缺失", r2.missingMeasured.length === 1);

console.log(`checkReportReadiness: ${p2} passed, ${f2} failed`);

// ---- checkStandardReadiness ----
let p3 = 0, f3 = 0;
function t3(name, cond) { if (cond) p3++; else { f3++; console.log("  ✗ FAIL:", name); } }

// 场景 1：正常标准（有可检测条款 + 有 scope）
let sr = checkStandardReadiness({
  clauses: [
    { is_testable_item: true, applies_to: { 适用对象: "变压器" } },
    { is_testable_item: true, applies_to: { 适用对象: "断路器" } },
    { is_testable_item: false, applies_to: { 适用对象: "通用" } }
  ],
  scope_metadata: { applicable_equipment: ["变压器"] }
});
t3("正常：totalClauses=3", sr.totalClauses === 3);
t3("正常：testableCount=2", sr.testableCount === 2);
t3("正常：failedCount=0", sr.failedCount === 0);
t3("正常：hasScope=true", sr.hasScope === true);
t3("正常：allGeneric=false", sr.allGeneric === false);
t3("正常：issues 为空", sr.issues.length === 0);

// 场景 2：无可检测条款
sr = checkStandardReadiness({
  clauses: [{ is_testable_item: false }, { is_testable_item: false }],
  scope_metadata: { applicable_equipment: ["变压器"] }
});
t3("无可检：testableCount=0", sr.testableCount === 0);
t3("无可检：有 error issue", sr.issues.some((i) => i.level === "error"));

// 场景 3：有标引失败
sr = checkStandardReadiness({
  clauses: [
    { is_testable_item: true, _annotation_status: "ok", applies_to: { 适用对象: "变压器" } },
    { is_testable_item: false, _annotation_status: "failed" },
    { is_testable_item: false, _annotation_status: "failed" }
  ],
  scope_metadata: { applicable_equipment: ["变压器"] }
});
t3("标引失败：failedCount=2", sr.failedCount === 2);
t3("标引失败：有 warn issue", sr.issues.some((i) => i.level === "warn" && /标引失败/.test(i.msg)));

// 场景 4：无 scope
sr = checkStandardReadiness({
  clauses: [{ is_testable_item: true, applies_to: { 适用对象: "变压器" } }],
  scope_metadata: null
});
t3("无 scope：hasScope=false", sr.hasScope === false);
t3("无 scope：有 warn issue", sr.issues.some((i) => i.level === "warn" && /scope/.test(i.msg)));

// 场景 5：applies_to 全为通用
sr = checkStandardReadiness({
  clauses: [
    { is_testable_item: true, applies_to: { 适用对象: "通用" } },
    { is_testable_item: true, applies_to: { 适用对象: "通用" } }
  ],
  scope_metadata: { applicable_equipment: ["变压器"] }
});
t3("全通用：allGeneric=true", sr.allGeneric === true);
t3("全通用：有 info issue", sr.issues.some((i) => i.level === "info"));

// 场景 6：空标准 / null
sr = checkStandardReadiness(null);
t3("null：不报错", sr.totalClauses === 0 && sr.testableCount === 0);
sr = checkStandardReadiness({});
t3("空对象：不报错", sr.totalClauses === 0);

console.log(`checkStandardReadiness: ${p3} passed, ${f3} failed`);
const totalFail = fail + f2 + f3;
process.exit(totalFail ? 1 : 0);