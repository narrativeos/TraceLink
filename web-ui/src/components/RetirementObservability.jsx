import { useState, useEffect, useCallback } from "react";
import { db, isTauri } from "../persistence";

// ============================================================================
// 退役观测面板（P4c）
// ----------------------------------------------------------------------------
// 展示「新 vs 旧」双跑通道的比较统计，用于数据驱动地决定旧实现何时可删。
// 判据：连续 N≥5 个会话各自差异率 = 0（看逐会话，不看会被稀释的全局均值）。
// 数据源：scope_diff_log（v42/v43），含全量比较行。
// ============================================================================

// 退役判据所需的零差异会话数
const NEEDED_CLEAN_SESSIONS = 5;

const pct = (r) => `${((r || 0) * 100).toFixed(1)}%`;

function DiffTrack({
  title,
  desc,
  statsCmd,
  listCmd,
  labelOf,
  leftOf,
  rightOf,
  leftDetail,
  rightDetail,
}) {
  const [stats, setStats] = useState(null);
  const [diffs, setDiffs] = useState([]);
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);

  const load = useCallback(async () => {
    if (!isTauri) return;
    setLoading(true);
    try {
      const [s, d] = await Promise.all([
        db.invoke(statsCmd, {}).catch(() => null),
        db.invoke(listCmd, { onlyDiffs: true, limit: 30 }).catch(() => []),
      ]);
      setStats(s);
      setDiffs(Array.isArray(d) ? d : []);
    } finally {
      setLoading(false);
    }
  }, [statsCmd, listCmd]);

  useEffect(() => {
    load();
  }, [load]);

  if (!isTauri) return null;

  const clean = stats?.clean_sessions ?? 0;
  const ready = clean >= NEEDED_CLEAN_SESSIONS;
  const total = stats?.total ?? 0;

  return (
    <div className="grid gap-1.5 border-t pt-2">
      <div className="flex items-baseline justify-between gap-2">
        <span className="text-foreground text-xs">{title}</span>
        <button
          type="button"
          className="shrink-0 text-[11px] text-blue-600 hover:underline"
          onClick={() => {
            setOpen(!open);
            if (!open) load();
          }}
        >
          {loading ? "读取中…" : open ? "收起" : "展开"}
        </button>
      </div>
      <div className="text-muted-foreground text-[11px]">{desc}</div>
      <div className="text-[11px]">
        {total === 0 ? (
          <span className="text-muted-foreground">
            尚无比较数据 —— 需运行真实会话（dual 模式）后累积。
          </span>
        ) : (
          <>
            <span className="text-muted-foreground">
              比较 {total} 次 / 差异 {stats.diff_count} 次（{pct(stats.diff_rate)}）/ 会话{" "}
              {stats.sessions} 个{stats.abstained ? ` / 本体弃权 ${stats.abstained}` : ""}
            </span>
            <span className={ready ? "ml-2 text-green-600" : "ml-2 text-amber-600"}>
              {ready
                ? `零差异会话 ${clean} 个 ≥ ${NEEDED_CLEAN_SESSIONS}：达标，可评估退役`
                : `零差异会话 ${clean}/${NEEDED_CLEAN_SESSIONS}：观察中`}
            </span>
          </>
        )}
      </div>
      {open && (
        <div className="bg-muted/30 grid max-h-40 gap-1.5 overflow-auto rounded border p-2">
          {diffs.length === 0 ? (
            <div className="text-muted-foreground text-[11px]">
              暂无差异记录 —— 两侧判定一致（或尚未运行）。
            </div>
          ) : (
            diffs.map((d) => (
              <div key={d.id} className="text-[11px] leading-snug">
                <span className="text-muted-foreground">{d.created_at}</span> <b>{labelOf(d)}</b>：
                <span className="text-blue-600"> {leftOf(d)}</span>
                {" / "}
                <span className="text-amber-600">{rightOf(d)}</span>
                {(leftDetail?.(d) || rightDetail?.(d)) && (
                  <div className="text-muted-foreground">
                    {leftDetail?.(d) && <div>新：{leftDetail(d)}</div>}
                    {rightDetail?.(d) && <div>旧：{rightDetail(d)}</div>}
                  </div>
                )}
              </div>
            ))
          )}
        </div>
      )}
    </div>
  );
}

export default function RetirementObservability() {
  if (!isTauri) return null;
  return (
    <div className="grid gap-2 rounded-md border p-3">
      <div className="text-foreground text-xs font-medium">退役观测（双跑差异率）</div>
      <div className="text-muted-foreground text-[11px]">
        记录「新实现 vs 旧实现」的逐次判定比较。旧路径在差异率归零且样本足够前保持在线，行为不变。
      </div>

      <DiffTrack
        title="标准适用性：本体门控 vs 硬编码 scope_metadata"
        desc="退役对象：utils/standardApplicability.js 设备词表/电压解析（数据源 scope_diff_log）"
        statsCmd="scope_diff_stats"
        listCmd="list_scope_diff_log"
        labelOf={(d) => d.standard_no || d.standard_id}
        leftOf={(d) => `ontology=${d.ontology_verdict}`}
        rightOf={(d) => `hardcoded=${d.hardcoded_verdict}`}
        leftDetail={(d) => d.ontology_detail}
        rightDetail={(d) => d.hardcoded_detail}
      />
    </div>
  );
}
