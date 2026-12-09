// ============================================================================
// 标准详情「导入溯源」Tab：该标准的导入溯源（流水线阶段 + 确认 + 修订历史）
// 从 StandardDetailDialog 提取（P3b），保持自包含
// 阶段 E：主展示改用持久化 import_provenance 快照（存活于自动归档）；
// 进行中的导入任务（importJobs）仍列表展示。
// ============================================================================
import { formatLocalTime } from "../utils/time";
import ImportProvenancePanel from "./import/ImportProvenancePanel";

export default function StandardProvenanceTab({ standardId, importJobs, importJobsLoading }) {
  return (
    <div className="flex-1 space-y-3 overflow-y-auto p-4">
      {/* 阶段 E：持久化导入溯源（流水线阶段 + 确认状态 + 修订历史） */}
      {standardId && (
        <div className="rounded-md border border-slate-200 p-3">
          <div className="text-muted-foreground mb-1 text-[10.5px]">导入溯源</div>
          <ImportProvenancePanel targetType="standard" targetId={standardId} />
        </div>
      )}
      {/* 进行中的导入任务（若标准正在重导入） */}
      {importJobsLoading ? (
        <div className="text-muted-foreground py-10 text-center text-[11.5px]">加载中…</div>
      ) : importJobs.length === 0 ? null : (
        importJobs.map((job) => (
          <div key={job.job_id} className="rounded-md border border-slate-200 p-3">
            <div className="flex items-center gap-2">
              <span className="flex-1 truncate text-[12px] font-semibold text-slate-700">
                {job.source_name || job.source_path || "—"}
              </span>
              <span
                className={`chip ${job.status === "completed" ? "green" : job.status === "failed" ? "red" : "blue"} flex-none text-[9px]`}
              >
                {job.status}
              </span>
            </div>
            <div className="text-muted-foreground mt-1 text-[10.5px]">
              {formatLocalTime(job.created_at, { withYear: true })}
              {job.stage && (
                <span>
                  {" "}
                  · 阶段：{job.stage}
                  {job.stage_detail ? `（${job.stage_detail}）` : ""}
                </span>
              )}
              {job.total > 0 && (
                <span>
                  {" "}
                  · 进度 {job.done}/{job.total}
                </span>
              )}
            </div>
            {job.error && (
              <div className="mt-1 text-[11px] break-all text-red-500">错误：{job.error}</div>
            )}
          </div>
        ))
      )}
    </div>
  );
}
