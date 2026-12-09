// ============================================================================
// 表格归一化（L1，阶段②a 数据画像）：measured_values [{param, unit, value}] → 结构化表格
// ----------------------------------------------------------------------------
// 报告表格的全部维度信息（分接 × 相 × 时间点 × 侧 × 电压等级）编码在 param 自由
// 字符串里。本模块用规则词表把 param 拆成 label（测的是什么）+ dims（在哪/何时测）。
// 解析失败退化为 flat（dims 全空）——code 执行器不介入，保持现状行为，不劣化。
// 纯代码，无 LLM 依赖（LLM 兜底结构化留待数据出现规则覆盖不了的新格式时再加）。
// ============================================================================

// ---- 单位归一化（L3 比对前置）----
// base → 基准单位；factor → 换算到基准的乘数。无法识别 → null（该 check 不介入）
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/utils/tablePivot.js

const UNIT_TABLE = {
  "": { base: "", factor: 1 },
  "%": { base: "%", factor: 1 },
  "℃": { base: "℃", factor: 1 },
  "°C": { base: "℃", factor: 1 },
  Ω: { base: "Ω", factor: 1 },
  μΩ: { base: "Ω", factor: 1e-6 },
  mΩ: { base: "Ω", factor: 1e-3 },
  kΩ: { base: "Ω", factor: 1e3 },
  MΩ: { base: "Ω", factor: 1e6 },
  GΩ: { base: "Ω", factor: 1e9 },
  V: { base: "V", factor: 1 },
  mV: { base: "V", factor: 1e-3 },
  kV: { base: "V", factor: 1e3 },
  MV: { base: "V", factor: 1e6 },
  A: { base: "A", factor: 1 },
  mA: { base: "A", factor: 1e-3 },
  kA: { base: "A", factor: 1e3 },
  "mm²": { base: "mm²", factor: 1 },
  "cm²": { base: "mm²", factor: 100 },
  "μL/L": { base: "μL/L", factor: 1 },
  ppm: { base: "μL/L", factor: 1 },
  s: { base: "s", factor: 1 },
  min: { base: "s", factor: 60 },
};

/** 单位 → { base, factor }；无法识别返回 null。兼容 μ 的两种 Unicode 变体（U+03BC / U+00B5） */
export function normalizeUnit(unit) {
  const u = String(unit ?? "")
    .trim()
    .replace(/\u00B5/g, "\u03BC");
  return UNIT_TABLE[u] || null;
}

/** 值+单位 → 基准单位数值；单位无法识别或值非数值返回 null */
export function toBase(value, unit) {
  const n = typeof value === "number" ? value : parseFloat(value);
  const u = normalizeUnit(unit);
  if (!isFinite(n) || !u) return null;
  return { base: u.base, factor: u.factor, value: n * u.factor };
}

// ---- param 维度解析 ----
// 派生量标记：吸收比/极化指数（param 含 R60s/R15s 形式比值表达式）
const DERIVED_RE = /吸收比|极化指数/;
const RATIO_EXPR_RE = /R\s*\d+\s*(?:s|min)\s*\/\s*R?\s*\d+\s*(?:s|min)/gi;
const SIDE_RE = /(高压侧|低压侧|中压侧)/;
const TAP_RE = /分接\s*(\d+)|tap\s*(\d+)/i;
const TIME_RE = /(\d+)\s*(min|分钟|s|秒)/i;
const PHASE_PAIR_RE = /\b([A-C])[A-C]\s*\/\s*([a-c])[a-c]\b/; // AB/ab
const PHASE_LOW_RE = /\b([a-c])\s*-\s*([a-c])\b/; // a-b
const PHASE_SINGLE_RE = /\b([A-C])\s*(?:-\d+)?\b/; // A / A-0
// 位置式分接号：侧 + 数字 + 相（真实报告格式「高压侧 1 A-0」，分接号在侧与相之间）
// 仅在显式 TAP_RE（分接N/tapN）未命中时兜底，避免误伤其他数字
const TAP_POS_RE = /(高压侧|低压侧|中压侧)\s*(\d+)\s*(?:[A-C]\s*-?\d*|[a-c]\s*-\s*[a-c])/;
const KV_RE = /(\d+(?:\.\d+)?)\s*kV/i;

/**
 * 解析单个 param → { dims, label, derived }
 * dims: { side?, tap?, time?, phase?, kv? }（time 归一为 "15s"/"10min"）
 * label: 去掉维度 token 后剩余的「测的是什么」（如 "误差"、"额定变比"、"绝缘电阻"）
 */
