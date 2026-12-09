// ============================================================================
// 报告详情对话框：原文对照（左 = PDF 原文 / 右 = 提取检测项）
// ----------------------------------------------------------------------------
// 左栏：PDF 页面渲染（Tauri asset 协议 + pdfjs，见 utils/pdfRender）+ 页码导航
// 右栏：检测项清单（点击跳转对应页码、展开查看试验方法/实测值、与当前 PDF 页联动高亮）
// 数据来源：get_report 的 test_items（page_no / test_method / measured_values）
//           + get_report_pdf_path（source_file → project.json → PdfPath）
// 布局与交互对齐 StandardDetailDialog，便于人工核对报告提取结果。
// ============================================================================
import { useCallback } from "react";
import { FileText, Search, AlertTriangle, ListChecks } from "lucide-react";
import { Dialog, DialogContent, DialogHeader } from "@/components/ui/dialog";
import { db } from "../persistence";
import usePdfCompare from "../hooks/usePdfCompare";
import useReportDetailData from "../hooks/useReportDetailData";
import { checkDeclaredStandards } from "../utils/standardMatch";
import { listStandardLibrary } from "../data";
import DeclaredStandardsCheck from "./DeclaredStandardsCheck";
import PreflightGate from "./PreflightGate";
import ReportOverviewTab from "./ReportOverviewTab";
import ReportTablesTab from "./ReportTablesTab";
import ReportSessionsTab from "./ReportSessionsTab";
import PdfPaneHeader from "./PdfPaneHeader";
import PdfPaneContent from "./PdfPaneContent";
import ReportOntologyTab from "./ReportOntologyTab";
import ReportItemsList from "./ReportItemsList";

