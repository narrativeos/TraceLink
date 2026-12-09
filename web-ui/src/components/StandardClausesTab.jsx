// ============================================================================
// 标准详情 -「条款」tab：按章节分组的条款树 + 未归章条款 + 章节结构对比
// 从 StandardDetailDialog 拆出（P3）；数据由 useStandardDetailData 提供
// ============================================================================
import { useMemo } from "react";
import { compareChapterStructures } from "../utils/chapterCompare";
import { compareClauseIds, deriveChapterId } from "../utils/clauseOrder";
import LatexText from "./LatexText";

// 条款角色中文标签
const ROLE_LABEL = {
  criterion: "验收标准",
  method: "检验方法",
  subject: "检验对象",
  applicability: "适用条件",
  procedure: "操作程序",
  general: "一般规定",
  reference: "引用",
  definition: "定义",
  reporting: "报告要求",
};

const CHAPTER_ROLE_LABEL = {
  scope: "范围",
  normative_refs: "引用文件",
  terms: "术语定义",
  test: "试验",
  inspection: "验收",
  appendix: "附录",
  design: "设计",
  general: "一般",
};

export default function StandardClausesTab({
  filtered,
  chapters,
  collapsedChapters,
  toggleChapter,
  onClauseClick,
  selected,
  expanded,
  onPageClauses,
  clauseOntoByClause,
  refsByClause,
  ontologyNames,
  otherChapters,
  otherStandards,
}) {
  // ---- 合并视图：按章节分组条款（deriveChapterId 反推）----
  const groupedClauses = useMemo(() => {
    const chapterMap = {}; // chapterId -> { chapter, clauses: [] }
    const orphans = []; // 无章节归属的条款（A-01 等）
    for (const c of filtered) {
      const chId = deriveChapterId(c.clause_id);
      if (chId) {
        if (!chapterMap[chId]) chapterMap[chId] = { chapter: null, clauses: [] };
        chapterMap[chId].clauses.push(c);
      } else {
        orphans.push(c);
      }
    }
    // 填充章节元数据
    for (const [chId, group] of Object.entries(chapterMap)) {
      const ch = chapters.find((c) => c.chapterId === chId);
      group.chapter = ch || null;
    }
    // 按章节自然序排列
    const entries = Object.entries(chapterMap).sort(([a], [b]) => compareClauseIds(a, b));
    return { orphans, entries };
  }, [filtered, chapters]);

  return (
    <>
      {/* 无章节归属的条款（前置部分 A-01 等） */}
      {groupedClauses.orphans.map((c) => (
        <div
          key={c.clause_id}
          className={
            "cmp-row" +
            (selected === c.clause_id ? " sel" : "") +
            (onPageClauses.has(c.clause_id) ? " on-page" : "")
          }
          onClick={() => onClauseClick(c)}
        >
          <div className="flex items-center gap-2">
            <span className="w-12 flex-none font-mono text-[11px] text-slate-400">
              {c.clause_id}
            </span>
            <span className="flex-1 truncate text-[12.5px] text-slate-700" title={c.title}>
              <LatexText text={c.title} />
            </span>
            {(() => {
              const role = c.clause_role;
              return role && role !== "general" ? (
                <span className="chip purple flex-none text-[9px]" title={ROLE_LABEL[role] || role}>
                  {ROLE_LABEL[role] || role}
                </span>
              ) : null;
            })()}
            {c.source_page ? (
              <span className="chip blue flex-none">P.{c.source_page}</span>
            ) : (
              <span className="chip gray flex-none">无页码</span>
            )}
            {c.is_testable_item && <span className="chip green flex-none">可检</span>}
          </div>
        </div>
      ))}
      {/* 按章节分组的条款树 */}
      {groupedClauses.entries.map(([chId, group]) => {
        const ch = group.chapter;
        const isCollapsed = collapsedChapters.has(chId);
        return (
          <div key={chId}>
            {/* 章节头：可折叠 */}
            <div
              className="flex cursor-pointer items-center gap-1.5 border-b border-slate-100 bg-slate-50/80 px-3 py-1.5 transition-colors select-none hover:bg-slate-100/60"
              onClick={() => toggleChapter(chId)}
            >
              <span className="w-3.5 flex-none text-center text-[10px] text-slate-400">
                {isCollapsed ? "▶" : "▼"}
              </span>
              <span className="flex-none font-mono text-[11px] font-semibold text-slate-500">
                {chId}
              </span>
              {ch?.title && (
                <span className="truncate text-[12px] font-semibold text-slate-700">
                  <LatexText text={ch.title} />
                </span>
              )}
              {(() => {
                const chRole = ch?.chapter_role;
                return chRole && chRole !== "general" ? (
                  <span
                    className="chip purple flex-none text-[9px]"
                    title={CHAPTER_ROLE_LABEL[chRole] || chRole}
                  >
                    {CHAPTER_ROLE_LABEL[chRole] || chRole}
                  </span>
                ) : null;
              })()}
              {ch?.scopeSource === "declared" && (
                <span className="chip yellow flex-none text-[9px]" title="本章显式声明了适配范围">
                  声明范围
                </span>
              )}
              {ch?.test_mode === "chapter" && (
                <span className="chip purple flex-none text-[9px]" title="章节级可检">
                  章节级
                </span>
              )}
              <span className="ml-auto flex-none text-[10px] text-slate-400 tabular-nums">
                {group.clauses.length} 条
                {ch?.testable_count > 0 ? ` · ${ch.testable_count} 可检` : ""}
              </span>
            </div>
            {/* 章节 scope + 概念（展开时） */}
            {!isCollapsed && ch?.scope && (
              <div
                className="truncate border-b border-slate-50 px-4 py-1 pl-9 text-[10.5px] text-slate-500"
                title={ch.scope}
              >
                {ch.scope}
              </div>
            )}
            {!isCollapsed && (ch?.concepts || []).length > 0 && (
              <div className="flex flex-wrap gap-1 border-b border-slate-50 px-4 py-1 pl-9">
                {ch.concepts.map((e) => (
                  <span key={e.conceptId} className="chip blue text-[9px]">
                    {ontologyNames.concepts[e.conceptId]?.name || e.conceptId}
                  </span>
                ))}
              </div>
            )}
            {/* 条款列表 */}
            {!isCollapsed &&
              group.clauses.map((c) => (
                <div
                  key={c.clause_id}
                  className={
                    "cmp-row" +
                    (selected === c.clause_id ? " sel" : "") +
                    (onPageClauses.has(c.clause_id) ? " on-page" : "")
                  }
                  style={{ paddingLeft: "2.25rem" }}
                  onClick={() => onClauseClick(c)}
                >
                  <div className="flex items-center gap-2">
                    <span className="w-14 flex-none font-mono text-[11px] text-slate-400">
                      {c.clause_id}
                    </span>
                    <span className="flex-1 truncate text-[12.5px] text-slate-700" title={c.title}>
                      <LatexText text={c.title} />
                    </span>
                    {(() => {
                      const role = c.clause_role;
                      return role && role !== "general" ? (
                        <span
                          className="chip purple flex-none text-[9px]"
                          title={ROLE_LABEL[role] || role}
                        >
                          {ROLE_LABEL[role] || role}
                        </span>
                      ) : null;
                    })()}
                    {c.source_page ? (
                      <span className="chip blue flex-none">P.{c.source_page}</span>
                    ) : (
                      <span className="chip gray flex-none">无页码</span>
                    )}
                    {c.is_testable_item && <span className="chip green flex-none">可检</span>}
                  </div>
                  {expanded === c.clause_id && (
                    <>
                      <div className="mt-1.5 mb-1 rounded-md border border-slate-100 bg-slate-50 p-2 pl-16 text-[11.5px] leading-relaxed whitespace-pre-wrap text-slate-600">
                        {c.content ? <LatexText text={c.content} /> : "（无正文，该条款为标题）"}
                      </div>
                      {(clauseOntoByClause[c.clause_id] || []).length > 0 && (
                        <div className="mt-1 flex flex-wrap gap-1 pl-16">
                          {clauseOntoByClause[c.clause_id].map((l, i) => (
                            <span
                              key={i}
                              className={
                                "chip text-[10px] " +
                                (l.relation === "constrains" ? "yellow" : "blue")
                              }
                              title={
                                l.relation === "constrains"
                                  ? "约束（constrains）"
                                  : "适用（applies_to）"
                              }
                            >
                              {l.conceptName || l.conceptId}
                              {l.propertyName
                                ? ` · ${l.propertyName}${l.propertyValue ? "=" + l.propertyValue : ""}`
                                : ""}
                            </span>
                          ))}
                        </div>
                      )}
                      {(refsByClause[c.clause_id] || []).length > 0 && (
                        <div className="mt-1 mb-1 flex flex-wrap gap-1 pl-16">
                          {refsByClause[c.clause_id].map((r) => (
                            <span
                              key={r.toClauseId}
                              className="chip gray text-[10px]"
                              title="引用（references）"
                            >
                              引用 {r.toClauseId}
                            </span>
                          ))}
                        </div>
                      )}
                    </>
                  )}
                </div>
              ))}
          </div>
        );
      })}
      {/* 章节结构对比（v18） */}
      {chapters.length > 0 && Object.values(otherChapters).some((chs) => chs.length > 0) && (
        <div className="mt-2 border-t-2 border-slate-200 px-3 py-2">
          <div className="mb-1.5 text-[11px] font-semibold text-slate-500">与其他标准对比</div>
          {(otherStandards || []).map((other) => {
            const otherChs = otherChapters[other.standard_id];
            if (!otherChs?.length) return null;
            const cmp = compareChapterStructures({ chapters }, { chapters: otherChs });
            if (
              cmp.summary.commonCount === 0 &&
              cmp.summary.onlyACount === 0 &&
              cmp.summary.onlyBCount === 0
            )
              return null;
            return (
              <div key={other.standard_id} className="mb-2 text-[11px]">
                <div className="mb-0.5 font-medium text-slate-600">
                  vs {other.standard_no || other.standard_id}
                  <span className="ml-1 text-slate-400">
                    （共 {cmp.summary.commonCount} / 仅本 {cmp.summary.onlyACount} / 仅彼{" "}
                    {cmp.summary.onlyBCount}）
                  </span>
                </div>
                {cmp.onlyA.length > 0 && (
                  <div className="text-emerald-700">
                    仅本：{cmp.onlyA.map((c) => c.title || c.chapterId).join("、")}
                  </div>
                )}
                {cmp.onlyB.length > 0 && (
                  <div className="text-amber-700">
                    仅彼：{cmp.onlyB.map((c) => c.title || c.chapterId).join("、")}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
      {filtered.length === 0 && (
        <div className="text-muted-foreground py-10 text-center text-[11.5px]">无匹配条款</div>
      )}
    </>
  );
}
