import { S, SESSIONS, SESSION_LIST, SESSION_STATUS } from "../data";
import { db, isTauri, loadPersistedSessions } from "../persistence";
import { formatLocalTime } from "../utils/time";
import { confirmDialog } from "../utils/confirm";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Settings,
  X,
  History,
  Download,
  Hash,
  FileText,
  BookOpen,
  Cpu,
  Database,
  Fingerprint,
  PenLine,
} from "lucide-react";
import { attributionText } from "../persistence/attribution";
import DataHealthBar from "./DataHealthBar";
import { useRef, useState } from "react";

export default function Header({
  onImportStandard,
  onImportReport,
  onOpenLibrary,
  session,
  onSessionChange,
  onExportPdf,
  onSignOff,
  onOpenSettings,
  onOpenHistory,
  activeArea,
  onAreaChange,
  libraryVersion,
  sessionsVersion,
  onSessionsChanged,
}) {
  const s = S.data ? S.data.alignment_session : null;
  const [deleting, setDeleting] = useState(null);
  // 键盘导航用 roving tabindex（区域 tab 与会话 tab 同一模型）：选中项 = 唯一可 Tab 到的项。
  // 方向键切换后必须把焦点交给新的选中项 —— 旧项此刻变 tabIndex=-1，不交接焦点就掉回 body。
  const tabRefs = useRef({});

  // 会话状态（running 显示呼吸灯）
  const sessionStatus = (id) =>
    (SESSIONS[id] &&
      SESSIONS[id].data &&
      SESSIONS[id].data.alignment_session &&
      SESSIONS[id].data.alignment_session.status) ||
    "";
  // 可见会话：最新 3 个 + 所有进行中（running）会话（去重，保持正序）
  // 进行中的会话即使不在最新 3 个内也临时追加显示（便于看到呼吸灯 / 进度）
  const latest3 = new Set(SESSION_LIST.slice(-3).map((it) => it.id));
  const visibleSessions = SESSION_LIST.filter(
    (it) => latest3.has(it.id) || sessionStatus(it.id) === SESSION_STATUS.RUNNING
  );
  // 同一报告多次对齐会产生同名 tab：重名时追加时间戳区分（基于可见会话计数；created_at 转本地时区展示）
  const labelCount = {};
  for (const it of visibleSessions) labelCount[it.label] = (labelCount[it.label] || 0) + 1;
  const sessionTime = (id) => {
    const t =
      (SESSIONS[id] &&
        SESSIONS[id].data &&
        SESSIONS[id].data.alignment_session &&
        SESSIONS[id].data.alignment_session.created_at) ||
      "";
    return formatLocalTime(t, { withYear: false });
  };

  const handleDelete = async (e, id) => {
    e.stopPropagation();
    if (!isTauri) return;
    if (!(await confirmDialog("确定删除该会话？删除后可在提示中撤销。"))) return;
    setDeleting(id);
    try {
      await db.deleteSession(id);
      // 从内存中移除
      const idx = SESSION_LIST.findIndex((it) => it.id === id);
      if (idx >= 0) SESSION_LIST.splice(idx, 1);
      // 如果当前正在查看被删除的会话，回到空状态
      onSessionChange(session === id ? null : session);
      // 桌面规范（HIG：破坏性操作可撤销）：软删除 + toast 撤销入口。
      // 时长给到 10s —— 4s 默认值不足以让用户读完提示再点撤销（HIG：撤销窗口要够长）。
      toast("已删除会话", {
        description: "撤销可原样恢复该会话及其全部对齐数据",
        duration: 10000,
        action: {
          label: "撤销",
          onClick: async () => {
            try {
              await db.restoreSession(id);
              await loadPersistedSessions();
              onSessionsChanged?.();
              toast.success("已恢复会话");
            } catch (err) {
              toast.error("撤销失败：" + (err?.message || err));
            }
          },
        },
      });
    } catch (err) {
      console.error("删除会话失败:", err);
    } finally {
      setDeleting(null);
    }
  };

  return (
    <header>
      {/* 第一行：品牌 + 会话分段控件 + 操作按钮组 */}
      <div className="hdr-main">
        <div className="brand">
          <div className="logo">TL</div>
          <h1>TraceLink</h1>
        </div>
        {/* 区域导航（UI 重设计 §1）：报告工作台（主）/ 标准管理区（偏管理）
            键盘可达（HIG：鼠标可达 = 键盘可达）：roving tabindex + 方向键切换 + Enter/Space 激活 */}
        <div className="seg area-nav" role="tablist" aria-label="区域">
          <span
            ref={(el) => {
              tabRefs.current.area_report = el;
            }}
            role="tab"
            tabIndex={activeArea === "report" ? 0 : -1}
            aria-selected={activeArea === "report"}
            className={"seg-item" + (activeArea === "report" ? " on" : "")}
            onClick={() => onAreaChange("report")}
            onKeyDown={(e) => {
              if (e.key === "ArrowRight") {
                onAreaChange("standard");
                tabRefs.current.area_standard?.focus();
              } else if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                onAreaChange("report");
              }
            }}
          >
            报告工作台
          </span>
          <span
            ref={(el) => {
              tabRefs.current.area_standard = el;
            }}
            role="tab"
            tabIndex={activeArea === "standard" ? 0 : -1}
            aria-selected={activeArea === "standard"}
            className={"seg-item" + (activeArea === "standard" ? " on" : "")}
            onClick={() => onAreaChange("standard")}
            onKeyDown={(e) => {
              if (e.key === "ArrowLeft") {
                onAreaChange("report");
                tabRefs.current.area_report?.focus();
              } else if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                onAreaChange("standard");
              }
            }}
          >
            标准管理区
          </span>
        </div>
        {activeArea === "report" && (
          <div className="seg" role="tablist" aria-label="对齐会话">
            {visibleSessions.map((it, i) => (
              <span
                key={it.id}
                ref={(el) => {
                  tabRefs.current["session:" + it.id] = el;
                }}
                role="tab"
                tabIndex={session === it.id ? 0 : -1}
                aria-selected={session === it.id}
                className={"seg-item" + (session === it.id ? " on" : "")}
                title={
                  "对齐会话" +
                  (sessionStatus(it.id) === SESSION_STATUS.RUNNING ? " · 进行中" : "") +
                  (sessionTime(it.id) ? " · " + sessionTime(it.id) : "")
                }
                onClick={() => onSessionChange(it.id)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    onSessionChange(it.id);
                  } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
                    const next =
                      visibleSessions[
                        (i + (e.key === "ArrowRight" ? 1 : -1) + visibleSessions.length) %
                          visibleSessions.length
                      ];
                    if (next) {
                      onSessionChange(next.id);
                      // roving tabindex：切换后交接焦点，否则焦点随旧项的 tabIndex=-1 掉回 body
                      tabRefs.current["session:" + next.id]?.focus();
                    }
                  }
                }}
              >
                {sessionStatus(it.id) === SESSION_STATUS.RUNNING && (
                  <span className="seg-breath" title="对齐进行中" />
                )}
                {it.label}
                {labelCount[it.label] > 1 && sessionTime(it.id) && (
                  <span className="seg-time">{sessionTime(it.id)}</span>
                )}
                {isTauri && it.id.startsWith("llm-") && (
                  <X
                    size={12}
                    role="button"
                    tabIndex={0}
                    aria-label={"删除会话 " + it.label}
                    className={"seg-del" + (deleting === it.id ? " busy" : "")}
                    onClick={(e) => handleDelete(e, it.id)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        e.stopPropagation();
                        handleDelete(e, it.id);
                      }
                    }}
                    title="删除会话"
                  />
                )}
              </span>
            ))}
          </div>
        )}
        {/* 会话历史：置于竖分隔线前（属会话域，与右侧导入/导出操作组分开） */}
        <Button
          variant="ghost"
          size="icon-sm"
          className="hdr-ghost hdr-icon-btn"
          onClick={onOpenHistory}
          title="会话历史"
          aria-label="会话历史"
        >
          <History size={15} />
        </Button>
        <div className="hdr-actions">
          {/* 导入按钮：标准 / 报告 平铺 */}
          <Button
            variant="ghost"
            size="sm"
            className="hdr-ghost hdr-btn"
            onClick={onImportStandard}
          >
            <BookOpen size={14} />
            导入标准
          </Button>
          <Button variant="ghost" size="sm" className="hdr-ghost hdr-btn" onClick={onImportReport}>
            <FileText size={14} />
            导入报告
          </Button>
          <Button variant="ghost" size="sm" className="hdr-ghost hdr-btn" onClick={onOpenLibrary}>
            <Database size={14} />
            数据资料库
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            className="hdr-ghost hdr-icon-btn"
            onClick={onOpenSettings}
            title="LLM 设置"
            aria-label="设置（⌘,）"
          >
            <Settings size={15} />
          </Button>
        </div>
      </div>
      {/* 第二行：当前会话上下文信息条（纯展示；无会话激活时隐藏） */}
      {s && (
        <div className="hdr-meta">
          <span className="meta-item">
            <Hash size={12} />
            会话 {s.alignment_id}
          </span>
          <span className="meta-item">
            <FileText size={12} />
            报告 {S.report.report_no} · {S.report.product_name} {S.report.product_model}
          </span>
          <span className="meta-item">
            <BookOpen size={12} />
            关联标准 {s.standard_ids.length} 份
          </span>
          <span className="meta-item">
            <Cpu size={12} />
            引擎 {s.engine_version}
          </span>
          {/* WP-05 结论归因：这条结论由哪个模型、哪版模板、本地还是哪个远端端点产出 */}
          <span className="meta-item" title="产出该结论时实际使用的模型、解码参数与端点类别">
            <Fingerprint size={12} />
            {attributionText(S.data)}
          </span>
          {/* 送签（审计发现 4 · 产品决策 2026-11-21）：标准环节，单人可本人自签；
              已签态直接显示留痕人与时间，导出与签字不再隐没（HIG：状态可见） */}
          <Button
            size="sm"
            variant="outline"
            onClick={onSignOff}
            title={
              s.signature
                ? `已送签：${s.signature.actor || "—"} · ${formatLocalTime(s.signature.ts)} · 留痕 audit_log #${s.signature.audit_id}`
                : "送签 · 本人自签留痕（单人操作 · 标准环节）"
            }
          >
            <PenLine size={13} />
            {s.signature ? "已送签" : "送签"}
          </Button>
          {/* 导出 PDF：置于信息条末尾（仅会话激活时可见，与导出对象一致） */}
          <Button size="sm" className="btn-primary hdr-export" onClick={onExportPdf}>
            <Download size={13} />
            导出 PDF
          </Button>
        </div>
      )}
      {/* 第三行：数据健康总览（§6.3，始终可见；浏览器模式无 DB 时组件自身返回 null） */}
      <DataHealthBar
        onAreaChange={onAreaChange}
        onOpenLibrary={onOpenLibrary}
        version={(libraryVersion || 0) + (sessionsVersion || 0)}
      />
    </header>
  );
}
