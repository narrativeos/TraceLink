// ============================================================================
// 表格结构分型（L2）：normalizeTable 结果 → 根本结构类型
// ----------------------------------------------------------------------------
// 与 tableNorm（维度解析）解耦：不关心具体维度词表（side/tap/phase/kv…），
// 只看"数据长什么样"的结构不变量，判定表格属于哪一类根本结构。
// 目的：让"是否用矩阵视图"由结构决定，而非由"恰好解析出哪些维度"的启发式决定
//       （后者对 RI-011 这类"有维度但 label 是行身份"的表会误判）。
//
// 类型（决定展示策略）：
//   scalar   —— ≤2 行，单值/少量值（如 末屏绝缘电阻 5.6GΩ）        → 列表/内联
//   embedded —— 值字符串内嵌多维（"A相74.8, B相73.7, C相75.1"）    → 列表
//   grid     —— 正交网格：label 是"测量类型"（种类少、高频重复），
//               维度构成正交交叉（直流电阻 侧×分接×相；变比 分接×测量量）→ 矩阵
//   record   —— 键值记录：每行是一个具名量，label 是行身份
//               （耐压 试验电压/频率/时间；RI-011 局放 电压×时间×相但 label 全唯一）→ 列表
//
// 纯代码、无 LLM 依赖；判据是经验阈值，对真实语料（36 项）全量验证。
// ============================================================================

// 值内嵌多维：值里出现 "A相/B相/C相" 且用逗号分隔多个子值（调压切换特性）
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/utils/tablePivot.js

const EMBEDDED_RE = /([A-C])\s*相/;
const COMMA_RE = /[,，]/;

// 网格判据阈值
const MAX_LABEL_KINDS = 4; // label 种类 ≤4 才视为"测量类型"（>4 更像行身份）
const MIN_LABEL_FREQ = 3; // 主导 label 至少重复 3 次（网格中同一测量量跨多格）

/**
 * 判定表格根本结构类型。
 * @param {ReturnType<import("./tableNorm.js").normalizeTable>} table normalizeTable 输出
 * @returns {"empty"|"scalar"|"embedded"|"grid"|"record"}
 */
export function classifyTable(table) {
  // 派生量（吸收比/极化指数）不参与结构判定——它们是比值，不是独立测量格
  const rows = (table?.rows || []).filter((r) => !r.derived);
  const n = rows.length;
  if (n === 0) return "empty";
  if (n <= 2) return "scalar";

  // 值内嵌多维：值字符串里塞了 "A相x, B相y, C相z"
  if (rows.some((r) => EMBEDDED_RE.test(r.valueStr || "") && COMMA_RE.test(r.valueStr || "")))
    return "embedded";

  // 结构不变量（基于非派生行）
  const labelFreq = {};
  const dimVals = {};
  rows.forEach((r) => {
    labelFreq[r.label] = (labelFreq[r.label] || 0) + 1;
    Object.entries(r.dims).forEach(([k, v]) => {
      if (!dimVals[k]) dimVals[k] = new Set();
      dimVals[k].add(v);
    });
  });
  const labelKinds = Object.keys(labelFreq).length;
  const maxLabelFreq = Math.max(...Object.values(labelFreq));
  const gridDimCount = Object.values(dimVals).filter((s) => s.size >= 2).length;

  // 正交网格判据（三者同时满足）：
  //   ① label 种类少（≤4）——是"测量类型"而非"行身份"
  //   ② 主导 label 高频重复（≥3）——同一测量量跨多格
  //   ③ 维度构成正交交叉：≥2 个基数≥2 的维度，或 1 个维度 + label 作另一轴（≥2 类）
  const hasCross = gridDimCount >= 2 || (gridDimCount === 1 && labelKinds >= 2);
  if (labelKinds <= MAX_LABEL_KINDS && maxLabelFreq >= MIN_LABEL_FREQ && hasCross) return "grid";

  return "record";
}
