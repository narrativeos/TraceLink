// ============================================================================
// Tauri invoke mock（headless 匹配阶段测试用）
// ----------------------------------------------------------------------------
// 把 @tauri-apps/api/core 的 invoke 接到真实 SQLite DB（sqlite3 CLI），
// 让 pipeline/matchingGraph 的 db.* 调用在纯 Node 下读真实数据。
// 向量检索返回空（报告4 无向量，避免报告2 陈旧向量噪声）→ 匹配走关键词+概念两路。
// LLM / embedding 走真实 Ollama（client.js / embeddings.js 直接 HTTP，不经 db）。
// ============================================================================
import { execSync } from "child_process";
import fs from "fs";
import { defaultDbPath } from "../../scripts/lib/paths.mjs";

const DB = process.env.TRACELINK_DB || defaultDbPath();
const q = (sql) => {
  try {
    const o = execSync(`sqlite3 -json "${DB}" "${sql}"`, { encoding: "utf8", maxBuffer: 50 * 1024 * 1024 }).trim();
    return o ? JSON.parse(o) : [];
  } catch (e) {
    return [];
  }
};

export async function invoke(cmd, args = {}) {
  switch (cmd) {
    case "get_setting": {
      const rows = q(`SELECT value FROM settings WHERE key='${args.key}';`);
      return rows[0]?.value || null;
    }
    case "list_ontology_concepts":
      return q("SELECT id, name, aliases, parent_id, kind, source, created_at FROM ontology_concepts ORDER BY name;").map((c) => ({
        id: c.id, name: c.name, aliases: c.aliases, parentId: c.parent_id, kind: c.kind, source: c.source, createdAt: c.created_at
      }));
    case "list_ontology_properties":
      return q("SELECT id, name, unit FROM ontology_properties;").map((p) => ({ id: p.id, name: p.name, unit: p.unit }));
    // ---- v15 层级数据（runAlignment 的 runStageMatching 需要）----
    case "get_standard_chapters": {
      const rows = q(`SELECT chapter_id, title, scope, scope_source, level, seq, clause_count, testable_count FROM standard_chapters WHERE standard_id='${args.standardId}' ORDER BY seq, chapter_id;`);
      const con = q(`SELECT chapter_id, concept_id FROM chapter_ontology WHERE standard_id='${args.standardId}';`);
      const byCh = {};
      for (const c of con) (byCh[c.chapter_id] ||= []).push({ conceptId: c.concept_id, propertyId: null, propertyValue: null });
      return rows.map((r) => ({ chapterId: r.chapter_id, title: r.title, scope: r.scope, scopeSource: r.scope_source, level: r.level || 1, seq: r.seq || 0, clause_count: r.clause_count || 0, testable_count: r.testable_count || 0, concepts: byCh[r.chapter_id] || [] }));
    }
    // 对齐前本体体检（WP-11 C2）：与 Rust 侧 ontology_incomplete_standards_impl 同判据 ——
    // 数实况边数而非读 clause_onto_status（历史库里该列可能仍是级联清空前的 'done'）。
    case "check_ontology_integrity": {
      const ids = (args.standardIds || []).map((s) => `'${s}'`).join(",");
      if (!ids) return [];
      return q(`SELECT s.standard_id, s.standard_no, s.standard_name, s.clause_onto_status,
        (SELECT COUNT(*) FROM clauses c WHERE c.standard_id=s.standard_id AND c.is_testable_item=1) testable,
        (SELECT COUNT(*) FROM clause_ontology co WHERE co.standard_id=s.standard_id) edges
        FROM standards s WHERE s.standard_id IN (${ids}) ORDER BY s.standard_no;`)
        .filter((r) => r.testable > 0 && r.edges === 0)
        .map((r) => ({
          standard_id: r.standard_id,
          standard_no: r.standard_no,
          standard_name: r.standard_name,
          clause_onto_status: r.clause_onto_status,
          testable_clauses: r.testable,
          ontology_edges: r.edges
        }));
    }
    case "get_clause_ontology":
      return q(`SELECT co.clause_id, co.concept_id, oc.name concept_name, co.property_id, op.name property_name, co.property_value, co.relation FROM clause_ontology co LEFT JOIN ontology_concepts oc ON oc.id=co.concept_id LEFT JOIN ontology_properties op ON op.id=co.property_id WHERE co.standard_id='${args.standardId}';`).map((r) => ({ clauseId: r.clause_id, conceptId: r.concept_id, conceptName: r.concept_name, propertyId: r.property_id || null, propertyName: r.property_name, propertyValue: r.property_value, relation: r.relation }));
    case "get_item_ontology":
      return q(`SELECT io.item_id, ri.name item_name, io.concept_id, oc.name concept_name, op.name property_name, io.relation FROM item_ontology io JOIN report_items ri ON ri.item_id=io.item_id LEFT JOIN ontology_concepts oc ON oc.id=io.concept_id LEFT JOIN ontology_properties op ON op.id=io.property_id WHERE ri.report_id='${args.reportId}';`).map((r) => ({ itemId: r.item_id, itemName: r.item_name, conceptId: r.concept_id, conceptName: r.concept_name, propertyName: r.property_name, relation: r.relation }));
    case "get_report_ontology":
      return q(`SELECT concept_id, property_id, property_value FROM report_ontology WHERE report_id='${args.reportId}';`).map((r) => ({ conceptId: r.concept_id, propertyId: r.property_id || null, propertyValue: r.property_value }));
    case "get_clause_relations":
      return q(`SELECT from_clause_id, to_clause_id, relation FROM clause_relations WHERE standard_id='${args.standardId}';`).map((r) => ({ fromClauseId: r.from_clause_id, toClauseId: r.to_clause_id, relation: r.relation }));
    // ---- 领域门控数据（loadDomainMaps；无绑定则领域门控放行）----
    case "list_standard_domains":
      return q(`SELECT sd.standard_id, d.id, d.name FROM standard_domains sd JOIN domains d ON sd.domain_id=d.id;`).map((r) => ({ standardId: r.standard_id, domainId: r.id, domainName: r.name }));
    case "list_domains":
      return q(`SELECT id, name FROM domains;`).map((r) => ({ id: r.id, name: r.name }));
    case "vector_search":
      return []; // 禁用向量路（见文件头说明）
    default:
      return null;
  }
}

export default { invoke };