export function parseParam(param) {
  const s = String(param || "").trim();
  const dims = {};
  const derived = DERIVED_RE.test(s);

  const side = s.match(SIDE_RE);
  if (side) dims.side = side[1];

  const tap = s.match(TAP_RE);
  if (tap) dims.tap = parseInt(tap[1] || tap[2], 10);
  else {
    // 位置式分接号兜底（「高压侧 1 A-0」→ tap=1）
    const tapPos = s.match(TAP_POS_RE);
    if (tapPos) dims.tap = parseInt(tapPos[2], 10);
  }

  // 时间点：派生量行（吸收比 R60s/R15s）不提取 time（避免双时间点歧义）
  if (!derived) {
    const time = s.match(TIME_RE);
    if (time) dims.time = time[1] + (/min|分钟/i.test(time[2]) ? "min" : "s");
  }

  const phasePair = s.match(PHASE_PAIR_RE);
  const phaseLow = s.match(PHASE_LOW_RE);
  const phaseSingle = s.match(PHASE_SINGLE_RE);
  if (phasePair) dims.phase = phasePair[0].replace(/\s/g, "");
  else if (phaseLow) dims.phase = phaseLow[0].replace(/\s/g, "");
  else if (phaseSingle) dims.phase = phaseSingle[1];

  const kv = s.match(KV_RE);
  if (kv) dims.kv = parseFloat(kv[1]);

  // label：依次去掉维度 token
  const label = s
    .replace(RATIO_EXPR_RE, "")
    .replace(SIDE_RE, "")
    .replace(TAP_RE, "")
    .replace(/\b\d+\s*(?:[A-C]\s*-?\d*|[a-c]\s*-\s*[a-c])\b/g, "") // 位置式分接号（侧已删）
    .replace(PHASE_PAIR_RE, "")
    .replace(PHASE_LOW_RE, "")
    .replace(/\b[A-C]\s*-\d+\b/g, "")
    .replace(TIME_RE, "")
    .replace(KV_RE, "")
    .replace(/[\s·、,，;；()（）:：]+/g, " ")
    .trim();

  return { dims, label, derived };
}

/**
 * 归一化整表。
 * @param {Array<{param, unit, value}>} measuredValues 报告项实测值（扁平数组）
 * @returns {{
 *   parse: "rule"|"flat",
 *   rows: Array<{raw, label, dims, value, valueStr, unit, derived}>,
 *   dims: Array<{key, values}>,   // 全部维度及取值（UI/完备性用）
 *   units: string[],              // 去重单位
 *   missing: string[]             // 值缺失（"/" 等）的 raw param
 * }}
 */
export function normalizeTable(measuredValues) {
  const rows = (Array.isArray(measuredValues) ? measuredValues : []).map((v) => {
    const { dims, label, derived } = parseParam(v.param);
    const valueStr = String(v.value ?? "").trim();
    const n = parseFloat(valueStr);
    return {
      raw: String(v.param || ""),
      label,
      dims,
      value: isFinite(n) ? n : null, // "/"、空、文本 → null（缺失）
      valueStr: valueStr === "" || valueStr === "/" ? null : valueStr,
      unit: v.unit || null,
      derived,
    };
  });

  // 维度汇总（保持插入序）
  const dimMap = new Map();
  rows.forEach((r) => {
    Object.entries(r.dims).forEach(([k, val]) => {
      if (!dimMap.has(k)) dimMap.set(k, new Set());
      dimMap.get(k).add(val);
    });
  });
  const dims = [...dimMap.entries()].map(([key, values]) => ({
    key,
    values: [...values].sort((a, b) =>
      typeof a === "number" && typeof b === "number" ? a - b : String(a).localeCompare(String(b))
    ),
  }));

  const units = [...new Set(rows.map((r) => r.unit).filter(Boolean))];
  const missing = rows.filter((r) => r.value === null).map((r) => r.raw);

  // 可解析行占比 ≥50% 视为 rule，否则 flat（flat = code 执行器不介入）
  const structured = rows.filter((r) => Object.keys(r.dims).length > 0 || r.derived).length;
  const parse = rows.length && structured * 2 >= rows.length ? "rule" : "flat";

  return { parse, rows, dims, units, missing };
}

/**
 * 按 { label, time? } 找行（派生比值 num/den 定位用）。
 * 精确 label 优先，其次 includes；time 指定时必须匹配 dims.time。
 */
export function findRow(rows, { label, time }) {
  const ok = (r) =>
    !r.derived &&
    (time ? r.dims.time === time : true) &&
    (label ? r.label === label || r.label.includes(label) : true);
  return (
    rows.find((r) => ok(r) && label && r.label === label && (time ? r.dims.time === time : true)) ||
    rows.find((r) => ok(r)) ||
    null
  );
}
