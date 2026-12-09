// ============================================================================
// ingest.js 的 IPC 序列化边界：toDbConcepts
// ----------------------------------------------------------------------------
// 规划已由 Rust 的 plan_scope_ontology 独家承担（语义契约见
// tests/test-plan-ontology-contract.mjs + tests/fixtures/plan_ontology.json），本文件只守
// 剩下的那一处会真炸的边界：规划结果里 aliases 有两种形状（新概念=数组、复用概念=库里
// 原样回写的 JSON 字符串），而 OntologyConcept.aliases 是 Option<String>。
// 送错形状 ⇒ upsert_ontology_concepts 反序列化失败 ⇒ 报告保存时整段标引静默丢失
// （sessionRepo 的 try/catch 只 warn），所以这条线要单独立岗。
// ============================================================================
import { toDbConcepts } from "../src/ontology/ingest.js";

let pass = 0,
  fail = 0;
function t(name, cond) {
  if (cond) pass++;
  else {
    fail++;
    console.error(`FAIL ${name}`);
  }
}

console.log("== toDbConcepts：aliases 序列化边界（Rust 侧 Option<String>）==");
// 新建概念：数组 → JSON 字符串
let dbCs = toDbConcepts([
  {
    id: "c-变压器",
    name: "变压器",
    parentId: null,
    kind: "equipment",
    aliases: ["主变"],
    source: "llm",
  },
]);
t("数组 aliases → JSON 字符串", dbCs[0].aliases === '["主变"]');
// 复用概念（DB 读出）：字符串 → 原样（不双重编码）
dbCs = toDbConcepts([
  {
    id: "c-变压器",
    name: "变压器",
    parentId: null,
    kind: "equipment",
    aliases: '["主变"]',
    source: "llm",
  },
]);
t("字符串 aliases 不双重编码", dbCs[0].aliases === '["主变"]');
// 空 / 缺失：→ "[]"
dbCs = toDbConcepts([
  { id: "c-a", name: "a", aliases: [], source: "llm" },
  { id: "c-b", name: "b", source: "llm" },
]);
t("空数组 → \"[]\"", dbCs[0].aliases === "[]");
t("缺失 → \"[]\"", dbCs[1].aliases === "[]");
// 混合（一次规划里同时有新建数组与复用字符串）→ 全部为字符串，其余字段原样透传
const mixed = toDbConcepts([
  { id: "c-电力", name: "电力", kind: "system", aliases: '["电网"]', source: "llm" },
  {
    id: "c-变压器",
    name: "变压器",
    parentId: "c-电力",
    kind: "equipment",
    aliases: ["主变"],
    description: "静止的电能转换设备",
    source: "llm",
  },
]);
t(
  "混合输入全部为字符串",
  mixed.length === 2 && mixed.every((c) => typeof c.aliases === "string")
);
t("新建概念别名已序列化", mixed[1].aliases === '["主变"]');
t(
  "其余字段透传（parentId/description 不丢）",
  mixed[1].parentId === "c-电力" &&
    mixed[1].description === "静止的电能转换设备" &&
    mixed[0].name === "电力"
);

console.log(`\nontology-ingest: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
