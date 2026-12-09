import { useEffect, useState } from "react";
import { S, clauseByKey, stdExcerpt } from "../data";
import { clauseIdFromRef } from "../utils/checkpointRules";
import { clauseStatus, itemStatus, pairFrom, REQ_LABEL } from "../utils/status";
import { db, isTauri } from "../persistence";
import { convertFileSrc } from "@tauri-apps/api/core";
import PdfPage from "./PdfPage";
import MeasuredTable from "./MeasuredTable";
import LatexText from "./LatexText";
import ReviewControls from "./ReviewControls";

// 适用对象列表：超过 3 条时折叠，点击展开
function LimitsList({ limits }) {
  const [expanded, setExpanded] = useState(false);
  const visible = expanded ? limits : limits.slice(0, 3);
  const hidden = limits.length - 3;
  return (
    <div className="kv limits-list" style={{ marginTop: 4 }}>
      {visible.map((l, i) => (
        <div key={i} className="limits-item">
          · 适用对象：<b>{l.apply_to}</b>；判定：<b>{l.accept_criteria}</b>
        </div>
      ))}
      {hidden > 0 && (
        <button type="button" className="limits-toggle" onClick={() => setExpanded(!expanded)}>
          {expanded ? "收起" : `展开全部 ${limits.length} 条`}
        </button>
      )}
    </div>
  );
}

function StdEvidenceCard({ clauseKey, noPdf }) {
  const info = clauseByKey[clauseKey];
  if (!info) return <div className="empty-ev">未找到对应标准条款。</div>;
  const std = info.std;
  const c = info.clause;
  const st = clauseStatus(clauseKey);
  const lay = S.layout.standard_clause_bbox[clauseKey];
  const excerpt = stdExcerpt(clauseKey);

  return (
    <div className="ev-card">
      <h4>
        <span className="tag std">标准原文</span>
        {std.standard_no} · 第{c.clause_id}条 <LatexText text={c.title} />
        <span className={"badge " + c.requirement_type}>{REQ_LABEL[c.requirement_type]}</span>
      </h4>
      <div className="kv" style={{ fontSize: 11, color: "var(--muted)" }}>
        {std.standard_name}（{std.nature} · {std.version_status}）
      </div>
      <div className={"excerpt" + (st === "red" ? " hl-red" : st === "yellow" ? " hl-yellow" : "")}>
        {excerpt}
      </div>
      {c.trigger_condition && (
        <div className="kv">
          {"⚡"} 触发条件：<b>{c.trigger_condition}</b>
        </div>
      )}
      {c.test_requirement && c.test_requirement.limits && (
        <LimitsList limits={c.test_requirement.limits} />
      )}
      {c.test_requirement && (
        <div className="kv" style={{ marginTop: 4, color: "var(--muted)" }}>
          检测方法引用：{c.test_requirement.test_method_ref}
        </div>
      )}
      {noPdf ? null : (
        <PdfPage
          pdfPath={null}
          side="std"
          page={lay ? lay.page : c.source_page}
          bbox={lay ? lay.bbox : null}
          headText={std.standard_no}
          status={st}
        />
      )}
    </div>
  );
}

