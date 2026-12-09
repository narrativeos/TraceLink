// 章节适配 + 词表归一 综合测试
import { isApplicable, mergeAppliesTo } from "../src/utils/metadata.js";
import { canonicalEquipmentTerm, normalizeAppliesToValues, normalizeAppliesTo, deriveChapterScope, equipmentFromTitle } from "../src/data/annotation.js";
import { deriveChapterId } from "../src/utils/clauseOrder.js";
import { autoMatchStandards } from "../src/utils/standardMatch.js";

let pass = 0, fail = 0;
function t(name, cond) {
  if (cond) { pass++; }
  else { fail++; console.log("  ✗ FAIL:", name); }
}

console.log("== clauseOrder: deriveChapterId 从 clause_id 反推章号（修 chapter_id 损坏）==");
t('10.0.1→10', deriveChapterId("10.0.1") === "10");
t('1.0.1→1', deriveChapterId("1.0.1") === "1");
t('11→11(章标题无点)', deriveChapterId("11") === "11");
t('8.0.16-2→8(去重号)', deriveChapterId("8.0.16-2") === "8");
t('10.0.10→10(多位小数)', deriveChapterId("10.0.10") === "10");
t('A-01→null(附录)', deriveChapterId("A-01") === null);
t('A.4.1→null(附录带点)', deriveChapterId("A.4.1") === null);
t('空→null', deriveChapterId("") === null);

console.log("== annotation: normalizeAppliesTo 维度归一 + 值归一 ==");
t('设备类型→适用对象', JSON.stringify(normalizeAppliesTo({ 设备类型: "通用" }).适用对象) === JSON.stringify("通用"));
t('设备型式被丢弃', !("设备型式" in normalizeAppliesTo({ 适用对象: ["变压器"], 设备型式: "油浸式" })));
t('null维度被丢弃', !("设备型式" in normalizeAppliesTo({ 适用对象: ["变压器"], 设备型式: null })));
t('设备类型+值归一(电力变压器→变压器)', JSON.stringify(normalizeAppliesTo({ 设备类型: ["电力变压器"] }).适用对象) === JSON.stringify(["变压器"]));
t('适用对象值归一(主变→变压器)', JSON.stringify(normalizeAppliesTo({ 适用对象: ["主变"] }).适用对象) === JSON.stringify(["变压器"]));
t('非对象原样', normalizeAppliesTo(null) === null);

console.log("== annotation: equipmentFromTitle 标题设备词 ==");
t('17 电力电缆线路→电力电缆', equipmentFromTitle("17 电力电缆线路") === "电力电缆");
t('11 真空断路器→断路器', equipmentFromTitle("11 真空断路器") === "断路器");
t('1 总则→null', equipmentFromTitle("1 总则") === null);
t('2 术语→null', equipmentFromTitle("2 术语") === null);
t('8 电力变压器→变压器', equipmentFromTitle("8 电力变压器") === "变压器");

console.log("== metadata: 通用通配（含数组形式）+ 包含匹配 ==");
t('字符串"通用"通配', isApplicable({ 适用对象: "通用" }, { 适用对象: ["主变"] }));
t('数组["通用"]通配', isApplicable({ 适用对象: ["通用"] }, { 适用对象: ["主变"] }));
t('具体值不匹配', !isApplicable({ 适用对象: ["断路器"] }, { 适用对象: ["变压器"] }));
t('包含:主变压器⊃变压器', isApplicable({ 适用对象: ["变压器"] }, { 适用对象: ["主变压器"] }));
t('单字不触发包含', !isApplicable({ 适用对象: ["变"] }, { 适用对象: ["变压器"] }));

console.log("== annotation: canonicalEquipmentTerm 归一 ==");
t('主变→变压器', canonicalEquipmentTerm("主变") === "变压器");
t('电力变压器→变压器', canonicalEquipmentTerm("电力变压器") === "变压器");
t('油浸式变压器→变压器', canonicalEquipmentTerm("油浸式变压器") === "变压器");
t('真空断路器→断路器', canonicalEquipmentTerm("真空断路器") === "断路器");
t('发电机→发电机(非电机)', canonicalEquipmentTerm("发电机") === "发电机");
t('交流电动机→电机', canonicalEquipmentTerm("交流电动机") === "电机");
t('接地电阻器→接地电阻器', canonicalEquipmentTerm("接地电阻器") === "接地电阻器");
t('电力电缆线路→电力电缆', canonicalEquipmentTerm("电力电缆线路") === "电力电缆");
t('通用→通用', canonicalEquipmentTerm("通用") === "通用");
t('非设备词原样', canonicalEquipmentTerm("灭弧室气室") === "灭弧室气室");

