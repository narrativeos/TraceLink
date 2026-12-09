// ============================================================================
// 表格解析（tableParse）测试
// ----------------------------------------------------------------------------
// 从 popo table 节点（HTML + structured rows）构建标准化表格。
// 夹具取自真实报告（洛口主变 RI-011 局部放电试验）。
// 覆盖：列角色分配、数据行构建、元数据分离、缺失行补全、双源校验。
// ============================================================================
import { parsePopoTable } from "../src/utils/tableParse.js";

let pass = 0, fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++;
  else { fail++; console.error(`FAIL ${name}:\n  got  ${JSON.stringify(actual)}\n  want ${JSON.stringify(expected)}`); }
}
function tTrue(name, cond, detail) {
  if (cond) pass++;
  else { fail++; console.error(`FAIL ${name}: ${detail !== undefined ? JSON.stringify(detail) : ""}`); }
}

// ---- RI-011 夹具（洛口主变 8.绕组连同套管的长时感应耐压试验带局部放电试验）----
const RI011_HTML = `<table><tr><td colspan="9">8.绕组连同套管的长时感应耐压试验带局部放电试验</td></tr><tr><td rowspan="2">电压</td><td rowspan="2">时间</td><td colspan="7">高压侧测量值(pC)</td></tr><tr><td colspan="4">A</td><td colspan="2">B</td><td>C</td></tr><tr><td>1.1Um/√3</td><td>5min</td><td colspan="4">27.9</td><td colspan="2">38.1</td><td>20.51</td></tr><tr><td>1.5Um/√3</td><td>5min</td><td colspan="4">41.6</td><td colspan="2">21.63</td><td>22.21</td></tr><tr><td>1.7Um/√3</td><td>33s/36s/35s</td><td colspan="4">/</td><td colspan="2">/</td><td>/</td></tr><tr><td rowspan="7">1.5Um/√3</td><td>0min</td><td colspan="4">39.9</td><td colspan="2">21.24</td><td>25.25</td></tr><tr><td>5min</td><td colspan="4">38.6</td><td colspan="2">21.03</td><td>23.90</td></tr><tr><td>10min</td><td colspan="4">35.8</td><td colspan="2">20.91</td><td>24.38</td></tr><tr><td>15min</td><td colspan="4">35.41</td><td colspan="2">20.90</td><td>25.64</td></tr><tr><td>20min</td><td colspan="4">35.76</td><td colspan="2">21.45</td><td>27.54</td></tr><tr><td>25min</td><td colspan="4">35.21</td><td colspan="2">20.73</td><td>26.37</td></tr><tr><td>30min</td><td colspan="4">34.03</td><td colspan="2">21.21</td><td>25.48</td></tr><tr><td>1.1Um/√3</td><td>5min</td><td colspan="4">29.7</td><td colspan="2">20.03</td><td>22.73</td></tr><tr><td colspan="2">试验频率(HZ)</td><td colspan="4">178</td><td colspan="2">166</td><td>170</td></tr><tr><td colspan="9">备注: t=120×额定频率/试验频率(秒),但不少于15(秒)</td></tr><tr><td colspan="2">规程要求</td><td colspan="7">1 110kV及以上变压器必须进行现场局放</td></tr><tr><td colspan="2">试验环境</td><td colspan="7">温度: 18℃</td></tr><tr><td colspan="2">试验人员</td><td colspan="3">刘超、苏玉磊</td><td colspan="2">试验日期</td><td colspan="2">2026年04月20日</td></tr></table>`;

const RI011_HEADERS = [
  { index: 0, name: "电压", group: null, unit: null },
  { index: 1, name: "时间", group: null, unit: null },
  { index: 2, name: "A", group: "高压侧测量值(pC)", unit: null },
  { index: 3, name: "B", group: "高压侧测量值(pC)", unit: null },
  { index: 4, name: "C", group: "高压侧测量值(pC)", unit: null }
];

