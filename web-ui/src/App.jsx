import { useState, useCallback, useRef, useEffect } from "react";
import { toast } from "sonner";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  SESSIONS,
  SESSION_LIST,
  S,
  STANDARD_LIBRARY,
  switchSession,
  useSessionDataVersion,
} from "./data";
import { loadPersistedSessions, loadPersistedLibraries, db, isTauri } from "./persistence";
import { initSettings, loadSettings, saveSettings } from "./llm/settings";
import { confirmEgressIfNeeded } from "./utils/egressConfirm";
import { useDesktopCommands } from "./utils/desktopCommands";
import Header from "./components/Header";
import SummaryBand from "./components/SummaryBand";
import TraceOverlay from "./components/TraceOverlay";
import TraceDrawer from "./components/TraceDrawer";
import AlignmentWorkspace from "./components/AlignmentWorkspace";
import ReportLibraryView from "./components/ReportLibraryView";
import StandardLibraryView from "./components/StandardLibraryView";
import ReportDetailDialog from "./components/ReportDetailDialog";
import StandardDetailDialog from "./components/StandardDetailDialog";
import SettingsDialog from "./components/SettingsDialog";
import StandardImportDialog from "./components/StandardImportDialog";
import ReportImportDialog from "./components/ReportImportDialog";
import ShortcutHelpDialog from "./components/ShortcutHelpDialog";
import DataLibraryPanel from "./components/DataLibraryPanel";
import SessionHistoryPanel from "./components/SessionHistoryPanel";
import PipelineProgressCard from "./components/PipelineProgressCard";
import StatusBar from "./components/StatusBar";
import BackendLogPanel from "./components/BackendLogPanel";
import { pushBackendLog } from "./llm/backendLogStore";
import { usePipelineProgress } from "./llm/progressStore";
import { useSessionResume } from "./llm/useSessionResume";
import { useImportJobs } from "./llm/useImportJobs";
import DomainSuggestionDialog from "./components/DomainSuggestionDialog";
import MatchConfirmDialog from "./components/MatchConfirmDialog";
import AlignDialog from "./components/import/AlignDialog";
import PdfPreviewDialog from "./components/PdfPreviewDialog";
import SignOffDialog from "./components/SignOffDialog";
import { Toaster } from "@/components/ui/sonner";
import PrintReport from "./components/PrintReport";

