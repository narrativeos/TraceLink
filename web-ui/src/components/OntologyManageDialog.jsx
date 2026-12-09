// ============================================================================
// 本体管理弹窗：动态概念树 + 属性维护（查看 / 新建 / 删除）
// ----------------------------------------------------------------------------
// 本体由 LLM 标引时动态生长（无种子）。此弹窗让用户查看本体概念树、
// 发现/修正 LLM 抽取错误（重复概念/错误父子）、手动补充概念/属性。
// 入口：数据资料库面板头部「本体管理」按钮
// ============================================================================
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import ConceptDetailPanel from "./ConceptDetailPanel";
import { Network, Trash2, Plus, Loader2 } from "lucide-react";
import { buildTree, ConceptNode } from "./OntologyConceptTree";
import useOntologyManage from "../hooks/useOntologyManage";

const KINDS = ["equipment", "material", "system", "process", "generic"];
const VALUE_TYPES = ["enum", "ordered_enum", "range", "text"];
const REL_LABEL = { part_of: "属于", measures: "度量", related_to: "相关", equal: "等价" };

// 构建概念树：roots + byParent（parentId → [concept]）
export default function OntologyManageDialog({ open, onOpenChange, onChanged }) {
  const {
    concepts,
    properties,
    loading,
    references,
    loadingRefs,
    scale,
    filtered,
    orphanSet,
    density,
    orphRels,
    side,
    pendingMined,
    selectedRelations,
    cName,
    cParent,
    cKind,
    creating,
    pName,
    pType,
    pUnit,
    creatingProp,
    deleting,
    editing,
    editForm,
    selectedId,
    search,
    mergeTarget,
    relForm,
    reviewing,
    setCName,
    setCParent,
    setCKind,
    setPName,
    setPType,
    setPUnit,
    setEditForm,
    setEditing,
    setSearch,
    setMergeTarget,
    setRelForm,
    handleCreateConcept,
    handleDeleteConcept,
    handleStartEdit,
    handleSaveEdit,
    handleSelect,
    handleAddRelation,
    handleDeleteRelation,
    handleAcceptRelation,
    handleRejectRelation,
    handleClearMined,
    handleMerge,
    handleCreateProperty,
    handleDeleteProperty,
    closeDetail,
  } = useOntologyManage({ open, onChanged });

  if (!open) return null;

  const tree = buildTree(filtered);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-lg">
        <DialogHeader>
          <span className="icon-tile accent">
            <Network size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>本体管理</DialogTitle>
            <DialogDescription>
              动态概念树 + 属性（LLM 标引时自动生长，可手动修正/补充）
            </DialogDescription>
          </div>
        </DialogHeader>
        {/* 本体健康度（M4 P1）：关系密度 + 孤立概念/关系 */}
        <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
          <span className="chip gray">概念 {density.conceptTotal}</span>
          <span className="chip gray">关系 {density.relationTotal}</span>
          <span className="chip gray" title="平均每概念横向关系数">
            密度 {density.avgDensity == null ? "—" : density.avgDensity.toFixed(2)}
          </span>
          <span className="chip gray" title="标准侧 vs 报告侧关系贡献（对称性度量）">
            对称 标准{side.standard}/报告{side.report}
          </span>
          {scale && (
            <span
              className="chip gray"
              title="数据规模观测（架构决策可观测性）：条款引用边走内存 BFS、向量走暴力余弦，越阈值需重估存储/检索方案（REMEDIATION_PLAN #29 / F1；阈值见 scripts/eval/run.mjs）"
            >
              引用边 {scale.clause_relations} · 向量{" "}
              {(scale.embeddings_by_collection || []).reduce((a, r) => a + r.n, 0)}
            </span>
          )}
          {side.reportUnderContributing && (
            <span
              className="chip yellow"
              title="报告侧未贡献横向关系（本体只从标准侧生长），建议补充报告侧标引"
            >
              报告侧 0 贡献
            </span>
          )}
          {density.isolatedConcepts.length > 0 && (
            <span className="chip yellow" title="无任何横向关系的概念，建议补充关系">
              {density.isolatedConcepts.length} 个孤立概念
            </span>
          )}
          {orphRels.length > 0 && (
            <span className="chip red" title="关系一端概念不存在（数据不一致）">
              {orphRels.length} 条孤立关系
            </span>
          )}
        </div>
        {/* WP-20：mined 边人工复核队列（单源挖掘边默认 pending，不直接进召回，确认后才生效） */}
        {pendingMined.length > 0 && (
          <div className="rounded-md border border-amber-300 bg-amber-50 p-2.5">
            <div className="mb-1.5 flex items-center justify-between">
              <span className="text-[12px] font-medium text-amber-800">
                待复核挖掘关系 {pendingMined.length} 条
                <span className="ml-1 text-[10px] text-amber-600">
                  （单源挖掘，未进召回，确认后才生效）
                </span>
              </span>
              <Button
                variant="ghost"
                size="sm"
                className="h-6 text-[11px] text-amber-700 hover:text-amber-900"
                disabled={reviewing}
                onClick={handleClearMined}
              >
                {reviewing ? "清除中…" : "一键清除全部挖掘边"}
              </Button>
            </div>
            <div className="max-h-40 space-y-1 overflow-y-auto">
              {pendingMined.map((r) => (
                <div
                  key={`${r.fromConceptId}|${r.toConceptId}|${r.relation}`}
                  className="flex items-center justify-between gap-2 text-[11px]"
                >
                  <span className="truncate">
                    {r.fromName}{" "}
                    <span className="text-amber-600">{REL_LABEL[r.relation] || r.relation}</span>{" "}
                    {r.toName}
                    <span className="ml-1.5 text-[10px] text-amber-500">
                      佐证 {r.corroborations} · 置信 {(r.confidence ?? 0).toFixed(2)}
                    </span>
                  </span>
                  <span className="flex shrink-0 gap-1">
                    <Button
                      variant="outline"
                      size="sm"
                      className="h-6 px-2 text-[11px]"
                      onClick={() => handleAcceptRelation(r)}
                    >
                      确认
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      className="h-6 px-2 text-[11px] text-red-600"
                      onClick={() => handleRejectRelation(r)}
                    >
                      驳回
                    </Button>
                  </span>
                </div>
              ))}
            </div>
          </div>
        )}
        <div className="grid gap-3">
          {/* 新建概念 */}
          <div>
            <div className="field-label">新建概念</div>
            <div className="flex gap-1.5">
              <input
                className="field-input min-w-0 flex-1"
                placeholder="概念名称（如 变压器）"
                value={cName}
                onChange={(e) => setCName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && cName.trim()) handleCreateConcept();
                }}
              />
              <select
                className="field-input w-32 flex-none"
                value={cParent}
                onChange={(e) => setCParent(e.target.value)}
              >
                <option value="">（根节点）</option>
                {concepts.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
              <select
                className="field-input w-24 flex-none"
                value={cKind}
                onChange={(e) => setCKind(e.target.value)}
              >
                {KINDS.map((k) => (
                  <option key={k} value={k}>
                    {k}
                  </option>
                ))}
              </select>
              <Button
                size="sm"
                variant="outline"
                className="flex-none"
                onClick={handleCreateConcept}
                disabled={creating || !cName.trim()}
              >
                {creating ? <Loader2 size={13} className="animate-spin" /> : <Plus size={13} />}{" "}
                创建
              </Button>
            </div>
          </div>

          {/* 编辑区（点击概念树节点进入） */}
          {editing && (
            <div className="border-border rounded-lg border bg-slate-50 p-2">
              <div className="field-label mb-1.5">编辑概念</div>
              <div className="flex gap-1.5">
                <input
                  className="field-input min-w-0 flex-1"
                  value={editForm.name}
                  onChange={(e) => setEditForm({ ...editForm, name: e.target.value })}
                />
                <select
                  className="field-input w-28 flex-none"
                  value={editForm.parentId}
                  onChange={(e) => setEditForm({ ...editForm, parentId: e.target.value })}
                >
                  <option value="">（根节点）</option>
                  {concepts
                    .filter((c) => c.id !== editing.id)
                    .map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name}
                      </option>
                    ))}
                </select>
                <select
                  className="field-input w-24 flex-none"
                  value={editForm.kind}
                  onChange={(e) => setEditForm({ ...editForm, kind: e.target.value })}
                >
                  {KINDS.map((k) => (
                    <option key={k} value={k}>
                      {k}
                    </option>
                  ))}
                </select>
                <input
                  className="field-input w-28 flex-none"
                  placeholder="别名(逗号)"
                  value={editForm.aliases}
                  onChange={(e) => setEditForm({ ...editForm, aliases: e.target.value })}
                />
                <Button size="sm" className="flex-none" onClick={handleSaveEdit}>
                  保存
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  className="flex-none"
                  onClick={() => setEditing(null)}
                >
                  取消
                </Button>
              </div>
            </div>
          )}

          {/* 搜索 */}
          <input
            className="field-input"
            placeholder="搜索概念（名称/别名）…"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />

          {/* 概念详情（选中节点后展示标引 + 操作） */}
          {selectedId && (
            <ConceptDetailPanel
              selectedId={selectedId}
              concepts={concepts}
              references={references}
              loadingRefs={loadingRefs}
              selectedRelations={selectedRelations}
              relForm={relForm}
              setRelForm={setRelForm}
              mergeTarget={mergeTarget}
              setMergeTarget={setMergeTarget}
              deleting={deleting}
              onStartEdit={handleStartEdit}
              onAddRelation={handleAddRelation}
              onDeleteRelation={handleDeleteRelation}
              onMerge={handleMerge}
              onClose={closeDetail}
            />
          )}

          {/* 概念树 */}
          <div>
            <div className="field-label flex items-center gap-2">
              <span>
                概念树（{filtered.length}
                {search ? ` / ${concepts.length}` : ""}）· 点击节点查看标引
              </span>
              {orphanSet.size > 0 && (
                <span
                  className="chip border-slate-200 text-[9px] text-slate-400"
                  title="无任何标引引用的概念，可清理"
                >
                  {orphanSet.size} 孤儿
                </span>
              )}
            </div>
            {loading ? (
              <div className="text-muted-foreground/70 py-1 text-[11px]">加载中…</div>
            ) : tree.roots.length === 0 ? (
              <div className="text-muted-foreground/70 py-1 text-[11px]">
                {search ? "无匹配概念" : "暂无概念（导入标准/报告时由 LLM 自动生长）"}
              </div>
            ) : (
              <div className="border-border grid max-h-56 gap-0 overflow-y-auto rounded-lg border px-2 py-1.5 pr-0.5">
                {tree.roots.map((c) => (
                  <ConceptNode
                    key={c.id}
                    concept={c}
                    byParent={tree.byParent}
                    depth={0}
                    onDelete={handleDeleteConcept}
                    onSelect={handleSelect}
                    selectedId={selectedId}
                    orphanSet={orphanSet}
                  />
                ))}
              </div>
            )}
          </div>

          {/* 新建属性 */}
          <div>
            <div className="field-label">新建属性</div>
            <div className="flex gap-1.5">
              <input
                className="field-input min-w-0 flex-1"
                placeholder="属性名称（如 电压等级）"
                value={pName}
                onChange={(e) => setPName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && pName.trim()) handleCreateProperty();
                }}
              />
              <select
                className="field-input w-32 flex-none"
                value={pType}
                onChange={(e) => setPType(e.target.value)}
              >
                {VALUE_TYPES.map((t) => (
                  <option key={t} value={t}>
                    {t}
                  </option>
                ))}
              </select>
              <input
                className="field-input w-16 flex-none"
                placeholder="单位"
                value={pUnit}
                onChange={(e) => setPUnit(e.target.value)}
              />
              <Button
                size="sm"
                variant="outline"
                className="flex-none"
                onClick={handleCreateProperty}
                disabled={creatingProp || !pName.trim()}
              >
                {creatingProp ? <Loader2 size={13} className="animate-spin" /> : <Plus size={13} />}{" "}
                创建
              </Button>
            </div>
          </div>

          {/* 属性列表 */}
          <div>
            <div className="field-label">属性（{properties.length}）</div>
            {properties.length === 0 ? (
              <div className="text-muted-foreground/70 py-1 text-[11px]">暂无属性</div>
            ) : (
              <div className="grid max-h-40 gap-1.5 overflow-y-auto pr-0.5">
                {properties.map((p) => (
                  <div
                    key={p.id}
                    className="border-border flex items-center gap-2 rounded-lg border px-3 py-1.5"
                  >
                    <span className="min-w-0 flex-1 truncate text-xs text-slate-700">{p.name}</span>
                    <span className="chip gray text-[9px]">{p.valueType}</span>
                    {p.unit && (
                      <span className="text-muted-foreground/70 text-[10px]">{p.unit}</span>
                    )}
                    <button
                      type="button"
                      title={`删除属性「${p.name}」`}
                      className="text-muted-foreground/50 hover:text-red flex h-5 w-5 items-center justify-center rounded hover:bg-slate-100"
                      onClick={() => handleDeleteProperty(p)}
                      disabled={deleting === p.id}
                    >
                      {deleting === p.id ? (
                        <Loader2 size={11} className="animate-spin" />
                      ) : (
                        <Trash2 size={11} />
                      )}
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            关闭
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
