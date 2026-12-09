// ============================================================================
// 本体图谱可视化：Cytoscape 常量 + 纯函数工具（从 OntologyGraphDialog 提取）
// ----------------------------------------------------------------------------
// 概念/关系 → Cytoscape 元素构建 + 样式表 + 布局选项 + 动效。
// 纯数据/逻辑，不依赖 React / DOM（动效函数接收 cytoscape 实例/collection 作参数）。
// 供 OntologyGraphDialog 使用。
// ============================================================================

// 概念 kind → 节点颜色
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/OntologyGraphDialog.jsx

export const KIND_COLORS = {
  equipment: "#2563eb",
  material: "#059669",
  system: "#d97706",
  process: "#dc2626",
  generic: "#64748b",
};
// 关系类型 → 边颜色
export const REL_COLORS = {
  part_of: "#0ea5e9",
  measures: "#f59e0b",
  related_to: "#8b5cf6",
  equal: "#10b981",
};
// 图谱视图默认高度（非全屏时）
export const VIEW_H = 560;
// 同心圆布局：kind → 环层（越核心越靠内）
export const KIND_RANK = { system: 0, process: 1, equipment: 2, material: 3, generic: 4 };

export const kindColor = (kind) => KIND_COLORS[kind] || KIND_COLORS.generic;
export const aliasText = (c) => {
  let a = c.aliases;
  if (typeof a === "string") {
    try {
      a = JSON.parse(a);
    } catch {
      a = [];
    }
  }
  return Array.isArray(a) ? a.join("、") : "";
};

// Cytoscape 布局选项（fcose 的 fcos 模式；力参数用 fcos 默认值 ——
// 实测 1041 节点从同点起步的最坏情形下仍稳定收敛，自定义弱引力参数会发散）
export const layoutOpts = (name) => {
  switch (name) {
    case "concentric":
      return {
        name: "concentric",
        fit: true,
        padding: 40,
        minNodeSpacing: 26,
        spacingBetweenLayers: 100,
        concentric: (n) => KIND_RANK[n.data("kind")] ?? 9,
      };
    case "grid":
      return { name: "grid", fit: true, padding: 40 };
    case "fcos":
    default:
      return {
        name: "fcose",
        type: "fcos", // 扁平图模式（无 compound 节点），比 fcose 快
        animate: false, // 大图直接落位，不做逐节点动画
        fit: true,
        padding: 40,
      };
  }
};

// Cytoscape 样式表：节点按 kind 着色、关系边按类型着色；dim/hl/hit/focused 为状态类
export const STYLES = [
  {
    selector: "node",
    style: {
      label: "data(label)",
      width: 46,
      height: 26,
      "border-radius": 4,
      "background-color": "data(bg)",
      "background-opacity": 0.12,
      "border-color": "data(bg)",
      "border-width": 1,
      color: "#1e293b",
      "font-size": 9,
      "text-valign": "center",
      "text-halign": "center",
      "text-wrap": "ellipsis",
      "text-max-width": "42px",
      "text-outline-color": "#ffffff",
      "text-outline-width": 1.5,
    },
  },
  { selector: "node.nolabel", style: { "text-opacity": 0 } },
  { selector: "node.dim", style: { opacity: 0.12 } },
  { selector: "node.hl", style: { "border-width": 2, "background-opacity": 0.25 } },
  {
    selector: "node.hit",
    style: { "border-width": 2.5, "border-color": "#eab308", "text-opacity": 1 },
  },
  { selector: "node.focused", style: { "border-width": 3, "border-color": "#0f172a" } },
  // 实时新增节点的高亮脉冲（黄色边框，短暂后由 JS 移除类恢复）
  {
    selector: "node.just-added",
    style: { "border-color": "#eab308", "border-width": 2.5, "background-opacity": 0.3 },
  },
  {
    selector: "edge",
    style: {
      width: 1,
      "line-color": "#cbd5e1",
      "target-arrow-color": "#cbd5e1",
      "target-arrow-shape": "triangle",
      "arrow-scale": 0.6,
      "curve-style": "bezier",
      opacity: 0.7,
    },
  },
  { selector: "edge.dim", style: { opacity: 0.04 } },
  { selector: "edge.relation", style: { width: 1.4 } },
  ...Object.entries(REL_COLORS).map(([rel, color]) => ({
    selector: `edge.relation[relation = "${rel}"]`,
    style: { "line-color": color, "target-arrow-color": color },
  })),
  // 优化动效：有改进 → 绿色边框短暂闪烁
  {
    selector: "node.optimize-flash",
    style: { "border-color": "#22c55e", "border-width": 2 },
  },
  {
    selector: "edge.optimize-flash",
    style: { "line-color": "#22c55e", "target-arrow-color": "#22c55e" },
  },
  // 挖掘动效：蓝色边框闪烁
  {
    selector: "node.mine-flash",
    style: { "border-color": "#3b82f6", "border-width": 2 },
  },
  {
    selector: "edge.mine-flash",
    style: { "line-color": "#3b82f6", "target-arrow-color": "#3b82f6" },
  },
  // 导入动效：黄色边框闪烁（新节点出现）
  {
    selector: "node.import-flash",
    style: { "border-color": "#eab308", "border-width": 2.5, "background-opacity": 0.3 },
  },
  {
    selector: "edge.import-flash",
    style: { "line-color": "#eab308", "target-arrow-color": "#eab308" },
  },
  // 优化动效：无改进 → 蓝色边框微提示（扫描完成）
  {
    selector: "node.optimize-scan",
    style: { "border-color": "#93c5fd", "border-width": 1.5 },
  },
  {
    selector: "edge.optimize-scan",
    style: { "line-color": "#bfdbfe", "target-arrow-color": "#bfdbfe" },
  },
];

