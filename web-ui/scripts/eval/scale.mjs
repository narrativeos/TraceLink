// ============================================================================
// 数据规模观测（架构决策可观测性）· 纯 Node，无 DB 时跳过
// ----------------------------------------------------------------------------
// 图数据（概念/关系边/条款引用边）走「全量加载 + 内存遍历」模型，向量走暴力余弦
// （O(N)/查询）。规模越过阈值需重新评估存储/检索方案（如 sqlite-vec，见
// REMEDIATION_PLAN #29 / F1）。经 sqlite3 CLI 读真实 DB；无 DB（CI）→ 跳过。
//
// WP-1 说明：原 scripts/eval/run.mjs 的「概念召回评测」已退役（它跑的是前端克隆件
// candidateSet.js/conceptCandidates.js，已删；召回门禁由 Rust golden_prefilter.rs 负责）。
// 本脚本只保留其中的「数据规模观测」段（架构决策用，与召回无关）。
//
// 用法：node scripts/eval/scale.mjs   （或 npm run eval）
// ============================================================================
import { execSync } from "child_process";
import { existsSync } from "fs";
import { defaultDbPath } from "../lib/paths.mjs";

const SCALE_THRESHOLDS = {
  ontology_concepts: 50_000, // 全量加载建 ConceptIndex 的内存阈值
  concept_relations: 100_000, // 内存邻接表边数阈值
  clause_relations: 100_000, // 内存 BFS 边数阈值
  embeddings: 10_000 // 暴力余弦 O(N)/查询，REMEDIATION_PLAN F1「万级」上限
};

function readScale() {
  const db = process.env.TRACELINK_DB || defaultDbPath();
  if (!existsSync(db)) return null;
  try {
    const q = (sql) =>
      JSON.parse(execSync(`sqlite3 -json ${JSON.stringify(db)} ${JSON.stringify(sql)}`, { encoding: "utf8" }));
    const one = (table) => q(`SELECT COUNT(*) AS n FROM ${table}`)[0].n;
    const clauses = q("SELECT COUNT(*) AS n, COALESCE(SUM(is_testable_item), 0) AS testable FROM clauses")[0];
    return {
      db,
      ontology_concepts: one("ontology_concepts"),
      concept_relations: one("concept_relations"),
      review_concept_links: one("review_concept_links"),
      clause_relations: one("clause_relations"),
      clauses: clauses.n,
      clauses_testable: clauses.testable,
      report_items: one("report_items"),
      embeddings_by_collection: q(
        "SELECT collection, COUNT(*) AS n FROM embeddings GROUP BY collection ORDER BY n DESC"
      ).map((r) => ({ collection: r.collection, n: r.n }))
    };
  } catch (e) {
    console.warn(`  ⚠ 数据规模读取失败（${String(e.message).split("\n")[0]}），跳过该段`);
    return null;
  }
}

const scale = readScale();
if (!scale) {
  console.log("（未检测到本地 DB，跳过规模观测；可用 TRACELINK_DB 指定）");
  process.exit(0);
}

const fmt = (v) => v.toLocaleString("en-US");
const status = (v, t) => (v >= t ? "⚠️ 达阈值" : "✅");
console.log("## 数据规模（架构决策观测）\n");
console.log("| 指标 | 当前值 | 阈值 | 状态 |");
console.log("|------|--------|------|------|");
console.log(`| 概念 ontology_concepts | ${fmt(scale.ontology_concepts)} | ${fmt(SCALE_THRESHOLDS.ontology_concepts)} | ${status(scale.ontology_concepts, SCALE_THRESHOLDS.ontology_concepts)} |`);
console.log(`| 概念关系边 concept_relations | ${fmt(scale.concept_relations)} | ${fmt(SCALE_THRESHOLDS.concept_relations)} | ${status(scale.concept_relations, SCALE_THRESHOLDS.concept_relations)} |`);
console.log(`| 复核沉淀边 review_concept_links | ${fmt(scale.review_concept_links)} | — | ✅ |`);
console.log(`| 条款引用边 clause_relations | ${fmt(scale.clause_relations)} | ${fmt(SCALE_THRESHOLDS.clause_relations)} | ${status(scale.clause_relations, SCALE_THRESHOLDS.clause_relations)} |`);
console.log(`| 条款 clauses（可测） | ${fmt(scale.clauses)}（${fmt(scale.clauses_testable)}） | — | ✅ |`);
console.log(`| 检测项 report_items | ${fmt(scale.report_items)} | — | ✅ |`);
for (const r of scale.embeddings_by_collection) {
  console.log(`| 向量 embeddings·${r.collection} | ${fmt(r.n)} | ${fmt(SCALE_THRESHOLDS.embeddings)} | ${status(r.n, SCALE_THRESHOLDS.embeddings)} |`);
}
if (!scale.embeddings_by_collection.length) console.log("| 向量 embeddings | 0 | — | ✅ |");
console.log("");
console.log("> 阈值语义：概念/关系边/引用边走「全量加载 + 内存遍历」模型，越过需重新评估存储方案；");
console.log("> 向量越过触发 sqlite-vec 决策（REMEDIATION_PLAN #29 / F1，暴力余弦 O(N)/查询）。");
console.log(`> DB：\`${scale.db}\``);
