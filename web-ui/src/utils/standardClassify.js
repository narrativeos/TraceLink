// ============================================================================
// 标准分类分级（纯函数）：从 standard_no 前缀解析类别 + 性质
// ----------------------------------------------------------------------------
// 数据全部来自导入后标准的元数据（standard_no + nature），用于标准库的
// 分类分级浏览（分组 / 筛选 / 卡片 chip）。展示层用，非对齐核心计算
// （区别于 alignment/prompts.rs 的 norm_standard_no —— 那个用于匹配召回）。
//
// 类别：国标 / 电力行标 / 机械行标 / 石化行标 / 化工行标 / 地方标准 / 团体标准 / 企业标准 / 其他
// 性质：强制性 / 推荐性 / 指导性技术文件（优先 nature 字段，回退 standard_no 前缀）
// ============================================================================

// 类别（展示顺序：国标 → 行标 → 地标 → 团标 → 企标 → 其他）
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/StandardsListView.jsx

export const CATEGORIES = [
  "国家标准",
  "电力行业标准",
  "机械行业标准",
  "石化行业标准",
  "化工行业标准",
  "地方标准",
  "团体标准",
  "企业标准",
  "其他",
];

// 前缀 → 类别 + 前缀推断的性质。
// 顺序敏感：带 /T 的推荐性前缀必须先于不带 /T 的强制性前缀匹配
// （如 "GB/T" 先于 "GB"），否则 "GB/T 24001" 会被 "GB" 误判为强制性。
const PREFIX_RULES = [
  { prefix: "GB/T", category: "国家标准", grade: "推荐性" },
  { prefix: "GB/Z", category: "国家标准", grade: "指导性技术文件" },
  { prefix: "GB", category: "国家标准", grade: "强制性" },
  { prefix: "DL/T", category: "电力行业标准", grade: "推荐性" },
  { prefix: "DL", category: "电力行业标准", grade: "强制性" },
  { prefix: "JB/T", category: "机械行业标准", grade: "推荐性" },
  { prefix: "JB", category: "机械行业标准", grade: "强制性" },
  { prefix: "SH/T", category: "石化行业标准", grade: "推荐性" },
  { prefix: "SH", category: "石化行业标准", grade: "强制性" },
  { prefix: "HG/T", category: "化工行业标准", grade: "推荐性" },
  { prefix: "HG", category: "化工行业标准", grade: "强制性" },
  { prefix: "DB", category: "地方标准", grade: null },
  { prefix: "T/", category: "团体标准", grade: null },
  { prefix: "Q/", category: "企业标准", grade: null },
];

/**
 * 从标准编号解析类别 + 性质。
 * @param {string} standardNo 标准编号（如 "GB/T 24001-2016"）
 * @param {string|null} nature 元数据性质（LLM 提取，"强制性"/"推荐性"），优先于前缀推断
 * @returns {{category: string, grade: string|null}}
 */
export function classifyStandardNo(standardNo, nature) {
  const no = (standardNo || "").trim().toUpperCase();
  let category = "其他";
  let gradeFromNo = null;
  for (const { prefix, category: cat, grade } of PREFIX_RULES) {
    if (no.startsWith(prefix)) {
      category = cat;
      gradeFromNo = grade;
      break;
    }
  }
  // 性质：优先元数据 nature（LLM 提取，更准），回退前缀推断
  const grade = nature || gradeFromNo || null;
  return { category, grade };
}
