// ============================================================================
// 表格透视（展示层）：measured_values [{param, unit, value}] → 二维矩阵视图
// ----------------------------------------------------------------------------
// 报告原表是二维矩阵（如直流电阻：分接 × 相），导入时被压平为一维数组、维度
// 编码在 param 字符串里。本模块把 normalizeTable 的结果重新透视回矩阵供 UI
// 展示，与 PDF 原表同构、便于逐格对照。
// 纯展示函数：不改数据模型、不参与判定；任一条件不满足返回 null（调用方
// 回退单行列表展示，保持现状行为，不劣化）。
//
// 是否透视由「结构分型」决定（tableType.classifyTable）：只有正交网格（grid）
// 才透视成矩阵；scalar/record/embedded 一律回退列表。分型基于结构不变量
// （label 种类/频次、维度正交交叉），与具体维度词表解耦。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/MeasuredTable.jsx, src/components/PrintReportSections.jsx

import { normalizeTable } from "./tableNorm.js";
import { classifyTable } from "./tableType.js";

// 维度角色优先级（并列时决胜）：phase 最宜作列，tap 作行，side 作分组
const DIM_PRIORITY = { phase: 0, tap: 1, time: 2, side: 3, kv: 4 };
// 行维度表头文案
const ROW_DIM_LABEL = { tap: "分接", side: "侧", time: "时间点", phase: "相", kv: "电压等级" };

const dimLabel = (dimKey, v) => (dimKey === "tap" ? `分接${v}` : String(v));

/**
 * 把实测值扁平数组透视为矩阵。
 * @param {Array<{param, unit, value}|string>} measuredValues 报告项实测值
 * @returns {null | {
 *   label: string,                 // 全行共同 label（如 "直流电阻"，可为空）
 *   rowDim: {key, label} | null,   // 行维度（表头文案，如 "分接"）
 *   groups: Array<{
 *     key: string | null,          // 分组维度值（如 "高压侧"）；无分组维度时 null
 *     unit: string | null,         // 组内唯一单位（混合/缺失为 null）
 *     columns: string[],           // 列维度值（展示文案，已排序）
 *     rows: Array<{ key: string | null, cells: Object<string, string|null> }>
 *   }>
 * }}
 */