// 检测项编号自然序比较："RI-2" < "RI-10"（DB 按字符串排序会把 10 排在 2 前）
export default function ReportDetailDialog({
  open,
  onOpenChange,
  report,
  onImportStandard,
  onSessionSelect,
  // 阶段 B：详情形态。「dialog」（默认）= 弹窗（DataLibraryPanel 嵌套用）；
  // 「page」= 全屏页面（App 主区域用，带返回按钮，无对话框缩放）。
  variant = "dialog",
  onBack,
}) {
  const isPage = variant === "page";
  // ---- 原文对照分栏（PDF 路径 + 渲染 + 宽度自适应 + 分栏拖拽 + 对话框缩放）----
  const pdfPathQuery = useCallback(
    () => db.getReportPdfPath(report.report_id),
    [report?.report_id]
  );
  const {
    pdfInfo,
    pdfReady,
    page,
    setPage,
    numPages,
    pageState,
    jumpInput,
    setJumpInput,
    pdfBoxRef,
    pdfUrl,
    pct,
    containerRef,
    dividerProps,
    resizeStyle,
    handleProps,
    resetSize,
    gotoPage,
  } = usePdfCompare({ open, pdfPathQuery, logPrefix: "ReportDetail" });
  // 数据逻辑（检测项/本体/会话/预检/声明标准/Tab）抽离到 useReportDetailData
  const {
    items,
    filtered,
    selected,
    expanded,
    filter,
    setFilter,
    onPageItems,
    onItemClick,
    handleItemRevised,
    itemOntoByItem,
    ontologyNames,
    ontologyLoading,
    ontoStatusMeta,
    ontoRerunning,
    ontoProgress,
    rerunOntology,
    ontologyGroups,
    sessions,
    sessionsLoading,
    pdfText,
    covOpen,
    setCovOpen,
    mainTab,
    setMainTab,
    rightTab,
    setRightTab,
  } = useReportDetailData({ open, report, page, setPage, resetSize, pdfUrl });
  // 标题栏内容（两种形态共用；不用 DialogTitle，页面形态无 Dialog 上下文）
  const headerContent = (
    <>
      <span className="icon-tile amber">
        <FileText size={15} />
      </span>
      <div className="min-w-0 flex-1">
        <div className="detail-title truncate">{report?.report_no || ""}</div>
        <div className="text-muted-foreground truncate text-[11.5px]">
          {[report?.product_name, report?.product_model].filter(Boolean).join(" · ") || "检测报告"}
        </div>
      </div>
      {report?.voltage_class && <span className="chip blue flex-none">{report.voltage_class}</span>}
      <span className="chip gray flex-none">{items.length} 项</span>
      {(() => {
        const declared = (report?.declared_standards || []).filter(Boolean);
        if (!declared.length) return null;
        const cov = checkDeclaredStandards(report, listStandardLibrary());
        const missing = cov.missing; // string[]（未导入标准库的声明标准号）
        const title =
          (missing.length
            ? `报告声明执行 ${declared.length} 项标准，其中 ${missing.length} 项未导入标准库：${missing.join("、")}。缺失标准的条款无法参与比对，可在「数据资料库」导入后补齐。`
            : `报告声明执行的 ${declared.length} 项标准均已在标准库就位。`) + "（点击查看明细）";
        return (
          <button
            type="button"
            className="chip inline-flex flex-none cursor-pointer items-center gap-1 transition-opacity hover:opacity-75"
            style={{
              background: missing.length ? "var(--yellow-bg, #fff3dc)" : "var(--green-bg, #e2efe9)",
              color: missing.length ? "var(--yellow-text, #b26a00)" : "var(--green, #115740)",
            }}
            title={title}
            onClick={() => setCovOpen((v) => !v)}
          >
            {missing.length > 0 && <AlertTriangle size={11} className="flex-none" />}
            声明标准 {cov.matched.length}/{declared.length} 在库
            {missing.length ? `，缺 ${missing.length}` : ""}
          </button>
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
        <DialogContent className="dlg w-2xl gap-0 overflow-hidden p-0" style={resizeStyle}>
          <DialogHeader className="flex-none">{headerContent}</DialogHeader>
          {content}
          <div {...handleProps} className="dlg-resize-handle" title="拖动调整窗口大小" />
        </DialogContent>
      </Dialog>
    );

  return shell(
    <>
      {/* 预检门禁（v34）：对齐前规则前置层，仅异常时显示 */}
      <div className="flex-none px-3 pt-2">
        <PreflightGate report={report} pdfText={pdfText} />
      </div>

      {/* 顶部主 Tab（阶段 B2）：概览 / 检测项 / 表格 / 原文 / 会话 */}
      <div className="border-border flex flex-none items-center gap-1 border-b bg-white px-3 py-1.5">
        <button
          className={"ont-tab" + (mainTab === "overview" ? " on" : "")}
          onClick={() => setMainTab("overview")}
        >
          概览
        </button>
        <button
          className={"ont-tab" + (mainTab === "items" ? " on" : "")}
          onClick={() => setMainTab("items")}
        >
          检测项（{items.length}）
        </button>
        <button
          className={"ont-tab" + (mainTab === "tables" ? " on" : "")}
          onClick={() => setMainTab("tables")}
        >
          表格
        </button>
        <button
          className={"ont-tab" + (mainTab === "original" ? " on" : "")}
          onClick={() => setMainTab("original")}
        >
          原文
        </button>
        <button
          className={"ont-tab" + (mainTab === "sessions" ? " on" : "")}
          onClick={() => setMainTab("sessions")}
        >
          会话（{sessions.length}）
        </button>
      </div>

      {mainTab === "items" && (
        <div ref={containerRef} className="flex min-h-0 flex-1">
          {/* 左栏：PDF 原文 */}
          <div className="flex min-h-0 min-w-0 flex-col bg-slate-50" style={{ width: pct + "%" }}>
            <PdfPaneHeader
              page={page}
              numPages={numPages}
              gotoPage={gotoPage}
              jumpInput={jumpInput}
              setJumpInput={setJumpInput}
              pdfInfo={pdfInfo}
            />
            <div ref={pdfBoxRef} className="flex-1 overflow-auto p-3">
              <PdfPaneContent
                pdfReady={pdfReady}
                pdfInfo={pdfInfo}
                pageState={pageState}
                page={page}
              />
            </div>
          </div>

          {/* 中间分隔条：拖动调整左右宽度，双击复位 */}
          <div {...dividerProps} className="split-divider" title="拖动调整宽度 · 双击复位" />

          {/* 右栏：提取检测项 / 本体标引（页签切换，与 StandardDetailDialog 同构） */}
          <div className="flex min-h-0 min-w-0 flex-1 flex-col bg-white">
            <div className="border-border flex flex-none items-center gap-1.5 border-b px-3 py-2">
              <button
                className={"ont-tab" + (rightTab === "items" ? " on" : "")}
                onClick={() => setRightTab("items")}
              >
                检测项（{items.length}）
              </button>
              <button
                className={"ont-tab" + (rightTab === "ontology" ? " on" : "")}
                onClick={() => setRightTab("ontology")}
              >
                本体（{ontologyGroups.length}）
              </button>
              {rightTab === "items" && (
                <>
                  <Search size={12} className="text-muted-foreground flex-none" />
                  <input
                    className="field-input h-6 min-w-0 flex-1 px-1.5 text-[11px]"
                    placeholder="按编号 / 名称过滤"
                    value={filter}
                    onChange={(e) => setFilter(e.target.value)}
                  />
                  <span className="text-muted-foreground flex-none text-[10.5px] tabular-nums">
                    {filtered.length} 项 · 当前页 {onPageItems.size} 项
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
                  <ReportOntologyTab
                    ontologyLoading={ontologyLoading}
                    ontologyGroups={ontologyGroups}
                    ontologyNames={ontologyNames}
                  />
                </div>
              ) : (
                <ReportItemsList
                  filtered={filtered}
                  selected={selected}
                  expanded={expanded}
                  onPageItems={onPageItems}
                  itemOntoByItem={itemOntoByItem}
                  onItemClick={onItemClick}
                  reportId={report?.report_id}
                  onRevised={handleItemRevised}
                />
              )}
            </div>
          </div>
        </div>
      )}

      {/* 概览 Tab（阶段 B2）：元数据 + 检测项统计 + 声明标准 */}
      {mainTab === "overview" && <ReportOverviewTab report={report} items={items} />}

      {/* 表格 Tab（阶段 B2）：实测值汇总 */}
      {mainTab === "tables" && <ReportTablesTab items={items} />}

      {/* 原文 Tab（阶段 B2b）：独立 PDF 浏览（页码导航 + 自适应宽度，复用 PdfPaneHeader/PdfPaneContent） */}
      {mainTab === "original" && (
        <div className="flex min-h-0 flex-1 flex-col bg-slate-50">
          <PdfPaneHeader
            page={page}
            numPages={numPages}
            gotoPage={gotoPage}
            jumpInput={jumpInput}
            setJumpInput={setJumpInput}
            pdfInfo={pdfInfo}
          />
          <div className="flex-1 overflow-y-auto p-3">
            <div className="mx-auto max-w-4xl">
              <PdfPaneContent
                pdfReady={pdfReady}
                pdfInfo={pdfInfo}
                pageState={pageState}
                page={page}
              />
            </div>
          </div>
        </div>
      )}

      {/* 会话 Tab（阶段 B2）：该报告的多次对话（需求 4） */}
      {mainTab === "sessions" && (
        <ReportSessionsTab
          sessions={sessions}
          sessionsLoading={sessionsLoading}
          onSessionSelect={onSessionSelect}
          onOpenChange={onOpenChange}
        />
      )}

      {/* 声明标准就位检查（桌面规范：轻操作不用嵌套弹框，改内联展开面板） */}
      {covOpen && (
        <div
          className="flex-none border-t p-3"
          style={{ borderColor: "var(--border)", background: "var(--surface2)" }}
        >
          <div className="mb-2 flex items-center justify-between gap-2">
            <span className="flex items-center gap-1.5 text-[12px] font-semibold">
              <ListChecks size={13} />
              声明标准就位检查
              <span className="text-muted-foreground font-normal">
                {report?.report_no || ""} · 报告声明执行的标准 vs 标准库
              </span>
            </span>
            <button className="act-btn" onClick={() => setCovOpen(false)}>
              收起
            </button>
          </div>
          <DeclaredStandardsCheck report={report} onImportStandard={onImportStandard} />
        </div>
      )}
    </>
  );
}