// structured rows（popo 解析器输出，缺少 row_index 5 = 1.7Um/√3 全 "/" 行）
const R = (ri, v, tm, a, b, c) => ({ row_index: ri, cells: { "电压": { raw: v, value: v }, "时间": { raw: tm, value: tm }, "A": { raw: String(a), value: a }, "B": { raw: String(b), value: b }, "C": { raw: String(c), value: c } }, page: 5 });
const RI011_ROWS = [
  R(3, "1.1Um/√3", "5min", 27.9, 38.1, 20.51),
  R(4, "1.5Um/√3", "5min", 41.6, 21.63, 22.21),
  // row_index 5 缺失（1.7Um/√3, 33s/36s/35s, /, /, /）
  R(6, "1.5Um/√3", "0min", 39.9, 21.24, 25.25),
  R(7, "1.5Um/√3", "5min", 38.6, 21.03, 23.9),
  R(8, "1.5Um/√3", "10min", 35.8, 20.91, 24.38),
  R(9, "1.5Um/√3", "15min", 35.41, 20.9, 25.64),
  R(10, "1.5Um/√3", "20min", 35.76, 21.45, 27.54),
  R(11, "1.5Um/√3", "25min", 35.21, 20.73, 26.37),
  R(12, "1.5Um/√3", "30min", 34.03, 21.21, 25.48),
  R(13, "1.1Um/√3", "5min", 29.7, 20.03, 22.73),
  { row_index: 14, cells: { "电压": { raw: "试验频率(HZ)", value: "试验频率(HZ)" }, "时间": { raw: null, value: null }, "A": { raw: "178", value: 178 }, "B": { raw: "166", value: 166 }, "C": { raw: "170", value: 170 } }, page: 5 }
];

const ri011Node = {
  content: RI011_HTML,
  children: [{ type: "table_data", title: "8.绕组连同套管的长时感应耐压试验带局部放电试验", headers: RI011_HEADERS, rows: RI011_ROWS }]
};

// ---- 解析 ----
const table = parsePopoTable(ri011Node);
tTrue("RI-011 解析成功", table !== null);

// ---- 列定义 ----
t("列数", table.columns.length, 5);
t("维度列", table.dimKeys, ["电压", "时间"]);
t("测量列", table.measureKeys, ["A", "B", "C"]);
t("A 列角色", table.columns[2].role, "measure");
t("A 列 group", table.columns[2].group, "高压侧测量值");
t("A 列 unit（从 group 提取）", table.columns[2].unit, "pC");
t("A 列 phase", table.columns[2].phase, "A");
t("电压列 role", table.columns[0].role, "dim");
t("电压列 phase", table.columns[0].phase, null);

// ---- 数据行 ----
// HTML 19 行 - 表头 3 行 = 数据区 16 行
// 元数据行：试验频率(14)、备注(15)、规程(16)、环境(17)、人员(18) = 5 行
// 数据行：16 - 5 = 11 行（含 HTML 补全的 1.7Um/√3 行）
t("数据行数（含 HTML 补全的 1.7Um/√3 行）", table.rows.length, 11);
t("首行 dims", table.rows[0].dims, { "电压": "1.1Um/√3", "时间": "5min" });
t("首行 values", table.rows[0].values, { A: 27.9, B: 38.1, C: 20.51 });

// 1.7Um/√3 行（HTML 有、structured 无 → 从 HTML 补全）
const row17 = table.rows.find((r) => r.dims["电压"] === "1.7Um/√3");
tTrue("1.7Um/√3 行存在（HTML 补全）", row17 !== undefined);
t("1.7Um/√3 时间", row17?.dims["时间"], "33s/36s/35s");
t("1.7Um/√3 A 值（/ → null）", row17?.values.A, null);
t("1.7Um/√3 B 值（/ → null）", row17?.values.B, null);
t("1.7Um/√3 C 值（/ → null）", row17?.values.C, null);

// 末行数据（1.1Um/√3 5min 第二次）
t("末行 dims", table.rows[10].dims, { "电压": "1.1Um/√3", "时间": "5min" });
t("末行 values", table.rows[10].values, { A: 29.7, B: 20.03, C: 22.73 });

// ---- 元数据分离 ----
t("conditions.frequency.A", table.conditions.frequency?.A, 178);
t("conditions.frequency.B", table.conditions.frequency?.B, 166);
t("conditions.frequency.C", table.conditions.frequency?.C, 170);
t("conditions.temperature.value", table.conditions.temperature?.value, 18);
t("notes 数量（备注+规程）", table.notes.length, 2);
tTrue("notes[0] 含备注", table.notes[0]?.includes("备注"), table.notes[0]);

// ---- 双源校验 ----
t("validation.htmlRowCount", table.validation.htmlRowCount, 19);
t("validation.structuredRowCount", table.validation.structuredRowCount, 11);
tTrue("validation 有警告（HTML > structured）", table.validation.warnings.length > 0);

// ---- 页码/标题 ----
t("page", table.page, 5);
t("title", table.title, "8.绕组连同套管的长时感应耐压试验带局部放电试验");

// ---- 边界 ----
t("无 table_data → null", parsePopoTable({ content: "<table></table>", children: [] }), null);
t("null 输入 → null", parsePopoTable(null), null);

// ---- 汇总 ----
console.log(`\ntable-parse: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);