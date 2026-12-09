// ============================================================================
// 本体图谱可视化：概念树（父子）+ 横向关系边，Cytoscape.js 渲染
// ----------------------------------------------------------------------------
// 数据源与本体管理弹窗同源（listOntologyConcepts + listConceptRelations）。
// 布局：Cytoscape 内置布局 —— 力导向（fcos，默认）/ 同心圆（concentric，按 kind 分环）/
//       网格（grid）。工具条可一键切换，无需重新加载数据。
// 交互：悬停高亮邻域 + 提示浮层 · 点击节点聚焦 ego 网络（再点/点空白/「全图」退出）·
//       搜索高亮 · 滚轮缩放 · 拖拽平移 · 适配视图（Cytoscape 内置）。
// 数据质量：孤儿节点（无父）占比 >50% 时显示警示条（图近乎扁平，建议标引补边）。
// 入口：数据资料库面板头部「图谱视图」按钮。
// ============================================================================
import { onEvent } from "../persistence/transport.js";
import { useState, useEffect, useMemo, useRef, useCallback } from "react";
import { db, isTauri } from "../persistence";
import { egoNetworkIds, neighborIds } from "../ontology/graphLayout.js";
import {
  KIND_COLORS,
  REL_COLORS,
  VIEW_H,
  aliasText,
  layoutOpts,
  STYLES,
  buildElements,
  relKey,
  buildDeltaElements,
  animateNewElements,
  animateOptimizePulse,
} from "../ontology/graphVisual.js";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Waypoints,
  Search,
  ZoomIn,
  ZoomOut,
  Maximize,
  Maximize2,
  ArrowLeft,
  Loader2,
  RefreshCw,
  AlertTriangle,
  CircleDot,
  LayoutGrid,
  Shrink,
  Wand2,
} from "lucide-react";

const LAYOUTS = [
  { id: "fcos", label: "力导向", icon: Waypoints },
  { id: "concentric", label: "同心圆", icon: CircleDot },
  { id: "grid", label: "网格", icon: LayoutGrid },
];