console.log("== 核心场景: 主变报告 vs 变压器条款（原 bug：被误杀）==");
const subject = normalizeAppliesToValues({ 适用对象: ["主变"] });
t('电力变压器条款 适用 主变报告', isApplicable(normalizeAppliesToValues({ 适用对象: ["电力变压器"] }), subject));
t('变压器条款 适用 主变报告', isApplicable(normalizeAppliesToValues({ 适用对象: ["变压器"] }), subject));
t('油浸式变压器条款 适用 主变报告', isApplicable(normalizeAppliesToValues({ 适用对象: ["油浸式变压器"] }), subject));
t('断路器条款 不适用 主变报告', !isApplicable(normalizeAppliesToValues({ 适用对象: ["真空断路器"] }), subject));
t('电力电缆条款 不适用 主变报告', !isApplicable(normalizeAppliesToValues({ 适用对象: ["电力电缆线路"] }), subject));

console.log("== annotation: deriveChapterScope 章级推导 ==");
const ch11 = [
  { clause_id: "11", chapter_id: "11", applies_to: { 适用对象: ["通用"] } },
  { clause_id: "11.0.1", chapter_id: "11", applies_to: { 适用对象: ["真空断路器"] } },
  { clause_id: "11.0.2", chapter_id: "11", applies_to: { 适用对象: ["真空断路器"] } },
  { clause_id: "11.0.3", chapter_id: "11", applies_to: { 适用对象: ["真空断路器"] } },
  { clause_id: "11.0.4", chapter_id: "11", applies_to: { 适用对象: ["真空断路器"] } },
  { clause_id: "11.0.5", chapter_id: "11", applies_to: null },
  { clause_id: "11.0.6", chapter_id: "11", applies_to: null },
  { clause_id: "11.0.7", chapter_id: "11", applies_to: null },
];
const scope11 = deriveChapterScope(ch11);
t('第11章推导为真空断路器', JSON.stringify(scope11["11"]) === JSON.stringify({ 适用对象: ["真空断路器"] }));
const chGeneral = [
  { clause_id: "1.0.1", chapter_id: "1", applies_to: { 适用对象: ["变压器"] } },
  { clause_id: "1.0.2", chapter_id: "1", applies_to: { 适用对象: ["断路器"] } },
  { clause_id: "1.0.3", chapter_id: "1", applies_to: { 适用对象: ["电缆"] } },
];
t('通用章不推导(分散)', !deriveChapterScope(chGeneral)["1"]);
const chSparse = [
  { clause_id: "17.0.1", chapter_id: "17", applies_to: { 适用对象: ["电力电缆线路"] } },
  { clause_id: "17.0.2", chapter_id: "17", applies_to: { 设备类型: "通用" } },
];
t('标注<3条且无标题→不推导', !deriveChapterScope(chSparse)["17"]);
const chTitleFallback = [
  { clause_id: "17.0.1", chapter_id: "17", chapter_title: "17 电力电缆线路", applies_to: { 适用对象: ["电力电缆线路"] } },
  { clause_id: "17.0.2", chapter_id: "17", chapter_title: "17 电力电缆线路", applies_to: { 适用对象: "通用" } },
];
t('标题兜底: 稀疏专章从标题推导', JSON.stringify(deriveChapterScope(chTitleFallback)["17"]) === JSON.stringify({ 适用对象: ["电力电缆"] }));
console.log("== 章级继承: 设备专章里懒标通用/未标注的条款 ==");
const clauseLazy = { clause_id: "11.0.15", chapter_id: "11", applies_to: { 适用对象: ["通用"] } };
const chScope = deriveChapterScope(ch11);
const mergedLazy = mergeAppliesTo({}, chScope[deriveChapterId(clauseLazy.clause_id)] || {}, clauseLazy.applies_to);
t('懒标通用继承章级(合并后=真空断路器)', JSON.stringify(mergedLazy.适用对象) === JSON.stringify(["真空断路器"]));
t('懒标通用条款 不适用 主变报告', !isApplicable(normalizeAppliesToValues(mergedLazy), subject));
const clauseNull = { clause_id: "11.0.5", chapter_id: "11", applies_to: null };
const mergedNull = mergeAppliesTo({}, chScope[deriveChapterId(clauseNull.clause_id)] || {}, clauseNull.applies_to);
t('未标注继承章级(合并后=真空断路器)', JSON.stringify(mergedNull.适用对象) === JSON.stringify(["真空断路器"]));
t('未标注条款 不适用 主变报告', !isApplicable(normalizeAppliesToValues(mergedNull), subject));
const ch8 = [
  { clause_id: "8.0.1", chapter_id: "8", applies_to: { 适用对象: ["电力变压器"] } },
  { clause_id: "8.0.2", chapter_id: "8", applies_to: { 适用对象: ["电力变压器"] } },
  { clause_id: "8.0.3", chapter_id: "8", applies_to: { 适用对象: ["电力变压器"] } },
  { clause_id: "8.0.16", chapter_id: "8", applies_to: { 适用对象: ["变压器"] } },
  { clause_id: "8.0.99", chapter_id: "8", applies_to: { 适用对象: ["通用"] } },
];
const ch8Scope = deriveChapterScope(ch8);
t('第8章推导为电力变压器', ch8Scope["8"] && ch8Scope["8"].适用对象[0] === "电力变压器");
const clause8Lazy = { clause_id: "8.0.99", chapter_id: "8", applies_to: { 适用对象: ["通用"] } };
const merged8 = mergeAppliesTo({}, ch8Scope[deriveChapterId(clause8Lazy.clause_id)] || {}, clause8Lazy.applies_to);
t('第8章懒标通用 适用 主变报告', isApplicable(normalizeAppliesToValues(merged8), subject));