// 标准侧 PDF 版面快照（独立成列，置于四列网格最左）
function StdPdfPage({ clauseKey }) {
  const info = clauseByKey[clauseKey];
  const [pdfUrl, setPdfUrl] = useState(null);
  useEffect(() => {
    if (!info || !isTauri) return;
    let cancelled = false;
    db.getStandardPdfPath(info.std.standard_id)
      .then((r) => {
        if (!cancelled && r?.exists) setPdfUrl(convertFileSrc(r.path));
      })
      .catch((e) => {
        console.warn("[Trace] 标准 PDF 路径查询失败，原文预览不可用:", e);
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 有意依赖 standard_id 派生值：info 对象每次渲染可能重建，仅标准切换时才需重查 PDF 路径
  }, [info?.std?.standard_id]);
  if (!info) return null;
  const std = info.std;
  const c = info.clause;
  const st = clauseStatus(clauseKey);
  const lay = S.layout.standard_clause_bbox[clauseKey];
  return (
    <PdfPage
      pdfPath={pdfUrl}
      side="std"
      page={lay ? lay.page : c.source_page}
      bbox={lay ? lay.bbox : null}
      headText={std.standard_no}
      status={st}
    />
  );
}

function RepEvidenceCard({ itemId, noPdf, onOpenCheckpoint }) {
  if (!itemId) {
    return (
      <div className="empty-ev">
        <b>{"❌"} 报告全文未检索到对应检测记录</b>
        <br />
        系统对报告全部 {S.report.test_items.length}{" "}
        个检测项进行了语义检索（含别名库），未命中该标准条款。
        <br />
        <b>建议</b>：补充检测，或提供书面不适用声明及理由（direction: 标准→报告 查缺）。
      </div>
    );
  }
  const t = S.itemById[itemId];
  const st = itemStatus(itemId);
  const lay = S.layout.report_item_bbox[itemId];
  const chs = S.checksByItem[itemId] || [];
  const plans = S.plansByItem?.[itemId] || [];

  return (
    <div className="ev-card">
      <h4>
        <span className="tag rep">报告原文</span>
        {t.item_id} · {t.name}
        <span className={"chip " + st}>
          {t.item_conclusion}
          {st === "yellow" ? " · 临界" : ""}
        </span>
      </h4>
      <div className="kv">
        章节 <b>{t.section_ref}</b> · P.<b>{t.page_no}</b> · 方法：{t.test_method}
      </div>
      <MeasuredTable measuredValues={t.measured_values} tableData={t.table_data} />
      {plans.length > 0 && (
        <div className="checks">
          <div style={{ fontSize: 11, color: "var(--muted)", marginBottom: 3 }}>
            阶段② 检验方案设计：
          </div>
          {plans.map((p, pi) => (
            <div key={pi} style={{ fontSize: 10.5, marginBottom: 4 }}>
              <div>
                <span className="chip gray" title="方案置信度">
                  {p.plan_confidence}
                </span>{" "}
                数据画像：{p.data_profile.row_count} 行 · 单位{" "}
                {(p.data_profile.units || []).join("、") || "无"}
                {p.data_profile.missing?.length
                  ? ` · 缺失 ${p.data_profile.missing.join("、")}`
                  : ""}
              </div>
              {(p.checks || []).map((c) => (
                <div key={c.id} style={{ marginLeft: 8 }}>
                  · {c.id} [{c.executor === "code" ? "代码执行" : "LLM 执行"}] {c.limit_text}
                  {c.spec && (
                    <div style={{ color: "var(--muted)" }}>
                      spec：{c.spec.op}{" "}
                      {c.spec.op === "range" ? `${c.spec.min}~${c.spec.max}` : c.spec.value}
                      {c.spec.unit || ""} · {c.spec.scope}
                      {c.row_refs?.length ? ` · 参与 ${c.row_refs.length} 行` : ""}
                    </div>
                  )}
                </div>
              ))}
            </div>
          ))}
        </div>
      )}
      {chs.length > 0 && (
        <div className="checks" style={{ marginTop: 6 }}>
          <div style={{ fontSize: 11, color: "var(--muted)", marginBottom: 3 }}>
            阶段③ 实施检查（报告→标准）：
          </div>
          {chs.map((ch, i) => {
            const icon = ch.result === "pass" ? (ch.borderline ? "⚠" : "✔") : "❌";
            const cls = ch.result === "pass" ? (ch.borderline ? "warn" : "pass") : "fail";
            const measured =
              typeof ch.measured === "object"
                ? Object.entries(ch.measured)
                    .map(([k, v]) => k + "=" + v)
                    .join("，")
                : String(ch.measured);
            // v33: 执行器三态——zen（Rust 规则引擎/JDM 决策表）/ code（JS 确定性代码）/ llm
            const execMeta =
              ch.executor === "zen"
                ? {
                    label: "规则引擎",
                    title: "Zen 规则引擎（JDM 决策表，Rust 确定性求值，可复算审计）",
                    chip: "blue",
                  }
                : ch.executor === "code"
                  ? { label: "代码", title: "确定性代码执行（可复算审计）", chip: "gray" }
                  : { label: "LLM", title: "LLM 判定", chip: "gray" };
            // v33: computed 计算过程（派生量/分组/参与行数等，可审计）
            const computedStr =
              ch.computed && typeof ch.computed === "object"
                ? Object.entries(ch.computed)
                    .filter(([, v]) => v !== null && v !== undefined)
                    .map(([k, v]) => k + "=" + (typeof v === "object" ? JSON.stringify(v) : v))
                    .join("，")
                : "";
            return (
              <div key={i} className="check-row">
                <span className={"ic " + cls}>{icon}</span>
                <div>
                  <b>{ch.check_type}</b>
                  {ch.check_id && onOpenCheckpoint && (
                    <button
                      className="chip blue"
                      style={{ marginLeft: 4, cursor: "pointer" }}
                      title="在检查点面板中定位该检查点（标准→检查点目录）"
                      onClick={(e) => {
                        e.stopPropagation();
                        const std =
                          S.data.standard_side.standards.find((s) =>
                            String(ch.standard_ref || "").startsWith(s.standard_no)
                          ) || {};
                        if (!std.standard_no) return;
                        onOpenCheckpoint(
                          std.standard_no,
                          clauseIdFromRef(std.standard_no, ch.standard_ref),
                          ch.check_id
                        );
                      }}
                    >
                      {ch.check_id}
                    </button>
                  )}
                  {ch.executor && (
                    <span
                      className={"chip " + execMeta.chip}
                      title={execMeta.title}
                      style={{ marginLeft: 4 }}
                    >
                      {execMeta.label}
                    </span>
                  )}
                  {ch.plan_source && (
                    <span
                      className="chip blue"
                      title={
                        ch.plan_source === "template"
                          ? "预存模板（确定性）"
                          : ch.plan_source === "derived"
                            ? "条款推导（确定性）"
                            : ch.plan_source === "hybrid"
                              ? "模板+异常检测（混合）"
                              : "LLM 生成"
                      }
                      style={{ marginLeft: 4 }}
                    >
                      {ch.plan_source === "template"
                        ? "模板"
                        : ch.plan_source === "derived"
                          ? "推导"
                          : ch.plan_source === "hybrid"
                            ? "混合"
                            : "LLM方案"}
                    </span>
                  )}
                  ：实测 {measured}；限值 {ch.limit}
                  {computedStr && (
                    <div style={{ color: "var(--muted)", fontSize: 10.5 }}>计算：{computedStr}</div>
                  )}
                  {ch.note && (
                    <div style={{ color: "var(--yellow)", fontSize: 10.5 }}>{ch.note}</div>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
      {noPdf ? null : (
        <PdfPage
          pdfPath={null}
          side="rep"
          page={lay ? lay.page : t.page_no}
          bbox={lay ? lay.bbox : null}
          headText={S.report.report_no}
          status={st}
        />
      )}
    </div>
  );
}

// 报告侧 PDF 版面快照（独立成列，置于四列网格最右）
function RepPdfPage({ itemId }) {
  const [pdfUrl, setPdfUrl] = useState(null);
  const reportId = S.report?.report_id || S.report?.report_no;
  useEffect(() => {
    if (!reportId || !isTauri) return;
    let cancelled = false;
    db.getReportPdfPath(reportId)
      .then((r) => {
        if (!cancelled && r?.exists) setPdfUrl(convertFileSrc(r.path));
      })
      .catch((e) => {
        console.warn("[Trace] 报告 PDF 路径查询失败，原文预览不可用:", e);
      });
    return () => {
      cancelled = true;
    };
  }, [reportId]);
  if (!itemId) return null;
  const t = S.itemById[itemId];
  const st = itemStatus(itemId);
  const lay = S.layout.report_item_bbox[itemId];
  return (
    <PdfPage
      pdfPath={pdfUrl}
      side="rep"
      page={lay ? lay.page : t.page_no}
      bbox={lay ? lay.bbox : null}
      headText={S.report.report_no}
      status={st}
    />
  );
}

// 证据链内容（匹配元信息 + 标准/报告双卡）；标题与空态由外层 TraceDrawer 承载
export default function TraceSection({ selected, onOpenCheckpoint }) {
  if (!selected) return null;

  const pair = pairFrom(selected);

  // 映射元信息
  const m = pair.clauseKey ? S.mapByClause[pair.clauseKey] : null;
  let meta = null;
  if (m) {
    meta = (
      <div className="match-meta">
        <span className="chip gray">匹配方式：{m.match_type === "exact" ? "精确" : "语义"}</span>
        {m.match_evidence?.candidate_source && (
          <span
            className={"chip " + (m.match_evidence.candidate_source.concept ? "blue" : "gray")}
            title="候选来源：该检测项由哪几路召回（词=关键词 / 向=向量 / 概=概念中介）"
          >
            候选来源 词{m.match_evidence.candidate_source.keyword ? "✓" : "·"} 向
            {m.match_evidence.candidate_source.vector ? "✓" : "·"} 概
            {m.match_evidence.candidate_source.concept ? "✓" : "·"}
            {m.match_evidence.candidate_source.concept && "（概念中介）"}
          </span>
        )}
        {m.match_evidence?.applicability && (
          <span
            className={"chip " + (m.match_evidence.applicability !== "string" ? "blue" : "gray")}
            title="适用性来源：该条款如何过门控（字符串=基线 / 本体=仅本体概念树召回，字符串漏掉由概念树补回 / 本体+字符串=两路都命中）"
          >
            适用性{" "}
            {m.match_evidence.applicability === "ontology"
              ? "本体召回"
              : m.match_evidence.applicability === "both"
                ? "本体+字符串"
                : "字符串"}
          </span>
        )}
        <span className="chip gray">相似度 {m.similarity_score.toFixed(2)}</span>
        <span className={"chip " + (m.confidence === "high" ? "green" : "yellow")}>
          置信度 {m.confidence}
        </span>
        {m.match_evidence?.conflict && <span className="chip yellow">多条款命中同一项</span>}
        <span className="chip gray">{m.match_evidence.name_similarity}</span>
        <ReviewControls m={m} />
      </div>
    );
  }

  return (
    <>
      {meta}
      {/* 四列：标准 PDF | 标准原文 | 报告原文 | 报告 PDF */}
      <div className="trace-grid">
        {pair.clauseKey ? (
          <>
            <StdPdfPage clauseKey={pair.clauseKey} />
            <StdEvidenceCard clauseKey={pair.clauseKey} noPdf />
          </>
        ) : (
          <div className="empty-ev" style={{ gridColumn: "span 2" }}>
            该报告项未匹配到任何标准条款（可能为超范围/自创项目）。
          </div>
        )}
        <RepEvidenceCard itemId={pair.itemId} noPdf onOpenCheckpoint={onOpenCheckpoint} />
        {pair.itemId && <RepPdfPage itemId={pair.itemId} />}
      </div>
    </>
  );
}
