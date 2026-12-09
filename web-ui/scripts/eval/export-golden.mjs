// ============================================================================
// 复核结果 → 黄金数据集导出工具（A2 方向2）
// ----------------------------------------------------------------------------
// 把人工复核确认的映射（review_provenance action=confirm）导出为 golden 用例
// （tests/golden/*.json），供 Rust 召回门禁（src-tauri/tests/golden_prefilter.rs）
// 与 JS 侧标准适用性回归（tests/eval-matching.mjs）消费。
// 形成"用得越多越准"飞轮：人工确认越多 → golden 集越大 → 评测越准。
//
// 用法：
//   node scripts/eval/export-golden.mjs <standard_id> <report_id> [output_id] [--out <dir>]
//   TRACELINK_DB=/path/to/db node scripts/eval/export-golden.mjs STD-UDC RPT-xxx
//
// 依赖：sqlite3 CLI（macOS 自带；Linux: apt install sqlite3）
// DB 路径：TRACELINK_DB 环境变量，默认 ~/.TraceLink/tracelink.db（TRACELINK_HOME 可覆盖）
// ============================================================================
import { execSync } from "child_process";
import { writeFileSync, existsSync, mkdirSync } from "fs";
import { dirname, join } from "path";
import { fileURLToPath } from "url";
import { buildGoldenCase } from "../../src/utils/goldenBuilder.js";
import { defaultDbPath } from "../lib/paths.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const DB = process.env.TRACELINK_DB || defaultDbPath();
const esc = (s) => String(s).replace(/'/g, "''");
const q = (sql) => {
  const o = execSync(`sqlite3 -json "${DB}" "${sql}"`, { encoding: "utf8", maxBuffer: 50 * 1024 * 1024 }).trim();
  return o ? JSON.parse(o) : [];
};

// ---- 解析参数：位置参数（standard_id, report_id, output_id）+ --out <dir> ----
const args = process.argv.slice(2);
const outIdx = args.indexOf("--out");
const outDir = outIdx >= 0 ? args[outIdx + 1] : join(__dirname, "..", "..", "tests", "golden");
const positional = args.filter((a, i) => a !== "--out" && args[i - 1] !== "--out");
const [standardId, reportId, outId] = positional;

if (!standardId || !reportId) {
  console.error("用法: node scripts/eval/export-golden.mjs <standard_id> <report_id> [output_id] [--out <dir>]");
  console.error("环境变量 TRACELINK_DB 可指定 DB 路径（默认 ~/.TraceLink/tracelink.db）");
  process.exit(1);
}
if (!existsSync(DB)) {
  console.error(`DB 不存在: ${DB}（用 TRACELINK_DB 指定路径）`);
  process.exit(1);
}

// 1. 复核确认映射（review_provenance action=confirm，取最新；驳回不进正例集）
const confirms = q(
  `SELECT clause_id, item_id, reviewed_at FROM review_provenance
   WHERE action='confirm' AND standard_id='${esc(standardId)}' AND report_id='${esc(reportId)}'
     AND item_id IS NOT NULL ORDER BY reviewed_at DESC;`
);
const mappings = {};
for (const c of confirms) if (!mappings[c.clause_id]) mappings[c.clause_id] = c.item_id;
if (!Object.keys(mappings).length) {
  console.error(`该 standard×report 无复核确认映射（review_provenance action=confirm）`);
  process.exit(1);
}

// 2. 标准（clauses + clauseOnto）
const stdRow = q(`SELECT standard_no, standard_name FROM standards WHERE standard_id='${esc(standardId)}';`)[0];
if (!stdRow) { console.error(`标准不存在: ${standardId}`); process.exit(1); }
const clauses = q(`SELECT clause_id, title, chapter_id, chapter_title, requirement_type, is_testable_item, keywords FROM clauses WHERE standard_id='${esc(standardId)}';`).map((c) => ({
  clause_id: c.clause_id, chapter_id: c.chapter_id, chapter_title: c.chapter_title, title: c.title,
  is_testable_item: !!c.is_testable_item, requirement_type: c.requirement_type,
  keywords: c.keywords ? JSON.parse(c.keywords) : []
}));
const clauseOnto = q(`SELECT co.clause_id, co.concept_id, oc.name concept_name FROM clause_ontology co LEFT JOIN ontology_concepts oc ON oc.id=co.concept_id WHERE co.standard_id='${esc(standardId)}';`).map((r) => ({ clauseId: r.clause_id, conceptId: r.concept_id, conceptName: r.concept_name }));

// 3. 报告（test_items + itemOnto）
const repRow = q(`SELECT subject FROM reports WHERE report_id='${esc(reportId)}';`)[0];
if (!repRow) { console.error(`报告不存在: ${reportId}`); process.exit(1); }
const testItems = q(`SELECT item_id, name, test_method FROM report_items WHERE report_id='${esc(reportId)}';`).map((r) => ({ item_id: r.item_id, name: r.name, test_method: r.test_method }));
const itemOnto = q(`SELECT io.item_id, io.concept_id, oc.name concept_name FROM item_ontology io JOIN report_items ri ON ri.item_id=io.item_id LEFT JOIN ontology_concepts oc ON oc.id=io.concept_id WHERE ri.report_id='${esc(reportId)}';`).map((r) => ({ itemId: r.item_id, conceptId: r.concept_id, conceptName: r.concept_name }));

// 4. 快照（概念 + 关系：concept_relations ∪ review_concept_links(scope IN global, standard_id)）
const concepts = q(`SELECT id, name, parent_id FROM ontology_concepts;`).map((c) => ({ id: c.id, name: c.name, parentId: c.parent_id }));
const conceptRelations = q(`SELECT from_concept_id, to_concept_id, relation FROM concept_relations;`).map((r) => ({ fromConceptId: r.from_concept_id, toConceptId: r.to_concept_id, relation: r.relation }));
const reviewLinks = q(`SELECT from_concept_id, to_concept_id, relation FROM review_concept_links WHERE scope IN ('global', '${esc(standardId)}');`).map((r) => ({ fromConceptId: r.from_concept_id, toConceptId: r.to_concept_id, relation: r.relation }));
const relations = [...conceptRelations, ...reviewLinks];

// 5. 组装 + 写文件
const golden = buildGoldenCase({
  standardId, reportId, standardNo: stdRow.standard_no, standardName: stdRow.standard_name,
  clauses, clauseOnto, testItems, itemOnto, concepts, relations, mappings, caseId: outId
});
mkdirSync(outDir, { recursive: true });
const outPath = join(outDir, `${golden.id}.json`);
writeFileSync(outPath, JSON.stringify(golden, null, 2));
console.log(`✅ 导出 golden 用例: ${outPath}`);
console.log(`   映射 ${Object.keys(mappings).length} 条，条款 ${clauses.length}，检测项 ${testItems.length}，概念 ${concepts.length}，关系 ${relations.length}`);
console.log(`   跑评测: npm run eval`);
