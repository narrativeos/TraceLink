// ============================================================================
// P4 覆盖度分析单测：standardCoverage + orphanConceptIds（纯函数）
// ============================================================================
import { standardCoverage, orphanConceptIds, relationDensity, orphanRelations, sideContribution } from "../src/ontology/coverage.js";

let pass = 0, fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++; else { fail++; console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`); }
}

// ---- standardCoverage：标引率 + 未标引可测条款 + 未覆盖概念 ----

// 空数据 → 全零，annotationRate = null
t("空数据", standardCoverage({ clauses: [], clauseOnto: [], ontology: [] }), {
  testableTotal: 0, annotatedTestable: 0, annotationRate: null,
  unannotatedClauses: [], stdConceptTotal: 0, coveredConcepts: 0, uncoveredConcepts: []
});

// 3 个可测条款，2 个已标引 → 标引率 2/3
const clauses = [
  { clause_id: "7.1", is_testable_item: true, title: "A" },
  { clause_id: "7.2", is_testable_item: true, title: "B" },
  { clause_id: "7.3", is_testable_item: false, title: "C" }, // 不可测，不计入
  { clause_id: "7.4", is_testable_item: true, title: "D" }
];
const clauseOnto = [
  { clauseId: "7.1", conceptId: "c-t" },
  { clauseId: "7.2", conceptId: "c-oil" }
];
const cov1 = standardCoverage({ clauses, clauseOnto, ontology: [] });
t("标引率分母(可测)", cov1.testableTotal, 3);
t("已标引可测", cov1.annotatedTestable, 2);
t("标引率", Math.round(cov1.annotationRate * 100), Math.round((2 / 3) * 100));
t("未标引条款", cov1.unannotatedClauses.map((c) => c.clause_id), ["7.4"]);

// 概念覆盖：标准级标引 c-t + c-oil + c-x，条款级只覆盖 c-t + c-oil → c-x 未覆盖
const ontology = [
  { conceptId: "c-t" },
  { conceptId: "c-oil" },
  { conceptId: "c-x" }
];
const cov2 = standardCoverage({ clauses, clauseOnto, ontology });
t("标准级概念总数", cov2.stdConceptTotal, 3);
t("已覆盖概念", cov2.coveredConcepts, 2);
t("未覆盖概念", cov2.uncoveredConcepts, ["c-x"]);

// 全部覆盖 → 无未覆盖
const cov3 = standardCoverage({
  clauses,
  clauseOnto: [...clauseOnto, { clauseId: "7.4", conceptId: "c-x" }],
  ontology
});
t("全覆盖无未覆盖", cov3.uncoveredConcepts, []);
t("全覆盖标引率100%", Math.round(cov3.annotationRate * 100), 100);

// ---- orphanConceptIds：孤儿概念检测 ----
const concepts = [
  { id: "c-a" },
  { id: "c-b" },
  { id: "c-orphan" }
];
t("孤儿检测(Set)", orphanConceptIds(concepts, new Set(["c-a", "c-b"])), ["c-orphan"]);
t("孤儿检测(数组)", orphanConceptIds(concepts, ["c-a"]), ["c-b", "c-orphan"]);
t("无孤儿", orphanConceptIds(concepts, new Set(["c-a", "c-b", "c-orphan"])), []);
t("空引用全孤儿", orphanConceptIds(concepts, new Set()), ["c-a", "c-b", "c-orphan"]);

// ---- relationDensity：关系密度 + 孤立概念（M4 P1）----
const relConcepts = [
  { id: "c-a" },
  { id: "c-b" },
  { id: "c-c" },
  { id: "c-isolated" }
];
const rels = [
  { fromConceptId: "c-a", toConceptId: "c-b", relation: "part_of" },
  { fromConceptId: "c-b", toConceptId: "c-c", relation: "measures" }
];
const rd = relationDensity(relConcepts, rels);
t("关系总数", rd.relationTotal, 2);
t("概念总数", rd.conceptTotal, 4);
t("平均每概念关系数", rd.avgDensity, 0.5);
t("c-a 度数(一端)", rd.perConcept["c-a"], 1);
t("c-b 度数(两端各计)", rd.perConcept["c-b"], 2);
t("c-c 度数(一端)", rd.perConcept["c-c"], 1);
t("孤立概念(无关系)", rd.isolatedConcepts, ["c-isolated"]);

// 空数据 → 全零，avgDensity = null
t("空关系密度", relationDensity([], []), { relationTotal: 0, conceptTotal: 0, avgDensity: null, perConcept: {}, isolatedConcepts: [] });
// 有概念无关系 → 全部孤立
t("无关系全孤立", relationDensity(relConcepts, []).isolatedConcepts, ["c-a", "c-b", "c-c", "c-isolated"]);
// 端点不在概念集的关系不计入 perConcept（但仍计入 relationTotal）
t("幽灵端点不计度数", relationDensity(relConcepts, [{ fromConceptId: "c-ghost", toConceptId: "c-a", relation: "part_of" }]).perConcept["c-a"], 1);

// ---- orphanRelations：孤立关系检测（M4 P1）----
t("无孤立关系", orphanRelations(relConcepts, rels), []);
t("检测 from 缺失", orphanRelations(relConcepts, [{ fromConceptId: "c-ghost", toConceptId: "c-a", relation: "part_of" }]), [{ fromConceptId: "c-ghost", toConceptId: "c-a", relation: "part_of" }]);
t("检测 to 缺失", orphanRelations(relConcepts, [{ fromConceptId: "c-a", toConceptId: "c-ghost", relation: "measures" }]).length, 1);
t("空关系无孤立", orphanRelations(relConcepts, []), []);
t("空概念全孤立", orphanRelations([], rels).length, 2);

// ---- sideContribution：对称性度量（M4 P1）----
// 空关系 → 全零，symmetryRatio = null
t("空对称", sideContribution([]), { standard: 0, report: 0, manual: 0, total: 0, symmetryRatio: null, reportUnderContributing: false });
// 仅标准侧贡献 → reportUnderContributing = true（不对称）
t("仅标准侧(不对称)", sideContribution([
  { fromConceptId: "a", toConceptId: "b", relation: "part_of", sourceSide: "standard" },
  { fromConceptId: "b", toConceptId: "c", relation: "measures", sourceSide: "standard" }
]), { standard: 2, report: 0, manual: 0, total: 2, symmetryRatio: 0, reportUnderContributing: true });
// 标准 2 + 报告 1 → ratio = 0.5，对称
t("标准2报告1", sideContribution([
  { sourceSide: "standard" }, { sourceSide: "standard" }, { sourceSide: "report" }
]), { standard: 2, report: 1, manual: 0, total: 3, symmetryRatio: 0.5, reportUnderContributing: false });
// 含手动 → manual 单独计数
t("含手动", sideContribution([
  { sourceSide: "standard" }, { sourceSide: "report" }, { sourceSide: "manual" }
]), { standard: 1, report: 1, manual: 1, total: 3, symmetryRatio: 1, reportUnderContributing: false });
// 无 sourceSide → 默认归入 standard
t("无sourceSide默认standard", sideContribution([{ fromConceptId: "a", toConceptId: "b" }]), { standard: 1, report: 0, manual: 0, total: 1, symmetryRatio: 0, reportUnderContributing: true });
// 仅报告侧（standard=0）→ symmetryRatio = null，reportUnderContributing = false
t("仅报告侧", sideContribution([{ sourceSide: "report" }]), { standard: 0, report: 1, manual: 0, total: 1, symmetryRatio: null, reportUnderContributing: false });

console.log(`\ncoverage: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
