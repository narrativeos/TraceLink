// ============================================================================
// 标准详情对话框：原文对照（左 = PDF 原文 / 右 = 提取条款）
// ----------------------------------------------------------------------------
// 左栏：PDF 页面渲染（Tauri asset 协议 + pdfjs，见 utils/pdfRender）+ 页码导航
// 右栏：条款清单（点击跳转对应页码、展开查看提取正文、与当前 PDF 页联动高亮）
// 数据来源：get_standard 的 clauses（source_page / content）+ get_standard_pdf_path
// ============================================================================
import { useState, useEffect, useMemo, useCallback, useRef } from "react";
import { toast } from "sonner";
import { BookOpen, ChevronLeft, ChevronRight, FileQuestion, Loader2, Search } from "lucide-react";
import { Dialog, DialogContent, DialogHeader } from "@/components/ui/dialog";
import { db, isTauri } from "../persistence";
import usePdfCompare from "../hooks/usePdfCompare";
import useStandardDetailData from "../hooks/useStandardDetailData";
import { checkStandardReadiness } from "../utils/standardMatch";
import { compareClauseIds } from "../utils/clauseOrder";
import StandardScopeTab from "./StandardScopeTab";
import StandardProvenanceTab from "./StandardProvenanceTab";
import StandardClausesTab from "./StandardClausesTab";
import StandardCheckpointsTab from "./StandardCheckpointsTab";
import StandardOntologyTab from "./StandardOntologyTab";
import StandardTemplatesTab from "./StandardTemplatesTab";

