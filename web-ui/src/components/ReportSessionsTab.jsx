// ============================================================================
// 报告详情「会话」Tab：该报告的多次对齐会话列表（需求 4）
// 从 ReportDetailDialog 提取（P3a），保持自包含
// ============================================================================
import { formatLocalTime } from "../utils/time";
import { SESSION_STATUS_LABEL } from "../data";
import { attributionParts, isRemoteAttribution } from "../persistence/attribution";

export default function ReportSessionsTab({
  sessions,
  sessionsLoading,
  onSessionSelect,
  onOpenChange,
}) {
  return (
    <div className="flex-1 overflow-y-auto">
      {sessionsLoading ? (
        <div className="text-muted-foreground py-10 text-center text-[11.5px]">加载中…</div>
      ) : sessions.length === 0 ? (
        <div className="text-muted-foreground py-10 text-center text-[11.5px]">
          暂无对齐会话（在报告工作台发起对齐后生成）
        </div>
      ) : (
        sessions.map((s) => (
          <div
            key={s.alignment_id}
            className="border-b border-slate-100 px-4 py-2.5 last:border-b-0"
          >
            <div className="flex items-center gap-2">
              <span className="text-muted-foreground flex-none text-[11.5px]">
                {formatLocalTime(s.created_at, { withYear: true })}
              </span>
              {s.engine_version && (
                <span className="chip gray text-[9px]">引擎 v{s.engine_version}</span>
              )}
              {/* WP-04 遗留的 per-record 角标：归因取自记录本身，v50 之前的会话不显示（不拿当前设置冒充） */}
              {isRemoteAttribution(s) && (
                <span className="chip text-red text-[9px]" title="该结论由远端 LLM 端点产出">
                  远端 {attributionParts(s).remoteHost}
                </span>
              )}
              <span className="chip blue text-[9px]">{s.standard_count || 0} 标准</span>
              <span className="flex-1" />
              <button
                className="act-btn"
                onClick={() => {
                  onSessionSelect?.(s.alignment_id);
                  onOpenChange(false);
                }}
              >
                打开
              </button>
            </div>
            <div className="text-muted-foreground mt-0.5 text-[10.5px]">
              状态：{SESSION_STATUS_LABEL[s.status] || s.status || "—"}
            </div>
          </div>
        ))
      )}
    </div>
  );
}
