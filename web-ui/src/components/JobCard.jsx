// ============================================================================
// 导入任务卡片（后台 TraceView 导入）
// ============================================================================
import { Eye, RefreshCw, Trash2 } from "lucide-react";

const JOB_STATUS_META = {
  queued: { label: "排队中", cls: "gray" },
  running: { label: "进行中", cls: "blue" },
  completed: { label: "已完成", cls: "green" },
  failed: { label: "失败", cls: "red" },
  interrupted: { label: "已中断", cls: "yellow" },
  cancelled: { label: "已取消", cls: "gray" },
};

export default function JobCard({
  job,
  onDetail,
  onRetry,
  onCancel,
  onDelete,
  onViewStd,
  onViewRpt,
}) {
  const running = job.status === "running" || job.status === "queued";
  const percent = job.total ? Math.min(100, Math.round((job.done / job.total) * 100)) : 0;
  const meta = JOB_STATUS_META[job.status] || { label: job.status, cls: "gray" };
  const icon =
    job.status === "completed"
      ? "✓"
      : job.status === "failed" || job.status === "interrupted"
        ? "✕"
        : "◌";
  const iconCls = running
    ? "run"
    : job.status === "completed"
      ? "ok"
      : job.status === "failed" || job.status === "interrupted"
        ? "err"
        : "";
  return (
    <div className="list-card">
      <div className="flex items-center gap-2">
        <span className={"job-icon " + iconCls}>{icon}</span>
        <span
          className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-slate-800"
          title={job.source_path}
        >
          {job.source_name || job.source_path}
        </span>
        <span className="chip gray flex-none">
          {job.kind === "report" ? "报告" : job.kind === "parse" ? "解析" : "标准"}
        </span>
        <span className={"chip " + meta.cls}>{meta.label}</span>
      </div>
      {job.status === "queued" && (
        <div className="text-muted-foreground mt-1.5 text-[10.5px]">
          排队中，等待前面的任务完成后开始
        </div>
      )}
      {job.status === "running" && (
        <>
          <div className="job-bar">
            <div className="job-bar-fill" style={{ width: percent + "%" }} />
          </div>
          <div className="text-muted-foreground mt-1.5 text-[10.5px]">
            {job.stage_detail || job.stage || ""}
            {job.total ? ` · ${job.done}/${job.total} · ${percent}%` : ""}
          </div>
        </>
      )}
      {(job.status === "failed" || job.status === "interrupted") && job.error && (
        <div className="text-red mt-1.5 truncate text-[10.5px]" title={job.error}>
          {job.error}
        </div>
      )}
      {job.status === "completed" && job.stage_detail && (
        <div className="text-muted-foreground mt-1.5 text-[10.5px]">{job.stage_detail}</div>
      )}
      {/* 解析任务的取消语义如实说明：Popo 无服务端取消 ⇒ 只是停止等待，任务可能仍在跑 */}
      {job.kind === "parse" && job.status === "cancelled" && (
        <div className="text-muted-foreground mt-1.5 text-[10.5px]">
          已停止等待；服务端任务可能仍在运行（Popo 无服务端取消）
        </div>
      )}
      <div className="actions">
        <button className="act-btn primary" onClick={() => onDetail(job)}>
          <Eye size={12} /> 详情
        </button>
        {running && (
          <button className="act-btn" onClick={() => onCancel(job)}>
            取消
          </button>
        )}
        {(job.status === "failed" ||
          job.status === "interrupted" ||
          job.status === "cancelled") && (
          <button className="act-btn" onClick={() => onRetry(job)}>
            <RefreshCw size={12} /> 断点续跑
          </button>
        )}
        {job.status === "completed" && job.result_standard_id && (
          <button className="act-btn primary" onClick={() => onViewStd(job)}>
            <Eye size={12} /> 查看标准
          </button>
        )}
        {job.status === "completed" && job.result_report_id && (
          <button className="act-btn primary" onClick={() => onViewRpt(job)}>
            <Eye size={12} /> 查看报告
          </button>
        )}
        {!running && (
          <button className="act-btn danger" onClick={() => onDelete(job)}>
            <Trash2 size={12} /> 删除
          </button>
        )}
      </div>
    </div>
  );
}
