// ============================================================================
// 标准级适用性核验（Phase 2）
// ----------------------------------------------------------------------------
// 用标准级 scope_metadata（Phase 1 抽取）做粗粒度适用性判断，比条款级更快，
// 用于在跑完整匹配前门控整本标准（not_applicable → 跳过，省 LLM token）。
// 注意：判定依据是 scope_metadata（结构化）；scope_note（原始备注）仅供 UI 展示，不参与判定。
// 纯函数、无副作用、无 LLM（确定性判定），便于单测。
// 保守原则：仅在「明确不适用」时门控（设备不覆盖 / 电压明确超范围）；
// 不确定时放行，回退条款级匹配（门控是优化，非正确性要求）。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/utils/standardMatch.js

import { canonicalEquipmentTerm, normalizeAppliesTo } from "../data/annotation.js";

// 版本状态归一：吸收 TraceView 自由文本差异（"现行有效"/"现行" → "现行"）
// 用于门控排除废止标准（废止标准不应参与合规判定）
export function normalizeVersionStatus(v) {
  const s = String(v || "").trim();
  if (!s) return "未知";
  if (/废止|作废|deprecated|repealed|abolished/i.test(s)) return "废止";
  if (/即将实施|待实施|upcoming|forthcoming/i.test(s)) return "即将实施";
  if (/现行|有效|current|active|in\s*force/i.test(s)) return "现行";
  return "未知";
}

// 电压范围解析：从 "750kV及以下" / "10kV～500kV" / "110kV" 提取 [min, max]（kV）
// 只认带 "kv" 后缀的数字（报告变比 "(110±8×1.25%)/10.5" 无 kv → 返回 null，不阻塞）
function parseVoltageRange(s) {
  if (!s) return null;
  const t = String(s)
    .toLowerCase()
    .replace(/[\uFF01-\uFF5E]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0));
  const nums = [...t.matchAll(/(\d+(?:\.\d+)?)\s*kv/g)].map((m) => parseFloat(m[1]));
  if (!nums.length) return null;
  const below = /及以下|以下/.test(t);
  const above = /及以上|以上/.test(t);
  if (nums.length >= 2) return { min: Math.min(...nums), max: Math.max(...nums) };
  const v = nums[0];
  if (below) return { min: 0, max: v };
  if (above) return { min: v, max: Infinity };
  return { min: v, max: v }; // 单值：精确等级
}

// 报告电压 vs 标准电压范围：有交集=适用；明确无交集=不适用；任一侧无法解析=不阻塞
function voltageCheck(reportVoltage, stdVoltageClass) {
  const range = parseVoltageRange(stdVoltageClass);
  if (!range) return { ok: true, reason: null };
  const rv = parseVoltageRange(reportVoltage);
  if (!rv) return { ok: true, reason: null };
  if (rv.max < range.min || rv.min > range.max) {
    const fmt = (a, b) => (a === b ? `${a}` : `${a}~${b === Infinity ? "∞" : b}`);
    return {
      ok: false,
      reason: `报告电压 ${fmt(rv.min, rv.max)}kV 超出标准范围 ${fmt(range.min, range.max)}kV`,
    };
  }
  return { ok: true, reason: null };
}

// 上位设备类别词（非具体设备类型）：covers 含此类词时标准覆盖范围广，
// 设备维度放行（不门控），交由条款级匹配精确判定（避免把「电气设备」误判为不覆盖「变压器」）
const GENERAL_EQUIPMENT = /电气设备|输变电设备|电气装置|电力设备|变电设备|一次设备|交接试验/;

