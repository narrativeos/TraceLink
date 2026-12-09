// ============================================================================
// 导入流水线共享展示组件：阶段进度列表 + 节点事件 → 进度文案 + 运行状态 hook
// ----------------------------------------------------------------------------
// 标准导入 / 报告导入 / 发起对齐 三个界面共用。
// 本文件是「共享展示模块」：除默认组件外还导出常量 / 纯函数 / hook，
// 供 PipelineProgressCard / MatrixProgress / AlignStep 等复用。
// ============================================================================
/* eslint-disable react-refresh/only-export-components -- 共享展示模块：组件 + 同域常量/纯函数/hook 同文件导出 */
import { useState, useEffect, useRef, useCallback } from "react";

export const STAGE_ICON = { running: "◌", done: "✓", error: "✕" };
export const STAGE_COLOR = { running: "var(--accent)", done: "var(--green)", error: "var(--red)" };

// 节点事件 → 阶段内进度文案（total/done 由前置 plan 类节点给出，Send 并行节点逐个累加）
export function nodeDetail(ev, p) {
  const { node, update } = ev;
  switch (node) {
    case "plan":
      if (update.batches) {
        p.total = update.batches.length;
        p.done = 0;
        return `已分 ${p.total} 批，开始标引…`;
      }
      if (update.chunks) {
        p.total = update.chunks.length;
        p.done = 0;
        return `已分 ${p.total} 片，开始抽取…`;
      }
      return null;
    case "annotate":
      if (update.retryCount) return "重试标引完成";
      p.done += 1;
      return p.total ? `标引批次 ${p.done}/${p.total} 完成` : "标引批次完成";
    case "extractMeta":
      return "报告元数据已抽取";
    case "extractItems":
      p.done += 1;
      return p.total ? `检测项抽取 ${p.done}/${p.total} 完成` : "检测项抽取完成";
    case "validate":
      if (update.failed)
        return update.failed.length ? `${update.failed.length} 条标引待重试` : "标引校验通过";
      if (update.deduped) return `去重后 ${update.deduped.length} 个检测项`;
      return "校验完成";
    case "prefilter":
      p.total = update.pairs?.length || 0;
      p.done = 0;
      return `预筛 ${p.total} 条可检条款（跳过 ${update.skipped?.length || 0} 条）`;
    case "match":
      p.done += 1;
      return p.total ? `条款匹配 ${p.done}/${p.total} 完成` : "条款匹配完成";
    case "planReview":
      p.total = update.reviewQueue?.length || 0;
      p.done = 0;
      return p.total ? `${p.total} 条待复核` : "无待复核项，跳过复核";
    case "review":
      p.done += 1;
      return p.total ? `复核 ${p.done}/${p.total} 完成` : "复核完成";
    case "planChecks":
      p.total = update.tasks?.length || 0;
      p.done = 0;
      return p.total ? `检验方案 ${p.total} 项，开始设计…` : "无可检映射，跳过检验";
    case "planLimits":
      p.done += 1;
      return p.total ? `检验方案设计 ${p.done}/${p.total} 完成` : "检验方案设计完成";
    case "execute":
      p.done += 1;
      return p.total ? `实施检查 ${p.done}/${p.total} 完成` : `实施检查 ${p.done} 项完成`;
    case "consistencyCheck":
      return "内部逻辑一致性检查完成";
    case "matrixBuild":
      return `红绿灯矩阵已生成（${update.matrix?.length || 0} 行）`;
    case "summarize":
      return "总结生成完成";
    case "finalize":
      return "收尾完成";
    default:
      return null;
  }
}

export function fmtElapsed(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return s + "s";
  const m = Math.floor(s / 60);
  if (m < 60) return m + "m " + (s % 60) + "s";
  return Math.floor(m / 60) + "h " + (m % 60) + "m";
}

// 阶段串行执行状态：stages 列表 + 每秒计时 + pushStage/handleNode 回调
export function useStageRunner() {
  const [stages, setStages] = useState([]);
  const [running, setRunning] = useState(false);
  const [now, setNow] = useState(Date.now());
  const activeKeyRef = useRef(null);
  const progressRef = useRef({ total: null, done: 0 });

  // 运行中每秒刷新一次，驱动「已进行 X」计时
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [running]);

  const pushStage = useCallback((s) => {
    if (s.status === "running") {
      activeKeyRef.current = s.key;
      progressRef.current = { total: null, done: 0 };
    }
    setStages((prev) => {
      const i = prev.findIndex((x) => x.key === s.key);
      if (i >= 0) {
        const next = [...prev];
        next[i] = {
          ...next[i],
          ...s,
          startedAt: s.status === "running" ? Date.now() : next[i].startedAt,
        };
        return next;
      }
      return [...prev, { ...s, startedAt: s.status === "running" ? Date.now() : undefined }];
    });
  }, []);

  // 图内节点事件 → 当前阶段行的 detail 文案
  const handleNode = useCallback((ev) => {
    const text = nodeDetail(ev, progressRef.current);
    const key = activeKeyRef.current;
    if (!text || !key) return;
    setStages((prev) => prev.map((s) => (s.key === key ? { ...s, detail: text } : s)));
  }, []);

  const resetStages = useCallback(() => setStages([]), []);

  return { stages, running, setRunning, now, pushStage, handleNode, setStages, resetStages };
}

// 从 detail 文案解析 X/Y 进度
function parseProgress(detail) {
  if (!detail) return null;
  const m = detail.match(/(\d+)\/(\d+)/);
  if (m) return { done: parseInt(m[1]), total: parseInt(m[2]) };
  return null;
}

// 阶段进度列表
export default function ImportStages({ stages, now }) {
  if (!stages?.length) return null;
  return (
    <div className="stage-list">
      {stages.map((s) => {
        const prog = s.status === "running" ? parseProgress(s.detail) : null;
        const eta =
          prog && s.startedAt
            ? ((prog.total - prog.done) / Math.max(1, prog.done)) * (now - s.startedAt)
            : null;
        const showEta =
          eta != null && prog.done > 0 && prog.done < prog.total && now - s.startedAt > 2000;
        return (
          <div key={s.key} className="row">
            <span style={{ color: STAGE_COLOR[s.status], width: 14, flexShrink: 0 }}>
              {STAGE_ICON[s.status]}
            </span>
            <span className="text-foreground">
              {s.label}
              {s.status === "running" && (
                <span className="text-muted-foreground">
                  {" "}
                  进行中 · 已进行 {fmtElapsed(now - (s.startedAt || now))}
                  {showEta && ` · 预计剩余 ${fmtElapsed(eta)}`}
                </span>
              )}
              {s.detail && <span className="text-muted-foreground"> · {s.detail}</span>}
              {s.error && <span className="text-red"> · {s.error}</span>}
            </span>
          </div>
        );
      })}
    </div>
  );
}
