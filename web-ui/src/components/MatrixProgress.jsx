// ============================================================================
// 矩阵底部进度行：钉在红绿灯矩阵列底部（滚动区外）
// ----------------------------------------------------------------------------
// 两种形态：
//   - 对齐进行中（progressStore 有本会话的活跃进度）→ 进度 + 取消
//   - 会话处于中止态（failed / cancelled / 残留 running 无活跃进度）→ 提示 + 恢复
// 与右下角 PipelineProgressCard 互斥（仅本会话页面显示本组件）。
// ============================================================================
import { useEffect, useState } from "react";
import { Loader2, XCircle, AlertCircle, Play } from "lucide-react";
import { usePipelineProgress, cancelPipelineProgress } from "../llm/progressStore";
import { fmtElapsed } from "./import/ImportStages";
import { SESSION_STATUS, SESSION_INTERRUPTED_LABEL, isResumable } from "../data";
import { confirmDialog } from "../utils/confirm";

export default function MatrixProgress({ status, mine, onResume, resuming, qualityWarning }) {
  const progress = usePipelineProgress();
  const [now, setNow] = useState(Date.now());

  // 运行中每秒刷新，驱动「已进行 X」计时
  // 依赖取 progress?.token（而非 progress 对象）：进度每次更新都会产生新 state 对象，
  // 若依赖 progress 会导致计时 interval 随每次进度事件重置（计时跳变）
  useEffect(() => {
    if (!progress) return;
    setNow(Date.now());
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 有意依赖 token 而非 progress 对象（见上注释）
  }, [progress?.token]);

  // 活跃进度不属于本会话（其他会话在跑）→ 不显示进度行（右下角悬浮卡负责）；
  // 本会话处于中止态时仍显示恢复行
  if (!progress || !mine) {
    if (isResumable(status) && onResume) {
      // degraded = 已完成但质量降级（映射率过低）：并非失败，须与失败态区分——
      // 黄色警告 + 展示降级原因（quality_warning）+ 「重新对齐」，避免误显示为「可断点续跑」
      const isDegraded = status === SESSION_STATUS.DEGRADED;
      // 阶段 D：awaiting_confirm = 匹配完成待人工确认（非中止态）——
      // 「继续检验」直接续跑验证（useSessionResume 按检查点 phase 分流）
      const isAwaiting = status === SESSION_STATUS.AWAITING_CONFIRM;
      return (
        <div className="matrix-progress">
          <div className="matrix-progress-main">
            <AlertCircle
              size={14}
              className={isDegraded || isAwaiting ? "text-yellow-500" : "text-red-500"}
            />
            <span className="font-semibold">
              {isAwaiting ? "匹配完成，待确认" : SESSION_INTERRUPTED_LABEL[status]}
            </span>
            {isAwaiting ? (
              <span className="matrix-progress-stage hint">确认后开始检测项目检验</span>
            ) : isDegraded && qualityWarning ? (
              <span className="matrix-progress-stage hint">{qualityWarning}</span>
            ) : (
              <span className="matrix-progress-stage hint">可断点续跑或从头重跑</span>
            )}
          </div>
          <div className="matrix-progress-actions">
            <button className="act-btn" onClick={onResume} disabled={resuming}>
              <Play size={12} />{" "}
              {resuming ? "恢复中…" : isDegraded ? "重新对齐" : isAwaiting ? "继续检验" : "恢复"}
            </button>
          </div>
        </div>
      );
    }
    return null;
  }

  const stages = progress.stages || [];
  // 当前阶段：最后一个 running 的阶段（无则取最后一个）
  const current =
    [...stages].reverse().find((s) => s.status === "running") ||
    (stages.length ? stages[stages.length - 1] : null);

  const handleCancel = async () => {
    if (progress.cancelling) return;
    if (!(await confirmDialog("确定取消本次对齐？已完成的阶段不会回滚。"))) return;
    cancelPipelineProgress(progress.token);
  };

  return (
    <div className="matrix-progress">
      <div className="matrix-progress-main">
        {progress.cancelling ? (
          <XCircle size={14} className="text-red-500" />
        ) : (
          <Loader2 size={14} className="animate-spin" />
        )}
        <span className="font-semibold">{progress.cancelling ? "取消中…" : "对齐进行中"}</span>
        {current && (
          <span className="matrix-progress-stage">
            {current.label}
            {current.status === "running" && current.detail && (
              <span className="hint"> · {current.detail}</span>
            )}
            {current.status === "error" && <span className="text-red"> · {current.error}</span>}
          </span>
        )}
        <span className="hint matrix-progress-elapsed">
          已进行 {fmtElapsed(now - progress.startedAt)}
        </span>
      </div>
      <div className="matrix-progress-actions">
        <button className="act-btn danger" onClick={handleCancel} disabled={progress.cancelling}>
          <XCircle size={12} />
          {progress.cancelling ? "等待当前批次结束…" : "取消对齐"}
        </button>
      </div>
    </div>
  );
}
