// ============================================================================
// 标准分类分级纯函数单测（src/utils/standardClassify.js）
// 覆盖：前缀→类别、/T 推荐性 vs 无 /T 强制性、nature 优先、边界
// ============================================================================
import { classifyStandardNo, CATEGORIES } from "../src/utils/standardClassify.js";

let pass = 0,
  fail = 0;
function t(name, cond) {
  if (cond) pass++;
  else {
    fail++;
    console.log("  ✗ FAIL:", name);
  }
}

console.log("== 类别解析（standard_no 前缀）==");
t(
  "GB → 国标·强制",
  classifyStandardNo("GB 50150-2016", null).category === "国家标准" &&
    classifyStandardNo("GB 50150-2016", null).grade === "强制性"
);
t(
  "GB/T → 国标·推荐",
  classifyStandardNo("GB/T 24001-2016", null).category === "国家标准" &&
    classifyStandardNo("GB/T 24001-2016", null).grade === "推荐性"
);
t("DL/T → 电力行标·推荐", classifyStandardNo("DL/T 596-2021", null).category === "电力行业标准");
t("DL → 电力行标·强制", classifyStandardNo("DL 408-1991", null).grade === "强制性");
t("JB/T → 机械行标", classifyStandardNo("JB/T 50001-2019", null).category === "机械行业标准");
t("SH/T → 石化行标", classifyStandardNo("SH/T 3521-2020", null).category === "石化行业标准");
t("HG/T → 化工行标", classifyStandardNo("HG/T 20570-2013", null).category === "化工行业标准");
t("T/ → 团体标准", classifyStandardNo("T/CADPA 002-2023", null).category === "团体标准");
t("DB → 地方标准", classifyStandardNo("DB11/T 1234-2020", null).category === "地方标准");
t("Q/ → 企业标准", classifyStandardNo("Q/ABC 001-2020", null).category === "企业标准");
t("未知前缀 → 其他", classifyStandardNo("ISO 9001:2015", null).category === "其他");

console.log("== 性质：nature 优先 + 前缀回退 ==");
t("nature 覆盖前缀", classifyStandardNo("GB/T 24001-2016", "强制性").grade === "强制性");
t("nature 空 → 前缀推断", classifyStandardNo("GB 50150-2016", null).grade === "强制性");
t("团标无 nature → grade null", classifyStandardNo("T/CADPA 002-2023", null).grade === null);

console.log("== 边界 ==");
t("空编号 → 其他", classifyStandardNo("", null).category === "其他");
t("null 编号 → 其他", classifyStandardNo(null, null).category === "其他");
t("小写编号", classifyStandardNo("gb/t 24001-2016", null).category === "国家标准");
t("CATEGORIES 含 其他", CATEGORIES.includes("其他"));

console.log(`\n${pass} passed, ${fail} failed`);
if (fail > 0) process.exit(1);
