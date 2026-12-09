// ============================================================================
// 黄金数据集用例组装（A2 方向2）· buildGoldenCase 纯函数单测
// 验证复核确认映射 + 标准/报告/概念数据 → golden 用例格式（tests/golden/*.json）。
// 纯 Node、无 DB / LLM，可纳入 CI。
// ============================================================================
import { buildGoldenCase } from "../src/utils/goldenBuilder.js";

let pass = 0, fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++; else { fail++; console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`); }
}

const golden = buildGoldenCase({
  standardId: "STD-1", reportId: "RPT-1", standardNo: "GB/T 1", standardName: "标准1",
  clauses: [{ clause_id: "3.1", chapter_id: "3", chapter_title: "3 主变", title: "主变试验", is_testable_item: true, requirement_type: "mandatory", keywords: ["主变"] }],
  clauseOnto: [{ clauseId: "3.1", conceptId: "c-主变", conceptName: "主变" }],
  testItems: [{ item_id: "i1", name: "主变压器变比", test_method: "变比电桥" }],
  itemOnto: [{ itemId: "i1", conceptId: "c-主变压器", conceptName: "主变压器" }],
  concepts: [{ id: "c-主变", name: "主变", parentId: null }, { id: "c-主变压器", name: "主变压器", parentId: null }],
  relations: [{ fromConceptId: "c-主变", toConceptId: "c-主变压器", relation: "related_to" }],
  mappings: { "3.1": "i1" }
});

t("id 默认", golden.id, "case-STD-1-RPT-1");
t("standard_id", golden.standard.standard_id, "STD-1");
t("standard_no", golden.standard.standard_no, "GB/T 1");
t("clauses 长度", golden.standard.clauses.length, 1);
t("clauseOnto 长度", golden.standard.clauseOnto.length, 1);
t("test_items 长度", golden.report.test_items.length, 1);
t("itemOnto 长度", golden.report.itemOnto.length, 1);
t("concepts 长度", golden.snapshot.concepts.length, 2);
t("relations 长度", golden.snapshot.relations.length, 1);
t("mappings", golden.expected.mappings, { "3.1": "i1" });
t("assumed_matched", golden.expected.assumed_matched, ["3.1"]);
t("description 含确认数", golden.description.includes("1 条映射"), true);
t("caseId 自定义", buildGoldenCase({ standardId: "S", reportId: "R", mappings: {}, caseId: "my-case" }).id, "my-case");
t("空 mappings", buildGoldenCase({ standardId: "S", reportId: "R", mappings: {} }).expected.mappings, {});

console.log(`\nexport-golden: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