export default function StandardDetailDialog({
  open,
  onOpenChange,
  standard,
  domains,
  otherStandards,
  // 阶段 B：详情形态。「dialog」（默认）= 弹窗（DataLibraryPanel 嵌套用）；
  // 「page」= 全屏页面（App 主区域用，带返回按钮，无对话框缩放）。
  variant = "dialog",
  onBack,
  // 检查点页签的数据会话：不传则面板回退最近一次会话（纯读）
  sessionId = null,
  // 双向跳转（切片 3）：外部 CK 定位请求 + 面板→工作区检测项回调
  ckFocus = null,
  onLocateItem = null,
}) {
  const isPage = variant === "page";
  // ---- 原文对照分栏（PDF 路径 + 渲染 + 宽度自适应 + 分栏拖拽 + 对话框缩放）----
  const pdfPathQuery = useCallback(
    () => db.getStandardPdfPath(standard.standard_id),
    [standard?.standard_id]
  );
  const {
    pdfInfo,
    pdfReady,
    page,
    numPages,
    pageState,
    jumpInput,
    setJumpInput,
    pdfBoxRef,
    pct,
    containerRef,
    dividerProps,
    resizeStyle,
    handleProps,
    resetSize,
    gotoPage,
  } = usePdfCompare({ open, pdfPathQuery, logPrefix: "StandardDetail" });
  // 组件级状态：P3f 抽离 usePdfCompare 时误删整块，补回（初始值同 966c06f^ 原版）
  const [selected, setSelected] = useState(null); // 选中条款 clause_id
  const [expanded, setExpanded] = useState(null); // 展开正文的条款 clause_id
  const [filter, setFilter] = useState("");
  const [mainTab, setMainTab] = useState("clauses"); // clauses | checkpoints | scope | provenance
  const [rightTab, setRightTab] = useState("clauses"); // clauses (含章节分组) | ontology | templates
  const [collapsedChapters, setCollapsedChapters] = useState(new Set()); // 折叠的章节 ID 集合
  // ---- 本体标引状态 + 按需重跑（P5）----
  const [ontoStatus, setOntoStatus] = useState(null); // processing | done | failed
  const [ontoRerunning, setOntoRerunning] = useState(false);
  const [ontoProgress, setOntoProgress] = useState("");
  const [ontoRefreshKey, setOntoRefreshKey] = useState(0); // 重跑完成后 bump 以刷新 hook 数据

  // 数据加载与派生计算（本体标引 / 章节 / 检验模板 / 导入溯源 / 章节对比）：见 hooks/useStandardDetailData
  const {
    ontologyNames,
    ontologyLoading,
    checkTemplates,
    chapters,
    otherChapters,
    importJobs,
    importJobsLoading,
    clauseOntoByClause,
    refsByClause,
    ontologyGroups,
    coverage,
  } = useStandardDetailData({ open, standard, otherStandards, refreshKey: ontoRefreshKey });
  useEffect(() => {
    if (!open) resetSize();
  }, [open, resetSize]);

  const clauses = useMemo(() => standard?.clauses || [], [standard?.clauses]);

  // 外部 CK 定位请求（同一标准）→ 切到检查点页签，面板内部负责滚动高亮
  useEffect(() => {
    if (ckFocus && ckFocus.stdNo === standard?.standard_no) setMainTab("checkpoints");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ckFocus?.nonce, standard?.standard_no]);

  // 面板→原文：点条款号回到条款树并翻到源页
  const locateClause = useCallback(
    (clauseId) => {
      setMainTab("clauses");
      setSelected(clauseId);
      const c = clauses.find((x) => x.clause_id === clauseId);
      if (c?.source_page) gotoPage(c.source_page);
    },
    [clauses, gotoPage]
  );

  // 排序：source_page 升序（缺失排最后），同页内按条款编号自然序
  const sorted = useMemo(() => {
    return [...clauses].sort((a, b) => {
      const pa = a.source_page ?? Infinity;
      const pb = b.source_page ?? Infinity;
      if (pa !== pb) return pa - pb;
      return compareClauseIds(a.clause_id, b.clause_id);
    });
  }, [clauses]);

  const filtered = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return sorted;
    return sorted.filter(
      (c) => c.clause_id.toLowerCase().includes(q) || (c.title || "").toLowerCase().includes(q)
    );
  }, [sorted, filter]);

  // 当前 PDF 页上的条款（右栏联动高亮）
  const onPageClauses = useMemo(
    () => new Set(sorted.filter((c) => c.source_page === page).map((c) => c.clause_id)),
    [sorted, page]
  );

  // ---- 合并视图：按章节分组条款（deriveChapterId 反推）----
  const toggleChapter = useCallback((chId) => {
    setCollapsedChapters((prev) => {
      const next = new Set(prev);
      if (next.has(chId)) next.delete(chId);
      else next.add(chId);
      return next;
    });
  }, []);

  // ---- 打开时重置 UI 状态（数据分片的重置在 useStandardDetailData 内）----
  // `standard_onto_status` 按「打开瞬间的快照」读取，刻意不进依赖数组：
  // 状态本身变化若触发本 effect，会把用户当前的选中/筛选一并清掉。
  // 经 ref 读最新值，effect 依赖仍只有 (open, standard_id)，语义不变、exhaustive-deps 不再黄。
  const ontoStatusSnapshot = useRef(null);
  ontoStatusSnapshot.current = standard?.standard_onto_status || null;
  useEffect(() => {
    if (!open) return;
    setSelected(null);
    setExpanded(null);
    setFilter("");
    setRightTab("clauses");
    setCollapsedChapters(new Set());
    setOntoStatus(ontoStatusSnapshot.current);
    setOntoRerunning(false);
    setOntoProgress("");
  }, [open, standard?.standard_id]);

  // 打开时拉取最新本体状态（重跑后内存注册表可能过期，避免徽章显示旧状态）
  useEffect(() => {
    if (!open || !standard?.standard_id || !isTauri) return;
    let cancelled = false;
    db.getStandard(standard.standard_id)
      .then((fresh) => {
        if (!cancelled && fresh) setOntoStatus(fresh.standard_onto_status || null);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [open, standard?.standard_id]);

  // 重新标引本体（可重跑的一等步骤）
  const rerunOntology = useCallback(async () => {
    if (!standard?.standard_id || !isTauri || ontoRerunning) return;
    setOntoRerunning(true);
    setOntoStatus("processing");
    setOntoProgress("启动重新标引…");
    try {
      await db.rerunStandardOntology(standard.standard_id);
    } catch (e) {
      console.warn("[StandardDetail] 重新标引启动失败:", e);
      setOntoRerunning(false);
      setOntoStatus("failed");
      setOntoProgress(`启动失败：${e}`);
    }
  }, [standard?.standard_id, ontoRerunning]);

  // 订阅本体重跑进度（standard://ontology-progress）
  useEffect(() => {
    if (!open || !standard?.standard_id || !isTauri) return;
    let unlisten = null;
    let cancelled = false;
    import("../persistence/transport.js")
      .then(({ onEvent }) =>
        onEvent("standard://ontology-progress", (p) => {
          if (p.standardId !== standard.standard_id) return;
          setOntoStatus(p.status || null);
          setOntoProgress(p.detail || "");
          if (p.status === "done" || p.status === "failed") {
            setOntoRerunning(false);
            setOntoRefreshKey((k) => k + 1); // 刷新 hook 数据
          }
        })
      )
      .then((u) => {
        if (!cancelled) unlisten = u;
      })
      .catch((e) => console.warn("[StandardDetail] 订阅本体进度失败:", e));
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [open, standard?.standard_id]);

  // 本体标引状态 → 徽章（label + chip 颜色）
  const ontoStatusMeta = {
    processing: { label: "标引中", cls: "blue" },
    done: { label: "已完成", cls: "green" },
    failed: { label: "失败", cls: "red" },
  }[ontoStatus] || { label: "未标引", cls: "gray" };

  const onClauseClick = (c) => {
    setSelected(c.clause_id);
    setExpanded((e) => (e === c.clause_id ? null : c.clause_id));
    if (c.source_page) {
      gotoPage(c.source_page);
    } else {
      toast.info("该条款无页码信息，无法定位原文");
    }
  };

  // ---- 左栏内容：按状态渲染 ----
  let pdfPane;
  if (!isTauri) {
    pdfPane = (
      <div className="text-muted-foreground flex flex-col items-center justify-center gap-2 py-16">
        <FileQuestion size={28} />
        <span className="text-[12px]">浏览器开发模式不可预览 PDF（请在 Tauri 应用中打开）</span>
      </div>
    );
  } else if (!pdfReady) {
    pdfPane = (
      <div className="text-muted-foreground flex items-center justify-center gap-2 py-16">
        <Loader2 size={16} className="animate-spin" />
        <span className="text-[12px]">正在查找原始 PDF…</span>
      </div>
    );
  } else if (!pdfInfo) {
    pdfPane = (
      <div className="text-muted-foreground flex flex-col items-center justify-center gap-2 px-8 py-16 text-center">
        <FileQuestion size={28} />
        <span className="text-[12px]">未记录原始 PDF 路径（该标准可能未通过 TraceView 导入）</span>
      </div>
    );
  } else if (!pdfInfo.exists) {
    pdfPane = (
      <div className="text-muted-foreground flex flex-col items-center justify-center gap-2 px-8 py-16 text-center">
        <FileQuestion size={28} />
        <span className="text-[12px]">原始 PDF 文件不存在</span>
        <span className="text-[11px] break-all opacity-70">{pdfInfo.path}</span>
      </div>
    );
  } else if (pageState.phase === "loading" || pageState.phase === "idle") {
    pdfPane = (
      <div className="text-muted-foreground flex items-center justify-center gap-2 py-16">
        <Loader2 size={16} className="animate-spin" />
        <span className="text-[12px]">正在加载第 {page} 页…</span>
      </div>
    );
  } else if (pageState.phase === "error") {
    pdfPane = (
      <div className="flex flex-col items-center justify-center gap-2 px-8 py-16 text-center text-red-600">
        <FileQuestion size={28} />
        <span className="text-[12px]">PDF 加载失败</span>
        <span className="text-[11px] break-all opacity-70">{pageState.reason}</span>
      </div>
    );
  } else {
    pdfPane = (
      <div className="flex justify-center">
        <img
          src={pageState.dataUrl}
          alt={"P." + page}
          style={{ maxWidth: "100%", boxShadow: "0 2px 12px rgba(15,23,42,.14)" }}
        />
      </div>
    );
  }

  // 标题栏内容（两种形态共用；不用 DialogTitle，页面形态无 Dialog 上下文）
  const headerContent = (
    <>
      <span className="icon-tile blue">
        <BookOpen size={15} />
      </span>
      <div className="min-w-0 flex-1">
        <div className="detail-title truncate">
          {standard?.standard_no} · 条款对照
          {standard?.trace_standard_snapshot && (
            <span
              className="chip blue ml-2 align-middle"
              title={`来源：TraceStandard 仓库 · 快照 ${standard.trace_standard_snapshot.slice(0, 8)}`}
            >
              仓库
            </span>
          )}
        </div>
        <div className="dlg-desc">
          {standard?.standard_name} · {clauses.length} 条条款
          {domains?.length > 0 ? ` · 领域：${domains.join("、")}` : ""}
          {pdfInfo?.fileName ? ` · ${pdfInfo.fileName}` : ""}
        </div>
      </div>
      {standard &&
        (() => {
          const r = checkStandardReadiness(standard);
          return (
            <div className="flex flex-none items-center gap-1.5">
              <span className={`chip ${r.testableCount > 0 ? "green" : "red"}`}>
                {r.testableCount} 可检
              </span>
              {r.failedCount > 0 && (
                <span className="chip yellow" title={`${r.failedCount} 条标引失败`}>
                  {r.failedCount} 失败
                </span>
              )}
              {!r.hasScope && (
                <span className="chip yellow" title="无 scope_metadata">
                  无 scope
                </span>
              )}
              {ontologyGroups.length > 0 && (
                <span className="chip blue" title="本体标引（右栏「本体」页签查看）">
                  {ontologyGroups.length} 本体
                </span>
              )}
            </div>
          );
        })()}
    </>
  );

  // 外壳：page=全屏页面（返回按钮 + 无缩放）；dialog=弹窗（对话框缩放）
  const shell = (content) =>
    isPage ? (
      <div className="detail-page">
        <div className="detail-page-header">
          <button className="detail-back" onClick={onBack} title="返回列表">
            ← 返回
          </button>
          {headerContent}
        </div>
        {content}
      </div>
    ) : (
      <Dialog open={open} onOpenChange={onOpenChange}>
        <DialogContent className="w-2xl" style={resizeStyle}>
          <DialogHeader>{headerContent}</DialogHeader>
          {content}
          <div {...handleProps} className="dlg-resize-handle" title="拖动调整窗口大小" />
        </DialogContent>
      </Dialog>
    );

  return shell(
    <>
      {/* 顶部主 Tab（阶段 B3）：条款树 / 范围 / 导入溯源 */}
      <div className="border-border flex flex-none items-center gap-1 border-b bg-white px-3 py-1.5">
        <button
          className={"ont-tab" + (mainTab === "clauses" ? " on" : "")}
          onClick={() => setMainTab("clauses")}
        >
          条款树（{clauses.length}）
        </button>
        <button
          className={"ont-tab" + (mainTab === "checkpoints" ? " on" : "")}
          onClick={() => setMainTab("checkpoints")}
          title="该标准在对齐会话中解读出的检查点目录"
        >
          检查点
        </button>
        <button
          className={"ont-tab" + (mainTab === "scope" ? " on" : "")}
          onClick={() => setMainTab("scope")}
        >
          范围
        </button>
        <button
          className={"ont-tab" + (mainTab === "provenance" ? " on" : "")}
          onClick={() => setMainTab("provenance")}
        >
          导入溯源
        </button>
      </div>

      {mainTab === "clauses" && (
        <div
          ref={containerRef}
          className="border-border flex min-h-0 flex-1 overflow-hidden rounded-lg border"
        >
          {/* 左栏：PDF 原文 */}
          <div className="flex min-h-0 min-w-0 flex-col bg-slate-50" style={{ width: pct + "%" }}>
            <div className="border-border flex flex-none items-center gap-1.5 border-b bg-white px-3 py-2">
              <button
                className="act-btn"
                onClick={() => gotoPage(page - 1)}
                disabled={page <= 1}
                title="上一页"
              >
                <ChevronLeft size={13} />
              </button>
              <span className="text-[11.5px] text-slate-600 tabular-nums">
                第 {page} / {numPages || "—"} 页
              </span>
              <button
                className="act-btn"
                onClick={() => gotoPage(page + 1)}
                disabled={numPages > 0 && page >= numPages}
                title="下一页"
              >
                <ChevronRight size={13} />
              </button>
              <input
                className="field-input h-6 w-14 px-1.5 text-center text-[11px]"
                placeholder="跳页"
                value={jumpInput}
                onChange={(e) => setJumpInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    gotoPage(jumpInput);
                    setJumpInput("");
                  }
                }}
              />
              {pdfInfo?.fileName && (
                <span
                  className="text-muted-foreground ml-auto max-w-[38%] truncate text-[10.5px]"
                  title={pdfInfo.path}
                >
                  {pdfInfo.fileName}
                </span>
              )}
            </div>
            <div ref={pdfBoxRef} className="flex-1 overflow-auto p-3">
              {pdfPane}
            </div>
          </div>

          {/* 中间分隔条：拖动调整左右宽度，双击复位 */}
          <div {...dividerProps} className="split-divider" title="拖动调整宽度 · 双击复位" />

          {/* 右栏：提取条款 / 本体标引（页签切换） */}
          <div className="flex min-h-0 min-w-0 flex-1 flex-col bg-white">
            <div className="border-border flex flex-none items-center gap-1.5 border-b px-3 py-2">
              <button
                className={"ont-tab" + (rightTab === "clauses" ? " on" : "")}
                onClick={() => setRightTab("clauses")}
              >
                条款（{clauses.length}）
              </button>
              <button
                className={"ont-tab" + (rightTab === "ontology" ? " on" : "")}
                onClick={() => setRightTab("ontology")}
              >
                本体（{ontologyGroups.length}）
              </button>
              {checkTemplates.length > 0 && (
                <button
                  className={"ont-tab" + (rightTab === "templates" ? " on" : "")}
                  onClick={() => setRightTab("templates")}
                >
                  检验模板（{checkTemplates.length}）
                </button>
              )}
              {rightTab === "clauses" && (
                <>
                  <Search size={12} className="text-muted-foreground flex-none" />
                  <input
                    className="field-input h-6 min-w-0 flex-1 px-1.5 text-[11px]"
                    placeholder="按编号 / 标题过滤"
                    value={filter}
                    onChange={(e) => setFilter(e.target.value)}
                  />
                  <span className="text-muted-foreground flex-none text-[10.5px] tabular-nums">
                    {filtered.length} 条 · 当前页 {onPageClauses.size} 条
                  </span>
                </>
              )}
            </div>
            <div className="flex-1 overflow-y-auto">
              {rightTab === "ontology" ? (
                <div className="flex flex-col">
                  <div className="flex items-center gap-2 border-b border-slate-100 px-3 py-2">
                    <span className={`chip ${ontoStatusMeta.cls} flex-none text-[9px]`}>
                      {ontoStatusMeta.label}
                    </span>
                    <span className="text-muted-foreground min-w-0 flex-1 truncate text-[10.5px]">
                      {ontoProgress}
                    </span>
                    <button
                      className="flex-none rounded border border-slate-200 bg-white px-2 py-0.5 text-[10.5px] text-slate-600 transition-colors hover:bg-slate-50 disabled:cursor-not-allowed disabled:opacity-50"
                      onClick={rerunOntology}
                      disabled={ontoRerunning}
                    >
                      {ontoRerunning ? "标引中…" : "重新标引"}
                    </button>
                  </div>
                  <StandardOntologyTab
                    loading={ontologyLoading}
                    ontologyGroups={ontologyGroups}
                    ontologyNames={ontologyNames}
                    coverage={coverage}
                  />
                </div>
              ) : rightTab === "templates" ? (
                <StandardTemplatesTab checkTemplates={checkTemplates} />
              ) : (
                <StandardClausesTab
                  filtered={filtered}
                  chapters={chapters}
                  collapsedChapters={collapsedChapters}
                  toggleChapter={toggleChapter}
                  onClauseClick={onClauseClick}
                  selected={selected}
                  expanded={expanded}
                  onPageClauses={onPageClauses}
                  clauseOntoByClause={clauseOntoByClause}
                  refsByClause={refsByClause}
                  ontologyNames={ontologyNames}
                  otherChapters={otherChapters}
                  otherStandards={otherStandards}
                />
              )}
            </div>
          </div>
        </div>
      )}

      {/* 检查点 Tab：该标准 × 会话的「条款→检查点」目录（设计切片 1+2，纯读） */}
      {mainTab === "checkpoints" && (
        <StandardCheckpointsTab
          clauses={clauses}
          standardNo={standard?.standard_no}
          sessionId={sessionId}
          focus={ckFocus}
          onLocateClause={locateClause}
          onLocateItem={onLocateItem}
        />
      )}

      {/* 范围 Tab（阶段 B3）：章节适用范围聚合（scope_metadata） */}
      {mainTab === "scope" && <StandardScopeTab chapters={chapters} />}

      {/* 导入溯源 Tab（阶段 B3b）：该标准的导入溯源（阶段 E：持久化快照 + 进行中任务） */}
      {mainTab === "provenance" && (
        <StandardProvenanceTab
          standardId={standard?.standard_id}
          importJobs={importJobs}
          importJobsLoading={importJobsLoading}
        />
      )}
    </>
  );
}
