// ============================================================================
// 表格透视（展示层）测试
// ----------------------------------------------------------------------------
// 真实数据：罗口主变报告 RI-001（直流电阻 54 值）/ RI-002（变比）/ RI-003（绝缘电阻）
// 覆盖：矩阵透视（组/行/列角色分配）、退化回退（混合 label / 派生量 / 单维度 /
//       flat / 同格冲突 / 样本不足 / 字符串条目）、缺失值补 null、二维表无分组
// ============================================================================
import { pivotTable } from "../src/utils/tablePivot.js";

let pass = 0, fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++; else { fail++; console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`); }
}
function tTrue(name, cond, detail) {
  if (cond) pass++; else { fail++; console.error(`FAIL ${name}: ${detail !== undefined ? JSON.stringify(detail) : ""}`); }
}

// ---- 真实数据夹具（与 test-table-check.mjs 一致）----
const TAPS = [
  [0.3523, 0.3533, 0.3554], [0.3464, 0.3476, 0.3493], [0.3388, 0.3399, 0.3418], [0.3325, 0.3339, 0.3357],
  [0.3254, 0.3265, 0.3281], [0.3190, 0.3203, 0.3218], [0.3120, 0.3130, 0.3147], [0.3055, 0.3071, 0.3085],
  [0.2960, 0.2968, 0.2977], [0.3033, 0.3051, 0.3069], [0.3105, 0.3122, 0.3142], [0.3168, 0.3187, 0.3207],
  [0.3244, 0.3259, 0.3278], [0.3305, 0.3323, 0.3342], [0.3382, 0.3397, 0.3418], [0.3444, 0.3464, 0.3481],
  [0.3520, 0.3535, 0.3553]
];
const ri001 = [];
TAPS.forEach((v, i) => v.forEach((x, j) => ri001.push({ param: `高压侧 分接${i + 1} ${"ABC"[j]}-0`, unit: "Ω", value: String(x) })));
ri001.push(
  { param: "低压侧 a-b", unit: "Ω", value: "0.005890" },
  { param: "低压侧 b-c", unit: "Ω", value: "0.005896" },
  { param: "低压侧 c-a", unit: "Ω", value: "0.005910" }
);
const ri002 = [
  { param: "分接1 额定变比", unit: null, value: "11.524" },
  { param: "分接1 AB/ab误差", unit: "%", value: "0.11" },
  { param: "分接1 BC/bc误差", unit: "%", value: "0.14" },
  { param: "分接1 CA/ca误差", unit: "%", value: "0.15" },
  { param: "分接2 额定变比", unit: null, value: "11.393" },
  { param: "分接2 AB/ab误差", unit: "%", value: "0.19" },
  { param: "分接2 BC/bc误差", unit: "%", value: "0.22" },
  { param: "分接2 CA/ca误差", unit: "%", value: "0.23" },
  { param: "分接3 额定变比", unit: null, value: "11.262" },
  { param: "分接3 AB/ab误差", unit: "%", value: "0.09" },
  { param: "分接3 BC/bc误差", unit: "%", value: "0.12" },
  { param: "分接3 CA/ca误差", unit: "%", value: "0.13" }
];
const ri003 = [
  { param: "绝缘电阻15s", unit: "GΩ", value: "11.34" },
  { param: "绝缘电阻60s", unit: "GΩ", value: "16.80" },
  { param: "绝缘电阻10min", unit: "GΩ", value: "/" },
  { param: "吸收比R60s/R15s", unit: null, value: "1.48" },
  { param: "极化指数R10min/R1min", unit: null, value: "/" }
];

// ---- RI-001 直流电阻：侧 × 分接 × 相 → 2 组矩阵 ----
const p1 = pivotTable(ri001);
tTrue("RI-001 可透视", p1 !== null, p1);
t("RI-001 行维度", p1.rowDim, { key: "tap", label: "分接" });
t("RI-001 共同 label", p1.label, "");
t("RI-001 分组数", p1.groups.length, 2);
t(
  "RI-001 高压侧组骨架",
  { key: p1.groups[0].key, unit: p1.groups[0].unit, columns: p1.groups[0].columns, rowCount: p1.groups[0].rows.length },
  { key: "高压侧", unit: "Ω", columns: ["A", "B", "C"], rowCount: 17 }
);
t("RI-001 分接1 行", p1.groups[0].rows[0], { key: "分接1", cells: { A: "0.3523", B: "0.3533", C: "0.3554" } });
t("RI-001 分接17 行", p1.groups[0].rows[16], { key: "分接17", cells: { A: "0.352", B: "0.3535", C: "0.3553" } });
t(
  "RI-001 低压侧组骨架",
  { key: p1.groups[1].key, unit: p1.groups[1].unit, columns: p1.groups[1].columns, rowCount: p1.groups[1].rows.length },
  { key: "低压侧", unit: "Ω", columns: ["a-b", "b-c", "c-a"], rowCount: 1 }
);
t("RI-001 低压侧行（无分接→key null）", p1.groups[1].rows[0], { key: null, cells: { "a-b": "0.005890", "b-c": "0.005896", "c-a": "0.005910" } });

// ---- RI-002 变比：Type B（混合 label）→ 列槽位 = 相+label / label，行 = 分接 ----
const p5 = pivotTable(ri002);
tTrue("RI-002 可透视（Type B 混合 label）", p5 !== null, p5);
t("RI-002 共同 label（混合→空）", p5.label, "");
t("RI-002 行维度", p5.rowDim, { key: "tap", label: "分接" });
t("RI-002 分组数（无侧→1 组）", p5.groups.length, 1);
t("RI-002 组 key（无分组维度）", p5.groups[0].key, null);
t("RI-002 单位（额定变比无单位→混合→null）", p5.groups[0].unit, null);
t("RI-002 列（首现序：额定变比→AB/ab误差→…）", p5.groups[0].columns, ["额定变比", "AB/ab误差", "BC/bc误差", "CA/ca误差"]);
t("RI-002 分接1 行", p5.groups[0].rows[0], { key: "分接1", cells: { "额定变比": "11.524", "AB/ab误差": "0.11", "BC/bc误差": "0.14", "CA/ca误差": "0.15" } });
t("RI-002 分接3 行", p5.groups[0].rows[2], { key: "分接3", cells: { "额定变比": "11.262", "AB/ab误差": "0.09", "BC/bc误差": "0.12", "CA/ca误差": "0.13" } });

// ---- 退化回退：一律 null（UI 回退单行列表）----
t("RI-003 含派生量（吸收比/极化指数）", pivotTable(ri003), null);
t(
  "单维度（仅时间点）",
  pivotTable([
    { param: "绝缘电阻15s", unit: "GΩ", value: "11.34" },
    { param: "绝缘电阻60s", unit: "GΩ", value: "16.80" },
    { param: "绝缘电阻5min", unit: "GΩ", value: "17.10" },
    { param: "绝缘电阻10min", unit: "GΩ", value: "17.50" }
  ]),
  null
);
t(
  "flat（param 无维度）",
  pivotTable([
    { param: "项目一", unit: null, value: "1" },
    { param: "项目二", unit: null, value: "2" },
    { param: "项目三", unit: null, value: "3" },
    { param: "项目四", unit: null, value: "4" }
  ]),
  null
);
t("含字符串条目", pivotTable([...ri001.slice(0, 3), "文本说明"]), null);
t("样本不足（<4）", pivotTable(ri001.slice(0, 3)), null);
t(
  "同格冲突（重复 分接1 A-0）",
  pivotTable([
    { param: "高压侧 分接1 A-0", unit: "Ω", value: "0.3523" },
    { param: "高压侧 分接1 B-0", unit: "Ω", value: "0.3533" },
    { param: "高压侧 分接1 C-0", unit: "Ω", value: "0.3554" },
    { param: "高压侧 分接2 A-0", unit: "Ω", value: "0.3464" },
    { param: "高压侧 分接1 A-0", unit: "Ω", value: "0.9999" }
  ]),
  null
);

// ---- 缺失值（"/"）→ 单元格 null ----
const ri001Missing = ri001.map((v, i) => (i === 2 ? { ...v, value: "/" } : v));
const p2 = pivotTable(ri001Missing);
t("缺失单元格为 null", p2.groups[0].rows[0].cells.C, null);
t("其余单元格不受影响", p2.groups[0].rows[0].cells.A, "0.3523");

// ---- 二维表 {分接, 相}：无分组、行 = 分接、缺失列补 null ----
const p3 = pivotTable([
  { param: "分接1 AB/ab误差", unit: "%", value: "0.11" },
  { param: "分接1 BC/bc误差", unit: "%", value: "0.14" },
  { param: "分接1 CA/ca误差", unit: "%", value: "0.15" },
  { param: "分接2 AB/ab误差", unit: "%", value: "0.19" }
]);
tTrue("二维表可透视", p3 !== null, p3);
t("二维表 单组且无组 key", [p3.groups.length, p3.groups[0].key], [1, null]);
t("二维表 列", p3.groups[0].columns, ["AB/ab", "BC/bc", "CA/ca"]);
t("二维表 单位", p3.groups[0].unit, "%");
t("二维表 行数", p3.groups[0].rows.length, 2);
t("二维表 分接2（部分缺失补 null）", p3.groups[0].rows[1], { key: "分接2", cells: { "AB/ab": "0.19", "BC/bc": null, "CA/ca": null } });
t("二维表 行维度", p3.rowDim, { key: "tap", label: "分接" });

// ---- {侧, 分接}：无相维度时分接作列（列文案 "分接N" 排序）----
const p4 = pivotTable([
  { param: "高压侧 分接1", unit: "kV", value: "110" },
  { param: "高压侧 分接2", unit: "kV", value: "115.5" },
  { param: "高压侧 分接3", unit: "kV", value: "121" },
  { param: "低压侧 分接1", unit: "kV", value: "10" },
  { param: "低压侧 分接2", unit: "kV", value: "10.5" },
  { param: "低压侧 分接3", unit: "kV", value: "11" }
]);
tTrue("{侧,分接} 可透视", p4 !== null, p4);
t("{侧,分接} 组", p4.groups.map((g) => g.key), ["高压侧", "低压侧"]);
t("{侧,分接} 列（分接N 文案排序）", p4.groups[0].columns, ["分接1", "分接2", "分接3"]);
t("{侧,分接} 高压侧行", p4.groups[0].rows[0], { key: null, cells: { "分接1": "110", "分接2": "115.5", "分接3": "121" } });

// ---- 汇总 ----
console.log(`\ntable-pivot: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);