// ============================================================================
// 导入任务阶段成果渲染（import_jobs.artifacts：stage 键 → 成果对象）
// ----------------------------------------------------------------------------
// 工具函数（解析 / 阶段推导 / 格式化）+ 成果渲染分发（renderArtifact）；
// 阶段成果展示组件见 ./artifactViews.jsx。
// ============================================================================
import { stagesForKind } from "./stageDefs";
import {
  MetaArtifact,
  TocArtifact,
  StdMetaArtifact,
  StdTocArtifact,
  AnnotateArtifact,
  ScopeArtifact,
  ReportOntologyArtifact,
  TocCheckArtifact,
  ItemsArtifact,
  ParseArtifact,
} from "./artifactViews";

// ---- 阶段成果（import_jobs.artifacts：stage 键 → 成果对象）----
export function parseArtifacts(job) {
  try {
    const a =
      typeof job?.artifacts === "string" ? JSON.parse(job.artifacts || "{}") : job?.artifacts;
    return a && typeof a === "object" ? a : {};
  } catch {
    return {};
  }
}

// 阶段成果与流水线阶段共用同一套 stage 键（artifacts 对象以 stage 键为索引），
// 因此有成果的阶段行可直接点击展开查看，无需独立页签。

// 按 stage 键渲染对应阶段成果（内联在流水线阶段行内展开）
export function renderArtifact(job, key, data) {
  const isStd = job?.kind !== "report";
  switch (key) {
    case "meta":
      return isStd ? <StdMetaArtifact data={data} /> : <MetaArtifact meta={data} />;
    case "toc":
      return isStd ? <StdTocArtifact data={data} /> : <TocArtifact sections={data?.sections} />;
    case "toc_check":
      return <TocCheckArtifact data={data} />;
    case "items":
      return <ItemsArtifact sections={data?.sections} />;
    case "annotate":
      return <AnnotateArtifact data={data} />;
    case "scope":
      return <ScopeArtifact data={data} />;
    case "ontology":
      return <ReportOntologyArtifact data={data} />;
    case "done":
      // 自提解析链路（kind='parse'）：产物自持证据 —— sha / 版本 / tier / 统计 / 出境类别
      return job?.kind === "parse" ? <ParseArtifact data={data} /> : null;
    default:
      return null;
  }
}

export const STATUS_META = {
  queued: { label: "排队中", cls: "gray" },
  running: { label: "进行中", cls: "blue" },
  completed: { label: "已完成", cls: "green" },
  failed: { label: "失败", cls: "red" },
  interrupted: { label: "已中断", cls: "yellow" },
  cancelled: { label: "已取消", cls: "gray" },
};

export const STAGE_ICON = {
  running: "◌",
  done: "✓",
  error: "✕",
  skipped: "–",
  cancelled: "✕",
  pending: "○",
  warn: "!",
};

export function parseStageLog(job) {
  try {
    const arr = JSON.parse(job?.stage_log || "[]");
    return Array.isArray(arr) ? arr : [];
  } catch {
    return [];
  }
}

// 由任务当前 stage + stage_log（实际执行过的阶段）+ status 推导各阶段状态
// 旧任务无 stage_log 时退化为按阶段序号推断（当前阶段之前均视为已完成）
export function deriveStages(job) {
  const def = stagesForKind(job.kind);
  const log = parseStageLog(job);
  const curIdx = def.findIndex((s) => s.key === job.stage);
  const completed = job.status === "completed";
  const failed = job.status === "failed" || job.status === "interrupted";
  const cancelled = job.status === "cancelled";
  return def.map((s, i) => {
    const seen = log.includes(s.key);
    const isCur = job.stage === s.key;
    // 非致命失败标记：stage_log 中的 "stage:warn:错误信息"（如 clause_onto LLM 失败）。
    // 断点续跑成功后该阶段会再次出现在 log 中（晚于 warn）→ 视为已完成
    const lastPlain = log.lastIndexOf(s.key);
    let lastWarn = -1;
    let warnEntry = null;
    log.forEach((e, i) => {
      if (typeof e === "string" && e.startsWith(s.key + ":warn:")) {
        lastWarn = i;
        warnEntry = e;
      }
    });
    if (lastWarn < lastPlain) warnEntry = null;
    let status = "pending";
    if (completed) {
      status = seen
        ? warnEntry
          ? "warn"
          : "done"
        : log.length === 0
          ? i < curIdx
            ? "done"
            : "skipped"
          : "skipped";
    } else if (isCur) {
      status =
        job.status === "running"
          ? "running"
          : failed
            ? "error"
            : cancelled
              ? "cancelled"
              : "pending";
    } else if (seen) {
      status = warnEntry ? "warn" : "done";
    } else if (curIdx > i) {
      status = log.length === 0 ? "done" : "skipped";
    }
    return { ...s, status, warn: warnEntry ? warnEntry.slice(s.key.length + 6) : null };
  });
}

export function fmtTime(iso) {
  if (!iso) return "";
  return iso.slice(0, 19).replace("T", " ");
}

export function fmtElapsed(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return s + "s";
  const m = Math.floor(s / 60);
  if (m < 60) return m + "m " + (s % 60) + "s";
  return Math.floor(m / 60) + "h " + (m % 60) + "m";
}
