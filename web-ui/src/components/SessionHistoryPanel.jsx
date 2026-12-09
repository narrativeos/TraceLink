// ============================================================================
// 会话历史面板：展示所有持久化会话，支持切换/删除/恢复
// 恢复：失败/中断会话可直接断点续跑（有检查点）或原样重跑（无检查点），
//       数据全部取自 DB（报告 + 关联标准），无需重新选择文件
//       （恢复流程与矩阵底部进度行共用 useSessionResume）
// ============================================================================
import { useState, useEffect, useCallback } from "react";
import { toast } from "sonner";
import { db, isTauri, loadPersistedSessions } from "../persistence";
import { SESSION_LIST, SESSION_STATUS, SESSION_STATUS_LABEL, isResumable } from "../data";
import { useSessionResume } from "../llm/useSessionResume";
import { formatLocalTime } from "../utils/time";
import { confirmDialog } from "../utils/confirm";
import { X, Clock, CheckCircle, AlertCircle, XCircle, History, Trash2, Play } from "lucide-react";

const STATUS_ICON = {
  [SESSION_STATUS.COMPLETED]: <CheckCircle size={14} className="text-green-600" />,
  [SESSION_STATUS.DEGRADED]: <AlertCircle size={14} className="text-yellow-500" />,
  [SESSION_STATUS.RUNNING]: <Clock size={14} className="animate-pulse text-blue-500" />,
  // 阶段 D：匹配完成待人工确认（非中止态，「恢复」= 继续检验）
  [SESSION_STATUS.AWAITING_CONFIRM]: <Clock size={14} className="text-yellow-500" />,
  [SESSION_STATUS.FAILED]: <AlertCircle size={14} className="text-red-500" />,
  [SESSION_STATUS.CANCELLED]: <XCircle size={14} className="text-muted-foreground" />,
};

export default function SessionHistoryPanel({ open, onClose, onSessionSelect, onNeedSettings }) {
  const [sessions, setSessions] = useState([]);
  const [loading, setLoading] = useState(false);

  const load = useCallback(() => {
    if (!isTauri) return;
    setLoading(true);
    db.listSessions()
      .then((list) => {
        // 按创建时间倒序
        setSessions(
          (list || []).sort((a, b) => (b.created_at || "").localeCompare(a.created_at || ""))
        );
      })
      .catch((e) => console.warn("[SessionHistory] 加载失败:", e))
      .finally(() => setLoading(false));
  }, []);

  useEffect(() => {
    if (!open) return;
    load();
  }, [open, load]);

  // 恢复（与矩阵底部进度行共用同一 hook）：成功后切换会话并关闭面板
  const { resumingId, resume } = useSessionResume({
    onNeedSettings,
    onSuccess: (id) => {
      onSessionSelect?.(id);
      onClose();
    },
  });

  // 删除（与顶栏同一语义）：后端软删除，toast 内可撤销 —— 两处入口不能一个可撤销一个说不可恢复
  const handleDelete = async (e, id) => {
    e.stopPropagation();
    if (!(await confirmDialog("确定删除该会话？删除后可在提示中撤销。"))) return;
    try {
      await db.deleteSession(id);
      setSessions((prev) => prev.filter((s) => s.alignment_id !== id));
      // 同步清理内存
      const idx = SESSION_LIST.findIndex((it) => it.id === id);
      if (idx >= 0) SESSION_LIST.splice(idx, 1);
      toast("已删除会话", {
        description: "撤销可原样恢复该会话及其全部对齐数据",
        duration: 10000,
        action: {
          label: "撤销",
          onClick: async () => {
            try {
              await db.restoreSession(id);
              await loadPersistedSessions();
              load();
              toast.success("已恢复会话");
            } catch (err) {
              toast.error("撤销失败：" + (err?.message || err));
            }
          },
        },
      });
    } catch (err) {
      toast.error("删除失败：" + (err.message || String(err)));
    }
  };

  // 恢复/重跑：数据取自 DB（报告 + 关联标准），有检查点断点续跑、无检查点从头重跑
  const handleResume = async (e, s) => {
    e.stopPropagation();
    await resume(s.alignment_id, s.report_no);
    // 恢复结束后刷新列表（成功时面板已关闭；失败/取消时状态已变更）
    load();
  };

  if (!open) return null;

  return (
    <>
      {/* 遮罩 */}
      <div className="fixed inset-0 z-40 bg-black/20" onClick={onClose} />
      {/* 侧滑面板（全局规范 .side-panel，见 DESIGN.md） */}
      <div className="side-panel">
        <div className="side-panel-h">
          <span className="icon-tile gray">
            <History size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <h3>会话历史</h3>
            <span className="hint">切换 / 恢复 / 删除持久化会话</span>
          </div>
          <button className="side-close" onClick={onClose}>
            <X size={16} />
          </button>
        </div>
        <div className="side-panel-b">
          {loading && (
            <div className="empty-state">
              <Clock size={28} />
              <span className="t1">加载中…</span>
            </div>
          )}
          {!loading && sessions.length === 0 && (
            <div className="empty-state">
              <History size={28} />
              <span className="t1">暂无持久化会话</span>
              <span className="t2">导入报告后会自动创建对齐会话</span>
            </div>
          )}
          {sessions.map((s) => (
            <div
              key={s.alignment_id}
              className="list-card cursor-pointer"
              onClick={() => {
                onSessionSelect?.(s.alignment_id);
                onClose();
              }}
            >
              <div className="flex items-start gap-2.5">
                <span className="icon-tile accent">
                  <History size={15} />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    <span className="flex-1 truncate text-[12.5px] font-semibold text-slate-800">
                      {s.report_no || s.alignment_id}
                    </span>
                    {STATUS_ICON[s.status] || STATUS_ICON[SESSION_STATUS.COMPLETED]}
                  </div>
                  <div className="text-muted-foreground mt-0.5 text-[11px]">
                    {formatLocalTime(s.created_at, { withYear: true })}
                    {s.standard_count > 0 && <span> · {s.standard_count} 标准</span>}
                    <span>
                      {" "}
                      · {SESSION_STATUS_LABEL[s.status] || SESSION_STATUS_LABEL.completed}
                    </span>
                  </div>
                  {s.status === SESSION_STATUS.RUNNING && (
                    <div className="mt-0.5 text-[10.5px] text-blue-500">
                      上次运行中断，可直接断点续跑
                    </div>
                  )}
                </div>
              </div>
              <div className="actions">
                {isResumable(s.status) && (
                  <button
                    className="act-btn"
                    disabled={!!resumingId}
                    onClick={(e) => handleResume(e, s)}
                  >
                    <Play size={12} /> {resumingId === s.alignment_id ? "恢复中…" : "恢复"}
                  </button>
                )}
                <button className="act-btn danger" onClick={(e) => handleDelete(e, s.alignment_id)}>
                  <Trash2 size={12} /> 删除
                </button>
              </div>
            </div>
          ))}
        </div>
      </div>
    </>
  );
}
