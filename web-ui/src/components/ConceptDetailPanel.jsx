// ============================================================================
// 本体管理 - 概念详情面板：标引列表 + 横向关系 + 合并操作
// 从 OntologyManageDialog 拆出（P3）；状态与操作仍由对话框持有
// ============================================================================
import { Button } from "@/components/ui/button";

export default function ConceptDetailPanel({
  selectedId,
  concepts,
  references,
  loadingRefs,
  selectedRelations,
  relForm,
  setRelForm,
  mergeTarget,
  setMergeTarget,
  deleting,
  onStartEdit,
  onAddRelation,
  onDeleteRelation,
  onMerge,
  onClose,
}) {
  return (
    <div className="border-border rounded-lg border bg-slate-50 p-2">
      <div className="mb-1.5 flex items-center justify-between">
        <div className="field-label">概念详情</div>
        <div className="flex gap-1">
          <Button
            size="sm"
            variant="outline"
            className="h-6 text-[11px]"
            onClick={() => {
              const c = concepts.find((x) => x.id === selectedId);
              if (c) onStartEdit(c);
            }}
          >
            编辑
          </Button>
          <Button
            size="sm"
            variant="outline"
            className="h-6 text-[11px]"
            onClick={() => setMergeTarget(mergeTarget === null ? "" : null)}
          >
            合并到…
          </Button>
          <Button size="sm" variant="ghost" className="h-6 text-[11px]" onClick={onClose}>
            关闭
          </Button>
        </div>
      </div>
      {loadingRefs ? (
        <div className="text-muted-foreground/70 py-1 text-[11px]">加载标引中…</div>
      ) : references.length === 0 ? (
        <div className="text-muted-foreground/70 py-1 text-[11px]">该概念暂无标准/报告标引</div>
      ) : (
        <div className="mb-1.5 grid max-h-32 gap-1 overflow-y-auto pr-0.5">
          {references.map((r, i) => {
            const typeLabel =
              {
                standard: "标准",
                report: "报告",
                chapter: "章节",
                clause: "条款",
                item: "检测项",
              }[r.sourceType] || r.sourceType;
            const isHier = r.sourceType === "chapter" || r.sourceType === "clause";
            return (
              <div key={i} className="flex items-center gap-2 text-[11px]">
                <span className="chip gray flex-none text-[9px]">{typeLabel}</span>
                <span className="min-w-0 flex-1 truncate text-slate-700">
                  {r.sourceName}
                  {isHier && r.sourceId ? (
                    <span className="text-muted-foreground/70">
                      {" "}
                      · {r.sourceId.split("/").pop()}
                    </span>
                  ) : null}
                </span>
                {r.propertyValue && (
                  <span className="text-muted-foreground/70 truncate">= {r.propertyValue}</span>
                )}
              </div>
            );
          })}
        </div>
      )}
      {/* 横向关系（P5）：部件/测量/关联 */}
      <div className="border-border/60 mt-1.5 border-t pt-1.5">
        <div className="field-label mb-1">横向关系（部件/测量/关联）</div>
        {selectedRelations.length === 0 ? (
          <div className="text-muted-foreground/70 py-0.5 text-[11px]">暂无横向关系</div>
        ) : (
          <div className="grid max-h-24 gap-1 overflow-y-auto pr-0.5">
            {selectedRelations.map((r, i) => (
              <div key={i} className="flex items-center gap-1.5 text-[11px]">
                <span className="chip gray flex-none text-[9px]">{r.relation}</span>
                <span className="min-w-0 flex-1 truncate text-slate-700">
                  {r.outgoing ? <>→ {r.otherName}</> : <>← {r.otherName}</>}
                </span>
                <button
                  className="text-muted-foreground/60 flex-none text-[10px] hover:text-red-500"
                  onClick={() => onDeleteRelation(r)}
                  title="删除关系"
                >
                  ✕
                </button>
              </div>
            ))}
          </div>
        )}
        <div className="mt-1.5 flex gap-1.5">
          <select
            className="field-input min-w-0 flex-1"
            value={relForm.type}
            onChange={(e) => setRelForm({ ...relForm, type: e.target.value })}
          >
            <option value="part_of">part_of（是…的部件）</option>
            <option value="measures">measures（测量…）</option>
            <option value="related_to">related_to（关联…）</option>
          </select>
          <select
            className="field-input min-w-0 flex-1"
            value={relForm.to}
            onChange={(e) => setRelForm({ ...relForm, to: e.target.value })}
          >
            <option value="">目标概念…</option>
            {concepts
              .filter((c) => c.id !== selectedId)
              .map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
          </select>
          <Button size="sm" className="flex-none" onClick={onAddRelation} disabled={!relForm.to}>
            添加
          </Button>
        </div>
      </div>
      {mergeTarget !== null && (
        <div className="mt-1.5 flex gap-1.5">
          <select
            className="field-input min-w-0 flex-1"
            value={mergeTarget}
            onChange={(e) => setMergeTarget(e.target.value)}
          >
            <option value="">选择合并目标…</option>
            {concepts
              .filter((c) => c.id !== selectedId)
              .map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
          </select>
          <Button
            size="sm"
            className="flex-none"
            onClick={onMerge}
            disabled={deleting !== null || !mergeTarget}
          >
            合并
          </Button>
        </div>
      )}
    </div>
  );
}
