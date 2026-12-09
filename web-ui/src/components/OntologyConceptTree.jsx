// ============================================================================
// 本体概念树：buildTree + ConceptNode（递归渲染）
// ============================================================================
// buildTree 为纯函数辅助（与树组件同文件，供 OntologyManageDialog 复用）
/* eslint-disable react-refresh/only-export-components -- 组件 + 同域纯函数辅助同文件导出 */
import { Trash2 } from "lucide-react";

export function buildTree(concepts) {
  const ids = new Set(concepts.map((c) => c.id));
  const byParent = new Map();
  const roots = [];
  for (const c of concepts) {
    if (!byParent.has(c.id)) byParent.set(c.id, []);
    if (!c.parentId || !ids.has(c.parentId)) roots.push(c);
  }
  for (const c of concepts) {
    if (c.parentId && ids.has(c.parentId)) byParent.get(c.parentId).push(c);
  }
  return { roots, byParent };
}

export function ConceptNode({
  concept,
  byParent,
  depth,
  onDelete,
  onSelect,
  selectedId,
  orphanSet,
}) {
  const children = byParent.get(concept.id) || [];
  const aliases = Array.isArray(concept.aliases) ? concept.aliases : [];
  const isOrphan = orphanSet?.has(concept.id);
  return (
    <div>
      <div
        className={
          "flex cursor-pointer items-center gap-1.5 rounded py-0.5 " +
          (selectedId === concept.id ? "bg-blue-50" : "hover:bg-slate-50")
        }
        style={{ paddingLeft: depth * 14 }}
        title={isOrphan ? "孤儿概念：无任何标引引用，可清理" : "点击查看标引"}
        onClick={() => onSelect(concept)}
      >
        <span
          className={
            "truncate text-xs " +
            (selectedId === concept.id
              ? "font-semibold text-blue-600"
              : isOrphan
                ? "text-slate-400"
                : "text-slate-700")
          }
        >
          {concept.name}
        </span>
        {aliases.length > 0 && (
          <span className="text-muted-foreground/70 truncate text-[10px]">
            （{aliases.join("/")}）
          </span>
        )}
        {concept.kind && <span className="chip gray text-[9px]">{concept.kind}</span>}
        {isOrphan && (
          <span
            className="chip border-slate-200 text-[9px] text-slate-400"
            title="无任何标引引用，可清理"
          >
            孤儿
          </span>
        )}
        <button
          type="button"
          title={`删除概念「${concept.name}」`}
          className="text-muted-foreground/50 hover:text-red flex h-5 w-5 items-center justify-center rounded hover:bg-slate-100"
          onClick={(e) => {
            e.stopPropagation();
            onDelete(concept);
          }}
        >
          <Trash2 size={11} />
        </button>
      </div>
      {children.map((c) => (
        <ConceptNode
          key={c.id}
          concept={c}
          byParent={byParent}
          depth={depth + 1}
          onDelete={onDelete}
          onSelect={onSelect}
          selectedId={selectedId}
          orphanSet={orphanSet}
        />
      ))}
    </div>
  );
}