// 设备覆盖：报告设备 vs 标准 covers（归一后相等 / 双向包含，≥2 字）
function equipmentCoverage(covers, subjectEquipment) {
  // 「通用」通配：仅当它是唯一 cover（整本通用）时放行；covers 同时含具体概念时忽略「通用」
  // （LLM 可能把「通用」用作概念树根节点，混入专标 covers 会击穿设备门控），继续设备匹配
  const specificCovers = (covers || []).filter((c) => c !== "通用");
  if (!specificCovers.length) {
    return { status: "pass", matched: [], reason: "标准整本通用" };
  }
  // 上位类别词：标准覆盖范围广，设备维度放行（保守，不门控）
  if (specificCovers.some((c) => GENERAL_EQUIPMENT.test(String(c)))) {
    return {
      status: "pass",
      matched: [],
      reason: "标准覆盖通用设备类别（" + specificCovers.join("/") + "），设备维度放行",
    };
  }
  const canonCovers = [...new Set(specificCovers.map(canonicalEquipmentTerm))];
  const matched = [];
  for (const eq of subjectEquipment) {
    const ce = canonicalEquipmentTerm(eq);
    if (
      canonCovers.some(
        (c) => c === ce || (c.length >= 2 && ce.length >= 2 && (c.includes(ce) || ce.includes(c)))
      )
    ) {
      if (!matched.includes(ce)) matched.push(ce);
    }
  }
  if (!matched.length) {
    const subj = [...new Set(subjectEquipment.map(canonicalEquipmentTerm))].join("/");
    return {
      status: "fail",
      matched: [],
      reason: `标准覆盖 ${canonCovers.join("/")}，不含报告设备 ${subj}`,
    };
  }
  return { status: "pass", matched, reason: `设备命中 ${matched.join("/")}` };
}

// 标准级适用性核验（确定性，无 LLM）
// 返回 { verdict: "applies"|"not_applicable", reasons[], confidence, gated, dimension }
//   gated=false 表示未做门控（无 scope_metadata），调用方应照常走条款级匹配
//   dimension 表示 not_applicable 的判定维度（"version"/"equipment"/"voltage"），供 LLM 兜底区分（仅设备维度可复核）
export function checkStandardApplicability(standard, report) {
  // 0. 版本状态（最高优先级）：废止标准不参与合规判定（即使无 scope_metadata 也排除）
  const version = normalizeVersionStatus(standard?.version_status);
  if (version === "废止") {
    return {
      verdict: "not_applicable",
      reasons: ["标准已废止（" + (standard.version_status || "废止") + "），不参与判定"],
      confidence: "high",
      gated: true,
      dimension: "version",
    };
  }
  const scope = standard?.scope_metadata;
  if (!scope) {
    return {
      verdict: "applies",
      reasons: ["无 scope_metadata，跳过标准级门控"],
      confidence: "low",
      gated: false,
      dimension: null,
    };
  }
  const subject = normalizeAppliesTo(report?.subject || {});
  const raw = subject["适用对象"];
  const subjectEquipment = (Array.isArray(raw) ? raw : raw ? [raw] : [])
    .map(String)
    .filter(Boolean);
  const reasons = [];

  // 1. 设备覆盖（主信号，硬门控）
  const eq = equipmentCoverage(scope.covers, subjectEquipment);
  if (eq.status === "fail") {
    return {
      verdict: "not_applicable",
      reasons: [eq.reason],
      confidence: "high",
      gated: true,
      dimension: "equipment",
    };
  }
  reasons.push(eq.reason);

  // 2. 电压等级（次信号，best-effort，解析失败不阻塞）
  const volt = voltageCheck(report?.voltage_class, scope.voltage_class);
  if (!volt.ok) {
    return {
      verdict: "not_applicable",
      reasons: [...reasons, volt.reason],
      confidence: "medium",
      gated: true,
      dimension: "voltage",
    };
  }

  return { verdict: "applies", reasons, confidence: "high", gated: true, dimension: null };
}

// 注：原 Phase 3「章节级收窄」(getExcludedChapterIds) 已移除——它依赖前端概念克隆
// (conceptCandidates.js equipmentRelated)，且无生产调用方（死代码）。概念匹配逻辑
// 统一收敛到 Rust（alignment/ontology_index.rs + candidates/concepts.rs）。
// 若未来需要章节级收窄，应在 Rust 侧实现（单一事实来源）。
