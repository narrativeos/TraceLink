// ============================================================================
// 报告详情 - 本体标引页签：按概念分组的属性标引
// 从 ReportDetailDialog 拆出（P3）
// ============================================================================

export default function ReportOntologyTab({ ontologyLoading, ontologyGroups, ontologyNames }) {
  if (ontologyLoading) {
    return <div className="text-muted-foreground py-10 text-center text-[11.5px]">加载中…</div>;
  }
  if (ontologyGroups.length === 0) {
    return (
      <div className="text-muted-foreground py-10 text-center text-[11.5px]">
        无本体标引（重新导入报告时由 LLM 自动标引生成）
      </div>
    );
  }
  return (
    <>
      {ontologyGroups.map((g) => (
        <div key={g.concept.id} className="border-b border-slate-100 px-3 py-2 last:border-b-0">
          <div className="flex items-center gap-1.5">
            <span
              className="truncate text-[12.5px] font-semibold text-slate-700"
              title={g.concept.name}
            >
              {g.concept.name}
            </span>
            {g.concept.kind && <span className="chip gray text-[9px]">{g.concept.kind}</span>}
          </div>
          {g.entries
            .filter((e) => e.propertyId)
            .map((e) => {
              const p = ontologyNames.properties[e.propertyId] || { name: e.propertyId };
              return (
                <div
                  key={e.propertyId}
                  className="mt-1 flex items-baseline gap-2 pl-3 text-[11.5px]"
                >
                  <span className="text-muted-foreground flex-none">
                    {p.name}
                    {p.unit ? `（${p.unit}）` : ""}
                  </span>
                  <span className="break-all text-slate-700">{e.propertyValue || "—"}</span>
                </div>
              );
            })}
        </div>
      ))}
    </>
  );
}
