// ============================================================================
// 对齐工作台（五列行对齐）：标准 | 检验项 | 检验结果 | 待检项 | 报告
// 统一行模型：每行 = 一个 matrix entry，五列水平对齐
// ============================================================================
import { useState, useEffect } from "react";
import { S, no2id, SESSION_STATUS } from "../data";
import { db, isTauri } from "../persistence";
import { itemStatus, REQ_LABEL, COLOR } from "../utils/status";
import { classifyStandardSources, STD_SOURCE_LABEL } from "../utils/standardMatch";
import { sortMatrixRows } from "../utils/clauseOrder";
import LatexText from "./LatexText";
import MeasuredTable from "./MeasuredTable";
import ReviewPanel from "./ReviewPanel";
import MatrixProgress from "./MatrixProgress";
import MatchQualityPanel from "./MatchQualityPanel";

// 阶段 D（UI 重设计 §5.3）：对齐阶段状态机（与 Rust checkpoint phase 同口径）
const PHASE_STEPS = [
  { key: "matching", label: "匹配" },
  { key: "match_confirmed", label: "确认" },
  { key: "verifying", label: "检验" },
  { key: "done", label: "完成" },
];
const PHASE_ORDER = { matching: 0, match_confirmed: 1, verifying: 2, done: 3 };

const SOURCE_MODES = ["declared", "recommended", "selected"];
const SOURCE_CHIP = { declared: "blue", recommended: "gray", selected: "green" };

