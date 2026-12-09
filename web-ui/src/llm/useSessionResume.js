// ============================================================================
// 会话恢复 hook：矩阵底部进度行 / 会话历史面板共用
// ----------------------------------------------------------------------------
// 数据取自 DB（报告 + 关联标准）：有检查点断点续跑、无检查点从头重跑。
// 生命周期（状态标记 / 持久化 / 失败诊断）统一由 runAlignmentLifecycle 负责；
// 运行期间同步全局进度卡（阶段 + 节点级详情）与会话实时披露。
// ============================================================================
import { useState, useCallback } from "react";
import { toast } from "sonner";
import { db, isTauri } from "../persistence";
import { isConfigured } from "./settings";
import { loadSessionInputs } from "./resume";
import {
  runAlignmentLifecycle,
  runVerificationStage,
  subscribeAlignmentProgress,
} from "./alignmentLifecycle";
import { startPipelineProgress, finishPipelineProgress } from "./progressStore";
import { CancelledError } from "./cancelToken";

/**
 * @param {object} opts
 * @param {function} [opts.onNeedSettings] - 未配置 LLM 时回调（打开设置）
 * @param {function} [opts.onSuccess] - 恢复成功后回调 (sessionId)
 * @returns {{ resumingId: string|null, resume: (id: string, label?: string) => Promise<void> }}
 */
export function useSessionResume({ onNeedSettings, onSuccess } = {}) {
  const [resumingId, setResumingId] = useState(null);

  const resume = useCallback(
    async (id, label) => {
      if (resumingId) return;
      if (!isTauri) {
        toast.error("恢复仅在桌面版可用");
        return;
      }
      if (!isConfigured()) {
        onNeedSettings?.();
        return;
      }
      setResumingId(id);
      const loadingId = toast.loading("正在恢复会话…");
      const token = startPipelineProgress(label || id, id);
      // 实时披露：UI 由进度事件通道驱动（节流在 Rust 侧，见 alignmentProgress）；
      // 进度事件携带 stage/status → 同步驱动全局进度卡
      const stopProgress = subscribeAlignmentProgress(id, token);
      try {
        // 数据取自 DB（报告 + 关联标准）；断点续跑判定在 Rust 引擎内部（checkpoint 表）
        const { standards, report } = await loadSessionInputs(id);
        // 恢复阶段结束：会话已恢复、流水线即将开始运行 → 关闭 loading toast。
        // 对齐进度由矩阵底部进度行 / 右下角进度卡展示，避免「正在恢复会话…」
        // 在整个对齐流水线（可能数分钟）期间滞留误导。
        toast.dismiss(loadingId);
        // 阶段 D：按检查点 phase 分流 —— match_confirmed（匹配完成待确认）直接续检验，
        // 其余（matching / verifying / 旧检查点）走完整流水线（Rust 内部按检查点跳过已完成段）
        let phase = null;
        try {
          const p = await db.getAlignmentPhase(id);
          phase = p?.phase || null;
        } catch (e) {
          console.warn("[resume] 读取对齐阶段失败（回退完整流水线）:", e);
        }
        const { persistError, status } =
          phase === "match_confirmed"
            ? await runVerificationStage({ id, standards, report })
            : await runAlignmentLifecycle({ id, standards, report });
        if (persistError) {
          toast.error(
            "恢复完成，但结果保存失败（会话已标记失败，可重新恢复）：" +
              (persistError.message || persistError)
          );
        } else if (status === "awaiting_confirm") {
          // twoStage 检查点续跑：匹配（重新）完成后再次暂停等确认
          toast.success("匹配完成：请核对映射结果后确认（工作台可继续检验）");
          onSuccess?.(id);
        } else {
          toast.success("会话恢复完成");
          onSuccess?.(id);
        }
      } catch (err) {
        const cancelled = err instanceof CancelledError;
        // loading toast 可能已关闭（流水线阶段报错）：复用 id 会新建一条 toast
        toast.error(cancelled ? "已取消恢复" : "恢复失败：" + (err.message || err), {
          id: loadingId,
        });
      } finally {
        stopProgress();
        finishPipelineProgress(token);
        setResumingId(null);
      }
    },
    [resumingId, onNeedSettings, onSuccess]
  );

  return { resumingId, resume };
}