// concepts/relations → Cytoscape 元素（跳过悬挂引用 / 自环 / 重复边）
// 节点带确定性网格初始位（避免同点起步导致力导向退化，且加速收敛）
export function buildElements(concepts, relations) {
  const byId = new Set(concepts.map((c) => c.id));
  const els = concepts.map((c, i) => {
    const col = i % 40;
    const row = Math.floor(i / 40);
    return {
      data: { id: c.id, label: c.name, kind: c.kind || "generic", bg: kindColor(c.kind) },
      position: { x: col * 60 + (i % 7) * 4, y: row * 60 + (i % 5) * 4 },
    };
  });
  const seen = new Set();
  for (const c of concepts) {
    if (c.parentId && c.parentId !== c.id && byId.has(c.parentId)) {
      const key = `t|${c.parentId}|${c.id}`;
      if (!seen.has(key)) {
        seen.add(key);
        els.push({ data: { id: `t-${c.parentId}->${c.id}`, source: c.parentId, target: c.id } });
      }
    }
  }
  relations.forEach((r, i) => {
    if (!r.fromConceptId || !r.toConceptId || r.fromConceptId === r.toConceptId) return;
    if (!byId.has(r.fromConceptId) || !byId.has(r.toConceptId)) return;
    const key = `r|${r.fromConceptId}|${r.toConceptId}|${r.relation}`;
    if (seen.has(key)) return;
    seen.add(key);
    els.push({
      data: {
        id: `r-${i}`,
        source: r.fromConceptId,
        target: r.toConceptId,
        relation: r.relation || "related_to",
      },
      classes: "relation",
    });
  });
  return els;
}

// 关系边的稳定键（source|target|relation），用于实时增量 diff（与 buildElements 的 r| 键一致）
export const relKey = (s, t, r) => `r|${s}|${t}|${r || "related_to"}`;

// 为「新增」概念/关系构建 Cytoscape 元素（实时增量更新用，节点格式与 buildElements 一致）
export function buildDeltaElements(newConcepts, newRelations, allConceptIds) {
  const byId = new Set(allConceptIds);
  const els = newConcepts.map((c, i) => {
    const col = i % 40;
    const row = Math.floor(i / 40);
    return {
      data: { id: c.id, label: c.name, kind: c.kind || "generic", bg: kindColor(c.kind) },
      position: { x: col * 60 + (i % 7) * 4, y: row * 60 + (i % 5) * 4 },
    };
  });
  // 新概念的树边（父已存在于全量概念集）
  for (const c of newConcepts) {
    if (c.parentId && c.parentId !== c.id && byId.has(c.parentId)) {
      els.push({ data: { id: `t-${c.parentId}->${c.id}`, source: c.parentId, target: c.id } });
    }
  }
  // 新关系边（稳定 id，避免与初始 r-<i> 冲突；悬挂引用/自环跳过）
  for (const r of newRelations) {
    if (!r.fromConceptId || !r.toConceptId || r.fromConceptId === r.toConceptId) continue;
    if (!byId.has(r.fromConceptId) || !byId.has(r.toConceptId)) continue;
    els.push({
      data: {
        id: `r-${r.fromConceptId}->${r.toConceptId}|${r.relation || "related_to"}`,
        source: r.fromConceptId,
        target: r.toConceptId,
        relation: r.relation || "related_to",
      },
      classes: "relation",
    });
  }
  return els;
}

// 新元素入场动效：淡入 + 新节点黄色高亮脉冲（1.8s 后恢复）
export function animateNewElements(added) {
  const nodes = added.nodes();
  const edges = added.edges();
  nodes.style("opacity", 0);
  edges.style("opacity", 0);
  nodes.animate({ opacity: 1 }, { duration: 600, easing: "ease-out" });
  edges.animate({ opacity: 0.7 }, { duration: 600, easing: "ease-out" });
  if (nodes.nonempty()) {
    nodes.addClass("just-added");
    setTimeout(() => nodes.removeClass("just-added"), 1800);
  }
}

/**
 * 优化动效：只对变更的节点/边施加视觉反馈
 * - hasImprovements: 变更节点绿色边框闪烁 1.2s
 * - !hasImprovements: 无动效（仅状态条提示）
 */
export function animateOptimizePulse(cy, hasImprovements, changedNodeIds) {
  if (!cy || cy.destroyed()) return;
  if (!hasImprovements || !changedNodeIds || changedNodeIds.length === 0) return;

  // 只选中变更的节点
  const changed = cy.nodes(changedNodeIds);
  if (changed.empty()) return;
  // 选中连接变更节点的边
  const affectedEdges = changed.connectedEdges();

  changed.addClass("optimize-flash");
  affectedEdges.addClass("optimize-flash");
  setTimeout(() => {
    if (cy.destroyed()) return;
    changed.removeClass("optimize-flash");
    affectedEdges.removeClass("optimize-flash");
  }, 1200);
}
