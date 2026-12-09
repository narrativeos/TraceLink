// ============================================================================
// 打印报告各 Section 组件（从 PrintReport.jsx 提取）
// ============================================================================
import { S, clauseByKey, no2id, SESSION_STATUS, SESSION_STATUS_LABEL } from "../data";
import { COLOR, REQ_LABEL, itemStatus } from "../utils/status";
import { classifyStandardSources, STD_SOURCE_LABEL } from "../utils/standardMatch";
import { formatLocalTime } from "../utils/time";
import { compareClauseIds, sortMatrixRows, deriveChapterId } from "../utils/clauseOrder";
import { pivotTable } from "../utils/tablePivot";
import { APP_VERSION } from "../utils/version";
import { attributionText } from "../persistence/attribution";
import { capabilityText } from "../persistence/capability";
import LatexText from "./LatexText";

const CLAUSE_STATUS_LABEL = {
  green: "合规",
  yellow: "临界/待复核",
  red: "缺失/超标",
  gray: "未触发/待确认",
};
const ITEM_STATUS_LABEL = { green: "通过", yellow: "临界", red: "不通过", gray: "未校验" };

const v = (x) => (x === null || x === undefined ? "—" : x);

// 状态单元格：色点 + 文字
function StatusCell({ st, label }) {
  const c = COLOR[st] || COLOR.gray;
  return (
    <span className="pr-status">
      <i style={{ background: c }} />
      <b style={{ color: c }}>{label || CLAUSE_STATUS_LABEL[st] || "待对齐"}</b>
    </span>
  );
}

// 矩阵行 → 条款 key（与 data/index.js 同规则：item 以 "(条款号)" 结尾）
function matrixKey(e) {
  const sid = no2id[e.standard];
  const m = e.item.match(/\(([^)]+)\)\s*$/);
  return sid && m ? sid + "#" + m[1] : "";
}

// ---------- 报告头 ----------
export function ReportHeader() {
  const s = S.data.alignment_session;
  const r = S.report;
  return (
    <div className="pr-head" data-pb-avoid>
      <h1>标准-报告对齐检验报告</h1>
      <div className="pr-sub">TraceLink · 标准-报告双向对齐 · 引擎 {s.engine_version}</div>
      {/* WP-05 结论归因：纸质记录离开软件后，这是唯一说明「谁产出的、能否复现」的地方 */}
      <div className="pr-sub">{attributionText(S.data)}</div>
      {/* WP-06 能力档位 + 信任上限：纸质记录离开软件后，这也是唯一说明「能当真到哪一步」的地方 */}
      <div className="pr-notice">{capabilityText(S.data)}</div>
      <table className="pr-meta">
        <tbody>
          <tr>
            <td>报告编号</td>
            <td>{r.report_no}</td>
            <td>产品名称</td>
            <td>{r.product_name}</td>
          </tr>
          <tr>
            <td>产品型号</td>
            <td>{r.product_model}</td>
            <td>电压等级</td>
            <td>{v(r.voltage_class)}</td>
          </tr>
          <tr>
            <td>会话 ID</td>
            <td>{s.alignment_id}</td>
            <td>生成时间</td>
            <td>{formatLocalTime(s.created_at, { withYear: true }) || "—"}</td>
          </tr>
          <tr>
            <td>关联标准</td>
            <td>{s.standard_ids.length} 份</td>
            <td>对齐状态</td>
            <td>{SESSION_STATUS_LABEL[s.status] || s.status || "—"}</td>
          </tr>
        </tbody>
      </table>
    </div>
  );
}

// ---------- 整体结论 + 关键指标 + 内部逻辑 ----------
function LogicChip({ name, obj }) {
  if (!obj) return null;
  const cls = obj.status === "consistent" ? "ok" : obj.status === "warning" ? "warn" : "bad";
  const icon = obj.status === "consistent" ? "✓" : obj.status === "warning" ? "⚠" : "✗";
  return (
    <span className={"pr-lchip " + cls}>
      {icon} {name}
      {obj.note ? <small>（{obj.note}）</small> : null}
    </span>
  );
}

