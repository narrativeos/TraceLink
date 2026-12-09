// ============================================================================
// 流水线进度悬浮卡：右下角，订阅全局进度 store（progressStore）
// ----------------------------------------------------------------------------
// 对齐对话框关闭后流水线仍在后台执行，本卡提供常驻进度入口与操作闭环：
// - 点击卡片展开/收起完整阶段列表（✓ 完成 / ◌ 进行中 / ✕ 失败）
// - 「取消对齐」：协作式取消，流水线在下一个批次边界停止
// - 完成/失败/取消后自动消失（结果由 toast + 自动切会话承接）
// ============================================================================
import { useEffect, useState } from "react";
import { Loader2, ChevronDown, ChevronUp, XCircle } from "lucide-react";
import { usePipelineProgress, cancelPipelineProgress } from "../llm/progressStore";
import { useCostStats } from "../llm/useCostStats";
import { formatCostStats } from "../llm/costTracker";
import { fmtElapsed, STAGE_ICON, STAGE_COLOR } from "./import/ImportStages";
import { confirmDialog } from "../utils/confirm";

// 从 detail 文案（如 "条款匹配 5/20 完成"）解析进度
function parseProgress(detail) {
  if (!detail) return null;
  const m = detail.match(/(\d+)\/(\d+)/);
  if (m) return { done: parseInt(m[1]), total: parseInt(m[2]) };
  return null;
}

// 基于已完成项的均速估算剩余时间（ms）
function calcETA(startedAt, done, total, now) {
  if (!done || !total || done >= total || !startedAt) return null;
  const elapsed = now - startedAt;
  if (elapsed < 2000) return null; // 数据不足，不估算
  return ((total - done) / done) * elapsed;
}

export default function PipelineProgressCard() {
  const progress = usePipelineProgress();
  const cost = useCostStats(); // P2.2 成本观测：本次运行的 LLM 调用数 / tokens / 耗时
  const active = !!progress;
  const [now, setNow] = useState(Date.now());
  const [expanded, setExpanded] = useState(false);

  // 运行中每秒刷新，驱动「已进行 X」计时
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [active]);

  // 新一轮流水线开始时收起
  useEffect(() => {
    if (active) setExpanded(false);
  }, [active, progress?.token]);

  if (!progress) return null;

  const stages = progress.stages || [];
  // 当前阶段：最后一个 running 的阶段（无则取最后一个）
  const current =
    [...stages].reverse().find((s) => s.status === "running") ||
    (stages.length ? stages[stages.length - 1] : null);

  // 预计剩余时间：从当前阶段 detail 解析 X/Y 进度 + 阶段 startedAt 均速推算
  const prog = parseProgress(current?.detail);
  const eta = prog ? calcETA(current.startedAt, prog.done, prog.total, now) : null;

  const handleCancel = async () => {
    if (progress.cancelling) return;
    if (!(await confirmDialog("确定取消本次对齐？已完成的阶段不会回滚。"))) return;
    cancelPipelineProgress(progress.token);
  };

  return (
    <div className="pipeline-card">
      {/* 头部：点击展开/收起完整阶段列表 */}
      <div
        className="pipeline-card-h"
        onClick={() => setExpanded((v) => !v)}
        title={expanded ? "收起" : "展开完整进度"}
      >
        {progress.cancelling ? (
          <XCircle size={14} className="text-red-500" />
        ) : (
          <Loader2 size={14} className="animate-spin" />
        )}
        <span className="font-semibold">{progress.cancelling ? "取消中…" : "对齐进行中"}</span>
        <span className="hint">
          已进行 {fmtElapsed(now - progress.startedAt)}
          {eta != null && ` · 预计剩余 ${fmtElapsed(eta)}`}
        </span>
        {expanded ? (
          <ChevronUp size={13} className="hint" />
        ) : (
          <ChevronDown size={13} className="hint" />
        )}
      </div>
      {formatCostStats(cost) && (
        <div className="pipeline-card-cost hint">{formatCostStats(cost)}</div>
      )}
      <div className="pipeline-card-label">{progress.label}</div>

      {expanded ? (
        <div className="pipeline-card-stages">
          {stages.map((s) => (
            <div key={s.key} className="row">
              <span style={{ color: STAGE_COLOR[s.status], width: 14, flexShrink: 0 }}>
                {STAGE_ICON[s.status]}
              </span>
              <span className="text-foreground">
                {s.label}
                {s.status === "running" && (
                  <span className="hint"> 进行中 · {fmtElapsed(now - (s.startedAt || now))}</span>
                )}
                {s.detail && <span className="hint"> · {s.detail}</span>}
                {s.error && <span className="text-red"> · {s.error}</span>}
              </span>
            </div>
          ))}
          {!stages.length && <div className="hint">准备中…</div>}
        </div>
      ) : (
        current && (
          <div className="pipeline-card-stage">
            {current.label}
            {current.status === "running" && current.detail && (
              <span className="hint"> · {current.detail}</span>
            )}
            {current.status === "done" && current.detail && (
              <span className="hint"> · {current.detail}</span>
            )}
            {current.status === "error" && <span className="text-red"> · {current.error}</span>}
          </div>
        )
      )}

      {/* 操作区：取消对齐（协作式取消，下一个批次边界生效） */}
      <div className="pipeline-card-actions">
        <button className="act-btn danger" onClick={handleCancel} disabled={progress.cancelling}>
          <XCircle size={12} />
          {progress.cancelling ? "等待当前批次结束…" : "取消对齐"}
        </button>
      </div>
    </div>
  );
}
