// ============================================================================
// 表格结构分型（L2）测试
// ----------------------------------------------------------------------------
// 验证 classifyTable 按「结构不变量」把表格分为 scalar/embedded/grid/record，
// 且与 pivotTable 联动：只有 grid 才透视成矩阵。
// 夹具取自真实报告（洛口主变）各结构类型的代表项。
// ============================================================================
import { normalizeTable } from "../src/utils/tableNorm.js";
import { classifyTable } from "../src/utils/tableType.js";
import { pivotTable } from "../src/utils/tablePivot.js";

let pass = 0, fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++; else { fail++; console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`); }
}
const typeOf = (mv) => classifyTable(normalizeTable(mv));

// ---- grid：正交网格（label 是测量类型，维度正交交叉）----
const ri001 = [];
for (let i = 1; i <= 4; i++)
  for (const ph of ["A", "B", "C"]) ri001.push({ param: `高压侧 分接${i} ${ph}-0`, unit: "Ω", value: "0.35" });
t("RI-001 直流电阻（侧×分接×相）→ grid", typeOf(ri001), "grid");

const ri002 = [
  { param: "分接1 额定变比", unit: null, value: "11.524" },
  { param: "分接1 AB/ab误差", unit: "%", value: "0.11" },
  { param: "分接1 BC/bc误差", unit: "%", value: "0.14" },
  { param: "分接2 额定变比", unit: null, value: "11.393" },
  { param: "分接2 AB/ab误差", unit: "%", value: "0.19" },
  { param: "分接2 BC/bc误差", unit: "%", value: "0.22" }
];
t("RI-002 变比（分接×测量量，2 类 label）→ grid", typeOf(ri002), "grid");

// ---- record：键值记录（label 是行身份，无正交交叉）----
const ri009 = [
  { param: "出厂耐压值", unit: "kV", value: "140" },
  { param: "试验电压", unit: "kV", value: "112" },
  { param: "试验频率", unit: "Hz", value: "95.05" },
  { param: "试验时间", unit: "s", value: "60" }
];
t("RI-009 交流耐压（4 具名量，无维度）→ record", typeOf(ri009), "record");

const ri007 = [
  { param: "高压对低压及地", unit: "%", value: "0.210" },
  { param: "低压对高压及地", unit: "%", value: "0.267" },
  { param: "高压、低压对地", unit: "%", value: "0.286" },
  { param: "20℃实测值 高压对低压及地", unit: "%", value: "0.221" },
  { param: "20℃实测值 低压对高压及地", unit: "%", value: "0.281" },
  { param: "20℃实测值 高压、低压对地", unit: "%", value: "0.301" }
];
t("RI-007 介损（6 具名量）→ record", typeOf(ri007), "record");

// RI-011 长时感应耐压+局放：有 time×phase 维度，但 label 全唯一（混入电压等级）
// → label 是行身份而非测量类型 → record（关键：不被误判为 grid）
const ri011 = [
  { param: "1.5Um/√3 0min 高压侧局放 A", unit: "pC", value: "39.9" },
  { param: "1.5Um/√3 0min 高压侧局放 B", unit: "pC", value: "21.24" },
  { param: "1.5Um/√3 0min 高压侧局放 C", unit: "pC", value: "25.25" },
  { param: "1.5Um/√3 5min 高压侧局放 A", unit: "pC", value: "41.6" },
  { param: "1.5Um/√3 5min 高压侧局放 B", unit: "pC", value: "21.63" },
  { param: "1.5Um/√3 5min 高压侧局放 C", unit: "pC", value: "22.21" },
  { param: "1.5Um/√3 10min 高压侧局放 A", unit: "pC", value: "35.8" },
  { param: "1.5Um/√3 10min 高压侧局放 B", unit: "pC", value: "20.91" },
  { param: "1.5Um/√3 10min 高压侧局放 C", unit: "pC", value: "24.38" },
  { param: "1.1Um/√3 5min 高压侧局放 A", unit: "pC", value: "27.9" },
  { param: "1.1Um/√3 5min 高压侧局放 B", unit: "pC", value: "38.1" },
  { param: "1.1Um/√3 5min 高压侧局放 C", unit: "pC", value: "20.51" },
  { param: "试验频率 A", unit: "HZ", value: "178" },
  { param: "试验频率 B", unit: "HZ", value: "166" },
  { param: "试验环境温度", unit: "℃", value: "18" }
];
t("RI-011 局放（有维度但 label 全唯一）→ record（非 grid）", typeOf(ri011), "record");

// 含派生量的绝缘电阻：派生行剔除后仅 1 类 label × 1 维度 → record
const ri003 = [
  { param: "绝缘电阻15s", unit: "GΩ", value: "11.34" },
  { param: "绝缘电阻60s", unit: "GΩ", value: "16.80" },
  { param: "绝缘电阻10min", unit: "GΩ", value: "/" },
  { param: "吸收比R60s/R15s", unit: null, value: "1.48" },
  { param: "极化指数R10min/R1min", unit: null, value: "/" }
];
t("RI-003 绝缘电阻（含派生量）→ record", typeOf(ri003), "record");

// ---- scalar：≤2 值 ----
t("RI-014 末屏绝缘电阻（单值）→ scalar", typeOf([{ param: "绝缘电阻", unit: "GΩ", value: "5.6" }]), "scalar");
t("两值 → scalar", typeOf([{ param: "甲", unit: null, value: "1" }, { param: "乙", unit: null, value: "2" }]), "scalar");

// ---- embedded：值字符串内嵌 A/B/C ----
const ri021 = [
  { param: "过渡时间", unit: "ms", value: "A相74.8, B相73.7, C相75.1" },
  { param: "过渡电阻", unit: "Ω", value: "A相2.45, B相2.48, C相2.47" },
  { param: "起跳同期", unit: "ms", value: "0.7" },
  { param: "过渡同期", unit: "ms", value: "1.4" }
];
t("RI-021 调压切换（值内嵌 A/B/C）→ embedded", typeOf(ri021), "embedded");

// ---- empty ----
t("空表 → empty", typeOf([]), "empty");

// ---- 与 pivotTable 联动：只有 grid 才透视 ----
t("grid（RI-001）→ pivotTable 非 null", pivotTable(ri001) !== null, true);
t("grid（RI-002）→ pivotTable 非 null", pivotTable(ri002) !== null, true);
t("record（RI-009）→ pivotTable null", pivotTable(ri009), null);
t("record（RI-011）→ pivotTable null", pivotTable(ri011), null);
t("record（RI-003）→ pivotTable null", pivotTable(ri003), null);
t("scalar → pivotTable null", pivotTable([{ param: "绝缘电阻", unit: "GΩ", value: "5.6" }]), null);
t("embedded（RI-021）→ pivotTable null", pivotTable(ri021), null);

// ---- 汇总 ----
console.log(`\ntable-type: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