export function pivotTable(measuredValues) {
  const values = Array.isArray(measuredValues) ? measuredValues : [];
  // 前置守卫：样本太少不值得透视；含非对象条目（字符串等）→ 回退列表
  if (values.length < 4) return null;
  if (values.some((v) => typeof v !== "object" || v === null)) return null;

  const table = normalizeTable(values);
  // 结构分型（L2）：只有正交网格才透视；scalar/record/embedded 回退列表
  if (classifyTable(table) !== "grid") return null;
  if (table.rows.some((r) => r.derived)) return null; // 派生量（吸收比等）不入矩阵（双保险）

  // label 语义分两类（区分表格类型决定列如何命名）：
  //   Type A（同 label，如直流电阻）：label 进分组头，列头 = 列维度值（A/B/C）
  //   Type B（混合 label，如 RI-002 变比）：label 参与列槽位——
  //     有列维度值 → 列头 = 维度值+label（"AB/ab误差"）；无列维度值 → 列头 = label（"额定变比"）
  const labels = new Set(table.rows.map((r) => r.label));
  const sameLabel = labels.size <= 1;
  const commonLabel = sameLabel ? [...labels][0] || "" : "";

  // ---- 维度角色分配：列 = phase（或取值最多的维度），组 = side（或取值最少的维度），行 = tap（或剩余）----
  const dimKeys = table.dims.map((d) => d.key);
  if (dimKeys.length < 2) return null;
  const countOf = (k) => table.dims.find((d) => d.key === k).values.length;
  const prio = (k) => DIM_PRIORITY[k] ?? 9;
  const byCountDesc = (a, b) => countOf(b) - countOf(a) || prio(a) - prio(b);
  const byCountAsc = (a, b) => countOf(a) - countOf(b) || prio(a) - prio(b);

  const colDim = dimKeys.includes("phase") ? "phase" : [...dimKeys].sort(byCountDesc)[0];
  const rest1 = dimKeys.filter((k) => k !== colDim);
  let groupDim = null;
  let rowDim = null;
  if (rest1.length === 1) {
    // 两维表：tap 作行（无分组），其余维度作分组（每组一行）
    if (rest1[0] === "tap") rowDim = "tap";
    else groupDim = rest1[0];
  } else {
    groupDim = rest1.includes("side") ? "side" : [...rest1].sort(byCountAsc)[0];
    const rest2 = rest1.filter((k) => k !== groupDim);
    rowDim = rest2.includes("tap") ? "tap" : [...rest2].sort(byCountDesc)[0];
  }

  // ---- 列槽位：Type A = 列维度值；Type B = 列维度值+label，行缺列维度值时退化为 label ----
  const slotOf = (r) => {
    const dv = r.dims[colDim];
    if (dv !== undefined) {
      const base = dimLabel(colDim, dv);
      return sameLabel ? base : base + (r.label || "");
    }
    return !sameLabel && r.label ? r.label : null;
  };

  // ---- 组装分组 × 行 × 列（同格冲突 / 行无法定位列 → 放弃透视）----
  const slotOrder = []; // 列槽位全局首现顺序（与 PDF 行序一致，如 额定变比 → AB/ab误差 → …）
  const slotSeen = new Set();
  const groupsMap = new Map(); // gk -> { unitSet, unitRows, totalRows, rows:Map<rk,{cells}> }
  for (const r of table.rows) {
    const slot = slotOf(r);
    if (slot === null) return null; // 该行无列维度值且无 label 兜底，无法入矩阵
    if (!slotSeen.has(slot)) {
      slotSeen.add(slot);
      slotOrder.push(slot);
    }
    const gk = groupDim ? (r.dims[groupDim] ?? null) : null;
    const rk = rowDim ? (r.dims[rowDim] ?? null) : null;
    if (!groupsMap.has(gk))
      groupsMap.set(gk, { unitSet: new Set(), unitRows: 0, totalRows: 0, rows: new Map() });
    const g = groupsMap.get(gk);
    g.totalRows++;
    if (r.unit) {
      g.unitSet.add(r.unit);
      g.unitRows++;
    }
    const rkKey = String(rk);
    if (!g.rows.has(rkKey))
      g.rows.set(rkKey, { key: rk === null ? null : dimLabel(rowDim, rk), cells: {} });
    const row = g.rows.get(rkKey);
    if (Object.prototype.hasOwnProperty.call(row.cells, slot)) return null; // 同格冲突
    row.cells[slot] = r.valueStr; // null = 缺失（"/"）
  }

  // ---- 收尾：列按首现序 + 缺失列补 null + 单位归并 + 规模守卫 ----
  const groups = [...groupsMap.entries()].map(([key, g]) => {
    const columns = slotOrder.filter((c) =>
      [...g.rows.values()].some((r) => Object.prototype.hasOwnProperty.call(r.cells, c))
    );
    const rows = [...g.rows.values()].map((r) => {
      const cells = {};
      for (const c of columns) cells[c] = r.cells[c] === undefined ? null : r.cells[c];
      return { key: r.key, cells };
    });
    return {
      key: key === null ? null : String(key),
      // 单位仅在组内全部行一致时展示（Type B 额定变比无单位 → 不展示，避免误导）
      unit: g.unitSet.size === 1 && g.unitRows === g.totalRows ? [...g.unitSet][0] : null,
      columns,
      rows,
    };
  });
  if (groups.length > 8) return null;
  if (groups.some((g) => g.columns.length < 2 || g.columns.length > 12)) return null;

  return {
    label: commonLabel,
    rowDim: rowDim ? { key: rowDim, label: ROW_DIM_LABEL[rowDim] || rowDim } : null,
    groups,
  };
}