export function SummarySection() {
  const sum = S.data.output.summary;
  const matrix = S.data.output.traffic_light_matrix || [];
  const lg = matrix.filter((e) => e.status === "green").length;
  const ly = matrix.filter((e) => e.status === "yellow").length;
  const lr = matrix.filter((e) => e.status === "red").length;
  const il = S.data.verification?.report_to_standard?.internal_logic;
  return (
    <>
      <div className={"pr-banner" + (sum?.overall_conclusion ? "" : " pending")} data-pb-avoid>
        <b>整体结论：</b>
        {sum?.overall_conclusion || "待生成（对齐流水线未完成）"}
        {sum?.confidence != null && <span className="pr-chip">置信度 {sum.confidence}</span>}
        {sum?.overall_conclusion && <span className="pr-chip red">需人工终审</span>}
      </div>
      <div className="pr-stats" data-pb-avoid>
        <div className="pr-stat">
          <div className="k">关联标准</div>
          <div className="v">
            {v(sum?.standards_count)} <small>份</small>
          </div>
        </div>
        <div className="pr-stat red">
          <div className="k">强制必检项</div>
          <div className="v">
            {v(sum?.mandatory_satisfied)} / {v(sum?.mandatory_total)}
            <small>缺失 {v(sum?.mandatory_missing)}</small>
          </div>
        </div>
        <div className="pr-stat yellow">
          <div className="k">条件触发项</div>
          <div className="v">
            {v(sum?.conditional_pending)}
            <small>待确认</small>
          </div>
        </div>
        <div className="pr-stat">
          <div className="k">可选项</div>
          <div className="v">
            {v(sum?.optional_covered)} / {v(sum?.optional_total)}
            <small>已覆盖</small>
          </div>
        </div>
        <div className="pr-stat green">
          <div className="k">红绿灯</div>
          <div className="v">
            <span className="pr-traffic">
              <i style={{ background: COLOR.green }} />
              {lg}
            </span>
            <span className="pr-traffic">
              <i style={{ background: COLOR.yellow }} />
              {ly}
            </span>
            <span className="pr-traffic">
              <i style={{ background: COLOR.red }} />
              {lr}
            </span>
          </div>
          <div className="s">合规 / 临界 / 缺失</div>
        </div>
      </div>
      {il && (
        <div className="pr-logic" data-pb-avoid>
          <span className="k">报告内部逻辑自洽：</span>
          <LogicChip name="结论 vs 数据" obj={il.conclusion_vs_data} />
          <LogicChip name="声明标准 vs 实际覆盖" obj={il.declared_vs_actual} />
          <LogicChip name="首页 vs 数据页" obj={il.front_vs_back} />
        </div>
      )}
    </>
  );
}

