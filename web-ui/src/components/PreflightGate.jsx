// ============================================================================
// 预检门禁（Pre-flight Gate）：报告进入条款对齐前的规则前置层
// ----------------------------------------------------------------------------
// P1 规则（zen 引擎 JDM 决策表裁决）：
//   completeness  完整性校验（拦截）：样品名/标准号/检测值/签字缺失
//   format        格式校验（预警）：单位尾随空格、非数值
//   timeliness    标准时效性校验（拦截）：声明标准被替代/不在库
// 处置三态：block（拦截，阻断对齐）/ warn（预警）/ mark（标记不合格）。
// 挂载：报告详情头部（声明标准检查上方）+ 对齐发起前。
// ============================================================================
import { useEffect, useState, useCallback } from "react";
import { ShieldCheck, ShieldAlert, ShieldX, RefreshCw } from "lucide-react";
import { db, isTauri } from "../persistence";

const RULE_LABEL = {
  completeness: "完整性校验",
  format: "格式校验",
  timeliness: "标准时效性校验",
  consistency: "逻辑一致性校验",
  rounding: "数值修约校验",
  timelogic: "时间逻辑校验",
  delta: "差值检查",
};

const STATUS_STYLE = {
  block: { color: "var(--red)", bg: "var(--red-bg, rgba(239,68,68,.08))" },
  warn: { color: "var(--yellow)", bg: "var(--yellow-bg, rgba(234,179,8,.08))" },
  pass: { color: "var(--green)", bg: "var(--green-bg, rgba(34,197,94,.08))" },
  pending: { color: "var(--muted-foreground)", bg: "transparent" },
};

const STATUS_ICON = { block: ShieldX, warn: ShieldAlert, pass: ShieldCheck, pending: ShieldAlert };

/**
 * @param {object} report 报告对象（需 report_id）
 * @param {string} [pdfText] 报告 PDF 全文（用于签字识别；缺省则跳过签字特征）
 * @param {function} [onBlocked] 存在 block 时回调（对齐发起前拦截用）
 */
export default function PreflightGate({ report, pdfText, onBlocked }) {
  const [results, setResults] = useState(null);
  const [loading, setLoading] = useState(false);

  const run = useCallback(async () => {
    if (!report?.report_id || !isTauri) return;
    setLoading(true);
    try {
      // 签字识别：PDF 文本含签字/签章/审查/批准词
      const signatureOk = pdfText
        ? ["签字", "签章", "审查", "批准"].some((k) => pdfText.includes(k))
        : null;
      const rs = await db.runPreflight(report.report_id, signatureOk);
      setResults(rs || []);
      if (onBlocked) {
        const blocked = (rs || []).some((r) => r.status === "block");
        onBlocked(blocked, rs || []);
      }
    } catch (e) {
      console.warn("[preflight] 预检失败:", e);
      setResults([]);
    } finally {
      setLoading(false);
    }
  }, [report?.report_id, pdfText, onBlocked]);

  useEffect(() => {
    if (!report?.report_id || !isTauri) return;
    // 先读库（上次结果），无则跑一次
    (async () => {
      try {
        const cached = await db.listPreflightResults(report.report_id);
        if (cached?.length) {
          setResults(cached);
          if (onBlocked) {
            onBlocked(
              cached.some((r) => r.status === "block"),
              cached
            );
          }
        } else {
          run();
        }
      } catch (e) {
        console.warn("[preflight] 预检结果读取失败:", e);
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [report?.report_id]);

  if (!isTauri || !report?.report_id) return null;

  const blocked = results?.some((r) => r.status === "block");
  const warned = results?.some((r) => r.status === "warn");
  const overall = blocked ? "block" : warned ? "warn" : results?.length ? "pass" : "pending";
  // 全部通过时不占版面（门禁静默）；加载中/有异常/无结果时显示
  if (overall === "pass" && !loading) return null;
  const Icon = STATUS_ICON[overall];
  const style = STATUS_STYLE[overall];

  return (
    <div
      className="grid gap-1 rounded-md border px-2.5 py-1.5"
      style={{ borderColor: style.color, background: style.bg }}
    >
      <div className="flex items-center gap-2">
        <Icon size={14} style={{ color: style.color }} />
        <span className="text-xs font-medium" style={{ color: style.color }}>
          预检门禁 {results ? `· ${results.filter((r) => r.status !== "pass").length} 项异常` : ""}
        </span>
        {blocked && <span className="chip red text-[10px]">阻断对齐</span>}
        <span className="flex-1" />
        <button
          type="button"
          className="act-btn flex items-center gap-1 text-[11px]"
          onClick={run}
          disabled={loading}
          title="重新预检"
        >
          <RefreshCw size={11} className={loading ? "animate-spin" : ""} />
          重检
        </button>
      </div>
      {results?.map((r) => {
        const rs = STATUS_STYLE[r.status] || STATUS_STYLE.pending;
        return (
          <div key={r.rule} className="flex items-center gap-2 pl-5 text-xs" title={r.source}>
            <span style={{ color: rs.color }}>{r.status === "pass" ? "✓" : "⚠"}</span>
            <span className="text-foreground">{RULE_LABEL[r.rule] || r.rule}</span>
            <span className="text-muted-foreground flex-1 truncate">{r.detail}</span>
            {r.source && (
              <span className="text-muted-foreground/70 shrink-0 text-[10px]">{r.source}</span>
            )}
            {r.status === "block" && <span className="chip red text-[10px]">拦截</span>}
            {r.status === "warn" && <span className="chip yellow text-[10px]">预警</span>}
          </div>
        );
      })}
    </div>
  );
}
