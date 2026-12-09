// ============================================================================
// 标准间章节结构对比（v18 章节实体）
// ----------------------------------------------------------------------------
// 对比两个（或多个）标准的章节结构差异：
//   - 仅 A 有的章节 / 仅 B 有的章节 / 共有章节
//   - 共有章节的 testable_count 差异
// 纯函数、无副作用，便于单测。
// ============================================================================

/**
 * 对比两个标准的章节结构
 * @param {object} stdA - 标准 A（含 chapters[]）
 * @param {object} stdB - 标准 B（含 chapters[]）
 * @returns {{
 *   onlyA: Array<{chapterId: string, title: string, testableCount: number}>,
 *   onlyB: Array<{chapterId: string, title: string, testableCount: number}>,
 *   common: Array<{chapterId: string, titleA: string, titleB: string, testableA: number, testableB: number}>,
 *   summary: { aTotal: number, bTotal: number, commonCount: number, onlyACount: number, onlyBCount: number }
 * }}
 */
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/StandardClausesTab.jsx, src/llm/useImportJobs.js

export function compareChapterStructures(stdA, stdB) {
  const chA = new Map((stdA?.chapters || []).map((c) => [c.chapterId, c]));
  const chB = new Map((stdB?.chapters || []).map((c) => [c.chapterId, c]));

  const onlyA = [];
  const onlyB = [];
  const common = [];

  for (const [cid, c] of chA) {
    if (chB.has(cid)) {
      const cb = chB.get(cid);
      common.push({
        chapterId: cid,
        titleA: c.title || "",
        titleB: cb.title || "",
        testableA: c.testable_count || 0,
        testableB: cb.testable_count || 0,
      });
    } else {
      onlyA.push({ chapterId: cid, title: c.title || "", testableCount: c.testable_count || 0 });
    }
  }
  for (const [cid, c] of chB) {
    if (!chA.has(cid)) {
      onlyB.push({ chapterId: cid, title: c.title || "", testableCount: c.testable_count || 0 });
    }
  }

  return {
    onlyA,
    onlyB,
    common,
    summary: {
      aTotal: chA.size,
      bTotal: chB.size,
      commonCount: common.length,
      onlyACount: onlyA.length,
      onlyBCount: onlyB.length,
    },
  };
}

/**
 * 条款数据质量检查（纯函数）
 * 检查条款是否"标准"：clause_id 格式、必要字段、chapter_id 一致性等
 * @param {object} standard - 标准对象（含 clauses[]、chapters[]）
 * @returns {{ issues: Array<{level: string, clauseId: string, msg: string}>, stats: {total: number, withChapter: number, testable: number} }}
 */
export function checkClauseQuality(standard) {
  const clauses = standard?.clauses || [];
  const chapters = new Set((standard?.chapters || []).map((c) => c.chapterId));
  const issues = [];
  let withChapter = 0;
  let testable = 0;

  for (const c of clauses) {
    const cid = c.clause_id || "";
    // 1. clause_id 格式检查：应为数字/点分数字/单大写字母（附录）/合成 ID（A-01）
    const valid =
      /^\d+(\.\d+)*(-\d+)?$/.test(cid) ||
      /^[A-Z](\.\d+)*(-\d+)?$/.test(cid) ||
      /^[A-Z]-\d+$/.test(cid);
    if (!valid && cid) {
      issues.push({ level: "warn", clauseId: cid, msg: `clause_id 格式异常: "${cid}"` });
    }
    // 2. 必要字段
    if (!c.title && c.is_testable_item) {
      issues.push({ level: "warn", clauseId: cid, msg: "可检测条款缺少标题" });
    }
    // 3. chapter_id 一致性（存储值 vs 章节表）
    if (c.chapter_id) {
      withChapter++;
      if (chapters.size > 0 && !chapters.has(c.chapter_id)) {
        issues.push({
          level: "info",
          clauseId: cid,
          msg: `chapter_id "${c.chapter_id}" 不在章节表中`,
        });
      }
    }
    if (c.is_testable_item) testable++;
  }

  return {
    issues,
    stats: { total: clauses.length, withChapter, testable },
  };
}
