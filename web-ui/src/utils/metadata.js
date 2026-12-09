// ============================================================================
// 通用对查核心：领域无关的统一元数据标准 + 通用 key-value 匹配
// ----------------------------------------------------------------------------
// 设计原则：核心工具零领域知识。
//   - 元数据 applies_to = { [维度名]: 值 | 值[] | "通用" }，维度名任意（由领域数据定义）。
//   - 报告 subject     = { [维度名]: 值 | 值[] }（报告自声明主题）。
//   - 适用性 = 报告 subject 与 条款有效元数据 的通用 key-value 匹配（无打分、无领域词）。
// 本文件不含任何领域词；换领域（食品/药品/机械/电子…）
// 只需换数据（annotation.js 的维度名与取值 + 报告 subject），本核心工具不动。
// ============================================================================

// 单值匹配：相等 或 包含（双向，两侧均 ≥2 字）
// 包含关系用于吸收 LLM 自由文本的词表差异：条款标「变压器」vs 报告 subject「主变」
// 无法靠相等命中，但「主变压器」类表述常含「变压器」子串。预筛是粗筛，偏召回
// （假阳性由匹配 LLM 过滤；假阴性会让 LLM 根本看不到该条款，代价更高）。
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/utils/standardMatch.js

function singleValueMatch(v, s) {
  if (v === s) return true;
  if (typeof v === "string" && typeof s === "string" && v.length >= 2 && s.length >= 2) {
    return v.includes(s) || s.includes(v);
  }
  return false;
}

// 值匹配：条款值（标量/数组/"通用"）vs 报告值（标量/数组），取交集非空
// 「通用」通配：兼容字符串 "通用" 与数组 ["通用"] 两种 LLM 输出形式
function valueMatches(clauseVal, subjVal) {
  const a = Array.isArray(clauseVal) ? clauseVal : [clauseVal];
  const b = Array.isArray(subjVal) ? subjVal : [subjVal];
  if (a.some((v) => v === "通用")) return true;
  return a.some((v) => b.some((s) => singleValueMatch(v, s)));
}

// 通用匹配：对条款约束的每个维度，报告须匹配；"通用"=通配；报告缺该维度=不适用
export function isApplicable(appliesTo, subject) {
  for (const [dim, clauseVal] of Object.entries(appliesTo || {})) {
    if (clauseVal === "通用") continue;
    const subjVal = (subject || {})[dim];
    if (subjVal === undefined) return false;
    if (!valueMatches(clauseVal, subjVal)) return false;
  }
  return true;
}

// 值是否「通用」（通配）：字符串 "通用" 或全元素为 "通用" 的数组
function isGenericValue(v) {
  if (v === "通用") return true;
  if (Array.isArray(v)) return v.length > 0 && v.every((x) => x === "通用");
  return false;
}

// 三层继承合并（纯）：文档级 ← 章级 ← 条款级，下层覆盖上层同名维度
// 「通用」= 该层无约束，不覆盖上层（设备专章里被懒标「通用」的条款仍继承章级范围）
export function mergeAppliesTo(doc, ch, cl) {
  const out = {};
  const dims = new Set([
    ...Object.keys(doc || {}),
    ...Object.keys(ch || {}),
    ...Object.keys(cl || {}),
  ]);
  for (const dim of dims) {
    for (const tier of [cl, ch, doc]) {
      const v = tier ? tier[dim] : undefined;
      if (v === undefined || isGenericValue(v)) continue;
      out[dim] = v;
      break;
    }
  }
  return out;
}

// 适用依据：列出报告命中的维度值（人类可读）
export function applicabilityReason(appliesTo, subject) {
  const parts = [];
  for (const [dim, clauseVal] of Object.entries(appliesTo || {})) {
    if (clauseVal === "通用") continue;
    const subjVal = (subject || {})[dim];
    if (subjVal === undefined) continue;
    const a = Array.isArray(clauseVal) ? clauseVal : [clauseVal];
    const b = Array.isArray(subjVal) ? subjVal : [subjVal];
    const matched = a.filter((v) => b.includes(v));
    if (matched.length) parts.push(matched.join("/"));
  }
  return parts.length ? parts.join(" · ") : "通用";
}