export default function OntologyGraphDialog({ open, onOpenChange }) {
  const [concepts, setConcepts] = useState([]);
  const [relations, setRelations] = useState([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState(null);
  const [scale, setScale] = useState(null);
  const [focusId, setFocusId] = useState(null);
  const [hoverId, setHoverId] = useState(null);
  const [q, setQ] = useState("");
  const [layoutName, setLayoutName] = useState("fcos");
  const [zoom, setZoom] = useState(1);
  const [tip, setTip] = useState(null); // {x, y, name, sub}
  const [fullscreen, setFullscreen] = useState(false);
  const [optimizeRunning, setOptimizeRunning] = useState(false);
  const [optimizeResult, setOptimizeResult] = useState(null);
  const [ontologyChange, setOntologyChange] = useState(null); // {source, summary, timestamp}
  const containerRef = useRef(null);
  const cyRef = useRef(null);
  const tipNodeRef = useRef(null);
  const layoutRef = useRef("fcos");

  const loadData = useCallback(() => {
    if (!isTauri) return;
    // 关键：在触发 re-render 前同步销毁 Cytoscape，
    // 确保其 SVG 在 React 移除容器 div 之前已从 DOM 清理，
    // 否则 WebKit 在 commit 阶段操作已脱离文档的节点会抛 NotFoundError → 白屏
    if (cyRef.current) {
      try {
        cyRef.current.destroy();
      } catch (err) {
        console.warn("[OntologyGraph] 预销毁 Cytoscape 异常:", err);
      }
      cyRef.current = null;
    }
    setFocusId(null);
    setHoverId(null);
    setTip(null);
    setQ("");
    setError(null);
    setLoading(true);
    Promise.all([
      db.listOntologyConcepts().catch((e) => {
        console.error("[OntologyGraph] listOntologyConcepts 失败:", e);
        throw e;
      }),
      db.listConceptRelations().catch(() => []),
      db.getScaleMetrics().catch(() => null),
    ])
      .then(([cs, rels, sc]) => {
        try {
          setConcepts(Array.isArray(cs) ? cs : []);
          // 图只显示活跃边（pruned 低置信边已剪枝，不展示；与 build_concept_index 一致）
          setRelations(Array.isArray(rels) ? rels.filter((r) => r.status !== "pruned") : []);
          setScale(sc || null);
        } catch (err) {
          console.error("[OntologyGraph] 数据处理失败:", err);
          setError(String(err?.message || err));
        }
      })
      .catch((e) => {
        console.warn("[OntologyGraph] 加载失败:", e);
        setError(String(e?.message || e));
      })
      .finally(() => setLoading(false));
  }, []);

  useEffect(() => {
    if (open) loadData();
  }, [open, loadData]);

  // 全屏：关闭弹窗时重置
  useEffect(() => {
    if (!open) setFullscreen(false);
  }, [open]);

  // 全屏：Escape 退出全屏（capture 阶段拦截，阻止 Radix 关闭弹窗）
  useEffect(() => {
    if (!open) return;
    const handler = (e) => {
      if (e.key === "Escape" && fullscreen) {
        e.stopPropagation();
        e.preventDefault();
        setFullscreen(false);
      }
    };
    document.addEventListener("keydown", handler, true);
    return () => document.removeEventListener("keydown", handler, true);
  }, [open, fullscreen]);

  // 全屏切换后 Cytoscape 画布尺寸变化，延迟 resize 等 CSS 生效
  useEffect(() => {
    const cy = cyRef.current;
    if (!cy) return;
    const t = setTimeout(() => cy.resize(), 100);
    return () => clearTimeout(t);
  }, [fullscreen]);

  const conceptById = useMemo(() => new Map(concepts.map((c) => [c.id, c])), [concepts]);

  const querySet = useMemo(() => {
    const s = q.trim().toLowerCase();
    if (!s) return null;
    return new Set(
      concepts
        .filter((c) => c.name.toLowerCase().includes(s) || aliasText(c).toLowerCase().includes(s))
        .map((c) => c.id)
    );
  }, [q, concepts]);

  // 数据质量：孤儿节点数（无父 / 父不存在）
  const orphanCount = useMemo(() => {
    const byId = new Set(concepts.map((c) => c.id));
    return concepts.filter((c) => !c.parentId || !byId.has(c.parentId)).length;
  }, [concepts]);
  const treeEdgeCount = useMemo(
    () => concepts.length - orphanCount,
    [concepts.length, orphanCount]
  );

  // ---- Cytoscape 实例生命周期：数据就绪时创建，卸载/数据变化时销毁 ----
  // 动态 import：cytoscape（~130KB gzip）仅打开图谱时加载，不进主包
  useEffect(() => {
    if (!open || loading || error || !concepts.length) return;
    const el = containerRef.current;
    if (!el) return;
    let disposed = false;
    let cy = null;
    (async () => {
      try {
        const [cytoscapeMod, fcoseMod] = await Promise.all([
          import("cytoscape"),
          import("cytoscape-fcose"),
        ]);
        const cytoscape = cytoscapeMod.default;
        fcoseMod.default(cytoscape); // 注册 fcose 布局（幂等）
        if (disposed || !containerRef.current) return;
        cy = cytoscape({
          container: el,
          elements: buildElements(concepts, relations),
          style: STYLES,
          minZoom: 0.02,
          maxZoom: 8,
          wheelSensitivity: 0.25,
        });
        cyRef.current = cy;

        cy.on("mouseover", "node", (e) => {
          setHoverId(e.target.id());
          tipNodeRef.current = e.target;
          const c = conceptById.get(e.target.id());
          if (c) {
            const p = e.target.renderedPosition();
            setTip({
              x: p.x,
              y: p.y,
              name: c.name,
              sub: `${c.kind || "generic"}${aliasText(c) ? " · " + aliasText(c) : ""}`,
            });
          }
        });
        cy.on("mouseout", "node", () => {
          setHoverId(null);
          tipNodeRef.current = null;
          setTip(null);
        });
        cy.on("tap", "node", (e) => {
          const id = e.target.id();
          setFocusId((f) => (f === id ? null : id));
        });
        cy.on("tap", (e) => {
          if (e.target === cy) setFocusId(null);
        });
        const syncTip = () => {
          const n = tipNodeRef.current;
          if (!n) return;
          const p = n.renderedPosition();
          setTip((t) => (t ? { ...t, x: p.x, y: p.y } : t));
        };
        cy.on("zoom", () => {
          setZoom(cy.zoom());
          syncTip();
        });
        cy.on("pan", syncTip);

        cy.layout(layoutOpts(layoutRef.current)).run();
      } catch (err) {
        console.error("[OntologyGraph] Cytoscape 初始化失败:", err);
        setError(String(err?.message || err));
      }
    })();

    return () => {
      disposed = true;
      // 仅当此实例仍是当前活跃实例时才销毁（loadData 可能已预销毁）
      if (cy && cyRef.current === cy) {
        try {
          cy.destroy();
        } catch (err) {
          console.warn("[OntologyGraph] Cytoscape 销毁异常:", err);
        }
      }
      cyRef.current = null;
    };
    // 依赖不含 concepts/relations：实时增量更新（applyGraphDelta）直接改 cy 实例，
    // 不重建（否则丢失布局 + 打断动效）；手动刷新走 loading 周期重建。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, loading, error]);

  // ---- 实时动态更新：监听 ontology://graph-changed，增量添加新节点/边（带动效）----
  // 后端导入/挖掘产生新概念/边时发射此事件；此处重新拉取 → diff → 增量添加（不重建 cy）。
  useEffect(() => {
    if (!open || !isTauri) return;
    let unlisten = null;
    let cancelled = false;
    (async () => {
      try {
        unlisten = await onEvent("ontology://graph-changed", async () => {
          if (cancelled) return;
          let cs, rels;
          try {
            [cs, rels] = await Promise.all([
              db.listOntologyConcepts(),
              db.listConceptRelations().catch(() => []),
            ]);
          } catch (err) {
            console.warn("[OntologyGraph] 实时刷新拉取失败:", err);
            return;
          }
          cs = cs || [];
          rels = (rels || []).filter((r) => r.status !== "pruned");
          const cy = cyRef.current;
          if (!cy) {
            // cy 尚未创建（空图/刚打开）→ 交给完整加载
            setConcepts(cs);
            setRelations(rels);
            return;
          }
          // diff：新增节点 + 新增关系边（按 source|target|relation 去重）
          const existingNodeIds = new Set(cy.nodes().map((n) => n.id()));
          const existingRelKeys = new Set(
            cy
              .edges()
              .filter((ed) => ed.hasClass("relation"))
              .map((ed) => relKey(ed.data("source"), ed.data("target"), ed.data("relation")))
          );
          const newConcepts = cs.filter((c) => !existingNodeIds.has(c.id));
          const newRelations = rels.filter(
            (r) =>
              r.fromConceptId &&
              r.toConceptId &&
              !existingRelKeys.has(relKey(r.fromConceptId, r.toConceptId, r.relation))
          );
          if (newConcepts.length === 0 && newRelations.length === 0) return;
          const newEls = buildDeltaElements(
            newConcepts,
            newRelations,
            cs.map((c) => c.id)
          );
          if (newEls.length) {
            const added = cy.add(newEls);
            animateNewElements(added);
          }
          // 更新状态（统计/提示/邻域用；cy 创建 effect 不依赖 concepts/relations，不会重建）
          setConcepts(cs);
          setRelations(rels);
        });
      } catch (err) {
        console.warn("[OntologyGraph] 订阅图变更事件失败:", err);
      }
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [open]);

  // ---- 统一本体变更事件：监听 ontology://changed（精准动效 + 状态展示）----
  // 所有来源（import/mine/optimize）共用此事件；按 source 区分动效颜色
  useEffect(() => {
    if (!open || !isTauri) return;
    let unlisten = null;
    let cancelled = false;
    (async () => {
      try {
        unlisten = await onEvent("ontology://changed", (event) => {
          if (cancelled) return;
          const { source, changedNodeIds, summary } = event.payload;
          // 1. 状态条显示
          setOntologyChange({ source, summary, timestamp: Date.now() });
          // 2. 精准动效（按 source 区分颜色）
          const cy = cyRef.current;
          if (!cy || cy.destroyed() || !changedNodeIds || changedNodeIds.length === 0) return;
          const changed = cy.nodes(changedNodeIds);
          if (changed.empty()) return;
          const affectedEdges = changed.connectedEdges();
          // 按 source 选择 CSS 类
          const cls =
            source === "optimize"
              ? "optimize-flash"
              : source === "mine"
                ? "mine-flash"
                : "import-flash";
          changed.addClass(cls);
          affectedEdges.addClass(cls);
          setTimeout(() => {
            if (cy.destroyed()) return;
            changed.removeClass(cls);
            affectedEdges.removeClass(cls);
          }, 1500);
        });
      } catch (err) {
        console.warn("[OntologyGraph] 统一变更事件监听失败:", err);
      }
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [open]);

  // ---- 优化任务：监听 ontology://optimize-result 事件 + 初始状态同步 ----
  useEffect(() => {
    if (!open || !isTauri) return;
    let unlisten = null;
    let cancelled = false;
    (async () => {
      try {
        // 同步初始状态
        const running = await db.invoke("get_optimize_status");
        if (!cancelled) setOptimizeRunning(!!running);

        unlisten = await onEvent("ontology://optimize-result", (event) => {
          if (cancelled) return;
          setOptimizeResult(event.payload);
          // 触发图谱动效（仅对变更节点）
          animateOptimizePulse(
            cyRef.current,
            !!event.payload?.hasImprovements,
            event.payload?.changedNodeIds
          );
        });
      } catch (e) {
        console.warn("[OntologyGraph] 优化事件监听失败:", e);
      }
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [open]);

  // ---- 强调：聚焦 > 悬停 > 搜索（非高亮集压暗）----
  useEffect(() => {
    const cy = cyRef.current;
    if (!cy) return;
    const nodes = cy.nodes();
    nodes.removeClass("dim hl hit focused");
    cy.edges().removeClass("dim");

    let emphasis = null;
    if (focusId) emphasis = egoNetworkIds(concepts, relations, focusId);
    else if (hoverId) emphasis = neighborIds(concepts, relations, hoverId);
    else if (querySet) emphasis = querySet;

    if (emphasis) {
      nodes.forEach((n) => {
        if (emphasis.has(n.id())) n.addClass("hl");
        else n.addClass("dim");
      });
      cy.edges().forEach((e) => {
        if (!emphasis.has(e.data("source")) || !emphasis.has(e.data("target"))) e.addClass("dim");
      });
    }
    if (querySet) nodes.forEach((n) => querySet.has(n.id()) && n.addClass("hit"));
    if (focusId && cy.getElementById(focusId).nonempty())
      cy.getElementById(focusId).addClass("focused");
  }, [focusId, hoverId, querySet, concepts, relations]);

  // 聚焦切换时适配 ego 网络
  useEffect(() => {
    const cy = cyRef.current;
    if (!cy || !focusId) return;
    const ego = egoNetworkIds(concepts, relations, focusId);
    const subset = cy.nodes().filter((n) => ego.has(n.id()));
    if (subset.nonempty()) cy.animate({ fit: { eles: subset, padding: 60 }, duration: 250 });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focusId]);

  // 缩小时隐藏标签（大图防标签糊成一片）；搜索时保持命中标签可见
  useEffect(() => {
    const cy = cyRef.current;
    if (!cy) return;
    if (zoom < 0.35 && !querySet) cy.nodes().addClass("nolabel");
    else cy.nodes().removeClass("nolabel");
  }, [zoom, querySet, concepts]);

  const runLayout = (name) => {
    setLayoutName(name);
    layoutRef.current = name;
    const cy = cyRef.current;
    if (cy) cy.layout(layoutOpts(name)).run();
  };

  const zoomBy = (f) => {
    const cy = cyRef.current;
    if (!cy) return;
    cy.animate(
      {
        zoom: { level: cy.zoom() * f, renderedPosition: { x: cy.width() / 2, y: cy.height() / 2 } },
      },
      150
    );
  };

  const fitView = () => {
    const cy = cyRef.current;
    if (!cy) return;
    if (focusId) {
      const ego = egoNetworkIds(concepts, relations, focusId);
      const subset = cy.nodes().filter((n) => ego.has(n.id()));
      if (subset.nonempty()) {
        cy.animate({ fit: { eles: subset, padding: 60 }, duration: 200 });
        return;
      }
    }
    cy.animate({ fit: { padding: 40 }, duration: 200 });
  };

  if (!open) return null;

  const focusConcept = focusId ? conceptById.get(focusId) : null;

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className={fullscreen ? "dlg-fullscreen" : "w-xl"}>
        <DialogHeader style={{ paddingRight: 66 }}>
          <span className="icon-tile accent">
            <Waypoints size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>本体图谱</DialogTitle>
            <DialogDescription>
              概念树（父子）+ 横向关系边 · 悬停看邻域 · 点击节点聚焦 · 滚轮缩放 · 拖拽平移
            </DialogDescription>
          </div>
          <button
            style={{
              marginLeft: "auto",
              flexShrink: 0,
              width: 32,
              height: 32,
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
              border: "2px solid var(--accent)",
              borderRadius: 8,
              background: "var(--accent-soft, #e8f0fe)",
              color: "var(--accent)",
              cursor: "pointer",
            }}
            onClick={() => setFullscreen((f) => !f)}
            title={fullscreen ? "退出全屏 (Esc)" : "全屏显示"}
          >
            {fullscreen ? <Shrink size={16} /> : <Maximize size={16} />}
          </button>
        </DialogHeader>

        {/* 工具条：搜索 + 布局切换 + 视图操作 + 聚焦状态 */}
        <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
          <div className="relative">
            <Search
              size={12}
              className="text-muted-foreground absolute top-1/2 left-2 -translate-y-1/2"
            />
            <input
              className="field-input h-7 w-44 pl-7 text-[11px]"
              placeholder="搜索概念名/别名…"
              value={q}
              onChange={(e) => setQ(e.target.value)}
            />
          </div>
          <div className="flex items-center gap-0.5 rounded-md border p-0.5">
            {LAYOUTS.map(({ id, label, icon: Icon }) => (
              <button
                key={id}
                className={`act-btn ${layoutName === id ? "bg-primary/10 text-primary" : "text-muted-foreground"}`}
                onClick={() => runLayout(id)}
                title={`${label}布局`}
              >
                <Icon size={12} /> {label}
              </button>
            ))}
          </div>
          {focusConcept && (
            <button className="act-btn" onClick={() => setFocusId(null)} title="退出聚焦，回到全图">
              <ArrowLeft size={12} /> 全图
            </button>
          )}
          <button className="act-btn" onClick={() => zoomBy(1 / 1.25)} title="缩小">
            <ZoomOut size={12} />
          </button>
          <button className="act-btn" onClick={() => zoomBy(1.25)} title="放大">
            <ZoomIn size={12} />
          </button>
          <button className="act-btn" onClick={fitView} title="适配当前视图">
            <Maximize2 size={12} />
          </button>
          <button className="act-btn" onClick={loadData} title="重新加载数据">
            <RefreshCw size={12} />
          </button>
          <button
            className={`act-btn ${optimizeRunning ? "bg-red-50 text-red-600" : ""}`}
            onClick={async () => {
              try {
                if (optimizeRunning) {
                  await db.invoke("stop_optimize");
                  setOptimizeRunning(false);
                } else {
                  await db.invoke("start_optimize");
                  setOptimizeRunning(true);
                  setOptimizeResult(null);
                }
              } catch (e) {
                console.warn("[OntologyGraph] 优化启停失败:", e);
              }
            }}
            title={
              optimizeRunning
                ? "停止后台优化任务"
                : "启动后台持续优化（升级关系/挂载孤立/回填描述/发现新边）"
            }
          >
            {optimizeRunning ? (
              <span className="inline-block h-2 w-2 animate-pulse rounded-full bg-red-500" />
            ) : (
              <Wand2 size={12} />
            )}
            {optimizeRunning ? "停止优化" : "优化"}
          </button>
          <span className="chip gray">概念 {concepts.length}</span>
          <span className="chip gray">树边 {treeEdgeCount}</span>
          <span className="chip gray">关系边 {relations.length}</span>
          {scale && (
            <span className="chip gray" title="DB 实际规模（含未加载数据）">
              DB: {scale.ontology_concepts} 概念 / {scale.concept_relations} 关系
            </span>
          )}
          {focusConcept && <span className="chip blue">聚焦：{focusConcept.name}</span>}
        </div>

        {/* 优化状态提示（每轮都推送，无论有无改进） */}
        {optimizeResult && (
          <div
            className={`flex items-center gap-2 rounded-md border px-2 py-1 text-[11px] ${
              optimizeResult.hasImprovements
                ? "border-green-200 bg-green-50 text-green-800"
                : "border-slate-200 bg-slate-50 text-slate-600"
            }`}
          >
            <Wand2 size={12} className="shrink-0" />
            <span>
              {optimizeResult.hasImprovements
                ? `第 ${optimizeResult.cycle} 轮：升级 ${optimizeResult.upgradedRelations} · 挂载 ${optimizeResult.reparentedOrphans} · 描述 ${optimizeResult.backfilledDescriptions} · 新边 ${optimizeResult.discoveredRelations}`
                : `第 ${optimizeResult.cycle} 轮：无待优化项`}
              {optimizeResult.errors?.length > 0 && ` · ⚠ ${optimizeResult.errors[0]}`}
            </span>
            <button
              className="text-muted-foreground hover:text-foreground ml-auto text-[10px]"
              onClick={() => setOptimizeResult(null)}
            >
              关闭
            </button>
          </div>
        )}

        {/* 统一本体变更状态条（import/mine/optimize 共用） */}
        {ontologyChange && (
          <div
            className={`flex items-center gap-2 rounded-md border px-2 py-1 text-[11px] ${
              ontologyChange.source === "import"
                ? "border-yellow-200 bg-yellow-50 text-yellow-800"
                : ontologyChange.source === "mine"
                  ? "border-blue-200 bg-blue-50 text-blue-800"
                  : "border-green-200 bg-green-50 text-green-800"
            }`}
          >
            <span className="shrink-0">
              {ontologyChange.source === "import"
                ? "📥"
                : ontologyChange.source === "mine"
                  ? "⛏️"
                  : "✨"}
            </span>
            <span>{ontologyChange.summary}</span>
            <button
              className="text-muted-foreground hover:text-foreground ml-auto text-[10px]"
              onClick={() => setOntologyChange(null)}
            >
              关闭
            </button>
          </div>
        )}

        {/* 数据质量警示：图近乎扁平（多数节点无父子关系） */}
        {concepts.length > 0 && orphanCount / concepts.length > 0.5 && (
          <div className="flex items-center gap-1.5 rounded-md border border-yellow-300 bg-yellow-50 px-2 py-1 text-[11px] text-yellow-800">
            <AlertTriangle size={12} className="shrink-0" />
            <span>
              {orphanCount}/{concepts.length} 个概念无父子关系、{relations.length} 条关系边 ——
              图近乎扁平，建议运行本体标引补全父子与关系边
            </span>
          </div>
        )}

        {/* 画布 */}
        <div
          className="bg-muted/20 relative overflow-hidden rounded-lg border"
          style={fullscreen ? { flex: 1, minHeight: 0 } : { height: VIEW_H }}
        >
          {loading ? (
            <div className="text-muted-foreground flex h-full items-center justify-center gap-2 text-[12px]">
              <Loader2 size={14} className="animate-spin" /> 加载本体…
            </div>
          ) : error ? (
            <div className="flex h-full flex-col items-center justify-center gap-2 text-[12px]">
              <AlertTriangle size={20} className="text-destructive" />
              <span className="text-destructive">加载失败：{error}</span>
              <button className="act-btn" onClick={loadData}>
                <RefreshCw size={12} /> 重试
              </button>
            </div>
          ) : !concepts.length ? (
            <div className="text-muted-foreground flex h-full flex-col items-center justify-center gap-1 text-[12px]">
              <span>暂无概念（导入标准/报告标引后自动生长）</span>
              {scale && scale.ontology_concepts > 0 && (
                <span className="text-destructive">
                  ⚠ DB 中有 {scale.ontology_concepts} 个概念但未加载，请点刷新重试
                </span>
              )}
              {scale && scale.ontology_concepts === 0 && (
                <span className="text-[11px] opacity-70">
                  DB 确认为空 · 标准 {scale.clauses} 条款 / {scale.report_items} 检测项 ·
                  需先运行本体标引
                </span>
              )}
            </div>
          ) : (
            <>
              <div ref={containerRef} className="h-full w-full" />
              {tip && (
                <div
                  className="bg-popover pointer-events-none absolute z-10 max-w-[260px] rounded-md border px-2 py-1 text-[11px] shadow-md"
                  style={{ left: tip.x + 12, top: tip.y - 8, transform: "translateY(-100%)" }}
                >
                  <div className="font-medium">{tip.name}</div>
                  <div className="text-muted-foreground">{tip.sub}</div>
                </div>
              )}
            </>
          )}
        </div>

        {/* 图例 */}
        <div className="text-muted-foreground flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px]">
          {Object.entries(KIND_COLORS).map(([k, color]) => (
            <span key={k} className="inline-flex items-center gap-1">
              <span className="inline-block h-2 w-2 rounded-full" style={{ background: color }} />
              {k}
            </span>
          ))}
          <span className="text-muted-foreground/40">|</span>
          {Object.entries(REL_COLORS).map(([r, color]) => (
            <span key={r} className="inline-flex items-center gap-1">
              <span className="inline-block h-0.5 w-4" style={{ background: color }} />
              {r}
            </span>
          ))}
          <span className="ml-auto">缩放 {Math.round(zoom * 100)}%</span>
        </div>
      </DialogContent>
    </Dialog>
  );
}