// ---------- 章节覆盖摘要（v18）：按 (标准, 章) 分组统计红绿灯 ----------
export function ChapterCoverageSection() {
  const matrix = S.data.output.traffic_light_matrix || [];
  const standards = S.data.standard_side.standards || [];
  if (!matrix.length) return null;
  // 按 (标准, 章) 分组
  const chMap = {};
  for (const e of matrix) {
    const m = e.item.match(/\(([^)]+)\)\s*$/);
    // v19: CH:<章号> 是章节级虚拟条款
    const rawId = m ? m[1] : null;
    const ch = rawId?.startsWith("CH:") ? rawId.slice(3) : rawId ? deriveChapterId(rawId) : null;
    const key = e.standard + "#" + (ch || "前置/附录");
    if (!chMap[key])
      chMap[key] = {
        standard: e.standard,
        chapter: ch || "前置/附录",
        green: 0,
        yellow: 0,
        red: 0,
        gray: 0,
      };
    chMap[key][e.status] = (chMap[key][e.status] || 0) + 1;
  }
  // 章节标题映射
  const chTitles = {};
  for (const s of standards) {
    for (const c of s.clauses || []) {
      const ch = deriveChapterId(c.clause_id);
      if (ch && c.chapter_title && !chTitles[s.standard_no + "#" + ch])
        chTitles[s.standard_no + "#" + ch] = c.chapter_title;
    }
  }
  const rows = Object.values(chMap).sort(
    (a, b) =>
      a.standard.localeCompare(b.standard) ||
      (a.chapter || "999").localeCompare(b.chapter || "999", undefined, { numeric: true })
  );
  if (!rows.length) return null;
  return (
    <section>
      <h2 className="pr-sec" data-pb-before>
        章节覆盖摘要
      </h2>
      <div className="pr-sec-body">
        <table className="pr-table">
          <thead data-pb-before>
            <tr>
              <th>标准</th>
              <th>章节</th>
              <th className="w-st">绿</th>
              <th className="w-st">黄</th>
              <th className="w-st">红</th>
              <th className="w-st">灰</th>
              <th className="w-req">覆盖率</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r, i) => {
              const total = r.green + r.yellow + r.red + r.gray;
              const covered = r.green + r.yellow;
              const rate = total ? Math.round((covered / total) * 100) : 0;
              const title = chTitles[r.standard + "#" + r.chapter] || "";
              return (
                <tr key={i} data-pb-avoid>
                  <td>{r.standard}</td>
                  <td>
                    {r.chapter === "前置/附录"
                      ? "前置 / 附录"
                      : title
                        ? `第${r.chapter}章 ${title}`
                        : `第${r.chapter}章`}
                  </td>
                  <td>{r.green || "—"}</td>
                  <td>{r.yellow || "—"}</td>
                  <td>{r.red || "—"}</td>
                  <td>{r.gray || "—"}</td>
                  <td>{rate}%</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}

// ---------- 一、问题项汇总（红优先，再黄） ----------
export function IssuesSection() {
  const matrix = S.data.output.traffic_light_matrix || [];
  const rank = { red: 0, yellow: 1 };
  // 先按条款自然序排（稳定排序），再按严重度排 → 同级问题按条款顺序出现，便于逐条核对
  const issues = sortMatrixRows(
    matrix.filter((e) => rank[e.status] !== undefined),
    S.data.standard_side.standards
  ).sort((a, b) => rank[a.status] - rank[b.status]);
  return (
    <section>
      <h2 className="pr-sec" data-pb-before>
        一、问题项汇总（{issues.length}）
      </h2>
      {issues.length ? (
        <div className="pr-sec-body">
          <table className="pr-table">
            <thead data-pb-before>
              <tr>
                <th className="w-idx">序号</th>
                <th>标准条款</th>
                <th className="w-req">性质</th>
                <th className="w-st">状态</th>
                <th>问题说明</th>
                <th className="w-item">对应报告项</th>
              </tr>
            </thead>
            <tbody>
              {issues.map((e, i) => {
                const key = matrixKey(e);
                const mp = key ? S.mapByClause[key] : null;
                const item = mp ? S.itemById[mp.report_ref.item_id] : null;
                return (
                  <tr key={i} data-pb-avoid className={"pr-row-" + e.status}>
                    <td>{i + 1}</td>
                    <td>
                      {e.standard} {e.item}
                    </td>
                    <td>{REQ_LABEL[e.requirement_type]}</td>
                    <td>
                      <StatusCell st={e.status} />
                    </td>
                    <td>{e.reason}</td>
                    <td>
                      {item ? (
                        item.item_id + " " + item.name
                      ) : (
                        <b style={{ color: COLOR.red }}>未覆盖</b>
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="pr-empty">无问题项（无红/黄状态条款）</div>
      )}
    </section>
  );
}

// ---------- 二、标准条款列举（按标准分组） ----------
export function StandardsSection() {
  const standards = S.data.standard_side.standards || [];
  const sources = classifyStandardSources(S.report, standards);
  return (
    <section>
      <h2 className="pr-sec" data-pb-before>
        二、标准条款列举（{standards.length} 份标准）
      </h2>
      {standards.map((std) => {
        const src = sources[std.standard_id];
        // 条款按自然序排列（DB 存储序不保证有序：前置合成 ID / 附录 / 去重后缀交错）
        const clauses = [...(std.clauses || [])].sort((a, b) =>
          compareClauseIds(a.clause_id, b.clause_id)
        );
        return (
          <div key={std.standard_id} className="pr-sec-body">
            <div className="pr-std-head" data-pb-avoid>
              <b>{std.standard_no}</b>
              {std.nature === "强制性" && <span className="pr-mand">强制性</span>}
              <span className="pr-std-name">{std.standard_name}</span>
              <span className="pr-chip">{STD_SOURCE_LABEL[src]}</span>
              <span className="pr-std-cnt">{clauses.length} 条</span>
            </div>
            <table className="pr-table">
              <thead data-pb-before>
                <tr>
                  <th className="w-clause">条款</th>
                  <th>标题</th>
                  <th className="w-req">性质</th>
                  <th className="w-st">状态</th>
                  <th>检测项 / 触发条件</th>
                  <th>对齐结论</th>
                  <th className="w-item">对应报告项</th>
                </tr>
              </thead>
              <tbody>
                {clauses.map((c) => {
                  const key = std.standard_id + "#" + c.clause_id;
                  const me = S.matrixByKey[key];
                  const st = me ? me.status : null;
                  const mp = S.mapByClause[key];
                  const item = mp ? S.itemById[mp.report_ref.item_id] : null;
                  return (
                    <tr
                      key={c.clause_id}
                      data-pb-avoid
                      className={st === "red" || st === "yellow" ? "pr-row-" + st : ""}
                    >
                      <td>{c.clause_id}</td>
                      <td>
                        <LatexText text={c.title} />
                      </td>
                      <td>{REQ_LABEL[c.requirement_type]}</td>
                      <td>
                        <StatusCell st={st} />
                      </td>
                      <td className="pr-sub-cell">
                        <div>
                          {c.test_requirement ? c.test_requirement.item_name : "非可检条款"}
                        </div>
                        {c.trigger_condition && (
                          <div className="pr-muted">触发：{c.trigger_condition}</div>
                        )}
                      </td>
                      <td>{me ? me.reason : <span className="pr-muted">待对齐</span>}</td>
                      <td>
                        {item ? (
                          item.item_id + " " + item.name
                        ) : st === "red" ? (
                          <b style={{ color: COLOR.red }}>未覆盖</b>
                        ) : (
                          <span className="pr-muted">—</span>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        );
      })}
    </section>
  );
}

// ---------- 三、报告检测项列举 ----------
export function ReportItemsSection() {
  const items = S.report.test_items || [];
  return (
    <section>
      <h2 className="pr-sec" data-pb-before>
        三、报告检测项列举（{items.length} 项）
      </h2>
      <div className="pr-sec-body">
        <table className="pr-table">
          <thead data-pb-before>
            <tr>
              <th className="w-clause">项目</th>
              <th>名称</th>
              <th className="w-st">结论</th>
              <th className="w-loc">章节·页</th>
              <th>实测值 / 方法</th>
              <th className="w-item">对应标准条款</th>
              <th>校验结果</th>
            </tr>
          </thead>
          <tbody>
            {items.map((t) => {
              const st = itemStatus(t.item_id);
              const mp = S.mapByItem[t.item_id];
              const cInfo = mp
                ? clauseByKey[mp.standard_ref.standard_id + "#" + mp.standard_ref.clause_id]
                : null;
              const chs = S.checksByItem[t.item_id] || [];
              return (
                <tr
                  key={t.item_id}
                  data-pb-avoid
                  className={st === "red" || st === "yellow" ? "pr-row-" + st : ""}
                >
                  <td>{t.item_id}</td>
                  <td>{t.name}</td>
                  <td>
                    <StatusCell st={st} label={ITEM_STATUS_LABEL[st]} />
                  </td>
                  <td>
                    {t.section_ref} · P.{t.page_no}
                  </td>
                  <td className="pr-sub-cell">
                    {(() => {
                      const p = pivotTable(t.measured_values);
                      if (!p)
                        return (t.measured_values || []).map((mv, i) => (
                          <div key={i}>
                            {mv.param}：
                            <b>
                              {mv.value}
                              {mv.unit ? " " + mv.unit : ""}
                            </b>
                          </div>
                        ));
                      // 矩阵紧凑行：分组头（侧 · label · 单位，可空）+ 每行「分接N：A 值 · B 值 · C 值」
                      return p.groups.map((g, gi) => {
                        const headerText = [g.key, p.label, g.unit ? `（${g.unit}）` : ""]
                          .filter(Boolean)
                          .join(" · ");
                        return (
                          <div key={gi}>
                            {headerText ? <div className="pr-muted">{headerText}</div> : null}
                            {g.rows.map((r, ri) => (
                              <div key={ri}>
                                {r.key ? r.key + "：" : ""}
                                {g.columns.map((c, ci) => (
                                  <span key={c}>
                                    {ci > 0 ? " · " : ""}
                                    {c} <b>{r.cells[c] ?? "/"}</b>
                                  </span>
                                ))}
                              </div>
                            ))}
                          </div>
                        );
                      });
                    })()}
                    {t.test_method && <div className="pr-muted">{t.test_method}</div>}
                  </td>
                  <td>
                    {cInfo ? (
                      cInfo.std.standard_no + " 第" + cInfo.clause.clause_id + "条"
                    ) : (
                      <span style={{ color: "var(--yellow-text, #b26a00)" }}>未匹配</span>
                    )}
                  </td>
                  <td className="pr-sub-cell">
                    {chs.map((ch, i) => {
                      const cls = ch.result === "pass" ? (ch.borderline ? "warn" : "pass") : "fail";
                      const icon = ch.result === "pass" ? (ch.borderline ? "⚠" : "✔") : "✘";
                      const measured =
                        typeof ch.measured === "object" && ch.measured !== null
                          ? Object.entries(ch.measured)
                              .map(([k, val]) => k + "=" + val)
                              .join("，")
                          : String(ch.measured);
                      // v33: 执行器标签（规则引擎=zen / 代码=code / LLM）
                      const execLabel =
                        ch.executor === "zen"
                          ? "规则引擎"
                          : ch.executor === "code"
                            ? "代码"
                            : ch.executor === "llm"
                              ? "LLM"
                              : "";
                      return (
                        <div key={i} className={"pr-check " + cls}>
                          {icon} {ch.check_type}
                          {execLabel && <span className="pr-exec">[{execLabel}]</span>}
                          ：实测 {measured} / 限值 {ch.limit}
                          {ch.note && <div className="pr-note">{ch.note}</div>}
                        </div>
                      );
                    })}
                    {!chs.length && <span className="pr-muted">—</span>}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}

// ---------- 四、未匹配项（由映射推导，任何会话状态下都成立） ----------
export function UnmatchedSection() {
  const standards = S.data.standard_side.standards || [];
  const stdUn = [];
  for (const std of standards) {
    const clauses = [...(std.clauses || [])].sort((a, b) =>
      compareClauseIds(a.clause_id, b.clause_id)
    );
    for (const c of clauses) {
      const key = std.standard_id + "#" + c.clause_id;
      if (!S.mapByClause[key]) {
        const me = S.matrixByKey[key];
        stdUn.push({ std, c, reason: me ? me.reason : "未匹配" });
      }
    }
  }
  const repUn = (S.report.test_items || []).filter((t) => !S.mapByItem[t.item_id]);
  const running = S.data.alignment_session.status === SESSION_STATUS.RUNNING;
  return (
    <section>
      <h2 className="pr-sec" data-pb-before>
        四、未匹配项
      </h2>
      {running && <div className="pr-running">对齐进行中，以下列表基于当前流水线进度。</div>}
      <div className="pr-unmatched" data-pb-avoid>
        <div className="k">无对应报告检测记录的标准条款（{stdUn.length}）</div>
        {stdUn.length ? (
          stdUn.map((u, i) => (
            <div key={i} className="pr-un-row">
              · {u.std.standard_no} 第{u.c.clause_id}条 <LatexText text={u.c.title} /> — {u.reason}
            </div>
          ))
        ) : (
          <div className="pr-muted">无</div>
        )}
      </div>
      <div className="pr-unmatched" data-pb-avoid>
        <div className="k">无标准条款映射的报告项（{repUn.length}）</div>
        {repUn.length ? (
          repUn.map((t) => (
            <div key={t.item_id} className="pr-un-row">
              · {t.item_id} {t.name} — 未匹配到标准条款（超范围/自创项目排查）
            </div>
          ))
        ) : (
          <div className="pr-muted">无</div>
        )}
      </div>
    </section>
  );
}

// ---------- 文档尾 ----------
export function DocFooter() {
  const s = S.data.alignment_session;
  // 送签留痕如实填充（审计发现 4 · 产品决策 2026-11-21）：已签 = 签署人 + 时间 + 审计行；
  // 未送签 = 空白签字栏（不虚构手签占位，HIG：状态如实）；批签中心接入后此处改填批签结果
  const sig = s.signature;
  return (
    <div className="pr-foot" data-pb-avoid>
      <span>TraceLink v{APP_VERSION} · 标准-报告对齐检验报告</span>
      <span>
        {sig
          ? `签字：${sig.actor || "本人自签"} · ${formatLocalTime(sig.ts)} · 留痕 audit_log #${sig.audit_id}`
          : "签字：未送签"}
      </span>
      <span>引擎 {s.engine_version}</span>
    </div>
  );
}
