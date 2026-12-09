// ============================================================================
// 复核结果 → 黄金数据集导出（A2 方向2）· 端到端测试
// 造临时 DB（sqlite3 CLI）→ 插复核确认数据 → 跑 export-golden.mjs → 验证 golden 用例。
// 依赖 sqlite3 CLI（macOS 自带）；不可用时跳过（exit 0）。
// ============================================================================
import { execSync, spawnSync } from "child_process";
import { mkdtempSync, readFileSync, rmSync } from "fs";
import { tmpdir } from "os";
import { join, dirname } from "path";
import { fileURLToPath } from "url";
import { requireTool } from "./helpers/real-data.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));

// sqlite3 可用？（工具类前置条件，与数据前置同一套措辞，运行器才数得到）
requireTool("sqlite3");

const tmp = mkdtempSync(join(tmpdir(), "tracelink-golden-"));
const dbPath = join(tmp, "test.db");
const outDir = join(tmp, "golden");

// 建表 + 插数据（最小集：导出脚本需要的表）
const setup = [
  "CREATE TABLE standards (standard_id TEXT PRIMARY KEY, standard_no TEXT, standard_name TEXT);",
  "CREATE TABLE clauses (clause_id TEXT, standard_id TEXT, title TEXT, chapter_id TEXT, chapter_title TEXT, requirement_type TEXT, is_testable_item INTEGER, keywords TEXT);",
  "CREATE TABLE reports (report_id TEXT PRIMARY KEY, subject TEXT);",
  "CREATE TABLE report_items (item_id TEXT, report_id TEXT, name TEXT, test_method TEXT);",
  "CREATE TABLE ontology_concepts (id TEXT PRIMARY KEY, name TEXT, parent_id TEXT);",
  "CREATE TABLE clause_ontology (standard_id TEXT, clause_id TEXT, concept_id TEXT);",
  "CREATE TABLE item_ontology (item_id TEXT, concept_id TEXT);",
  "CREATE TABLE concept_relations (from_concept_id TEXT, to_concept_id TEXT, relation TEXT);",
  "CREATE TABLE review_concept_links (from_concept_id TEXT, to_concept_id TEXT, relation TEXT, scope TEXT);",
  "CREATE TABLE review_provenance (id TEXT PRIMARY KEY, standard_id TEXT, clause_id TEXT, report_id TEXT, item_id TEXT, action TEXT, reviewed_at TEXT);",
  "INSERT INTO standards VALUES ('STD-1','GB/T 1','标准1');",
  "INSERT INTO clauses VALUES ('3.1','STD-1','主变试验','3','3 主变','mandatory',1,'[\"主变\"]');",
  "INSERT INTO reports VALUES ('RPT-1','{}');",
  "INSERT INTO report_items VALUES ('i1','RPT-1','主变压器变比','变比电桥');",
  "INSERT INTO ontology_concepts VALUES ('c-主变','主变',NULL),('c-主变压器','主变压器',NULL);",
  "INSERT INTO clause_ontology VALUES ('STD-1','3.1','c-主变');",
  "INSERT INTO item_ontology VALUES ('i1','c-主变压器');",
  "INSERT INTO review_concept_links VALUES ('c-主变','c-主变压器','related_to','STD-1');",
  "INSERT INTO review_provenance VALUES ('p1','STD-1','3.1','RPT-1','i1','confirm','2026-09-10 10:00:00');",
].join(" ");
execSync(`sqlite3 "${dbPath}" ${JSON.stringify(setup)}`, { encoding: "utf8" });

// 跑导出脚本（--out 输出到临时目录，不污染 tests/golden/）
const out = spawnSync(
  "node",
  [
    join(__dirname, "..", "scripts", "eval", "export-golden.mjs"),
    "STD-1",
    "RPT-1",
    "case-e2e",
    "--out",
    outDir,
  ],
  {
    encoding: "utf8",
    env: { ...process.env, TRACELINK_DB: dbPath },
  }
);
if (out.status !== 0) {
  console.error("导出脚本失败:", out.stderr || out.stdout);
  rmSync(tmp, { recursive: true, force: true });
  process.exit(1);
}

// 验证 golden 用例
let pass = 0,
  fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++;
  else {
    fail++;
    console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}
const golden = JSON.parse(readFileSync(join(outDir, "case-e2e.json"), "utf8"));
t("id", golden.id, "case-e2e");
t("mappings", golden.expected.mappings, { 3.1: "i1" });
t(
  "relations 含复核边",
  golden.snapshot.relations.some(
    (r) => r.fromConceptId === "c-主变" && r.toConceptId === "c-主变压器"
  ),
  true
);
t("clauses 长度", golden.standard.clauses.length, 1);
t("test_items 长度", golden.report.test_items.length, 1);
t("concepts 长度", golden.snapshot.concepts.length, 2);

// 清理
rmSync(tmp, { recursive: true, force: true });

console.log(`\nexport-golden-e2e: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
