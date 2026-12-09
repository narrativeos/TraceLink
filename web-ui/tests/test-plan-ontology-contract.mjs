// ============================================================================
// WP-09 跨语言契约（B1 第二处）：ontology/plan.js + ontology/ingest.js ↔ import/scope.rs::plan_ontology
// ----------------------------------------------------------------------------
// 「这份 scope 标引了哪些概念、带什么属性约束」决定结论的可采信记录，此前有两份实现：
// 前端 planOntology（经 ingest.js 落库）与 Rust plan_ontology（经导入管线落库），两侧在
// 11 处行为上分叉。现在规划器只剩 Rust 一份，前端经 plan_scope_ontology 取规划结果。
// 本文件守两件事：
//   ① 前端仍在用的两个纯函数（id 派生、概念名归一）与 Rust 逐字符一致 —— 口径由
//      tests/fixtures/plan_ontology.json 的 ids/key 两段钉住，Rust 侧同读该文件；
//   ② 规划命令确实注册着（前端取规划的通路若在 lib.rs 掉出来，本文件变红）。
//      「前端不得复活规划器」这条结构断言只在 Rust 侧有一份
//      （import/scope.rs::frontend_does_not_carry_its_own_planner），此处不再克隆。
// ============================================================================
import { readFileSync } from "node:fs";
import { normalizeConceptKey } from "../src/ontology/ontology.js";
import { conceptId, propertyId } from "../src/ontology/plan.js";

let pass = 0,
  fail = 0;
function t(name, actual, expected) {
  if (JSON.stringify(actual) === JSON.stringify(expected)) {
    pass++;
  } else {
    fail++;
    console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}
function tTrue(name, cond) {
  if (cond) pass++;
  else {
    fail++;
    console.error(`FAIL ${name}: expected truthy`);
  }
}

const contract = JSON.parse(
  readFileSync(new URL("./fixtures/plan_ontology.json", import.meta.url), "utf8")
);

// 比对器要能被反向探针检验（WP-07/WP-10 教训）：写成纯函数，既跑真值也跑故意改坏的副本。
function diffIds(rows) {
  return rows
    .filter((r) => conceptId(r.name) !== r.conceptId || propertyId(r.name) !== r.propertyId)
    .map((r) => r.name);
}
function diffKeys(rows) {
  return rows.filter((r) => normalizeConceptKey(r.name) !== r.expect).map((r) => r.name);
}

tTrue("fixture 有 ids 段", contract.ids.length >= 8);
tTrue("fixture 有 key 段", contract.key.length >= 8);
tTrue("fixture 有 cases 段（Rust 侧消费）", contract.cases.length >= 10);

t("JS 侧 conceptId/propertyId 全例一致", diffIds(contract.ids), []);
t("JS 侧 normalizeConceptKey 全例一致", diffKeys(contract.key), []);

// ---- 反向探针：两个比对器都必须会因为单侧改动而变红 ----
const badId = contract.ids.map((r, i) => (i === 0 ? { ...r, conceptId: "c-___" } : r));
t("探针：改错一条 id 期望 ⇒ 比对器报出且只报出这一条", diffIds(badId), [contract.ids[0].name]);
const badKey = contract.key.map((r, i) => (i === 2 ? { ...r, expect: "___" } : r));
t("探针：改错一条归一化期望 ⇒ 比对器报出", diffKeys(badKey), [contract.key[2].name]);

// ---- 通路自证：前端取规划的命令必须注册着（摘掉它，报告保存就静默不再标引） ----
tTrue(
  "plan_scope_ontology 已注册为 tauri 命令",
  readFileSync(new URL("../../desktop-app/src/lib.rs", import.meta.url), "utf8").includes(
    "db::ontology::plan_scope_ontology"
  )
);

// ---- 契约覆盖面自证：fixture 必须真的含「只有一侧才会写错」的形态 ----
const forms = {
  doubleSep: contract.ids.filter((r) => /--/.test(r.conceptId)).length,
  trimmed: contract.ids.filter((r) => /-\s|\s-/.test(r.name)).length,
  reuseString: contract.cases.filter((c) =>
    c.expect.toUpsert.some((x) => typeof x.aliases === "string")
  ).length,
  cycle: contract.cases.filter((c) => /cycle/.test(c.name)).length,
};
tTrue("fixture 覆盖连续分隔符派生", forms.doubleSep >= 2);
tTrue("fixture 覆盖带分隔符空白的名字", forms.trimmed >= 1);
tTrue("fixture 覆盖复用概念的字符串 aliases 原样回写", forms.reuseString >= 2);
tTrue("fixture 覆盖防环挂父", forms.cycle >= 1);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
