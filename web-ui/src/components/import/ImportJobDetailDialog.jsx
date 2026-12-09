// ============================================================================
// 导入任务详情对话框：流水线可视化 + 实时进展
// ----------------------------------------------------------------------------
// 数据来源：App 层订阅 import://progress 事件 → importJobs（job prop 实时刷新）。
// 任务完成并自动归档（任务记录被删除、job prop 变 undefined）时，
// 对话框保留最后一次快照，完成态与「查看标准」入口不丢失。
// 阶段五态：done 已完成 / running 进行中 / error 失败 / skipped 已跳过 / pending 未开始
// ============================================================================
import { useState, useEffect, useRef } from "react";
import { toast } from "sonner";
import { BookOpen, FileText, Eye, RotateCcw, Trash2, History } from "lucide-react";
import { STATUS_META } from "./ImportJobArtifacts";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import {
  parseArtifacts,
  renderArtifact,
  deriveStages,
  fmtTime,
  fmtElapsed,
  STAGE_ICON,
} from "./ImportJobArtifacts";
import RevisionTimeline from "./RevisionTimeline";
import { db, isTauri } from "../../persistence";

// 流水线阶段定义（STD_STAGES / RPT_STAGES）见 ./stageDefs.js

export default function ImportJobDetailDialog({
  open,
  job,
  onOpenChange,
  onRetry,
  onCancel,
  onDelete,
  onViewStd,
  onViewRpt,
}) {
  // 本地快照：job prop 随进度事件实时刷新；任务归档后（job → undefined）保留最后状态
  const [snap, setSnap] = useState(null);
  // 阶段成果展开：默认自动展开最新有成果的阶段；用户手动切换后不再自动跟随
  const [expandedKey, setExpandedKey] = useState(null);
  const [touched, setTouched] = useState(false);
  useEffect(() => {
    if (!open) {
      setSnap(null);
      setExpandedKey(null);
      setTouched(false);
      return;
    }
    setSnap(job || null);
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (job) setSnap(job);
  }, [job]);

  // 运行中每秒刷新，驱动「已进行 X」计时
  const running = snap?.status === "running";
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [running]);

  // 当前阶段开始时间（任务/阶段键变化时记录，近似「已进行 X」）
  const stageStartRef = useRef(null);
  useEffect(() => {
    if (snap?.stage) {
      const cur = stageStartRef.current;
      if (!cur || cur.key !== snap.stage || cur.jobId !== snap.job_id) {
        stageStartRef.current = { key: snap.stage, ts: Date.now(), jobId: snap.job_id };
      }
    }
    if (!snap) stageStartRef.current = null;
  }, [snap]);

  // 阶段 E：修订历史（打开时拉取）+ 阶段确认
  const [revisions, setRevisions] = useState(null);
  const [showRevisions, setShowRevisions] = useState(false);
  const [confirming, setConfirming] = useState(null);
  useEffect(() => {
    if (!open || !isTauri || !job) return;
    const targetId = job.result_report_id || job.result_standard_id;
    if (!targetId) return;
    const targetType = job.kind === "report" ? "report" : "standard";
    db.getImportRevisions(targetType, targetId)
      .then(setRevisions)
      .catch(() => setRevisions(null));
  }, [open, job]);

  const j = snap;
  if (!open || !j) return null;

  // 已确认阶段集合（confirmed_stages：JSON 数组 [{stage, at, actor}]）
  const confirmedSet = new Set(
    (typeof j.confirmed_stages === "string"
      ? (() => {
          try {
            return JSON.parse(j.confirmed_stages || "[]");
          } catch {
            return [];
          }
        })()
      : j.confirmed_stages || []
    ).map((c) => c.stage)
  );
  const revisionCount =
    (revisions?.item_revisions?.length || 0) + (revisions?.stage_confirms?.length || 0);

  const confirmStage = async (stage) => {
    setConfirming(stage);
    try {
      await db.confirmImportStage(j.job_id, stage, "当前用户");
      toast.success("阶段已确认");
      // 刷新 job（confirmed_stages 更新）
      const fresh = await db.getImportJob(j.job_id);
      if (fresh) setSnap(fresh);
    } catch (e) {
      console.error(e);
      toast.error("确认失败：" + (e.message || e));
    } finally {
      setConfirming(null);
    }
  };

  const stages = deriveStages(j);
  const artifacts = parseArtifacts(j);
  const artifactKeys = stages.filter((s) => artifacts[s.key] != null).map((s) => s.key);
  const activeKey = touched ? expandedKey : artifactKeys[artifactKeys.length - 1];
  const meta = STATUS_META[j.status] || { label: j.status, cls: "gray" };
  const isStd = j.kind !== "report";
  const percent = j.total ? Math.min(100, Math.round((j.done / j.total) * 100)) : 0;
  const failed = j.status === "failed" || j.status === "interrupted";
  const resumable = failed || j.status === "cancelled";

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-lg">
        <DialogHeader>
          <span className={"icon-tile " + (isStd ? "blue" : "amber")}>
            {isStd ? <BookOpen size={15} /> : <FileText size={15} />}
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle className="truncate">{j.source_name || j.source_path}</DialogTitle>
            <div className="dlg-desc">
              导入任务 · {isStd ? "标准" : "报告"} · {j.job_id}
            </div>
          </div>
          <span className={"chip " + meta.cls + " mt-1 flex-none"}>{meta.label}</span>
        </DialogHeader>

        {/* 总体进度条 */}
        {(j.status === "running" || j.status === "completed") && (
          <div>
            <div className="text-muted-foreground mb-1 flex items-center justify-between text-[11px]">
              <span>{j.status === "completed" ? "导入完成" : "总体进度"}</span>
              <span className="tabular-nums">
                {j.total
                  ? `${j.done}/${j.total} · ${percent}%`
                  : j.status === "completed"
                    ? "100%"
                    : "—"}
              </span>
            </div>
            <div className="job-bar" style={{ marginTop: 0 }}>
              <div
                className="job-bar-fill"
                style={{ width: (j.status === "completed" ? 100 : percent) + "%" }}
              />
            </div>
          </div>
        )}

        {/* 流水线阶段可视化（有成果的阶段可点击展开查看） */}
        <div className="stage-pipe">
          {stages.map((s) => {
            const hasArt = artifacts[s.key] != null;
            const isOpen = hasArt && activeKey === s.key;
            return (
              <div
                key={s.key}
                className={
                  "stage-pipe-row " +
                  s.status +
                  (hasArt ? " has-artifact" : "") +
                  (isOpen ? " open" : "")
                }
                onClick={
                  hasArt
                    ? () => {
                        setTouched(true);
                        setExpandedKey(isOpen ? null : s.key);
                      }
                    : undefined
                }
              >
                <span className="stage-pipe-dot">{STAGE_ICON[s.status]}</span>
                <div className="stage-pipe-body">
                  <div className="stage-pipe-label">
                    {s.label}
                    {hasArt && (
                      <span className="stage-pipe-art-badge">{isOpen ? "收起 ▴" : "成果 ▾"}</span>
                    )}
                    {s.status === "running" && (
                      <span className="stage-pipe-live">
                        进行中
                        {stageStartRef.current?.ts
                          ? " · 已进行 " + fmtElapsed(now - stageStartRef.current.ts)
                          : ""}
                      </span>
                    )}
                    {s.status === "skipped" && <span className="stage-pipe-skip">已跳过</span>}
                    {s.status === "cancelled" && <span className="stage-pipe-skip">已取消</span>}
                    {/* 阶段 E：关键阶段完成后「确认」锁定 / 已确认 chip */}
                    {s.status === "done" &&
                      !s.key.startsWith("done") &&
                      (confirmedSet.has(s.key) ? (
                        <span className="chip green ml-1.5 flex-none text-[9px]">已确认</span>
                      ) : (
                        <button
                          className="chip blue ml-1.5 flex-none cursor-pointer text-[9px] hover:opacity-80"
                          disabled={confirming === s.key}
                          onClick={(e) => {
                            e.stopPropagation();
                            confirmStage(s.key);
                          }}
                        >
                          {confirming === s.key ? "确认中…" : "确认"}
                        </button>
                      ))}
                  </div>
                  {s.status === "running" && (
                    <div className="stage-pipe-detail">
                      {j.stage_detail || "执行中…"}
                      {j.total ? ` · ${j.done}/${j.total}` : ""}
                    </div>
                  )}
                  {s.status === "error" && (
                    <div className="stage-pipe-err">{j.error || "执行失败"}</div>
                  )}
                  {s.status === "warn" && (
                    <div className="stage-pipe-warn">
                      已跳过（非致命，可断点续跑重试）：{s.warn}
                    </div>
                  )}
                  {s.status === "done" && s.key === "done" && j.stage_detail && (
                    <div className="stage-pipe-detail">{j.stage_detail}</div>
                  )}
                  {isOpen && (
                    <div className="stage-pipe-artifact" onClick={(e) => e.stopPropagation()}>
                      {renderArtifact(j, s.key, artifacts[s.key])}
                    </div>
                  )}
                </div>
              </div>
            );
          })}
        </div>

        {/* 阶段 E：修订历史（检测项修订 + 阶段确认，来自 audit_log） */}
        {(revisionCount > 0 || showRevisions) && (
          <div className="grid gap-1.5">
            <button
              className="flex items-center gap-1.5 text-[11px] text-slate-600 hover:text-slate-900"
              onClick={() => setShowRevisions((v) => !v)}
            >
              <History size={12} />
              修订历史（{revisionCount}）
              <span className="text-muted-foreground">{showRevisions ? "▴" : "▾"}</span>
            </button>
            {showRevisions && <RevisionTimeline revisions={revisions} />}
          </div>
        )}

        {/* 排队提示 / 错误提示 */}
        {j.status === "queued" && (
          <div className="alert blue">排队中，等待前面的任务完成后开始</div>
        )}
        {failed && j.error && (
          <div className="alert red">
            <span className="font-semibold">
              {j.status === "interrupted" ? "任务中断" : "导入失败"}
            </span>
            <span>{j.error}</span>
          </div>
        )}
        {j.status === "cancelled" && (
          <div className="alert amber">
            {j.kind === "parse"
              ? "已停止等待，可从断点续跑；服务端任务可能仍在运行（Popo 无服务端取消）"
              : "任务已取消，可从断点续跑"}
          </div>
        )}

        {/* 任务元信息 */}
        <div className="job-meta">
          <div>
            <span>来源</span>
            <span className="mono truncate" title={j.source_path}>
              {j.source_path}
            </span>
          </div>
          <div>
            <span>创建</span>
            <span className="tabular-nums">{fmtTime(j.created_at)}</span>
          </div>
          <div>
            <span>更新</span>
            <span className="tabular-nums">{fmtTime(j.updated_at)}</span>
          </div>
          {j.dup_action && (
            <div>
              <span>重复策略</span>
              <span>{j.dup_action === "overwrite" ? "覆盖已有" : "跳过"}</span>
            </div>
          )}
        </div>

        <DialogFooter>
          {(j.status === "running" || j.status === "queued") && (
            <Button variant="outline" onClick={() => onCancel?.(j)}>
              取消任务
            </Button>
          )}
          {resumable && (
            <Button variant="outline" onClick={() => onRetry?.(j)}>
              <RotateCcw size={13} /> 断点续跑
            </Button>
          )}
          {j.status === "completed" && j.result_standard_id && (
            <Button onClick={() => onViewStd?.(j)}>
              <Eye size={13} /> 查看标准
            </Button>
          )}
          {j.status === "completed" && j.result_report_id && (
            <Button onClick={() => onViewRpt?.(j)}>
              <Eye size={13} /> 查看报告
            </Button>
          )}
          {j.status !== "running" && j.status !== "queued" && (
            <Button variant="ghost" className="text-red" onClick={() => onDelete?.(j)}>
              <Trash2 size={13} /> 删除
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
