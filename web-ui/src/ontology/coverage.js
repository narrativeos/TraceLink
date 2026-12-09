// ============================================================================
// 本体覆盖度分析（P4 · 纯函数）
// ----------------------------------------------------------------------------
// 从已加载的内存数据（标准条款 + 条款级标引 + 标准级标引）计算覆盖度，
// 帮助快速定位「标引缺失」：
//   - unannotatedClauses：可测条款中无概念标引的（标引率）
//   - uncoveredConcepts：标准级标引了但无条款关联的概念
// 零副作用、零 LLM、零 DB，便于单测。
// ============================================================================

/**
 * 计算单个标准的本体覆盖度。
 * @param {object} args
 * @param {Array}  args.clauses      标准条款列表（含 clause_id / is_testable_item / title）
 * @param {Array}  args.clauseOnto   条款级标引 [{clauseId, conceptId, conceptName, relation, ...}]
 * @param {Array}  args.ontology     标准级标引 [{conceptId, propertyId, propertyValue}]
 * @returns {object} {
 *   testableTotal, annotatedTestable, annotationRate,   // 标引率
 *   unannotatedClauses: [{clause_id, title}],           // 未标引的可测条款
 *   stdConceptTotal, coveredConcepts,                   // 概念覆盖
 *   uncoveredConcepts: [conceptId]                      // 标准级标引但无条款关联的概念
 * }
 */
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/hooks/useOntologyManage.js, src/hooks/useStandardDetailData.js

export function standardCoverage({ clauses = [], clauseOnto = [], ontology = [] } = {}) {
  // ---- 条款标引率 ----
  const testableClauses = (clauses || []).filter((c) => c.is_testable_item);
  const annotatedClauseIds = new Set((clauseOnto || []).map((l) => l.clauseId).filter(Boolean));
  const unannotatedClauses = testableClauses
    .filter((c) => !annotatedClauseIds.has(c.clause_id))
    .map((c) => ({ clause_id: c.clause_id, title: c.title || "" }));
  const testableTotal = testableClauses.length;
  const annotatedTestable = testableTotal - unannotatedClauses.length;
  const annotationRate = testableTotal > 0 ? annotatedTestable / testableTotal : null;

  // ---- 概念覆盖（标准级标引的概念是否被条款级标引覆盖）----
  const stdConceptIds = [...new Set((ontology || []).map((e) => e.conceptId).filter(Boolean))];
  const clauseConceptIds = new Set((clauseOnto || []).map((l) => l.conceptId).filter(Boolean));
  const uncoveredConcepts = stdConceptIds.filter((id) => !clauseConceptIds.has(id));
  const coveredConcepts = stdConceptIds.length - uncoveredConcepts.length;

  return {
    testableTotal,
    annotatedTestable,
    annotationRate,
    unannotatedClauses,
    stdConceptTotal: stdConceptIds.length,
    coveredConcepts,
    uncoveredConcepts,
  };
}

/**
 * 全局孤儿概念：本体中无任何标引引用的概念 id 集合。
 * @param {Array}  concepts         全部概念 [{id, ...}]
 * @param {Set}    referencedIds    被标引引用的概念 id 集合（来自 DB 聚合查询）
 * @returns {string[]} 孤儿概念 id 列表
 */
export function orphanConceptIds(concepts, referencedIds) {
  const refSet = referencedIds instanceof Set ? referencedIds : new Set(referencedIds || []);
  return (concepts || []).filter((c) => c.id && !refSet.has(c.id)).map((c) => c.id);
}

/**
 * 关系密度分析（M4 P1）：横向关系（concept_relations）的密度 + 孤立概念检测。
 * 纯函数：从内存中的概念 + 关系计算，零副作用、零 LLM、零 DB，便于单测。
 * 用途：识别「孤立概念」（无任何横向关系）→ 关系稀疏提示 / 补充建议。
 * @param {Array} concepts   全部概念 [{id, ...}]
 * @param {Array} relations  概念横向关系 [{fromConceptId, toConceptId, relation, ...}]
 * @returns {object} {
 *   relationTotal,              // 关系总数
 *   conceptTotal,               // 概念总数
 *   avgDensity,                 // 平均每概念关系数（relationTotal / conceptTotal，无概念时 null）
 *   perConcept: {id: count},    // 每概念参与的关系数（每条边两端各 +1）
 *   isolatedConcepts: [id]      // 无任何横向关系的概念（孤立概念）
 * }
 */
export function relationDensity(concepts, relations) {
  const conceptIds = (concepts || []).map((c) => c.id).filter(Boolean);
  const conceptSet = new Set(conceptIds);
  const perConcept = {};
  for (const id of conceptIds) perConcept[id] = 0;
  for (const r of relations || []) {
    if (r.fromConceptId && conceptSet.has(r.fromConceptId)) perConcept[r.fromConceptId] += 1;
    if (r.toConceptId && conceptSet.has(r.toConceptId)) perConcept[r.toConceptId] += 1;
  }
  const relationTotal = (relations || []).length;
  const conceptTotal = conceptIds.length;
  const avgDensity = conceptTotal > 0 ? relationTotal / conceptTotal : null;
  const isolatedConcepts = conceptIds.filter((id) => perConcept[id] === 0);
  return { relationTotal, conceptTotal, avgDensity, perConcept, isolatedConcepts };
}

/**
 * 孤立关系检测（M4 P1）：关系一端概念不存在（数据一致性）。
 * 正常情况（ON DELETE CASCADE + plan.js 占位概念）不应出现；用于防御性数据校验。
 * @param {Array} concepts   全部概念 [{id, ...}]
 * @param {Array} relations  概念横向关系 [{fromConceptId, toConceptId, relation, ...}]
 * @returns {Array} 端点缺失（from 或 to 不在概念集）的关系列表
 */
export function orphanRelations(concepts, relations) {
  const conceptSet = new Set((concepts || []).map((c) => c.id).filter(Boolean));
  return (relations || []).filter(
    (r) => !conceptSet.has(r.fromConceptId) || !conceptSet.has(r.toConceptId)
  );
}

/**
 * 对称性度量（M4 P1）：标准侧 vs 报告侧关系贡献比。
 * 纯函数：从内存中的关系（含 sourceSide）计算，零副作用、零 LLM、零 DB，便于单测。
 * 用途：识别「报告侧不贡献关系」的不对称（本体只从标准侧生长）→ 提示补充报告侧标引。
 * 注：sourceSide 追踪领域侧（standard/report/manual），区别于 source（llm/manual/review 来源）。
 * @param {Array} relations 概念横向关系 [{fromConceptId, toConceptId, relation, sourceSide, ...}]
 * @returns {object} {
 *   standard, report, manual,   // 各侧贡献的关系数
 *   total,                       // 关系总数
 *   symmetryRatio,               // report/standard（standard=0 时 null）
 *   reportUnderContributing      // 标准侧有贡献但报告侧为 0（不对称）
 * }
 */
export function sideContribution(relations) {
  const counts = { standard: 0, report: 0, manual: 0 };
  for (const r of relations || []) {
    const side = r.sourceSide || "standard";
    if (Object.prototype.hasOwnProperty.call(counts, side)) counts[side] += 1;
    else counts.standard += 1; // 未知侧归入 standard（防御）
  }
  const { standard, report, manual } = counts;
  const total = standard + report + manual;
  const symmetryRatio = standard > 0 ? report / standard : null;
  const reportUnderContributing = standard > 0 && report === 0;
  return { standard, report, manual, total, symmetryRatio, reportUnderContributing };
}
