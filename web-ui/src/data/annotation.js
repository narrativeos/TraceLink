// ============================================================================
// 领域数据：电气交接试验（统一元数据标注）
// ----------------------------------------------------------------------------
// 这是「通用对查工具」的领域适配层。核心工具（src/utils/metadata.js）领域无关，
// 只认 key-value；本文件定义电气领域的维度名与取值：
//   设备类型：变压器 电抗器 互感器 断路器 开关设备 组合电器 套管 绝缘子 电力电缆
//             电容器 避雷器 接地装置 母线 电机 发电机 二次回路 绝缘油 架空线路
//             配电装置 低压电器 电除尘器 串联补偿 接地电阻器 输电线路 通用
//   设备型式：油浸式 干式 气体绝缘 真空 六氟化硫 交联聚乙烯 通用
// 结构：APPLIES_TO[standard_id] = { document, chapters, nullChapter, clauses }
//   - document：文档级（整本标准的主题）
//   - chapters：章级（按 chapter_id 覆盖）
//   - nullChapter：无章条款（如 6.1.x）的兜底
//   - clauses：条款级显式标注（可选，最高优先级）
// 换领域（食品/药品/机械…）：改本文件的维度名与取值 + 报告 subject，核心工具不动。
// ============================================================================

import { deriveChapterId } from "../utils/clauseOrder.js";

const norm = (s) => (s || "").replace(/\s+/g, "");

// 条款级 设备型式 派生（领域特定规则）：内容含「油浸式」/「干式」时标注，否则继承上级
export function deriveClauseForm(clause) {
  const t = norm(clause.content || "") + norm(clause.title || "");
  const hasOil = /油浸式/.test(t);
  const hasDry = /干式/.test(t);
  if (hasOil && !hasDry) return { 设备型式: "油浸式" };
  if (hasDry && !hasOil) return { 设备型式: "干式" };
  return {};
}

// 动态标注表：导入标准时由 syncStandardIndex 按条款 applies_to 注册（无内置静态条目）
export const APPLIES_TO = {};

// ============================================================================
// 适用对象归一化：LLM 自由文本词表差异吸收
// ----------------------------------------------------------------------------
// 条款标「电力变压器/油浸式变压器」、报告 subject「主变」——字符串相等/包含都
// 命中不了（「主变」是「主变压器」缩写，不含「变压器」子串）。归一到规范基础词
// 后两侧可比。规则按「长词优先」排列（接地电阻器 先于 接地；发电机 先于 电机）。
// 无规则命中时原样返回，交给 metadata 的包含匹配兜底。
// ============================================================================
const EQUIPMENT_CANON = [
  [/主变|变压器/, "变压器"],
  [/电抗器/, "电抗器"],
  [/互感器/, "互感器"],
  [/组合电器/, "组合电器"],
  [/断路器/, "断路器"],
  [/套管/, "套管"],
  [/绝缘子/, "绝缘子"],
  [/电缆/, "电力电缆"],
  [/电容器/, "电容器"],
  [/避雷器/, "避雷器"],
  [/接地电阻器/, "接地电阻器"],
  [/接地/, "接地装置"],
  [/发电机/, "发电机"],
  [/电机|电动机/, "电机"],
  [/二次回路/, "二次回路"],
  [/绝缘油/, "绝缘油"],
  [/架空/, "架空线路"],
  [/电除尘/, "电除尘器"],
  [/配电/, "配电装置"],
  [/低压电器/, "低压电器"],
];

// 单值归一：自由文本 → 规范基础词（"通用" 与非设备词原样返回）
export function canonicalEquipmentTerm(v) {
  if (v === "通用") return "通用";
  const s = String(v || "");
  for (const [re, canon] of EQUIPMENT_CANON) if (re.test(s)) return canon;
  return s;
}

// 归一化 applies_to / subject 对象的所有维度值（标量/数组），非设备词原样通过
export function normalizeAppliesToValues(obj) {
  if (!obj || typeof obj !== "object") return obj;
  const out = {};
  for (const [dim, val] of Object.entries(obj)) {
    out[dim] = Array.isArray(val) ? val.map(canonicalEquipmentTerm) : canonicalEquipmentTerm(val);
  }
  return out;
}

// ============================================================================
// applies_to 完整归一：维度名 + 值（设备词）。匹配前对 applies_to / subject 统一调用
// ----------------------------------------------------------------------------
// 维度名归一（修 LLM 标注不一致）：
//   - legacy「设备类型」→「适用对象」（同一概念，报告 subject 用「适用对象」）
//   - 丢弃「设备型式」（油浸式/干式）：报告 subject 无此维度，保留会造成假阴性
//   - 丢弃 null/undefined 维度（标注失败残留，如 {设备型式:null}）
// ============================================================================
function normalizeAppliesToDimensions(at) {
  const out = {};
  for (const [dim, val] of Object.entries(at || {})) {
    if (val === null || val === undefined) continue;
    if (dim === "设备型式") continue;
    const newDim = dim === "设备类型" ? "适用对象" : dim;
    if (out[newDim] === undefined) {
      out[newDim] = val;
      continue;
    }
    const a = Array.isArray(out[newDim]) ? out[newDim] : [out[newDim]];
    const b = Array.isArray(val) ? val : [val];
    out[newDim] = [...new Set([...a, ...b])];
  }
  return out;
}

