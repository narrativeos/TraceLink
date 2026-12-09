// ============================================================================
// 真实数据门禁的前置条件契约（ticket #21）
// ----------------------------------------------------------------------------
// 背景：三处测试硬依赖本机 tracelink.db 的真实数据（两份前端 + 一份 Rust）。它们原先
// 只在 **DB 文件不存在** 时 skip，文件存在而**表空**时以别的名义失败 —— 本机 `./check.sh full`
// 因此恒红。恒红的门禁等于没有门禁（WP-07 的"只会绿的门禁"的反面同族）：人会学会忽略红。
//
// 本门禁钉住三件事：
//   1. 前置条件缺失 ⇒ 显式 `SKIP:` + exit 0（而不是崩溃、也不是零断言的假绿）
//   2. 缺数据的 skip **不是无条件的绿灯** —— `TRACELINK_REQUIRE_REAL_DATA=1` 时同一情形必须 exit 1
//      （否则"skip"会变成藏红的第二个抽屉）
//   3. 前置条件判定只有 `tests/helpers/real-data.mjs` 一处实现（单判据点，同 WP-11 的状态位手法）
//
// 用法：node tests/test-real-data-gates.mjs
// ============================================================================
import { execFileSync } from "child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "fs";
import { tmpdir } from "os";
import { dirname, join } from "path";
import { fileURLToPath } from "url";

import { REQUIRE_ENV } from "./helpers/real-data.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const root = dirname(__dirname);
const HELPERS = join(__dirname, "helpers");

let pass = 0;
let fail = 0;
function t(name, cond, extra = "") {
  if (cond) {
    pass++;
  } else {
    fail++;
    console.log(`  ✗ FAIL: ${name}${extra ? " — " + extra : ""}`);
  }
}

// ---- 夹具：一个「表齐、数据空」的 DB，正是本机现状（DB 在、库里没导标准） ----
const dir = mkdtempSync(join(tmpdir(), "tl-empty-db-"));
const emptyDb = join(dir, "empty.sqlite");
const filledDb = join(dir, "filled.sqlite");
const schema = `
CREATE TABLE standards(standard_id TEXT PRIMARY KEY, standard_no TEXT, standard_name TEXT, scope_metadata TEXT);
CREATE TABLE clauses(clause_id TEXT, standard_id TEXT, chapter_id TEXT, title TEXT, chapter_title TEXT,
                     is_testable_item INTEGER, applies_to TEXT);
CREATE TABLE reports(report_id TEXT PRIMARY KEY, subject TEXT, declared_standards TEXT, created_at TEXT);
CREATE TABLE report_items(item_id TEXT, report_id TEXT, name TEXT);
CREATE TABLE ontology_concepts(id TEXT PRIMARY KEY, name TEXT, aliases TEXT, parent_id TEXT);
CREATE TABLE standard_chapters(standard_id TEXT, chapter_id TEXT, title TEXT, level INTEGER, seq INTEGER);
CREATE TABLE chapter_ontology(standard_id TEXT, chapter_id TEXT, concept_id TEXT);
CREATE TABLE clause_ontology(standard_id TEXT, clause_id TEXT, concept_id TEXT, property_id TEXT,
                             property_value TEXT, relation TEXT);
CREATE TABLE report_ontology(report_id TEXT, concept_id TEXT, property_id TEXT, property_value TEXT);
CREATE TABLE item_ontology(item_id TEXT, concept_id TEXT, property_id TEXT, relation TEXT);
`;
const sqlite = (file, sql) => execFileSync("sqlite3", [file, sql], { encoding: "utf8" }).trim();
sqlite(emptyDb, schema);

// 有数据的库：只喂到「各文件的前置条件成立」为止，断言本身仍由被测试自己跑
const seed = `
INSERT INTO standards VALUES('s1','Q/GDW 11447-2015','输变电设备',
  '{"covers":["输变电设备"],"voltage":{"min":10,"max":500}}');
INSERT INTO standards VALUES('s2','GB 50150-2016','电气设备交接试验标准',
  '{"covers":["主变","变压器","电抗器","电力电缆","发电机","接地装置"]}');
INSERT INTO clauses VALUES('6.1','s2','6','接地装置','6 接地装置',1,NULL);
INSERT INTO clauses VALUES('8.0.1','s2','8','绕组变形','8 变压器绕组变形',1,NULL);
INSERT INTO clauses VALUES('15.0.2','s2','15','电缆','15 电力电缆线路',1,NULL);
INSERT INTO clauses VALUES('4.0.1','s2','4','发电机','4 同步发电机',1,NULL);
INSERT INTO reports VALUES('RPT-洛口主变试验报告4','{"适用对象":["主变"]}','["GB 50150-2016"]','2026-01-01');
INSERT INTO report_items VALUES('i1','RPT-洛口主变试验报告4','绕组变形');
INSERT INTO ontology_concepts VALUES('c-主变','主变','["变压器"]',NULL);
INSERT INTO standard_chapters VALUES('STD-UDC','6','接地装置',1,1);
INSERT INTO chapter_ontology VALUES('STD-UDC','6','c-主变');
INSERT INTO clause_ontology VALUES('STD-UDC','6.1','c-主变',NULL,NULL,'applies');
INSERT INTO report_ontology VALUES('RPT-洛口主变试验报告4','c-主变',NULL,NULL);
INSERT INTO item_ontology VALUES('i1','c-主变',NULL,'applies');
`;
sqlite(filledDb, schema);
sqlite(filledDb, seed);

