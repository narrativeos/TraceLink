// ============================================================================
// 标准详情「范围」Tab：章节适用范围聚合（scope_metadata）
// 从 StandardDetailDialog 提取（P3b），保持自包含（仅依赖 chapters prop）
// ============================================================================
export default function StandardScopeTab({ chapters }) {
  const scoped = chapters.filter((c) => c.scope);
  return (
    <div className="flex-1 space-y-2 overflow-y-auto p-4">
      {scoped.length === 0 ? (
        <div className="text-muted-foreground py-10 text-center text-[11.5px]">
          无章节适用范围（scope_metadata）
        </div>
      ) : (
        scoped.map((c) => (
          <div key={c.chapterId} className="rounded-md border border-slate-200 p-3">
            <div className="flex items-center gap-2">
              <span className="text-[12px] font-semibold text-slate-700">
                {c.title || c.chapterId}
              </span>
              {c.scopeSource === "declared" && (
                <span className="chip blue text-[9px]">声明范围</span>
              )}
              {c.scopeSource === "inherited" && (
                <span className="chip gray text-[9px]">继承范围</span>
              )}
            </div>
            <div className="mt-1 text-[11.5px] text-slate-600">{c.scope}</div>
          </div>
        ))
      )}
    </div>
  );
}