export function normalizeAppliesTo(at) {
  if (!at || typeof at !== "object") return at;
  return normalizeAppliesToValues(normalizeAppliesToDimensions(at));
}

// 章标题含的设备词（标题兜底推导用）：「17 电力电缆线路」→「电力电缆」；无设备词→null
export function equipmentFromTitle(title) {
  const t = norm(title);
  if (!t) return null;
  for (const [re, canon] of EQUIPMENT_CANON) if (re.test(t)) return canon;
  return null;
}

// 章标题含的所有设备词（去重）：「变压器和电抗器」→["变压器","电抗器"]；无设备词→[]
// 用于章节级收窄：判断章节是否覆盖报告设备（需全部匹配词，非仅首个）
export function equipmentTermsFromTitle(title) {
  const t = norm(title);
  if (!t) return [];
  const found = new Set();
  for (const [re, canon] of EQUIPMENT_CANON) if (re.test(t)) found.add(canon);
  return [...found];
}

// ============================================================================
// 相关设备组（同组设备视为相关，收窄时不互相排除，避免误删相关章节造成假阴性）
// 例：变压器/电抗器（电抗设备，常同范围）；断路器/组合电器（开关设备）
// 单一来源：章节级收窄（getExcludedChapterIds / getDeclaredChapterExclusions）共用，
// 消除此前在两处 utils 的重复定义（P4c 章节级统一适配）。
// ============================================================================
export const EQUIPMENT_GROUPS = [new Set(["变压器", "电抗器"]), new Set(["断路器", "组合电器"])];

// 两设备词是否相关（同组或相同）：硬编码相关组（概念树兄弟关系兜底，见 equipmentRelated）
export function isRelatedEquipment(a, b) {
  if (a === b) return true;
  return EQUIPMENT_GROUPS.some((g) => g.has(a) && g.has(b));
}

// ============================================================================
// 章级适用对象推导（纯代码，无 LLM）
// ----------------------------------------------------------------------------
// 章号从 clause_id 反推（deriveChapterId，可靠；存储 chapter_id 可能损坏）。
// 两路推导，取并（路1 优先）：
//   1. 条款标注聚合：该章具体「适用对象」标注 ≥3 条且众数占比 ≥60% → 采纳众数
//   2. 标题兜底：未推导出的章，若章标题含设备词 → 从标题推导（抓稀疏标注的专章）
// 设备专章里被懒标「通用」/未标注的条款，经三层合并继承章级范围（防对无关设备放行）。
// ============================================================================
export function deriveChapterScope(clauses) {
  const byChapter = {};
  const chapterTitleVotes = {}; // chapter_id → { 标题: 次数 }（众数投票，抗 -2 重复条款标题错配污染）
  const chapterHeadingTitle = {}; // chapter_id → 章标题条款的标题（权威，优先于投票）
  for (const c of clauses || []) {
    const ch = deriveChapterId(c.clause_id);
    if (!ch) continue;
    if (c.chapter_title) {
      const votes = (chapterTitleVotes[ch] = chapterTitleVotes[ch] || {});
      votes[c.chapter_title] = (votes[c.chapter_title] || 0) + 1;
      // 章标题条款：clause_id 去重号后 == 章号（如 "10"、"11"、"10-2"）→ 其标题最权威
      if (String(c.clause_id).replace(/-\d+$/, "") === ch)
        chapterHeadingTitle[ch] = c.chapter_title;
    }
    const v = (c.applies_to || {})["适用对象"];
    if (!v || v === "通用") continue;
    const vals = (Array.isArray(v) ? v : [v]).filter((x) => x && x !== "通用");
    if (!vals.length) continue;
    (byChapter[ch] = byChapter[ch] || []).push(...vals);
  }
  const out = {};
  // 路1：条款标注聚合
  for (const [ch, vals] of Object.entries(byChapter)) {
    const freq = {};
    vals.forEach((v) => {
      freq[v] = (freq[v] || 0) + 1;
    });
    const [top, topCount] = Object.entries(freq).sort((a, b) => b[1] - a[1])[0];
    if (vals.length >= 3 && topCount / vals.length >= 0.6) out[ch] = { 适用对象: [top] };
  }
  // 路2：标题兜底（未推导出的章，章标题条款优先，否则众数标题；含设备词则推导）
  for (const [ch, votes] of Object.entries(chapterTitleVotes)) {
    if (out[ch]) continue;
    const topTitle =
      chapterHeadingTitle[ch] || Object.entries(votes).sort((a, b) => b[1] - a[1])[0][0];
    const canon = equipmentFromTitle(topTitle);
    if (canon) out[ch] = { 适用对象: [canon] };
  }
  return out;
}
