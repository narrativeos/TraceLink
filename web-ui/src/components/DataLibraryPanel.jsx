// ============================================================================
// 数据资料库面板：导入任务 / 标准列表 / 报告列表（侧滑面板）
// ----------------------------------------------------------------------------
// 数据来源：内存注册表（STANDARD_LIBRARY / REPORT_LIBRARY），
// 启动时由 loadPersistedLibraries 从 SQLite 补齐 LLM 导入数据。
// 导入任务区：后台 TraceView 导入任务的实时进度（App 层订阅 import://progress）。
// ============================================================================
import { useState, useEffect, useCallback } from "react";
import { toast } from "sonner";
import {
  X,
  BookOpen,
  FileText,
  Trash2,
  Database,
  Tag,
  Network,
  Waypoints,
  AlertTriangle,
  ScanSearch,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  SESSIONS,
  SESSION_LIST,
  STANDARD_LIBRARY,
  REPORT_LIBRARY,
  listStandardLibrary,
  listReportLibrary,
  removeStandard,
  removeReport,
  registerStandard,
  registerReport,
} from "../data";
import { db, isTauri } from "../persistence";
import { confirmDialog } from "../utils/confirm";
import { useBackgroundTasks, clearFinishedBackgroundTasks } from "../llm/backgroundTasks";
import AlignDialog from "./import/AlignDialog";
import ImportJobDetailDialog from "./import/ImportJobDetailDialog";
import StandardDetailDialog from "./StandardDetailDialog";
import ReportDetailDialog from "./ReportDetailDialog";
import DomainSuggestionDialog from "./DomainSuggestionDialog";
import DomainAssignDialog from "./DomainAssignDialog";
import DomainManageDialog from "./DomainManageDialog";
import OntologyManageDialog from "./OntologyManageDialog";
import OntologyGraphDialog from "./OntologyGraphDialog";
import LibraryTaskSections from "./LibraryTaskSections";
import ParseImportDialog from "./parse/ParseImportDialog";
import ParseArtifactsDialog from "./parse/ParseArtifactsDialog";
import TraceStandardSyncDialog from "./TraceStandardSyncDialog";
import StandardsListView from "./StandardsListView";
import ReportsListView from "./ReportsListView";

