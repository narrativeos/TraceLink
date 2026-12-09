// ============================================================================
// 黄金数据集用例组装（A2 方向2）· 纯函数
// ----------------------------------------------------------------------------
// 把人工复核确认的映射 + 标准/报告/概念数据组装为 golden 用例（tests/golden/*.json
// 格式），供 A1 评测体系（scripts/eval/run.mjs）消费。纯函数、无 DB 依赖，可单测。
// 形成"用得越多越准"飞轮：人工确认越多 → golden 集越大 → 评测越准 → 引擎越稳。
// ============================================================================

/**
 * 组装 golden 用例
 * @param {object} args
 * @param {string} args.standardId   标准 id
 * @param {string} args.reportId     报告 id
 * @param {string} args.standardNo   标准编号
 * @param {string} args.standardName 标准名称
 * @param {Array}  args.clauses      标准条款（clause_id/chapter_id/chapter_title/title/is_testable_item/requirement_type/keywords）
 * @param {Array}  args.clauseOnto   条款标引（clauseId/conceptId/conceptName）
 * @param {Array}  args.testItems    检测项（item_id/name/test_method）
 * @param {Array}  args.itemOnto     项标引（itemId/conceptId/conceptName）
 * @param {Array}  args.concepts     概念（id/name/parentId）
 * @param {Array}  args.relations    概念关系（fromConceptId/toConceptId/relation，含复核沉淀边）
 * @param {object} args.mappings     复核确认映射 {clause_id: item_id}
 * @param {string} [args.caseId]     用例 id（默认 case-<standard>-<report>）
 * @returns {object} golden 用例（tests/golden/*.json 格式）
 */
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: scripts/eval/export-golden.mjs

export function buildGoldenCase({
  standardId,
  reportId,
  standardNo,
  standardName,
  clauses,
  clauseOnto,
  testItems,
  itemOnto,
  concepts,
  relations,
  mappings,
  caseId,
}) {
  const id =
    caseId || `case-${String(standardId)}-${String(reportId)}`.replace(/[^a-zA-Z0-9_-]/g, "-");
  const m = mappings || {};
  return {
    id,
    description: `复核沉淀 golden（${standardNo} × ${reportId}）：人工确认 ${Object.keys(m).length} 条映射`,
    standard: {
      standard_id: standardId,
      standard_no: standardNo,
      standard_name: standardName,
      clauses: clauses || [],
      chapters: [],
      clauseOnto: clauseOnto || [],
      clauseRefs: [],
    },
    report: {
      report_id: reportId,
      subject: {},
      ontologyEntries: [],
      itemOnto: itemOnto || [],
      test_items: testItems || [],
    },
    snapshot: {
      concepts: concepts || [],
      properties: [],
      relations: relations || [],
    },
    expected: {
      excluded_chapters: [],
      excluded_dimensions: {},
      concept_candidates: {},
      assumed_matched: Object.keys(m),
      covered_clauses: {},
      mappings: m,
    },
  };
}
