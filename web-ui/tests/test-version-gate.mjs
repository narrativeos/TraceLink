// P0-2 版本门控测试：normalizeVersionStatus 归一 + 废止标准排除
import { checkStandardApplicability, normalizeVersionStatus } from "../src/utils/standardApplicability.js";

let pass = 0, fail = 0;
function t(name, cond) { if (cond) pass++; else { fail++; console.log("  ✗ FAIL:", name); } }

// 1. normalizeVersionStatus 归一
t("现行有效 → 现行", normalizeVersionStatus("现行有效") === "现行");
t("现行 → 现行", normalizeVersionStatus("现行") === "现行");
t("已废止 → 废止", normalizeVersionStatus("已废止") === "废止");
t("废止 → 废止", normalizeVersionStatus("废止") === "废止");
t("即将实施 → 即将实施", normalizeVersionStatus("即将实施") === "即将实施");
t("null → 未知", normalizeVersionStatus(null) === "未知");
t("空串 → 未知", normalizeVersionStatus("") === "未知");

// 2. 废止标准 → not_applicable（dimension=version），即使无 scope_metadata
const rep = { subject: { 适用对象: ["主变"] }, voltage_class: "110kV" };
const r1 = checkStandardApplicability({ standard_no: "X", version_status: "已废止" }, rep);
t("废止标准（无 scope）→ not_applicable", r1.verdict === "not_applicable" && r1.dimension === "version");
t("废止标准 gated=true", r1.gated === true);

// 3. 废止标准即使有 scope_metadata 也排除（version 优先于设备/电压）
const r2 = checkStandardApplicability(
  { standard_no: "X", version_status: "废止", scope_metadata: { covers: ["变压器"], voltage_class: null } },
  rep
);
t("废止标准（有 scope）→ 仍 not_applicable", r2.verdict === "not_applicable" && r2.dimension === "version");

// 4. 现行标准正常放行（不因 version 门控）
const r3 = checkStandardApplicability(
  { standard_no: "X", version_status: "现行有效", scope_metadata: { covers: ["变压器"], voltage_class: null } },
  rep
);
t("现行标准 → applies", r3.verdict === "applies");

// 5. 即将实施标准放行（仍可参考）
const r4 = checkStandardApplicability(
  { standard_no: "X", version_status: "即将实施", scope_metadata: { covers: ["变压器"], voltage_class: null } },
  rep
);
t("即将实施标准 → applies", r4.verdict === "applies");

// 6. 未知版本放行（保守，不因版本不确定而排除）
const r5 = checkStandardApplicability(
  { standard_no: "X", version_status: null, scope_metadata: { covers: ["变压器"], voltage_class: null } },
  rep
);
t("未知版本 → applies（保守放行）", r5.verdict === "applies");

console.log(`\nversion-gate: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);