export default function App() {
  // 会话数据版本：对齐流水线运行期间，部分会话数据增量更新时驱动本组件重渲染（对齐页面动态刷新）
  useSessionDataVersion();
  const progress = usePipelineProgress(); // 全局对齐进度（决定进度展示位置：矩阵底部 vs 右下角）
  const [session, setSession] = useState(null); // 无内置会话：启动后自动打开最近的历史会话（若有）
  const progressInCurrentSession = progress && session === progress.sessionId;
  // 会话恢复（矩阵底部进度行 / 会话历史面板共用）：数据取自 DB，有检查点续跑、无检查点重跑
  const { resumingId, resume } = useSessionResume({ onNeedSettings: () => setSettingsOpen(true) });
  const showToast = useCallback((msg) => {
    toast(msg, { duration: 2600 });
  }, []);
  const [filterMode, setFilterMode] = useState("all"); // all | declared | recommended | selected | issues
  const [selected, setSelected] = useState(null);
  const [pdfPreviewOpen, setPdfPreviewOpen] = useState(false);
  // 送签弹窗（审计发现 4）：顶栏「送签」与导出预览「去送签」两处入口共用
  const [signOffOpen, setSignOffOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [importStdOpen, setImportStdOpen] = useState(false);
  const [importRptOpen, setImportRptOpen] = useState(false);
  const [libraryOpen, setLibraryOpen] = useState(false);
  const [libraryVersion, setLibraryVersion] = useState(0);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [shortcutHelpOpen, setShortcutHelpOpen] = useState(false);
  const [logOpen, setLogOpen] = useState(false); // 后端日志面板开合（StatusBar「日志」开关）
  // UI 重设计 §1：区域导航（报告工作台为主 / 标准管理区偏管理）+ 库详情（阶段 A 用 Dialog，阶段 B 提升为页面）
  const [activeArea, setActiveArea] = useState("report"); // report | standard
  const [reportDetail, setReportDetail] = useState(null);
  const [stdDetail, setStdDetail] = useState(null);
  const [domainSuggestions, setDomainSuggestions] = useState([]);
  const [domainDialogOpen, setDomainDialogOpen] = useState(false);
  // 阶段 D：匹配确认视图（匹配完成后自动打开；工作台横幅「继续检验」也可打开）
  const [matchConfirmId, setMatchConfirmId] = useState(null);
  // 首页直达发起对齐（审计发现 2：此前唯一入口在数据资料库浮层内）
  const [alignReport, setAlignReport] = useState(null);
  // 弹窗编排（审计发现 3）：领域建议弹窗打开时，匹配完成自动弹进队列，待其关闭后再弹，
  // 避免两个模态抢前台。onOpenChange 路径拿不到最新 state，用 ref 镜像开合状态。
  const pendingMatchRef = useRef(null);
  const domainOpenRef = useRef(false);
  // 标准侧 Collapse 开合状态（上移以便 TraceOverlay 感知布局变化）
  const [openStds, setOpenStds] = useState({});
  const toggleStd = useCallback((id) => setOpenStds((prev) => ({ ...prev, [id]: !prev[id] })), []);
  const colsRef = useRef(null);

  // 激活会话：切换 S + 展开全部标准分组（启动恢复 / LLM 流水线完成 / 手动切换共用）
  const activateSession = useCallback((id) => {
    switchSession(id);
    setSession(id);
    setSelected(null);
    setOpenStds(
      Object.fromEntries(
        ((SESSIONS[id] && SESSIONS[id].data.standard_side.standards) || []).map((s) => [
          s.standard_id,
          true,
        ])
      )
    );
  }, []);

  // 匹配完成 → 确认视图的统一入口：领域建议弹窗在场则排队，避免双模态抢占
  const openMatchConfirm = useCallback(
    (id) => {
      if (domainOpenRef.current) {
        pendingMatchRef.current = id;
        return;
      }
      activateSession(id);
      setMatchConfirmId(id);
    },
    [activateSession]
  );
  const flushPendingMatch = useCallback(() => {
    const p = pendingMatchRef.current;
    if (!p) return;
    pendingMatchRef.current = null;
    openMatchConfirm(p);
  }, [openMatchConfirm]);

  // 应用启动时加载持久化会话 + 初始化设置缓存 + 检查领域建议（Tauri 环境下生效）
  const [sessionsVersion, setSessionsVersion] = useState(0);
  useEffect(() => {
    let cancelled = false;
    (async () => {
      await initSettings(); // 从 SQLite 加载 LLM 设置到内存缓存
      // WP-04：配远端接口即出境客户数据。确认机制之前配好的存量远端配置，启动时告知一次；
      // 取消不阻断使用，只是不记录确认（状态栏角标持续显示远端主机，下次启动仍会提示）。
      const gated = await confirmEgressIfNeeded(
        loadSettings(),
        "取消仍可继续使用，但状态栏会持续显示远端主机；下次启动仍会提示。"
      );
      if (gated) await saveSettings(gated);
      await loadPersistedLibraries(); // 加载标准库 / 报告库（数据资料库面板数据源）
      const count = await loadPersistedSessions();
      if (!cancelled && count > 0) {
        setSessionsVersion((v) => v + 1); // 触发 Header 重渲染以显示新会话
        console.info(`[App] 已恢复 ${count} 个历史会话`);
        // 无内置会话：自动打开最近创建的历史会话（SESSION_LIST 已按创建时间正序，最新会话在末尾）
        const latest = SESSION_LIST[SESSION_LIST.length - 1];
        if (latest) {
          activateSession(latest.id);
          // 审计发现 1：启动自动恢复静默进入会话，与手动切换的 toast 不对称 —— 补可感知提示
          showToast("已恢复最近会话：" + (latest.label || latest.id));
        }
      }
      // 检查待处理的领域建议
      if (isTauri) {
        try {
          const pending = await db.listPendingSuggestions();
          if (!cancelled && pending?.length) {
            setDomainSuggestions(pending);
            domainOpenRef.current = true;
            setDomainDialogOpen(true);
          }
        } catch (e) {
          console.warn("[App] 待处理领域建议查询失败:", e);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [activateSession, showToast]);

  // ---- 后台导入任务：初始列表 + 进度事件订阅（任务完成后联动标准库）----
  const bumpLibrary = useCallback(() => setLibraryVersion((v) => v + 1), []);
  const { importJobs, setImportJobs } = useImportJobs({ onLibraryChanged: bumpLibrary });

  // 后端日志 → 全局日志面板（StatusBar「日志」开关）；终端 eprintln! 仍同步输出供调试
  useEffect(() => {
    if (!isTauri) return;
    let unlisten = null;
    listen("log://backend", (e) => {
      if (typeof e.payload === "string") pushBackendLog(e.payload);
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

  // 选中条款：若条款行在标准侧可视区外则滚入（scroll 事件触发连线重算）；分组折叠时不影响开合状态
  const selectClause = useCallback((key) => {
    setSelected({ kind: "clause", key });
    requestAnimationFrame(() => {
      const el = document.querySelector('[data-anchor="std:' + key + '"]');
      if (el) el.scrollIntoView({ block: "nearest", behavior: "smooth" });
    });
  }, []);
  const selectItem = useCallback((id) => setSelected({ kind: "item", id }), []);

  // 检查点双向跳转（设计 §2.1）：证据卡 CK 徽标 → 标准详情「检查点」页定位；
  // 面板行内检测项 → 回到对齐工作区并选中该项
  const [ckFocus, setCkFocus] = useState(null); // {stdNo, clauseId, checkId, nonce}
  const openCheckpoint = useCallback(
    (stdNo, clauseId, checkId) => {
      const entry = Object.values(STANDARD_LIBRARY).find((e) => e.std?.standard_no === stdNo);
      if (!entry) {
        showToast(`标准库中未找到 ${stdNo}`);
        return;
      }
      setActiveArea("standard");
      setStdDetail(entry.std);
      setCkFocus({ stdNo, clauseId, checkId, nonce: Date.now() });
    },
    [showToast]
  );
  const locateReportItem = useCallback(
    (itemId) => {
      setStdDetail(null);
      setActiveArea("report");
      selectItem(itemId);
    },
    [selectItem]
  );

  const handleSessionChange = useCallback(
    (id) => {
      if (id) {
        activateSession(id);
        const label = SESSION_LIST.find((it) => it.id === id)?.label || id;
        showToast("已切换对齐会话：" + label);
      } else {
        setSession(null);
        setSelected(null);
      }
    },
    [activateSession, showToast]
  );

  // LLM 流水线完成：切换到新生成的会话
  const handleSessionReady = useCallback(
    (id) => {
      activateSession(id);
    },
    [activateSession]
  );

  const handleExportPdf = useCallback(() => {
    setPdfPreviewOpen(true);
  }, []);

  // ---- 桌面规范（HIG）：菜单栏命令 + 全局快捷键 → 应用动作 ----
  const activeAreaRef = useRef(activeArea);
  activeAreaRef.current = activeArea;
  const sessionRef = useRef(session);
  sessionRef.current = session;

  useDesktopCommands({
    import_standard: () => setImportStdOpen(true),
    import_report: () => setImportRptOpen(true),
    export_pdf: () => sessionRef.current && handleExportPdf(),
    open_settings: () => setSettingsOpen(true),
    open_library: () => setLibraryOpen(true),
    open_history: () => setHistoryOpen(true),
    open_help: () => setShortcutHelpOpen(true),
    select_session: (n) => {
      // ⌘1-8 按列表序切换；⌘9 = 最新会话
      const idx = n === 9 ? SESSION_LIST.length - 1 : n - 1;
      const it = SESSION_LIST[idx];
      if (it) handleSessionChange(it.id);
    },
  });

  // 菜单项状态联动（HIG Rule 1.3）：无活跃会话 ⇒ 禁用「导出 PDF」
  useEffect(() => {
    if (!isTauri) return;
    db.setMenuCommandEnabled("export_pdf", !!session).catch(() => {});
  }, [session]);

  // ---- 拖拽导入（HIG：Mac 是拖拽平台）----
  // Tauri webview 会截获 HTML5 drop 事件，必须走 onDragDropEvent；
  // 放入即打开当前区域的导入弹窗并直接预检拖入的 TraceView 项目路径。
  const [dragOver, setDragOver] = useState(false);
  const [stdDrop, setStdDrop] = useState(null);
  const [rptDrop, setRptDrop] = useState(null);
  // 拖入的路径是一次性输入：弹窗预检后立即清空。否则下次用菜单/快捷键/按钮打开弹窗时，
  // effect 会拿陈旧路径重跑预检，把用户看到的空列表覆盖成上次拖入的内容。
  const consumeStdDrop = useCallback(() => setStdDrop(null), []);
  const consumeRptDrop = useCallback(() => setRptDrop(null), []);
  // 整批预检失败时的出路（HIG：出错要给出路）：换一类导入，路径原样带过去并切到对应区域
  const importRptAsStd = useCallback((paths) => {
    setImportRptOpen(false);
    setActiveArea("standard");
    setStdDrop(paths);
    setImportStdOpen(true);
  }, []);
  const importStdAsRpt = useCallback((paths) => {
    setImportStdOpen(false);
    setActiveArea("report");
    setRptDrop(paths);
    setImportRptOpen(true);
  }, []);
  useEffect(() => {
    if (!isTauri) return;
    let unlisten = null;
    getCurrentWebview()
      .onDragDropEvent((e) => {
        const t = e.payload?.type;
        if (t === "enter" || t === "over") setDragOver(true);
        else if (t === "leave" || t === "cancel") setDragOver(false);
        else if (t === "drop") {
          setDragOver(false);
          const paths = (e.payload.paths || []).map((p) => p.replace(/\/+$/, ""));
          if (!paths.length) return;
          if (activeAreaRef.current === "standard") {
            setStdDrop(paths);
            setImportStdOpen(true);
          } else {
            setRptDrop(paths);
            setImportRptOpen(true);
          }
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

  return (
    <>
      <div id="app-root">
        <Header
          onImportStandard={() => setImportStdOpen(true)}
          onImportReport={() => setImportRptOpen(true)}
          onOpenLibrary={() => setLibraryOpen(true)}
          session={session}
          onSessionChange={handleSessionChange}
          onExportPdf={handleExportPdf}
          onSignOff={() => setSignOffOpen(true)}
          onOpenSettings={() => setSettingsOpen(true)}
          onOpenHistory={() => setHistoryOpen(true)}
          sessionsVersion={sessionsVersion}
          libraryVersion={libraryVersion}
          activeArea={activeArea}
          onAreaChange={setActiveArea}
          onSessionsChanged={() => setSessionsVersion((v) => v + 1)}
        />
        {activeArea === "standard" ? (
          stdDetail ? (
            <StandardDetailDialog
              open
              onOpenChange={() => setStdDetail(null)}
              standard={stdDetail}
              otherStandards={[]}
              variant="page"
              sessionId={session}
              ckFocus={ckFocus}
              onLocateItem={locateReportItem}
              onBack={() => setStdDetail(null)}
            />
          ) : (
            <StandardLibraryView
              onOpenStd={(std) => setStdDetail(std)}
              onImportStandard={() => setImportStdOpen(true)}
              version={libraryVersion}
            />
          )
        ) : reportDetail ? (
          <ReportDetailDialog
            open
            onOpenChange={() => setReportDetail(null)}
            report={reportDetail}
            onImportStandard={() => setImportStdOpen(true)}
            onSessionSelect={handleSessionChange}
            variant="page"
            onBack={() => setReportDetail(null)}
          />
        ) : session === null ? (
          <ReportLibraryView
            onOpenReport={(report) => setReportDetail(report)}
            onImportReport={() => setImportRptOpen(true)}
            onAlign={(report) => setAlignReport(report)}
            version={libraryVersion}
          />
        ) : (
          <>
            <SummaryBand />
            <main className="cols" ref={colsRef}>
              <AlignmentWorkspace
                filterMode={filterMode}
                onFilterMode={setFilterMode}
                selected={selected}
                onSelectClause={selectClause}
                onSelectItem={selectItem}
                openStds={openStds}
                onToggleStd={toggleStd}
                session={session}
                progressInCurrentSession={progressInCurrentSession}
                onResume={() => resume(session, S.report?.report_no)}
                resumingId={resumingId}
                onContinueVerify={(id) => setMatchConfirmId(id)}
              />
              {/* 溯源连线叠加层：锚定五列状态点，只画选中项的映射 */}
              <TraceOverlay
                scopeRef={colsRef}
                selected={selected}
                filterMode={filterMode}
                session={session}
                openStds={openStds}
              />
            </main>

            {/* 底部抽屉：溯源证据链（选中项时自动展开） */}
            <TraceDrawer
              selected={selected}
              onClear={() => setSelected(null)}
              onOpenCheckpoint={openCheckpoint}
            />
          </>
        )}

        {/* LLM 设置 + 标准/报告导入 + 数据资料库 + 会话历史 */}
        <SettingsDialog open={settingsOpen} onOpenChange={setSettingsOpen} />
        <StandardImportDialog
          open={importStdOpen}
          onOpenChange={setImportStdOpen}
          droppedPaths={stdDrop}
          onDroppedConsumed={consumeStdDrop}
          onImportAsOther={importStdAsRpt}
          onNeedSettings={() => {
            setImportStdOpen(false);
            setSettingsOpen(true);
          }}
          onLibraryChanged={bumpLibrary}
        />
        <ReportImportDialog
          open={importRptOpen}
          onOpenChange={setImportRptOpen}
          droppedPaths={rptDrop}
          onDroppedConsumed={consumeRptDrop}
          onImportAsOther={importRptAsStd}
          onNeedSettings={() => {
            setImportRptOpen(false);
            setSettingsOpen(true);
          }}
          onLibraryChanged={bumpLibrary}
        />
        <DataLibraryPanel
          open={libraryOpen}
          onClose={() => setLibraryOpen(false)}
          version={libraryVersion}
          importJobs={importJobs}
          onJobsRemoved={(ids) =>
            setImportJobs((prev) => prev.filter((j) => !ids.includes(j.job_id)))
          }
          onSessionReady={handleSessionReady}
          onNeedSettings={() => setSettingsOpen(true)}
          onImportStandard={() => setImportStdOpen(true)}
          onImportReport={() => setImportRptOpen(true)}
          onMatchReady={openMatchConfirm}
          onLibraryChanged={bumpLibrary}
        />
        {/* 阶段 B：报告/标准详情已提升为全屏页面（主区域 activeArea 分支内渲染，带返回按钮） */}
        {/* 阶段 D：匹配确认视图（确认后续跑检验） */}
        <MatchConfirmDialog
          sessionId={matchConfirmId}
          open={!!matchConfirmId}
          onOpenChange={(open) => {
            if (!open) setMatchConfirmId(null);
          }}
          onVerified={(id) => activateSession(id)}
        />
        <SessionHistoryPanel
          open={historyOpen}
          onClose={() => setHistoryOpen(false)}
          onSessionSelect={(id) => handleSessionChange(id)}
          onNeedSettings={() => setSettingsOpen(true)}
        />
        <ShortcutHelpDialog open={shortcutHelpOpen} onOpenChange={setShortcutHelpOpen} />
        <DomainSuggestionDialog
          open={domainDialogOpen}
          onOpenChange={(v) => {
            if (!v) {
              setDomainDialogOpen(false);
              domainOpenRef.current = false;
              flushPendingMatch(); // 领域建议关闭后，补弹排队中的匹配确认
            }
          }}
          suggestions={domainSuggestions}
          onResolved={(id) => {
            setDomainSuggestions((prev) => {
              const next = prev.filter((s) => s.id !== id);
              if (!next.length) {
                setDomainDialogOpen(false);
                domainOpenRef.current = false;
                flushPendingMatch();
              }
              return next;
            });
          }}
        />

        {/* 首页直达发起对齐（审计发现 2）：与资料库浮层内同一组件与回调链路 */}
        <AlignDialog
          open={!!alignReport}
          onOpenChange={() => setAlignReport(null)}
          report={alignReport}
          onSessionReady={handleSessionReady}
          onMatchReady={openMatchConfirm}
          onNeedSettings={() => setSettingsOpen(true)}
          onGoImportStandard={() => {
            setAlignReport(null);
            setImportStdOpen(true);
          }}
        />

        <BackendLogPanel open={logOpen} onClose={() => setLogOpen(false)} />
        <StatusBar
          libraryVersion={libraryVersion}
          onOpenSettings={() => setSettingsOpen(true)}
          logOpen={logOpen}
          onToggleLog={() => setLogOpen((v) => !v)}
        />
        {/* 拖拽导入遮罩：文件悬停在窗口上方时显示（Tauri onDragDropEvent） */}
        {dragOver && (
          <div className="drop-overlay">
            松开以导入{activeArea === "standard" ? "标准" : "报告"}
          </div>
        )}
      </div>
      {/* 打印版式：屏幕外渲染（宽 794px = A4@96dpi），PDF 导出对该容器逐页截图 */}
      {session && (
        <div id="print-root" aria-hidden="true">
          <PrintReport />
        </div>
      )}
      <PdfPreviewDialog
        open={pdfPreviewOpen}
        onOpenChange={setPdfPreviewOpen}
        onGoSignOff={() => {
          // V01→V03（未送签 · 去送签）：关预览开送签，避免双弹窗叠层
          setPdfPreviewOpen(false);
          setSignOffOpen(true);
        }}
      />
      <SignOffDialog open={signOffOpen} onOpenChange={setSignOffOpen} />
      <Toaster />
      {/* 流水线进度：非当前会话页面时显示在右下角（当前会话页面显示在矩阵底部，二者互斥） */}
      {!progressInCurrentSession && <PipelineProgressCard />}
    </>
  );
}
