// ============================================================================
// 导入溯源面板（UI 重设计 §6.2 落点：报告详情「概览」/ 标准详情「导入溯源」）
// ----------------------------------------------------------------------------
// 任务完成后 import_jobs 行被自动归档删除，流水线数据靠 import_provenance 快照
// 存活。本面板按 (targetType, targetId) 取快照 + 修订时间线，展示：
//   - 流水线阶段条（五态 + 已确认 chip）
//   - 修订历史（检测项修订 + 阶段确认，来自 audit_log）
// 只读展示（修订入口在报告详情检测项列表 / 标准详情各 tab）。
// ============================================================================
import { useState, useEffect } from "react";
import { History } from "lucide-react";
import { db, isTauri } from "../../persistence";
import { STD_STAGES, RPT_STAGES } from "./stageDefs";
import { STAGE_ICON } from "./ImportJobArtifacts";
import RevisionTimeline from "./RevisionTimeline";

function parseArr(s) {
  try {
    const v = typeof s === "string" ? JSON.parse(s || "[]") : s;
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
}

// 由 stage_log + 阶段定义推导各阶段状态（与 deriveStages 同构，但基于持久化快照）
function deriveFromLog(def, stageLog) {
  const log = parseArr(stageLog);
  return def.map((s) => {
    const seen = log.includes(s.key);
    let warnEntry = null;
    log.forEach((e) => {
      if (typeof e === "string" && e.startsWith(s.key + ":warn:")) warnEntry = e;
    });
    if (warnEntry && log.lastIndexOf(s.key) < log.indexOf(warnEntry)) warnEntry = null;
    let status = "pending";
    if (seen) status = warnEntry ? "warn" : "done";
    else if (log.length > 0) status = "skipped";
    return { ...s, status, warn: warnEntry ? warnEntry.slice(s.key.length + 6) : null };
  });
}

export default function ImportProvenancePanel({ targetType, targetId, itemNames }) {
  const [prov, setProv] = useState(null);
  const [revisions, setRevisions] = useState(null);
  const [showRevisions, setShowRevisions] = useState(false);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    if (!isTauri || !targetId) return;
    let cancelled = false;
    (async () => {
      try {
        const [p, r] = await Promise.all([
          db.getImportProvenance(targetType, targetId),
          db.getImportRevisions(targetType, targetId),
        ]);
        if (!cancelled) {
          setProv(p);
          setRevisions(r);
          setLoaded(true);
        }
      } catch (e) {
        console.warn("[ImportProvenance] 加载失败:", e);
        if (!cancelled) setLoaded(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [targetType, targetId]);

  if (!loaded) return null;
  if (!prov) {
    return (
      <div className="text-muted-foreground py-2 text-[11px]">
        无导入溯源（该{targetType === "report" ? "报告" : "标准"}可能由早期版本导入，无任务日志）
      </div>
    );
  }

  const def = targetType === "report" ? RPT_STAGES : STD_STAGES;
  const stages = deriveFromLog(def, prov.stage_log);
  const confirmedSet = new Set(parseArr(prov.confirmed_stages).map((c) => c.stage));
  const revisionCount =
    (revisions?.item_revisions?.length || 0) + (revisions?.stage_confirms?.length || 0);

  return (
    <div className="grid gap-2">
      <div className="text-muted-foreground text-[10.5px]">
        来源：{prov.source_name || "—"}
        {prov.job_id ? ` · 任务 ${prov.job_id}` : ""}
      </div>
      {/* 阶段条 */}
      <div className="grid gap-1">
        {stages.map((s) => (
          <div key={s.key} className="flex items-center gap-2 text-[11px]">
            <span className={"stage-pipe-dot " + s.status}>{STAGE_ICON[s.status]}</span>
            <span className="min-w-0 flex-1 truncate">{s.label}</span>
            {s.status === "warn" && (
              <span className="text-muted-foreground flex-none text-[10px]">非致命跳过</span>
            )}
            {s.status === "done" &&
              !s.key.startsWith("done") &&
              (confirmedSet.has(s.key) ? (
                <span className="chip green flex-none text-[9px]">已确认</span>
              ) : (
                <span className="chip gray flex-none text-[9px]">未确认</span>
              ))}
          </div>
        ))}
      </div>
      {/* 修订历史 */}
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
          {showRevisions && <RevisionTimeline revisions={revisions} itemNames={itemNames} />}
        </div>
      )}
    </div>
  );
}