export default function AlignmentWorkspace({
  filterMode,
  onFilterMode,
  selected,
  onSelectClause,
  onSelectItem,
  session,
  progressInCurrentSession,
  onResume,
  resumingId,
  // 阶段 D：待确认会话「继续检验」（打开匹配确认视图）
  onContinueVerify,
}) {
  const [density, setDensity] = useState("normal"); // compact | normal | wide
  // 阶段 D：对齐阶段（打开会话时从检查点读取；驱动阶段条 + 待确认横幅）
  // 依赖会话状态：检验完成（awaiting_confirm → completed）后重读 phase（→ done）
  const [phase, setPhase] = useState(null);
  const sessionStatus = S.data?.alignment_session?.status;
  useEffect(() => {
    setPhase(null);
    if (!isTauri || !session) return;
    let cancelled = false;
    db.getAlignmentPhase(session)
      .then((p) => {
        if (!cancelled && p) setPhase(p.phase || null);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [session, sessionStatus]);
  const awaitingConfirm =
    phase === "match_confirmed" &&
    S.data?.alignment_session?.status === SESSION_STATUS.AWAITING_CONFIRM;

  const standards = S.data.standard_side.standards;
  const sources = classifyStandardSources(S.report, standards);
  const isSourceMode = SOURCE_MODES.includes(filterMode);

  const matrixRows = sortMatrixRows(S.data.output.traffic_light_matrix || [], standards);

  // 构建统一行模型：每行 = 一个 matrix entry
  const unifiedRows = matrixRows.map((e) => {
    const m = e.item.match(/\(([^)]+)\)\s*$/);
    const clauseId = m ? m[1] : null;
    const sid = no2id[e.standard];
    const key = sid ? sid + "#" + clauseId : "";
    const std = standards.find((s) => s.standard_id === sid);
    const clause = std?.clauses?.find((c) => c.clause_id === clauseId);
    const testReq = clause?.test_requirement;
    const status = e.status;
    const reason = e.reason;
    const mapping = session?.mapByClause?.[key];
    const itemId = mapping?.report_ref?.item_id;
    const testItem = itemId ? S.report.test_items.find((t) => t.item_id === itemId) : null;
    const reportRef = testItem
      ? { section: testItem.section_ref, page: testItem.page_no, method: testItem.test_method }
      : null;
    return { key, std, clause, testReq, status, reason, testItem, reportRef, raw: e };
  });

  // 筛选
  const filteredRows = unifiedRows.filter((row) => {
    if (isSourceMode) {
      if (!row.std || sources[row.std.standard_id] !== filterMode) return false;
    }
    if (filterMode === "issues") {
      return row.status === "red" || row.status === "yellow";
    }
    return true;
  });

  const isRowSelected = (row) => {
    if (selected?.kind === "clause" && selected.key === row.key) return true;
    if (selected?.kind === "item" && row.testItem?.item_id === selected.id) return true;
    return false;
  };

  return (
    <div className="unified-workspace" data-density={density}>
      <div className="unified-header">
        <div className="filter-btn">
          <span
            className={"fbtn" + (filterMode === "all" ? " on" : "")}
            onClick={() => onFilterMode("all")}
          >
            全部
          </span>
          <span
            className={"fbtn" + (filterMode === "declared" ? " on" : "")}
            onClick={() => onFilterMode("declared")}
          >
            声明
          </span>
          <span
            className={"fbtn" + (filterMode === "recommended" ? " on" : "")}
            onClick={() => onFilterMode("recommended")}
          >
            推荐
          </span>
          <span
            className={"fbtn" + (filterMode === "selected" ? " on" : "")}
            onClick={() => onFilterMode("selected")}
          >
            自选
          </span>
          <span
            className={"fbtn" + (filterMode === "issues" ? " on" : "")}
            onClick={() => onFilterMode("issues")}
          >
            问题项
          </span>
        </div>
        <div className="density-toggle">
          <span
            className={"fbtn" + (density === "compact" ? " on" : "")}
            onClick={() => setDensity("compact")}
            title="紧凑"
          >
            紧凑
          </span>
          <span
            className={"fbtn" + (density === "normal" ? " on" : "")}
            onClick={() => setDensity("normal")}
            title="标准"
          >
            标准
          </span>
          <span
            className={"fbtn" + (density === "wide" ? " on" : "")}
            onClick={() => setDensity("wide")}
            title="宽"
          >
            宽
          </span>
        </div>
        {/* 阶段 D：对齐阶段条（匹配 → 确认 → 检验 → 完成，取自检查点 phase） */}
        {phase && (
          <div className="phase-bar" title="对齐阶段（匹配完成后需人工确认，再执行检验）">
            {PHASE_STEPS.map((s, i) => {
              const cur = PHASE_ORDER[phase] ?? 0;
              const state = i < cur ? "done" : i === cur ? "cur" : "todo";
              return (
                <span key={s.key} className={"phase-step " + state}>
                  {i > 0 && <span className="phase-sep">→</span>}
                  {s.label}
                </span>
              );
            })}
          </div>
        )}
        <div className="legend">
          <span>
            <i style={{ borderColor: COLOR.green }} />
            符合
          </span>
          <span>
            <i style={{ borderColor: COLOR.yellow }} />
            临界
          </span>
          <span>
            <i style={{ borderColor: COLOR.red }} />
            缺失/超标
          </span>
          <span>
            <i style={{ borderColor: COLOR.gray }} />
            未触发
          </span>
        </div>
        {/* 阶段 D：待确认横幅（匹配完成、等人工确认后继续检验） */}
        {awaitingConfirm && onContinueVerify && (
          <div className="alert amber" style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span>
              匹配已完成，等待确认映射结果。确认后开始检测项目检验（检验结果在确认前不生效）。
            </span>
            <button className="btn-review confirm" onClick={() => onContinueVerify(session)}>
              继续检验
            </button>
          </div>
        )}
        {session && (
          <MatrixProgress
            status={S.data?.alignment_session?.status}
            qualityWarning={S.data?.alignment_session?.quality_warning}
            mine={!!progressInCurrentSession}
            onResume={onResume}
            resuming={resumingId === session}
          />
        )}
        {/* P1-3：向量召回降级提示（concept 向量为空 → 向量路不可用） */}
        {session && (S.data?.alignment_session?.degraded_paths || []).includes("vector") && (
          <div className="alert amber" style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span>
              本次未启用向量召回（概念向量为空），匹配退化为关键词 +
              概念路，质量可能下降。建议生成概念向量后重新对齐。
            </span>
          </div>
        )}
      </div>

      {/* 匹配质量概览：独立细带（覆盖率 | 匹配质量），横向铺开便于阅读 */}
      {session && (
        <MatchQualityPanel
          mappings={S.data?.mapping_layer?.mappings}
          unmatched={S.data?.mapping_layer?.unmatched}
        />
      )}

      <div className="unified-col-headers">
        <div>
          ① 标准 <span className="hint">要求原文</span>
        </div>
        <div>
          ② 检验项 <span className="hint">检验要求</span>
        </div>
        <div>
          ③ 结果 <span className="hint">判定</span>
        </div>
        <div>
          ④ 待检项 <span className="hint">实检什么</span>
        </div>
        <div>
          ⑤ 报告 <span className="hint">原文/元数据</span>
        </div>
      </div>

      <div className="unified-rows">
        {filteredRows.map((row) => {
          const isSel = isRowSelected(row);
          const st = row.status;
          return (
            <div
              key={row.key + (row.testItem?.item_id || "")}
              className={"unified-row" + (isSel ? " selected" : "")}
              data-status={st}
              onClick={() => row.key && onSelectClause(row.key)}
            >
              <div className="cell cell-std">
                {row.std ? (
                  <>
                    <div className="row-std">
                      <span className={"dot " + st} data-anchor={"clause:" + row.key} />
                      {row.std.standard_no}
                      {row.std.standard_version ? " " + row.std.standard_version : ""}
                      {sources[row.std.standard_id] && (
                        <span className={"chip " + SOURCE_CHIP[sources[row.std.standard_id]]}>
                          {STD_SOURCE_LABEL[sources[row.std.standard_id]]}
                        </span>
                      )}
                    </div>
                    {row.clause && (
                      <div className="row-clause">
                        <b>{row.clause.clause_id}</b> {row.clause.title}
                      </div>
                    )}
                    {row.clause?.text && (
                      <div className="row-text">
                        <LatexText text={row.clause.text} />
                      </div>
                    )}
                  </>
                ) : (
                  <span className="muted">—</span>
                )}
              </div>
              <div className="cell cell-req">
                {row.testReq ? (
                  <>
                    <div className="row-req-label">
                      <span className={"chip " + (row.testReq.requirement_type || "recommended")}>
                        {REQ_LABEL[row.testReq.requirement_type] || row.testReq.requirement_type}
                      </span>
                    </div>
                    {row.testReq.description && (
                      <div className="row-text">
                        <LatexText text={row.testReq.description} />
                      </div>
                    )}
                    {Array.isArray(row.testReq.limits) && row.testReq.limits.length > 0 && (
                      <div className="row-limits">
                        {row.testReq.limits.slice(0, 4).map((l, i) => (
                          <span key={i} className="limit-chip">
                            {l.type || ""} {l.max_pct ? `≤${l.max_pct}%` : ""}
                          </span>
                        ))}
                        {row.testReq.limits.length > 4 && (
                          <span className="limit-chip-more">
                            +{row.testReq.limits.length - 4}
                            <span className="limit-chip-popover">
                              {row.testReq.limits.slice(4).map((l, i) => (
                                <span key={i} className="limit-chip">
                                  {l.type || ""} {l.max_pct ? `≤${l.max_pct}%` : ""}
                                </span>
                              ))}
                            </span>
                          </span>
                        )}
                      </div>
                    )}
                  </>
                ) : (
                  <span className="muted">—</span>
                )}
              </div>
              <div className="cell cell-status">
                <span className={"chip " + st} data-anchor={"matrix:" + row.key}>
                  {st === "green"
                    ? "通过"
                    : st === "yellow"
                      ? "临界"
                      : st === "red"
                        ? "不通过"
                        : "未触发"}
                </span>
                {row.reason && <div className="row-reason">{row.reason}</div>}
              </div>
              <div className="cell cell-item">
                {row.testItem ? (
                  <div
                    className="row-item"
                    onClick={(ev) => {
                      ev.stopPropagation();
                      onSelectItem(row.testItem.item_id);
                    }}
                  >
                    <div className="row-item-id">
                      <span
                        className={"dot " + itemStatus(row.testItem.item_id)}
                        data-anchor={"item:" + row.testItem.item_id}
                      />
                      {row.testItem.item_id} · {row.testItem.name}
                    </div>
                    <span className={"chip " + itemStatus(row.testItem.item_id)}>
                      {row.testItem.item_conclusion}
                    </span>
                    <MeasuredTable
                      measuredValues={row.testItem.measured_values}
                      tableData={row.testItem.table_data}
                    />
                  </div>
                ) : (
                  <span className="muted">—</span>
                )}
              </div>
              <div className="cell cell-report">
                {row.reportRef ? (
                  <div className="row-report">
                    <div className="row-report-ref">
                      §{row.reportRef.section} · P.{row.reportRef.page}
                    </div>
                    {row.reportRef.method && (
                      <div className="row-report-method">{row.reportRef.method}</div>
                    )}
                  </div>
                ) : (
                  <span className="muted">—</span>
                )}
              </div>
            </div>
          );
        })}
      </div>

      <div className="unified-footer">
        <ReviewPanel session={session} onSelectClause={onSelectClause} />
        {(() => {
          const gates = S.data.mapping_layer.unmatched?.chapter_gates || [];
          if (!gates.length) return null;
          const stdNo = (id) =>
            (S.data.standard_side.standards.find((s) => s.standard_id === id) || {}).standard_no ||
            id;
          return (
            <div className="section" style={{ marginBottom: 8 }}>
              <div style={{ fontSize: 11, color: "var(--muted)", margin: "0 2px 4px" }}>
                章节门控审计：<b>{gates.length}</b>
              </div>
              {gates.map((g, i) => (
                <div key={i} className="matrix-row" style={{ fontSize: 11 }}>
                  <span className="m-std">{stdNo(g.standard_id)}</span>
                  <span>第{g.chapter_id}章</span>
                  <span className={"chip " + (g.verdict === "applies" ? "green" : "gray")}>
                    {g.verdict === "applies" ? "翻案" : "排除"}
                  </span>
                </div>
              ))}
            </div>
          );
        })()}
        <div style={{ fontSize: 11, color: "var(--muted)", margin: "4px 2px" }}>
          未匹配条款：
          <b>
            {(S.data.mapping_layer.unmatched?.standard_clauses_without_match || []).length ||
              "0 · 无"}
          </b>
          {" · "}未匹配报告项：
          <b>
            {(S.data.mapping_layer.unmatched?.report_items_without_match || []).length || "0 · 无"}
          </b>
        </div>
      </div>
    </div>
  );
}