export default function DataLibraryPanel({
  open,
  onClose,
  version,
  importJobs = [],
  onJobsRemoved,
  onSessionReady,
  onNeedSettings,
  onImportStandard,
  onImportReport,
  onLibraryChanged,
  // 阶段 D：匹配完成回调（App 层打开匹配确认视图）
  onMatchReady,
}) {
  const [tab, setTab] = useState("std");
  const [stds, setStds] = useState([]);
  const [rpts, setRpts] = useState([]);
  const bgTasks = useBackgroundTasks(); // 前端后台任务（scope/本体标引补全等，实时刷新）
  const [detail, setDetail] = useState(null); // { kind: 'std'|'rpt', item }
  const [jobDetailId, setJobDetailId] = useState(null); // 导入任务详情（job_id，进度由 App 层事件实时刷新）
  const [alignReport, setAlignReport] = useState(null); // 发起对齐的报告对象
  const [deleting, setDeleting] = useState(null);
  const [deleteStdConfirm, setDeleteStdConfirm] = useState(null); // 待确认删除的标准 item

  const refresh = useCallback(() => {
    setStds(listStandardLibrary());
    setRpts(listReportLibrary());
  }, []);

  // ---- 领域：standardId → [domainName]（多对多绑定表 standard_domains）+ domainId → name（报告领域标签用）----
  const [domainMap, setDomainMap] = useState({});
  const [domainNameMap, setDomainNameMap] = useState({});
  const loadDomainMap = useCallback(async () => {
    if (!isTauri) return;
    try {
      const [list, domains] = await Promise.all([db.listStandardDomains(), db.listDomains()]);
      const m = {};
      (list || []).forEach((it) => {
        if (it.standardId) (m[it.standardId] ||= []).push(it.domainName);
      });
      setDomainMap(m);
      const nm = {};
      (domains || []).forEach((d) => {
        nm[d.id] = d.name;
      });
      setDomainNameMap(nm);
    } catch (e) {
      console.warn("[DataLibrary] 领域映射加载失败，领域列将不显示:", e);
    }
  }, []);

  useEffect(() => {
    if (open) {
      refresh();
      loadDomainMap();
    }
  }, [open, version, refresh, loadDomainMap]);

  // ---- 待处理领域建议：standardId → suggestion（导入完成的标准显示「建议」按钮）----
  const [sugMap, setSugMap] = useState({});
  const [sugStdId, setSugStdId] = useState(null); // 当前打开建议对话框的标准
  const [assignStd, setAssignStd] = useState(null); // 当前手动标注领域的标准
  const [manageOpen, setManageOpen] = useState(false); // 领域管理（全局领域库维护）
  const [ontologyOpen, setOntologyOpen] = useState(false); // 本体管理（动态概念树 + 属性）
  const [graphOpen, setGraphOpen] = useState(false); // 本体图谱可视化（概念树 + 横向关系）
  const [parseOpen, setParseOpen] = useState(false); // 解析 PDF（MinerU + Popo，只产生产物）
  const [artifactsOpen, setArtifactsOpen] = useState(false); // 解析产物浏览器（自持证据 + 溯源）
  const [stdSyncOpen, setStdSyncOpen] = useState(false); // TraceStandard 仓库同步（标准基线）
  useEffect(() => {
    if (!open || !isTauri) return;
    let cancelled = false;
    (async () => {
      try {
        const list = await db.listPendingSuggestions();
        if (!cancelled) {
          const m = {};
          (list || []).forEach((s) => {
            if (s.standardId) m[s.standardId] = s;
          });
          setSugMap(m);
        }
      } catch (e) {
        console.warn("[DataLibrary] 待处理领域建议查询失败，「建议」按钮不显示:", e);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [open, version]);

  // ---- 导入任务操作（进度由 App 层事件订阅更新）----
  const handleJobRetry = async (job) => {
    try {
      await db.resumeImportJob(job.job_id);
      toast.success("已恢复任务，从断点继续执行");
    } catch (e) {
      toast.error("续跑失败：" + (e.message || e));
    }
  };
  const handleJobCancel = async (job) => {
    try {
      await db.cancelImportJob(job.job_id);
    } catch (e) {
      toast.error("取消失败：" + (e.message || e));
    }
  };
  const handleJobDelete = async (job) => {
    if (!(await confirmDialog("删除该任务记录？"))) return;
    try {
      await db.deleteImportJob(job.job_id);
      onJobsRemoved?.([job.job_id]);
    } catch (e) {
      toast.error("删除失败：" + (e.message || e));
    }
  };
  const handleJobViewStd = async (job) => {
    const id = job.result_standard_id;
    if (id && !STANDARD_LIBRARY[id]) {
      try {
        const std = await db.getStandard(id);
        if (std) registerStandard(std);
      } catch (e) {
        console.warn("[DataLibrary] 标准加载失败，详情可能不完整:", e);
      }
    }
    refresh();
    setDetail({ kind: "std", item: { standard_id: id } });
  };
  const handleJobViewRpt = async (job) => {
    const id = job.result_report_id;
    // 报告库按 report_no 索引，需先由 report_id 取回完整报告
    let rpt = Object.values(REPORT_LIBRARY).find((e) => e.report?.report_id === id)?.report;
    if (!rpt) {
      try {
        rpt = await db.getReport(id);
        if (rpt) registerReport(rpt);
      } catch (e) {
        console.warn("[DataLibrary] 报告加载失败:", e);
      }
    }
    if (!rpt) {
      toast.error("报告不存在或已被删除");
      return;
    }
    refresh();
    setDetail({ kind: "rpt", item: { report_no: rpt.report_no } });
  };
  // 任务详情对话框内的操作：先关闭任务详情，再打开标准/报告详情
  const handleJobDetailViewStd = (job) => {
    setJobDetailId(null);
    handleJobViewStd(job);
  };
  const handleJobDetailViewRpt = (job) => {
    setJobDetailId(null);
    handleJobViewRpt(job);
  };
  // 任务详情对话框内删除：删除成功后关闭对话框（区别于列表删除）
  const handleJobDetailDelete = async (job) => {
    if (!(await confirmDialog("删除该任务记录？"))) return;
    try {
      await db.deleteImportJob(job.job_id);
      onJobsRemoved?.([job.job_id]);
      setJobDetailId(null);
    } catch (e) {
      toast.error("删除失败：" + (e.message || e));
    }
  };

  // 引用计数：被多少对齐会话使用
  const stdRefCount = (id) =>
    SESSION_LIST.filter((it) =>
      SESSIONS[it.id]?.data.standard_side.standards.some((s) => s.standard_id === id)
    ).length;
  const rptRefCount = (no) =>
    SESSION_LIST.filter((it) => SESSIONS[it.id]?.report?.report_no === no).length;

  const handleDeleteStd = (e, item) => {
    e.stopPropagation();
    setDeleteStdConfirm(item);
  };

  const confirmDeleteStd = async () => {
    const item = deleteStdConfirm;
    if (!item) return;
    setDeleteStdConfirm(null);
    setDeleting(item.standard_id);
    try {
      if (isTauri) await db.deleteStandard(item.standard_id);
      removeStandard(item.standard_id);
      refresh();
      toast.success("标准已删除");
    } catch (err) {
      toast.error("删除失败：" + (err.message || String(err)));
    } finally {
      setDeleting(null);
    }
  };

  const handleDeleteRpt = async (e, item) => {
    e.stopPropagation();
    const refs = rptRefCount(item.report_no);
    const msg = refs
      ? `该报告有 ${refs} 个对齐会话，删除将同时移除关联数据。确定删除？`
      : "确定删除该报告？此操作不可恢复。";
    if (!(await confirmDialog(msg))) return;
    setDeleting(item.report_no);
    try {
      // TraceView 导入的报告 report_id 为 RPT- 派生 ID，删除需按真实 report_id
      const rptId = REPORT_LIBRARY[item.report_no]?.report?.report_id || item.report_no;
      if (isTauri) await db.deleteReport(rptId);
      removeReport(item.report_no);
      refresh();
      toast.success("报告已删除");
    } catch (err) {
      toast.error("删除失败：" + (err.message || String(err)));
    } finally {
      setDeleting(null);
    }
  };

  if (!open) return null;

  const detailStd = detail?.kind === "std" ? STANDARD_LIBRARY[detail.item.standard_id]?.std : null;
  const detailRpt = detail?.kind === "rpt" ? REPORT_LIBRARY[detail.item.report_no]?.report : null;

  return (
    <>
      {/* 遮罩 */}
      <div className="fixed inset-0 z-40 bg-black/20" onClick={onClose} />
      {/* 侧滑面板（全局规范 .side-panel.wide 宽版，见 DESIGN.md） */}
      <div className="side-panel wide">
        <div className="side-panel-h">
          <span className="icon-tile accent">
            <Database size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <h3>数据资料库</h3>
            <span className="hint">标准与报告统一管理</span>
          </div>
          <button
            className="act-btn"
            onClick={() => setManageOpen(true)}
            title="管理全局领域库（领域是相对抽象的分类概念，行业只是其中一种）"
          >
            <Tag size={12} /> 领域管理
          </button>
          <button
            className="act-btn"
            onClick={() => setOntologyOpen(true)}
            title="管理本体概念树 + 属性"
          >
            <Network size={12} /> 本体管理
          </button>
          <button
            className="act-btn"
            onClick={() => setGraphOpen(true)}
            title="本体图谱可视化（概念树 + 横向关系，悬停/聚焦/缩放）"
          >
            <Waypoints size={12} /> 图谱视图
          </button>
          <button
            className="act-btn"
            onClick={() => setStdSyncOpen(true)}
            title="TraceStandard 仓库：标准基线（标准原文 + 校验方法/限值）的唯一权威来源；同步进本地库，快照对账增量入库"
          >
            <Database size={12} /> 仓库同步
          </button>
          <button
            className="act-btn"
            onClick={() => setParseOpen(true)}
            title="自提解析：MinerU + Popo 解析 PDF，产物落本机 ~/.TraceLink/parse，不入库标准/报告"
          >
            <ScanSearch size={12} /> 解析 PDF
          </button>
          <button
            className="act-btn"
            onClick={() => setArtifactsOpen(true)}
            title="解析产物：sha / 服务版本 / tier / 模型溯源，以及产物文件是否仍在盘上"
          >
            <Database size={12} /> 解析产物
          </button>
          <button className="side-close" onClick={onClose}>
            <X size={16} />
          </button>
        </div>
        {/* Tab 切换：浅色分段控件（.seg-light） */}
        <div className="flex-none px-4 pt-4">
          <div className="seg-light">
            <button className={tab === "std" ? "on" : ""} onClick={() => setTab("std")}>
              <BookOpen size={13} /> 标准列表（{stds.length}）
            </button>
            <button className={tab === "rpt" ? "on" : ""} onClick={() => setTab("rpt")}>
              <FileText size={13} /> 报告列表（{rpts.length}）
            </button>
          </div>
        </div>
        <div className="side-panel-b">
          <LibraryTaskSections
            importJobs={importJobs}
            bgTasks={bgTasks}
            onJobDetail={(job) => setJobDetailId(job.job_id)}
            onJobRetry={handleJobRetry}
            onJobCancel={handleJobCancel}
            onJobDelete={handleJobDelete}
            onJobViewStd={handleJobViewStd}
            onJobViewRpt={handleJobViewRpt}
            onClearFinished={clearFinishedBackgroundTasks}
          />
          {tab === "std" && (
            <StandardsListView
              stds={stds}
              domainMap={domainMap}
              sugMap={sugMap}
              stdRefCount={stdRefCount}
              deleting={deleting}
              onSuggest={setSugStdId}
              onAssignDomain={setAssignStd}
              onDetail={(item) => setDetail({ kind: "std", item })}
              onReimport={() => {
                onClose();
                onImportStandard?.();
              }}
              onDelete={handleDeleteStd}
            />
          )}
          {tab === "rpt" && (
            <ReportsListView
              rpts={rpts}
              domainNameMap={domainNameMap}
              rptRefCount={rptRefCount}
              deleting={deleting}
              onDetail={(item) => setDetail({ kind: "rpt", item })}
              onAlign={(r) => setAlignReport(REPORT_LIBRARY[r.report_no].report)}
              onDelete={handleDeleteRpt}
            />
          )}
        </div>
        {/* 底部快捷入口：主按钮用全局规范 .btn-primary */}
        <div className="side-panel-f">
          <Button
            size="sm"
            className="btn-primary h-8 flex-1 text-xs"
            onClick={() => {
              onClose();
              onImportStandard?.();
            }}
          >
            <BookOpen size={13} /> 导入标准
          </Button>
          <Button
            size="sm"
            variant="outline"
            className="h-8 flex-1 rounded-lg text-xs"
            onClick={() => {
              onClose();
              onImportReport?.();
            }}
          >
            <FileText size={13} /> 导入报告
          </Button>
        </div>
      </div>

      {/* 导入任务详情：流水线可视化 + 实时进展（job 随 import://progress 事件刷新） */}
      <ImportJobDetailDialog
        open={!!jobDetailId}
        onOpenChange={() => setJobDetailId(null)}
        job={importJobs.find((j) => j.job_id === jobDetailId)}
        onRetry={handleJobRetry}
        onCancel={handleJobCancel}
        onDelete={handleJobDetailDelete}
        onViewStd={handleJobDetailViewStd}
        onViewRpt={handleJobDetailViewRpt}
      />

      {/* 标准详情：原文对照（左 PDF 原文 / 右提取条款，供人工核对） */}
      <StandardDetailDialog
        open={detail?.kind === "std"}
        onOpenChange={() => setDetail(null)}
        standard={detailStd}
        domains={detailStd ? domainMap[detailStd.standard_id] : undefined}
        otherStandards={
          detailStd ? stds.filter((s) => s.standard_id !== detailStd.standard_id) : []
        }
      />

      {/* 报告详情：原文对照（左 PDF 原文 / 右提取检测项，供人工核对） */}
      <ReportDetailDialog
        open={detail?.kind === "rpt"}
        onOpenChange={() => setDetail(null)}
        report={detailRpt}
        onImportStandard={onImportStandard}
      />

      {/* 领域建议对话框（标准列表「建议」按钮触发） */}
      <DomainSuggestionDialog
        open={!!sugStdId}
        onOpenChange={() => setSugStdId(null)}
        suggestions={sugStdId && sugMap[sugStdId] ? [sugMap[sugStdId]] : []}
        onResolved={(id) => {
          setSugMap((prev) => {
            const next = { ...prev };
            Object.keys(next).forEach((k) => {
              if (next[k].id === id) delete next[k];
            });
            return next;
          });
          setSugStdId(null);
          loadDomainMap(); // 接受/手动指定后刷新领域归属标注
        }}
      />

      {/* 领域手动标注对话框（标准列表「领域」按钮触发） */}
      <DomainAssignDialog
        open={!!assignStd}
        onOpenChange={() => setAssignStd(null)}
        standard={assignStd}
        onAssigned={loadDomainMap}
      />

      {/* 领域管理对话框（面板头部「领域管理」触发：全局领域库维护） */}
      <DomainManageDialog
        open={manageOpen}
        onOpenChange={setManageOpen}
        onChanged={loadDomainMap}
      />

      {/* 本体管理对话框（面板头部「本体管理」触发：动态概念树 + 属性维护） */}
      <OntologyManageDialog open={ontologyOpen} onOpenChange={setOntologyOpen} />

      {/* 本体图谱可视化（面板头部「图谱视图」触发：概念树 + 横向关系） */}
      <OntologyGraphDialog open={graphOpen} onOpenChange={setGraphOpen} />

      {/* 解析链路：只解析不入库（MinerU + Popo）+ 自持产物浏览器 */}
      <ParseImportDialog open={parseOpen} onOpenChange={setParseOpen} />
      <ParseArtifactsDialog open={artifactsOpen} onOpenChange={setArtifactsOpen} />
      <TraceStandardSyncDialog
        open={stdSyncOpen}
        onOpenChange={setStdSyncOpen}
        onSynced={() => {
          refresh();
          onLibraryChanged?.();
        }}
      />

      {/* 发起对齐对话框 */}
      <AlignDialog
        open={!!alignReport}
        onOpenChange={() => setAlignReport(null)}
        report={alignReport}
        onSessionReady={(id) => {
          onSessionReady?.(id);
          onClose();
        }}
        onMatchReady={onMatchReady}
        onNeedSettings={onNeedSettings}
        onGoImportStandard={() => {
          setAlignReport(null);
          onClose();
          onImportStandard?.();
        }}
      />

      {/* 删除标准确认对话框：展示影响范围，用户确认后才执行删除 */}
      <Dialog
        open={!!deleteStdConfirm}
        onOpenChange={(v) => {
          if (!v) setDeleteStdConfirm(null);
        }}
      >
        <DialogContent className="sm:max-w-[420px]">
          <DialogHeader>
            <div className="mb-1 flex items-center gap-2.5">
              <span
                className="icon-tile"
                style={{ background: "var(--red-bg)", color: "var(--red)" }}
              >
                <AlertTriangle size={16} />
              </span>
              <DialogTitle>确认删除标准</DialogTitle>
            </div>
            <DialogDescription>
              即将删除以下标准，此操作<strong>不可恢复</strong>。
            </DialogDescription>
          </DialogHeader>

          {deleteStdConfirm && (
            <div className="space-y-3 py-2">
              {/* 标准信息 */}
              <div className="bg-muted/30 rounded-lg border p-3">
                <div className="text-[13px] font-semibold text-slate-800">
                  {deleteStdConfirm.standard_no}
                </div>
                {deleteStdConfirm.standard_name && (
                  <div className="text-muted-foreground mt-0.5 text-[11.5px]">
                    {deleteStdConfirm.standard_name}
                  </div>
                )}
              </div>

              {/* 影响范围 */}
              <div className="space-y-1.5">
                <div className="text-[11.5px] font-medium text-slate-600">将同时删除：</div>
                <ul className="text-muted-foreground list-none space-y-1 pl-1 text-[11.5px]">
                  <li className="flex items-center gap-1.5">
                    <span className="h-1 w-1 flex-none rounded-full bg-slate-400" />
                    {deleteStdConfirm.clause_count} 条条款数据
                  </li>
                  {deleteStdConfirm.has_scope && (
                    <li className="flex items-center gap-1.5">
                      <span className="h-1 w-1 flex-none rounded-full bg-slate-400" />
                      scope 元数据 + 本体标引
                    </li>
                  )}
                  {domainMap[deleteStdConfirm.standard_id]?.length > 0 && (
                    <li className="flex items-center gap-1.5">
                      <span className="h-1 w-1 flex-none rounded-full bg-slate-400" />
                      领域绑定（{domainMap[deleteStdConfirm.standard_id].join("、")}）
                    </li>
                  )}
                </ul>
              </div>

              {/* 会话引用警告 */}
              {stdRefCount(deleteStdConfirm.standard_id) > 0 && (
                <div className="flex items-start gap-2 rounded-lg border border-amber-200 bg-amber-50 p-2.5">
                  <AlertTriangle size={14} className="mt-0.5 flex-none text-amber-600" />
                  <div className="text-[11.5px] text-amber-800">
                    该标准被 <strong>{stdRefCount(deleteStdConfirm.standard_id)} 个对齐会话</strong>
                    引用，删除后这些会话的标准侧数据将丢失。
                  </div>
                </div>
              )}
            </div>
          )}

          <DialogFooter className="gap-2">
            <Button variant="outline" size="sm" onClick={() => setDeleteStdConfirm(null)}>
              取消
            </Button>
            <Button
              size="sm"
              className="bg-red-600 text-white hover:bg-red-700"
              onClick={confirmDeleteStd}
              disabled={!!deleting}
            >
              <Trash2 size={13} />
              {deleting ? "删除中…" : "确认删除"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
