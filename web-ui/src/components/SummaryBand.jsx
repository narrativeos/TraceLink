import { useState, useEffect } from "react";
import { S } from "../data";
import { checkDeclaredStandards } from "../utils/standardMatch";
import { resolveCategory } from "../utils/status";
import { capabilityText, capabilityTier, tierLabel, trustCeiling } from "../persistence/capability";
import { db } from "../persistence/db";

function LogicChip({ name, obj }) {
  const st = obj.status;
  const cls = st === "consistent" ? "ok" : st === "warning" ? "warn" : "";
  const icon = st === "consistent" ? "✓" : "⚠";
  return (
    <span className={"lchip " + cls} title={obj.note || ""}>
      {icon} {name}
    </span>
  );
}

export default function SummaryBand() {
  const sum = S.data.output.summary;
  const matrix = S.data.output.traffic_light_matrix;
  const lg = matrix.filter((e) => e.status === "green").length;
  const ly = matrix.filter((e) => e.status === "yellow").length;
  const lr = matrix.filter((e) => e.status === "red").length;
  const il =
    S.data.verification && S.data.verification.report_to_standard
      ? S.data.verification.report_to_standard.internal_logic
      : null; // DB 恢复的会话可能无此字段
  // 待确定指标占位：total 类初始化即有值；分子类需匹配 + 验证后确定（null/undefined → 「…」）
  const v = (x) => (x === null || x === undefined ? "…" : x);
  // 声明标准覆盖度：报告声明的标准 vs 本会话纳入的标准
  const sessionStds = S.data.standard_side.standards || [];
  const declaredCov =
    (S.report?.declared_standards || []).filter(Boolean).length > 0
      ? checkDeclaredStandards(S.report, sessionStds)
      : null;

  // WP-39 结论快照哈希链完整性校验：结论自上次落库后是否被改动（≠ 结论可复现，见 capability 复现性说明）
  const [integrity, setIntegrity] = useState(null);
  useEffect(() => {
    let cancelled = false;
    db.verifyIntegrity()
      .then((r) => {
        if (!cancelled && r) setIntegrity(r);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <div className="summary-band">
      <div className="banner">
        <span style={{ fontSize: 14, flex: "none" }}>{"⚠"}</span>
        <div className="banner-text">
          <b>整体结论：</b>
          {sum?.overall_conclusion ? sum.overall_conclusion : "待生成"}
        </div>
        <span className="chip red">需人工终审</span>
        {/* WP-06 能力档位：结论能当真到哪一步，由控制完成度算出，不可手填 */}
        <span className="chip gray" title={capabilityText(S.data)}>
          能力档位：{tierLabel(capabilityTier(S.data))}
        </span>
        {/* WP-39 结论快照哈希链 + WP-44 外部时间戳锚点：
            完整性 = 链连续 + 快照匹配 + 已锚定。无锚点 ⇒ 显式报「未锚定」（降级，不静默通过） */}
        {integrity &&
          (() => {
            const anchor = integrity.anchor;
            const isNotAnchored = anchor === "NotAnchored";
            const isMismatch = anchor && typeof anchor === "object" && "Mismatch" in anchor;
            const chainIntact =
              integrity.chain && typeof integrity.chain === "object" && "Intact" in integrity.chain;
            const dataIntact = chainIntact && (integrity.sessions || []).every((s) => s.matches);
            let cls, text, title;
            if (integrity.all_intact) {
              cls = "gray";
              text = "✓ 完整性";
              title =
                "结论自上次落库后未被改动，且链头已锚定外部时间戳（≠ 结论可复现，复现性见能力档位说明）";
            } else if (dataIntact && isNotAnchored) {
              cls = "yellow";
              text = "未锚定";
              title = "结论数据未被改动，但链头尚未锚定外部时间戳（降级：未锚定，不静默通过）";
            } else if (dataIntact && isMismatch) {
              cls = "red";
              text = "⚠ 锚点失配";
              title = anchor.Mismatch.reason;
            } else {
              cls = "red";
              text = "⚠ 完整性异常";
              title = "结论数据与快照不符，或快照链断裂 —— 请核查";
            }
            return (
              <span className={`chip ${cls}`} title={title}>
                {text}
              </span>
            );
          })()}
        {sum?.confidence != null && <span className="chip gray">置信度 {sum.confidence}</span>}
      </div>
      {/* 信任上限一句话常驻（R-I9）：它不属于任何档位，所以不放 tooltip，也不随档位升级消失 */}
      <div className="cap-ceiling">{trustCeiling()}</div>
      <div className="cards">
        <div className="card">
          <div className="k">关联标准</div>
          <div className="v">
            {v(sum?.standards_count)} <small>份</small>
          </div>
          {declaredCov && (
            <div className="v" style={{ fontSize: 11, fontWeight: 400, marginTop: 2 }}>
              声明 {declaredCov.matched.length}/
              {declaredCov.matched.length + declaredCov.missing.length} 覆盖
              {declaredCov.missing.length > 0 && (
                <span style={{ color: "var(--yellow)" }}> 缺 {declaredCov.missing.length}</span>
              )}
            </div>
          )}
        </div>
        <div className="card red">
          <div className="k">强制必检项</div>
          <div className="v">
            {v(sum?.mandatory_satisfied)} / {v(sum?.mandatory_total)}{" "}
            <small>缺失 {v(sum?.mandatory_missing)}</small>
          </div>
        </div>
        <div className="card yellow">
          <div className="k">条件触发项</div>
          <div className="v">
            {v(sum?.conditional_pending)} <small>待确认</small>
          </div>
        </div>
        <div className="card">
          <div className="k">可选项</div>
          <div className="v">
            {v(sum?.optional_covered)} / {v(sum?.optional_total)} <small>已覆盖</small>
          </div>
        </div>
        <div className="card green">
          <div className="k">红绿灯</div>
          <div className="v">
            <span style={{ color: "var(--green)" }}>{lg}</span>{" "}
            <span style={{ color: "var(--yellow)" }}>{ly}</span>{" "}
            <span style={{ color: "var(--red)" }}>{lr}</span>
          </div>
        </div>
      </div>
      {il && (
        <div className="logic-row">
          <span className="lchip">报告内部逻辑自洽：</span>
          <LogicChip name="结论 vs 数据" obj={il.conclusion_vs_data} />
          <LogicChip name="声明标准 vs 实际覆盖" obj={il.declared_vs_actual} />
          <LogicChip name="首页 vs 数据页" obj={il.front_vs_back} />
        </div>
      )}
      {/* 下一步行动：对齐完成后可操作项（缺失标准 / 缺数据 / 超标 / 临界） */}
      <ActionItems declaredCov={declaredCov} lr={lr} matrix={matrix} />
    </div>
  );
}

// 下一步行动：从对齐结果中提取可操作项
function ActionItems({ declaredCov, lr, matrix }) {
  const items = [];

  // 1. 缺失声明标准 → 建议导入
  if (declaredCov?.missing?.length) {
    items.push({
      level: "error",
      icon: "📥",
      text: `建议导入 ${declaredCov.missing.length} 份缺失标准：${declaredCov.missing.map((m) => m.declared).join("、")}`,
    });
  }

  // 2. 待核验项（无实测值）→ 建议重新导入报告
  const pendingCount = matrix.filter(
    (e) => e.status === "yellow" && resolveCategory(e) === "pending_verify"
  ).length;
  if (pendingCount > 0) {
    items.push({
      level: "warn",
      icon: "📋",
      text: `${pendingCount} 项检测缺少实测值（待核验），建议重新导入报告补充数据`,
    });
  }

  // 3. 超标/缺失项 → 需要关注
  if (lr > 0) {
    items.push({
      level: "error",
      icon: "🚨",
      text: `${lr} 项必检超标或缺失，需要关注`,
    });
  }

  // 4. 临界/待复核项 → 建议人工复核
  const reviewCount = matrix.filter(
    (e) => e.status === "yellow" && resolveCategory(e) !== "pending_verify"
  ).length;
  if (reviewCount > 0) {
    items.push({
      level: "warn",
      icon: "🔍",
      text: `${reviewCount} 项临界/待复核，建议人工确认`,
    });
  }

  if (items.length === 0) return null;

  return (
    <div className="logic-row" style={{ flexWrap: "wrap", gap: 6 }}>
      <span className="lchip">下一步：</span>
      {items.map((it, i) => (
        <span key={i} className={`lchip ${it.level === "error" ? "bad" : "warn"}`}>
          {it.icon} {it.text}
        </span>
      ))}
    </div>
  );
}
