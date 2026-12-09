// ============================================================================
// 数据资料库 - 任务区：导入任务（后台 TraceView）+ 后台任务（前端异步）
// 从 DataLibraryPanel 拆出（P3）；进度由 App 层事件订阅实时刷新
// ============================================================================
import { Database, Loader2, Sparkles } from "lucide-react";
import JobCard from "./JobCard";

export default function LibraryTaskSections({
  importJobs,
  bgTasks,
  onJobDetail,
  onJobRetry,
  onJobCancel,
  onJobDelete,
  onJobViewStd,
  onJobViewRpt,
  onClearFinished,
}) {
  return (
    <>
      {/* 导入任务区（后台 TraceView 导入，实时进度） */}
      {importJobs.length > 0 && (
        <div className="job-section">
          <div className="job-section-h">
            {importJobs.some((j) => j.status === "running" || j.status === "queued") ? (
              <Loader2 size={12} className="animate-spin" />
            ) : (
              <Database size={12} />
            )}
            导入任务
            {importJobs.some((j) => j.status === "running" || j.status === "queued") && (
              <span className="text-brand">
                （{importJobs.filter((j) => j.status === "running" || j.status === "queued").length}{" "}
                个进行中）
              </span>
            )}
          </div>
          {importJobs.slice(0, 8).map((j) => (
            <JobCard
              key={j.job_id}
              job={j}
              onDetail={onJobDetail}
              onRetry={onJobRetry}
              onCancel={onJobCancel}
              onDelete={onJobDelete}
              onViewStd={onJobViewStd}
              onViewRpt={onJobViewRpt}
            />
          ))}
        </div>
      )}
      {/* 后台任务区（前端异步任务：scope/本体标引补全等，实时进度） */}
      {bgTasks.length > 0 && (
        <div className="job-section">
          <div className="job-section-h">
            {bgTasks.some((t) => t.status === "running") ? (
              <Loader2 size={12} className="animate-spin" />
            ) : (
              <Sparkles size={12} />
            )}
            后台任务
            {bgTasks.some((t) => t.status === "running") && (
              <span className="text-brand">
                （{bgTasks.filter((t) => t.status === "running").length} 个进行中）
              </span>
            )}
            {bgTasks.some((t) => t.status !== "running") && (
              <button className="act-btn" style={{ marginLeft: "auto" }} onClick={onClearFinished}>
                清除已完成
              </button>
            )}
          </div>
          {bgTasks.slice(0, 8).map((t) => {
            const meta =
              t.status === "running"
                ? { label: "进行中", cls: "blue", icon: "◌", iconCls: "run" }
                : t.status === "done"
                  ? { label: "已完成", cls: "green", icon: "✓", iconCls: "ok" }
                  : { label: "失败", cls: "red", icon: "✕", iconCls: "err" };
            return (
              <div key={t.id} className="list-card">
                <div className="flex items-center gap-2">
                  <span className={"job-icon " + meta.iconCls}>{meta.icon}</span>
                  <span
                    className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-slate-800"
                    title={t.label}
                  >
                    {t.label}
                  </span>
                  <span className={"chip " + meta.cls}>{meta.label}</span>
                </div>
                {(t.detail || t.error) && (
                  <div
                    className={
                      "mt-1.5 truncate text-[10.5px] " +
                      (t.status === "error" ? "text-red" : "text-muted-foreground")
                    }
                    title={t.error || t.detail}
                  >
                    {t.status === "error" ? t.error || t.detail : t.detail}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </>
  );
}
