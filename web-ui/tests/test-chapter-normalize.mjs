// P1-1 测试：deriveChapterId 重算 chapter_id（复刻 normalizeStandardInput 的 clauses.map 逻辑）
// 注：pipeline.js 依赖 ../persistence 目录导入，纯 Node 无法加载，故直接验证核心重算逻辑
import { deriveChapterId } from "../src/utils/clauseOrder.js";

let pass = 0, fail = 0;
function t(name, cond) { if (cond) pass++; else { fail++; console.log("  ✗ FAIL:", name); } }

// normalizeStandardInput 的核心重算逻辑（与 pipeline.js 一致）
const remap = (clauses) => clauses.map((c) => {
  const derived = deriveChapterId(c.clause_id);
  return derived ? { ...c, chapter_id: derived } : c;
});

// 模拟 TraceView 损坏的 chapter_id（"10 互感器"→"1-2"，"1 总则"→"1-2" 碰撞）
const raw = [
  { clause_id: "1.0.1", chapter_id: "1-2", title: "总则条款" },        // 损坏：应为 "1"
  { clause_id: "10.0.1", chapter_id: "1-2", title: "互感器条款" },      // 损坏：应为 "10"（与上面碰撞）
  { clause_id: "15.0.1", chapter_id: "1-3", title: "套管条款" },        // 损坏：应为 "15"
  { clause_id: "21.0.1", chapter_id: "2-2", title: "电除尘器条款" },    // 损坏：应为 "21"
  { clause_id: "2.0.1", chapter_id: "2-2", title: "术语条款" },         // 损坏：应为 "2"（与上面碰撞）
  { clause_id: "A-01", chapter_id: null, title: "封面" },               // 前置部分：保留原值
  { clause_id: "A.4.1", chapter_id: "26-2", title: "附录A子条款" }      // 附录：保留原值
];

const clauses = remap(raw);
const byId = Object.fromEntries(clauses.map((c) => [c.clause_id, c]));

t("1.0.1 → chapter_id=1", byId["1.0.1"].chapter_id === "1");
t("10.0.1 → chapter_id=10（碰撞消除）", byId["10.0.1"].chapter_id === "10");
t("15.0.1 → chapter_id=15", byId["15.0.1"].chapter_id === "15");
t("21.0.1 → chapter_id=21（碰撞消除）", byId["21.0.1"].chapter_id === "21");
t("2.0.1 → chapter_id=2", byId["2.0.1"].chapter_id === "2");
t("A-01 前置部分保留原值(null)", byId["A-01"].chapter_id === null);
t("A.4.1 附录保留原值(26-2)", byId["A.4.1"].chapter_id === "26-2");

// 碰撞验证：1 和 10 不再同为 "1-2"
t("1 与 10 chapter_id 不同", byId["1.0.1"].chapter_id !== byId["10.0.1"].chapter_id);
t("2 与 21 chapter_id 不同", byId["2.0.1"].chapter_id !== byId["21.0.1"].chapter_id);

// 其他字段透传
t("title 透传", byId["1.0.1"].title === "总则条款");
t("clauses 数量不变", clauses.length === 7);

console.log(`\nchapter_id 重算逻辑: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);