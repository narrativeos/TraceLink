// ============================================================================
// 标准详情 -「本体」tab：覆盖度摘要 + 概念分组（标准级标引 + 条款级关联）
// 从 StandardDetailDialog 拆出（P3）；数据由 useStandardDetailData 提供
// ============================================================================
export default function StandardOntologyTab({ loading, ontologyGroups, ontologyNames, coverage }) {
  if (loading) {
    return <div className="text-muted-foreground py-10 text-center text-[11.5px]">加载中…</div>;
  }
  return (
    <>
      {/* 覆盖度摘要（P4）：标引率 + 未标引可测条款 + 未覆盖概念 */}
      {(coverage.testableTotal > 0 || coverage.stdConceptTotal > 0) && (
        <div className="border-b-2 border-slate-200 bg-slate-50/60 px-3 py-2">
          <div className="mb-1.5 text-[11px] font-semibold text-slate-500">覆盖度</div>
          <div className="flex flex-wrap items-center gap-3 text-[11px]">
            {coverage.testableTotal > 0 && (
              <span
                className={
                  coverage.annotationRate >= 0.8
                    ? "text-emerald-600"
                    : coverage.annotationRate >= 0.5
                      ? "text-amber-600"
                      : "text-red-600"
                }
                title="可测条款中已标引概念的比例"
              >
                标引率 {Math.round(coverage.annotationRate * 100)}%（
                {coverage.annotatedTestable}/{coverage.testableTotal} 条款）
              </span>
            )}
            {coverage.stdConceptTotal > 0 && (
              <span className="text-slate-600" title="标准级标引的概念中，被条款级标引覆盖的比例">
                概念覆盖 {coverage.coveredConcepts}/{coverage.stdConceptTotal}
              </span>
            )}
          </div>
          {coverage.unannotatedClauses.length > 0 && (
            <div className="mt-1.5 text-[10.5px] text-amber-700">
              未标引可测条款（{coverage.unannotatedClauses.length}）：
              {coverage.unannotatedClauses
                .slice(0, 8)
                .map((c) => c.clause_id)
                .join("、")}
              {coverage.unannotatedClauses.length > 8 ? "…" : ""}
            </div>
          )}
          {coverage.uncoveredConcepts.length > 0 && (
            <div className="mt-1 text-[10.5px] text-amber-700">
              未覆盖概念（{coverage.uncoveredConcepts.length}）：
              {coverage.uncoveredConcepts
                .slice(0, 8)
                .map((id) => ontologyNames.concepts[id]?.name || id)
                .join("、")}
              {coverage.uncoveredConcepts.length > 8 ? "…" : ""}
            </div>
          )}
        </div>
      )}
      {ontologyGroups.length === 0 ? (
        <div className="text-muted-foreground py-10 text-center text-[11.5px]">
          无本体标引（导入时由 LLM 自动标引生成；缺失的将在启动时自动补全）
        </div>
      ) : (
        ontologyGroups.map((g) => (
          <div key={g.concept.id} className="border-b border-slate-100 px-3 py-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="chip blue">{g.concept.name}</span>
              {g.concept.kind && <span className="chip gray">{g.concept.kind}</span>}
              {g.concept.parentName && (
                <span className="text-[10px] text-slate-400">上级：{g.concept.parentName}</span>
              )}
            </div>
            {g.concept.description && (
              <div className="mt-1 text-[11px] text-slate-500">{g.concept.description}</div>
            )}
            {g.entries.length > 0 && (
              <div className="mt-1.5 flex flex-wrap gap-1 pl-3">
                {g.entries.map((e, i) => {
                  const p = ontologyNames.properties[e.propertyId];
                  return (
                    <span key={i} className="chip gray" title={p?.description || ""}>
                      {p?.name || e.propertyId}
                      {e.propertyValue ? ` = ${e.propertyValue}` : ""}
                    </span>
                  );
                })}
              </div>
            )}
            {g.clauseLinks.length > 0 && (
              <div className="mt-1.5 flex flex-wrap items-center gap-1 pl-3">
                <span className="flex-none text-[10.5px] text-slate-400">
                  关联 {g.clauseLinks.length} 条款
                </span>
                {g.clauseLinks.slice(0, 8).map((l, i) => (
                  <span
                    key={i}
                    className={
                      "chip text-[9.5px] " + (l.relation === "constrains" ? "yellow" : "blue")
                    }
                    title={`条款 ${l.clauseId}：${l.relation === "constrains" ? "约束（constrains）" : "适用（applies_to）"}`}
                  >
                    {l.clauseId}
                  </span>
                ))}
                {g.clauseLinks.length > 8 && <span className="text-[10px] text-slate-400">…</span>}
              </div>
            )}
          </div>
        ))
      )}
    </>
  );
}