const run = (file, env) => {
  // 外层若设了 REQUIRE，本门禁的「默认应 skip」用例会被它污染 —— 契约的两半必须各跑各的
  const base = { ...process.env };
  delete base[REQUIRE_ENV];
  try {
    const out = execFileSync("node", [join(__dirname, file)], {
      encoding: "utf8",
      env: { ...base, ...env },
    });
    return { code: 0, out };
  } catch (e) {
    return { code: e.status ?? 1, out: `${e.stdout || ""}${e.stderr || ""}` };
  }
};

const REAL_DATA_TESTS = [
  "e2e-standard-gate.mjs",
];

for (const f of REAL_DATA_TESTS) {
  // 1) 文件不存在 ⇒ 显式 skip（原行为，防回归）
  const noFile = run(f, { TRACELINK_DB: join(dir, "nope.sqlite") });
  t(`${f}: DB 文件缺失 → exit 0`, noFile.code === 0, `code=${noFile.code}`);
  t(`${f}: DB 文件缺失 → 打印 SKIP`, /^SKIP:/m.test(noFile.out), noFile.out.slice(0, 120));

  // 2) 表空 ⇒ 也必须是显式 skip，而不是 TypeError / 零断言假绿
  const empty = run(f, { TRACELINK_DB: emptyDb });
  t(`${f}: 表空 → exit 0`, empty.code === 0, `code=${empty.code} out=${empty.out.slice(0, 200)}`);
  t(
    `${f}: 表空 → 打印 SKIP 且写明缺什么前置`,
    /^SKIP: .{6,}/m.test(empty.out),
    empty.out.slice(0, 200)
  );
  t(`${f}: 表空 → 不得崩溃`, !/TypeError|Cannot read properties/.test(empty.out));

  // 3) 同一情形在 require 模式下必须红 —— skip 不能是藏红的抽屉
  const strict = run(f, { TRACELINK_DB: emptyDb, TRACELINK_REQUIRE_REAL_DATA: "1" });
  t(`${f}: require 模式缺数据 → exit 1`, strict.code === 1, `code=${strict.code}`);

  // 4) 有数据时不得 skip（否则前置判据松到把真测试也跳掉）
  const filled = run(f, { TRACELINK_DB: filledDb });
  t(`${f}: 有最小真实数据 → 不 skip`, !/^SKIP:/m.test(filled.out), filled.out.slice(0, 200));
}

// ---- 单判据点：前置条件只能由 helpers/real-data.mjs 实现 ----
t("存在 tests/helpers/real-data.mjs", existsSync(join(HELPERS, "real-data.mjs")));
const helperSrc = existsSync(join(HELPERS, "real-data.mjs"))
  ? readFileSync(join(HELPERS, "real-data.mjs"), "utf8")
  : "";
t("helper 认 TRACELINK_DB", helperSrc.includes("TRACELINK_DB"));
t("helper 认 TRACELINK_REQUIRE_REAL_DATA", helperSrc.includes("TRACELINK_REQUIRE_REAL_DATA"));
t("helper 打印 SKIP 前缀", helperSrc.includes("SKIP:"));

for (const f of readdirSync(__dirname).filter((n) => /^(test|e2e)-.*\.mjs$/.test(n))) {
  const src = readFileSync(join(__dirname, f), "utf8");
  // 只圈「消费真实库」的文件；自造临时库再把 TRACELINK_DB 注给子进程的是提供者
  if (!src.includes("process.env.TRACELINK_DB")) continue;
  if (f === "test-real-data-gates.mjs") continue; // 本门禁自己就是判据的执行者
  t(
    `${f}: 读真实库必须走 helper`,
    src.includes("helpers/real-data.mjs"),
    "自带 DB 守卫 = 前置条件的第二副本"
  );
  t(`${f}: 不得自带 existsSync(DB) 守卫`, !/existsSync\(\s*DB\s*\)/.test(src));
}

// ---- Rust 侧同契约（同一份环境变量的两个实现，判据名字不得分叉） ----
const rustPath = join(root, "..", "desktop-app", "tests", "real-data-preflight.rs");
const rust = readFileSync(rustPath, "utf8");
t("Rust: 认 TRACELINK_DB（与前端同一条环境变量）", rust.includes("TRACELINK_DB"));
t("Rust: 认 TRACELINK_REQUIRE_REAL_DATA", rust.includes("TRACELINK_REQUIRE_REAL_DATA"));
t("Rust: 缺报告时不得 panic", !rust.includes('.expect("无带声明标准的报告")'));
t("Rust: 缺前置时打印 skip 行", /skip:/.test(rust));

// ---- 运行器必须把 skip 计数露出来（skip 不等于 pass） ----
const runner = readFileSync(join(__dirname, "run.mjs"), "utf8");
t("run.mjs 汇总里出现 skip 计数", /跳过/.test(runner) && /SKIP/.test(runner));

console.log(`\nreal-data-gates: ${pass} passed, ${fail} failed`);
rmSync(dir, { recursive: true, force: true });
process.exit(fail ? 1 : 0);
