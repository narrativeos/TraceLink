// ============================================================================
// 章节结构对比 + 条款质量检查 单元测试
// ============================================================================
import assert from "node:assert";
import { compareChapterStructures, checkClauseQuality } from "../src/utils/chapterCompare.js";

let passed = 0, failed = 0;
function t(name, fn) {
  try { fn(); passed++; } catch (e) { failed++; console.error(`✗ FAIL: ${name}\n  ${e.message}`); }
}

// ---- compareChapterStructures ----
const stdA = {
  standard_no: "GB 50150",
  chapters: [
    { chapterId: "1", title: "总则", testable_count: 0 },
    { chapterId: "8", title: "电力变压器", testable_count: 15 },
    { chapterId: "10", title: "互感器", testable_count: 8 },
    { chapterId: "A", title: "附录A", testable_count: 3 }
  ]
};
const stdB = {
  standard_no: "DL/T 596",
  chapters: [
    { chapterId: "1", title: "总则", testable_count: 0 },
    { chapterId: "8", title: "变压器", testable_count: 12 },
    { chapterId: "11", title: "断路器", testable_count: 5 }
  ]
};

t("共有章节", () => {
  const r = compareChapterStructures(stdA, stdB);
  assert.strictEqual(r.common.length, 2);
  assert.strictEqual(r.common[0].chapterId, "1");
  assert.strictEqual(r.common[1].chapterId, "8");
});

t("仅 A 有的章节", () => {
  const r = compareChapterStructures(stdA, stdB);
  assert.strictEqual(r.onlyA.length, 2);
  assert(r.onlyA.some((c) => c.chapterId === "10"));
  assert(r.onlyA.some((c) => c.chapterId === "A"));
});

t("仅 B 有的章节", () => {
  const r = compareChapterStructures(stdA, stdB);
  assert.strictEqual(r.onlyB.length, 1);
  assert.strictEqual(r.onlyB[0].chapterId, "11");
});

t("summary 统计", () => {
  const r = compareChapterStructures(stdA, stdB);
  assert.strictEqual(r.summary.aTotal, 4);
  assert.strictEqual(r.summary.bTotal, 3);
  assert.strictEqual(r.summary.commonCount, 2);
  assert.strictEqual(r.summary.onlyACount, 2);
  assert.strictEqual(r.summary.onlyBCount, 1);
});

t("空标准", () => {
  const r = compareChapterStructures({}, {});
  assert.strictEqual(r.summary.aTotal, 0);
  assert.strictEqual(r.summary.bTotal, 0);
});

t("testable 差异", () => {
  const r = compareChapterStructures(stdA, stdB);
  const ch8 = r.common.find((c) => c.chapterId === "8");
  assert.strictEqual(ch8.testableA, 15);
  assert.strictEqual(ch8.testableB, 12);
});

// ---- checkClauseQuality ----
const goodStd = {
  clauses: [
    { clause_id: "1.0.1", title: "范围", chapter_id: "1", is_testable_item: 0 },
    { clause_id: "8.0.4", title: "绕组绝缘", chapter_id: "8", is_testable_item: 1 },
    { clause_id: "A.1", title: "附录条款", chapter_id: "A", is_testable_item: 1 }
  ],
  chapters: [
    { chapterId: "1", title: "总则" },
    { chapterId: "8", title: "电力变压器" },
    { chapterId: "A", title: "附录A" }
  ]
};

t("正常条款无问题", () => {
  const r = checkClauseQuality(goodStd);
  assert.strictEqual(r.issues.length, 0);
  assert.strictEqual(r.stats.total, 3);
  assert.strictEqual(r.stats.testable, 2);
});

const badStd = {
  clauses: [
    { clause_id: "abc-1.2", title: "", chapter_id: "99", is_testable_item: 1 },
    { clause_id: "8.0.4", title: "绕组", chapter_id: "8", is_testable_item: 1 }
  ],
  chapters: [{ chapterId: "8", title: "电力变压器" }]
};

t("异常 clause_id 格式", () => {
  const r = checkClauseQuality(badStd);
  assert(r.issues.some((i) => i.clauseId === "abc-1.2" && i.msg.includes("格式异常")));
});

t("可检测条款缺标题", () => {
  const r = checkClauseQuality(badStd);
  assert(r.issues.some((i) => i.clauseId === "abc-1.2" && i.msg.includes("缺少标题")));
});

t("chapter_id 不在章节表", () => {
  const r = checkClauseQuality(badStd);
  assert(r.issues.some((i) => i.clauseId === "abc-1.2" && i.msg.includes("不在章节表")));
});

console.log(`\nchapter-compare: ${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);