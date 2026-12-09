import { checkStandardApplicability } from "../src/utils/standardApplicability.js";

let pass = 0, fail = 0;
function t(name, cond) { if (cond) pass++; else { fail++; console.log("  ✗ FAIL:", name); } }
const std = (scope_metadata, standard_no = "GB 50150-2016") => ({ standard_no, scope_metadata, clauses: [] });
const rep = (subject, voltage_class = null, declared_standards = []) => ({ subject, voltage_class, declared_standards });

console.log("== 无 scope_metadata → 放行（不门控）==");
let r = checkStandardApplicability(std(null), rep({ 适用对象: "主变" }));
t('verdict=applies', r.verdict === "applies");
t('gated=false', r.gated === false);

console.log("== 整本通用 covers=['通用'] → 放行 ==");
r = checkStandardApplicability(std({ covers: ["通用"] }), rep({ 适用对象: "断路器" }));
t('applies', r.verdict === "applies");
t('gated=true', r.gated === true);

console.log("== 设备命中：主变(→变压器) vs covers=['变压器'] ==");
r = checkStandardApplicability(std({ covers: ["变压器"] }), rep({ 适用对象: "主变" }));
t('applies', r.verdict === "applies");
t('confidence=high', r.confidence === "high");

console.log("== 设备不覆盖：断路器 vs covers=['变压器'] → 门控 ==");
r = checkStandardApplicability(std({ covers: ["变压器"] }), rep({ 适用对象: "断路器" }));
t('not_applicable', r.verdict === "not_applicable");
t('confidence=high', r.confidence === "high");
t('reason 提及设备', /标准覆盖/.test(r.reasons.join("")));

console.log("== 设备部分命中：[变压器,断路器] vs covers=['变压器'] → 放行 ==");
r = checkStandardApplicability(std({ covers: ["变压器"] }), rep({ 适用对象: ["变压器", "断路器"] }));
t('applies', r.verdict === "applies");

console.log("== 电压在范围内：110kV vs 750kV及以下 ==");
r = checkStandardApplicability(std({ covers: ["变压器"], voltage_class: "750kV及以下交流电压等级" }), rep({ 适用对象: "变压器" }, "110kV"));
t('applies', r.verdict === "applies");

console.log("== 电压超范围：1000kV vs 750kV及以下 → 门控 ==");
r = checkStandardApplicability(std({ covers: ["变压器"], voltage_class: "750kV及以下" }), rep({ 适用对象: "变压器" }, "1000kV"));
t('not_applicable', r.verdict === "not_applicable");
t('confidence=medium', r.confidence === "medium");
t('reason 提及电压', /电压/.test(r.reasons.join("")));

console.log("== 报告变比无 kv：(110±8×1.25%)/10.5 vs 750kV及以下 → 电压检查跳过，放行 ==");
r = checkStandardApplicability(std({ covers: ["变压器"], voltage_class: "750kV及以下" }), rep({ 适用对象: "变压器" }, "(110±8×1.25%)/10.5"));
t('applies（电压无法解析不阻塞）', r.verdict === "applies");

console.log("== 电压区间有交集：110kV vs 10kV～500kV ==");
r = checkStandardApplicability(std({ covers: ["输变电设备"], voltage_class: "10kV～500kV" }), rep({ 适用对象: "输变电设备" }, "110kV"));
t('applies', r.verdict === "applies");

console.log("== 电压区间无交集：750kV vs 10kV～500kV → 门控 ==");
r = checkStandardApplicability(std({ covers: ["输变电设备"], voltage_class: "10kV～500kV" }), rep({ 适用对象: "输变电设备" }, "750kV"));
t('not_applicable', r.verdict === "not_applicable");

console.log("== 真实数据：GB50150(covers=电气设备) vs 主变报告 ==");
r = checkStandardApplicability(
  std({ covers: ["电气设备"], voltage_class: "750kV及以下交流电压等级" }, "GB 50150-2016"),
  rep({ 适用对象: "主变" }, "(110±8×1.25%)/10.5")
);
t('applies（电气设备涵盖变压器）', r.verdict === "applies");

console.log("== 真实数据：QGDW11651.1(covers=变压器/电抗器) vs 断路器报告 → 门控 ==");
r = checkStandardApplicability(
  std({ covers: ["变压器", "电抗器"], part: "1" }, "Q/GDW 11651.1—2017"),
  rep({ 适用对象: "断路器" })
);
t('not_applicable', r.verdict === "not_applicable");

console.log("== 「通用」混入具体概念（LLM 用作概念树根节点）：covers=['通用','油浸式变压器（电抗器）','验收工作'] ==");
r = checkStandardApplicability(
  std({ covers: ["通用", "油浸式变压器（电抗器）", "验收工作"] }, "Q/GDW 11651.1—2017"),
  rep({ 适用对象: "断路器" })
);
t('断路器报告 → 门控', r.verdict === "not_applicable");
t('dimension=equipment', r.dimension === "equipment");
r = checkStandardApplicability(
  std({ covers: ["通用", "油浸式变压器（电抗器）", "验收工作"] }, "Q/GDW 11651.1—2017"),
  rep({ 适用对象: "主变" })
);
t('主变报告 → 放行（变压器⊂油浸式变压器（电抗器））', r.verdict === "applies");

console.log(`\nstandardApplicability: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);