console.log("== 损坏 chapter_id 场景: 存储值碰撞但 clause_id 可靠 ==");
// 模拟 GB50150：10.0.1(互感器) 与 1.0.1(总则) 存储 chapter_id 都损坏为 "1-2"
const chCorrupt = [
  { clause_id: "10.0.1", chapter_id: "1-2", chapter_title: "10 互感器", applies_to: { 适用对象: ["互感器"] } },
  { clause_id: "10.0.2", chapter_id: "1-2", chapter_title: "10 互感器", applies_to: { 适用对象: ["互感器"] } },
  { clause_id: "10.0.3", chapter_id: "1-2", chapter_title: "10 互感器", applies_to: { 适用对象: ["互感器"] } },
  { clause_id: "1.0.1", chapter_id: "1-2", chapter_title: "1 总则", applies_to: { 适用对象: ["通用"] } },
];
const chCorruptScope = deriveChapterScope(chCorrupt);
t('互感器章(10)从clause_id反推并推导', JSON.stringify(chCorruptScope["10"]) === JSON.stringify({ 适用对象: ["互感器"] }));
t('总则章(1)不被互感器污染', !chCorruptScope["1"]);

console.log("== mergeAppliesTo: 通用不覆盖上级 ==");
t('条款通用不覆盖章级', JSON.stringify(mergeAppliesTo({}, { 适用对象: ["断路器"] }, { 适用对象: "通用" }).适用对象) === JSON.stringify(["断路器"]));
t('条款具体覆盖章级', JSON.stringify(mergeAppliesTo({}, { 适用对象: ["断路器"] }, { 适用对象: ["真空断路器"] }).适用对象) === JSON.stringify(["真空断路器"]));
t('全通用→空(空真适用)', Object.keys(mergeAppliesTo({ 适用对象: "通用" }, {}, {})).length === 0);

console.log("== standardMatch: 部分级校验 + 适用性归一 ==");
t('同部分命中', (() => { const r = autoMatchStandards({ declared_standards: ["Q/GDW 11651.1-2017"], subject: {} }, [{ standard_id: "A", standard_no: "Q/GDW 11651.1—2017", clauses: [] }]); return r.get("A")?.declared === true; })());
t('跨部分不命中', (() => { const r = autoMatchStandards({ declared_standards: ["Q/GDW 11651.1-2017"], subject: {} }, [{ standard_id: "B", standard_no: "Q/GDW 11651.2—2017", clauses: [] }]); return !r.has("B"); })());
t('无部分标准命中', (() => { const r = autoMatchStandards({ declared_standards: ["GB 50150-2016"], subject: {} }, [{ standard_id: "C", standard_no: "GB 50150-2016", clauses: [] }]); return r.get("C")?.declared === true; })());
t('变压器标准 适用 主变报告', (() => {
  const r = autoMatchStandards({ declared_standards: [], subject: { 适用对象: ["主变"] } }, [{ standard_id: "D", standard_no: "GB 50150-2016", clauses: [{ is_testable_item: true, applies_to: { 适用对象: ["电力变压器"] } }] }]);
  return r.get("D")?.applicable === true;
})());
t('断路器标准 不适用 主变报告', (() => {
  const r = autoMatchStandards({ declared_standards: [], subject: { 适用对象: ["主变"] } }, [{ standard_id: "E", standard_no: "GB 50150-2016", clauses: [{ is_testable_item: true, applies_to: { 适用对象: ["真空断路器"] } }] }]);
  return !r.has("E");
})());

console.log(`\napplicability: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
