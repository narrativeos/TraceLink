// ============================================================================
// useOntologyManage：本体管理弹窗的数据加载 + 派生计算 + 事件处理
// ----------------------------------------------------------------------------
// 从 OntologyManageDialog 抽离（P3 重构）：组件只负责渲染，数据逻辑集中于此。
// 封装：概念/属性/关系加载、搜索过滤、孤儿/密度/对称派生、待复核挖掘边，
// 以及 新建/删除/编辑/合并/关系/属性 等全部事件处理。
// 错误隔离：每个 DB 命令独立兜底（失败只降级自身分片并 console.warn）。
// ============================================================================
import { useState, useEffect } from "react";
import { toast } from "sonner";
import { db, isTauri } from "../persistence";
import { conceptId, propertyId } from "../ontology/plan.js";
import { getDescendants } from "../ontology/ontology.js";
import { confirmDialog } from "../utils/confirm";
import {
  orphanConceptIds,
  relationDensity,
  orphanRelations,
  sideContribution,
} from "../ontology/coverage.js";

export default function useOntologyManage({ open, onChanged }) {
  const [concepts, setConcepts] = useState([]);
  const [properties, setProperties] = useState([]);
  const [loading, setLoading] = useState(false);
  const [cName, setCName] = useState("");
  const [cParent, setCParent] = useState("");
  const [cKind, setCKind] = useState("equipment");
  const [creating, setCreating] = useState(false);
  const [pName, setPName] = useState("");
  const [pType, setPType] = useState("text");
  const [pUnit, setPUnit] = useState("");
  const [creatingProp, setCreatingProp] = useState(false);
  const [deleting, setDeleting] = useState(null);
  const [editing, setEditing] = useState(null); // 正在编辑的概念对象
  const [editForm, setEditForm] = useState({
    name: "",
    parentId: "",
    kind: "equipment",
    aliases: "",
  });
  const [selectedId, setSelectedId] = useState(null); // 选中的概念（详情展示）
  const [references, setReferences] = useState([]); // 选中概念的标引
  const [loadingRefs, setLoadingRefs] = useState(false);
  const [search, setSearch] = useState(""); // 搜索关键词
  const [mergeTarget, setMergeTarget] = useState(null); // 合并目标（null=隐藏, ""=未选, id=已选）
  const [referencedIds, setReferencedIds] = useState(new Set()); // 被标引引用的概念 id（P4 孤儿检测）
  const [relations, setRelations] = useState([]); // 概念横向关系（P5）
  const [relForm, setRelForm] = useState({ to: "", type: "part_of" }); // 新增关系表单
  const [scale, setScale] = useState(null); // 数据规模观测（架构决策可观测性）
  const [reviewing, setReviewing] = useState(false); // 清除挖掘边进行中

  const loadAll = async () => {
    const [cs, ps, refs, rels, sc] = await Promise.all([
      db.listOntologyConcepts(),
      db.listOntologyProperties(),
      db.getReferencedConceptIds().catch(() => []),
      db.listConceptRelations().catch(() => []),
      db.getScaleMetrics().catch(() => null),
    ]);
    setConcepts(cs || []);
    setProperties(ps || []);
    setReferencedIds(new Set(refs || []));
    setRelations(rels || []);
    setScale(sc || null);
  };

  useEffect(() => {
    if (open && isTauri) {
      setCName("");
      setCParent("");
      setCKind("equipment");
      setPName("");
      setPType("text");
      setPUnit("");
      setLoading(true);
      loadAll()
        .catch((e) => {
          console.warn("[OntologyManage] 本体数据加载失败:", e);
        })
        .finally(() => setLoading(false));
    }
  }, [open]);

  // ---- 派生计算 ----
  const q = search.trim();
  const filtered = q
    ? concepts.filter(
        (c) =>
          c.name.includes(q) || (Array.isArray(c.aliases) && c.aliases.some((a) => a.includes(q)))
      )
    : concepts;
  // 孤儿概念（P4）：本体中无任何标引引用的概念（可清理）
  const orphanSet = new Set(orphanConceptIds(concepts, referencedIds));
  // 关系密度 + 孤立概念/关系（M4 P1）
  const density = relationDensity(concepts, relations);
  const orphRels = orphanRelations(concepts, relations);
  const side = sideContribution(relations);
  // WP-20：待复核挖掘边（单源 mined 默认 pending，不直接进召回，需人工确认/驳回）
  const pendingMined = relations
    .filter((r) => r.status === "pending" && r.source === "mined")
    .map((r) => {
      const from = concepts.find((c) => c.id === r.fromConceptId);
      const to = concepts.find((c) => c.id === r.toConceptId);
      return { ...r, fromName: from?.name || r.fromConceptId, toName: to?.name || r.toConceptId };
    });
  // 选中概念的横向关系（P5）：出边 + 入边
  const selectedRelations = selectedId
    ? relations
        .filter((r) => r.fromConceptId === selectedId || r.toConceptId === selectedId)
        .map((r) => {
          const outgoing = r.fromConceptId === selectedId;
          const otherId = outgoing ? r.toConceptId : r.fromConceptId;
          const other = concepts.find((c) => c.id === otherId);
          return { ...r, outgoing, otherName: other?.name || otherId };
        })
    : [];

  // ---- 事件处理 ----
  const handleCreateConcept = async () => {
    const name = cName.trim();
    if (!name) {
      toast.error("请输入概念名称");
      return;
    }
    if (concepts.some((c) => c.name === name)) {
      toast.error("已存在同名概念");
      return;
    }
    setCreating(true);
    try {
      await db.upsertOntologyConcepts([
        {
          id: conceptId(name),
          name,
          parentId: cParent || null,
          kind: cKind,
          aliases: "[]",
          source: "manual",
        },
      ]);
      toast.success(`已创建概念「${name}」`);
      setCName("");
      setCParent("");
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("创建失败：" + (e.message || String(e)));
    } finally {
      setCreating(false);
    }
  };

  const handleDeleteConcept = async (c) => {
    // 删除前：查询标引统计，提示影响
    let refs = [];
    try {
      refs = (await db.getConceptReferences(c.id)) || [];
    } catch (e) {
      console.debug("[OntologyManage] 标引统计查询失败，继续删除（影响提示省略）:", e);
    }
    const nStd = refs.filter((r) => r.sourceType === "standard").length;
    const nRep = refs.filter((r) => r.sourceType === "report").length;
    const impact =
      nStd + nRep > 0
        ? `\n\n⚠ 该概念被 ${nStd} 个标准、${nRep} 个报告标引，删除会同时删除这些标引。`
        : "";
    if (!(await confirmDialog(`确定删除概念「${c.name}」？其子节点将变为根节点。${impact}`)))
      return;
    setDeleting(c.id);
    try {
      await db.deleteOntologyConcept(c.id);
      toast.success(`已删除概念「${c.name}」`);
      if (selectedId === c.id) {
        setSelectedId(null);
        setReferences([]);
        setMergeTarget(null);
      }
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("删除失败：" + (e.message || String(e)));
    } finally {
      setDeleting(null);
    }
  };

  const handleStartEdit = (concept) => {
    setEditing(concept);
    setEditForm({
      name: concept.name,
      parentId: concept.parentId || "",
      kind: concept.kind || "equipment",
      aliases: (Array.isArray(concept.aliases) ? concept.aliases : []).join(", "),
    });
  };

  const handleSaveEdit = async () => {
    const name = editForm.name.trim();
    if (!name) {
      toast.error("概念名称不能为空");
      return;
    }
    if (concepts.some((c) => c.name === name && c.id !== editing.id)) {
      toast.error("已存在同名概念");
      return;
    }
    // 防环：新父不能是自己的后代（否则形成环）
    if (editForm.parentId) {
      const descendants = getDescendants(concepts, editing.id);
      if (descendants.some((d) => d.id === editForm.parentId)) {
        toast.error("不能设为其子节点的父（会形成环）");
        return;
      }
    }
    try {
      const aliases = editForm.aliases
        .split(/[,，]/)
        .map((s) => s.trim())
        .filter(Boolean);
      await db.upsertOntologyConcepts([
        {
          id: editing.id,
          name,
          parentId: editForm.parentId || null,
          kind: editForm.kind,
          aliases: JSON.stringify(aliases),
          source: editing.source || "manual",
        },
      ]);
      toast.success(`已更新概念「${name}」`);
      setEditing(null);
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("保存失败：" + (e.message || String(e)));
    }
  };

  const handleSelect = async (concept) => {
    setSelectedId(concept.id);
    setEditing(null);
    setMergeTarget(null);
    setRelForm({ to: "", type: "part_of" });
    setLoadingRefs(true);
    try {
      const refs = await db.getConceptReferences(concept.id);
      setReferences(refs || []);
    } catch (e) {
      setReferences([]);
      toast.error("加载标引失败：" + (e.message || String(e)));
    } finally {
      setLoadingRefs(false);
    }
  };

  const handleAddRelation = async () => {
    const toId = relForm.to;
    if (!selectedId || !toId) {
      toast.error("请选择目标概念");
      return;
    }
    if (toId === selectedId) {
      toast.error("不能关联到自身");
      return;
    }
    try {
      // M4 P0 ②：手动添加的关系带 confidence=1.0 / source=manual（区别于 LLM 提取）
      await db.saveConceptRelations([
        {
          fromConceptId: selectedId,
          toConceptId: toId,
          relation: relForm.type,
          confidence: 1.0,
          source: "manual",
          sourceSide: "manual",
        },
      ]);
      toast.success("已添加关系");
      setRelForm({ to: "", type: "part_of" });
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("添加关系失败：" + (e.message || String(e)));
    }
  };

  const handleDeleteRelation = async (r) => {
    try {
      await db.deleteConceptRelation(r.fromConceptId, r.toConceptId, r.relation);
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("删除关系失败：" + (e.message || String(e)));
    }
  };

  // WP-20：人工确认待复核挖掘边（pending → active + manual）
  const handleAcceptRelation = async (r) => {
    try {
      await db.acceptConceptRelation(r.fromConceptId, r.toConceptId, r.relation);
      toast.success("已确认，关系生效");
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("确认失败：" + (e.message || String(e)));
    }
  };

  // WP-20：驳回待复核挖掘边（删除）
  const handleRejectRelation = async (r) => {
    try {
      await db.rejectConceptRelation(r.fromConceptId, r.toConceptId, r.relation);
      toast.success("已驳回");
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("驳回失败：" + (e.message || String(e)));
    }
  };

  // WP-20：一键回滚，清除所有未确认的挖掘边
  const handleClearMined = async () => {
    if (
      !(await confirmDialog(
        "将删除所有尚未人工确认的自动挖掘关系（已确认的保留）。确定继续？",
        "清除挖掘关系"
      ))
    )
      return;
    setReviewing(true);
    try {
      const n = await db.clearMinedEdges();
      toast.success(`已清除 ${n} 条挖掘关系`);
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("清除失败：" + (e.message || String(e)));
    } finally {
      setReviewing(false);
    }
  };

  const handleMerge = async () => {
    const source = concepts.find((c) => c.id === selectedId);
    if (!source) return;
    if (!mergeTarget) {
      toast.error("请选择合并目标");
      return;
    }
    if (mergeTarget === source.id) {
      toast.error("不能合并到自身");
      return;
    }
    const descendants = getDescendants(concepts, source.id);
    if (descendants.some((d) => d.id === mergeTarget)) {
      toast.error("不能合并到其子节点（会形成环）");
      return;
    }
    const target = concepts.find((c) => c.id === mergeTarget);
    if (
      !(await confirmDialog(
        `将「${source.name}」合并到「${target.name}」？\n\n· 「${source.name}」的标引 + 子节点将迁移到「${target.name}」\n· 「${source.name}」将被删除`
      ))
    )
      return;
    setDeleting(source.id);
    try {
      const n = await db.mergeOntologyConcepts(source.id, mergeTarget);
      toast.success(`已合并，迁移 ${n} 条标引`);
      setSelectedId(mergeTarget);
      setMergeTarget(null);
      await loadAll();
      const refs = await db.getConceptReferences(mergeTarget);
      setReferences(refs || []);
      onChanged?.();
    } catch (e) {
      toast.error("合并失败：" + (e.message || String(e)));
    } finally {
      setDeleting(null);
    }
  };

  const handleCreateProperty = async () => {
    const name = pName.trim();
    if (!name) {
      toast.error("请输入属性名称");
      return;
    }
    if (properties.some((p) => p.name === name)) {
      toast.error("已存在同名属性");
      return;
    }
    setCreatingProp(true);
    try {
      await db.upsertOntologyProperties([
        {
          id: propertyId(name),
          name,
          valueType: pType,
          values: null,
          unit: pUnit.trim() || null,
        },
      ]);
      toast.success(`已创建属性「${name}」`);
      setPName("");
      setPUnit("");
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("创建失败：" + (e.message || String(e)));
    } finally {
      setCreatingProp(false);
    }
  };

  const handleDeleteProperty = async (p) => {
    if (!(await confirmDialog(`确定删除属性「${p.name}」？`))) return;
    setDeleting(p.id);
    try {
      await db.deleteOntologyProperty(p.id);
      toast.success(`已删除属性「${p.name}」`);
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("删除失败：" + (e.message || String(e)));
    } finally {
      setDeleting(null);
    }
  };

  // 关闭概念详情（重置选中/标引/合并目标）
  const closeDetail = () => {
    setSelectedId(null);
    setReferences([]);
    setMergeTarget(null);
  };

  return {
    // 数据
    concepts,
    properties,
    loading,
    references,
    loadingRefs,
    relations,
    scale,
    // 派生
    filtered,
    orphanSet,
    density,
    orphRels,
    side,
    pendingMined,
    selectedRelations,
    // 表单 state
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
    // setters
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
    // 事件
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
  };
}
