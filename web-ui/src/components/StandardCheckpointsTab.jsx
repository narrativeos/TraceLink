// ============================================================================
// 标准详情 -「检查点」tab：该标准 × 当前会话的检查点目录（查缺方向的主体视图）
// ----------------------------------------------------------------------------
// 设计：CHECKPOINT_PANEL_DESIGN.md 切片 1+2+4（只读目录 + 认证修正写回）。
// 数据：SESSIONS[sid].data.check_plans（阶段②）+ verification.report_to_standard
//       .check 结果（阶段③）；会话未传时回退最近一次会话。
// 认证修正（切片 4）：list_checkpoint_edits 拉取、save_checkpoint_edit 保存；
//       已认证条目在展示层合并覆盖，实例化时（verification）同样叠加优先。
// 派生计算全部在 utils/checkpointRules（纯函数，单测覆盖）。
// ============================================================================
import { Fragment, useEffect, useMemo, useState } from "react";
import { SESSIONS, SESSION_LIST, useSessionDataVersion } from "../data";
import { db } from "../persistence/db";
import {
  buildCheckpointCatalog,
  checkStatus,
  checkTypeLabel,
  executorLabel,
  formatSpecHuman,
  planConfidenceBadge,
} from "../utils/checkpointRules";

export default function StandardCheckpointsTab({
  clauses,
  standardNo,
  sessionId,
  focus = null, // 外部 CK 定位：{stdNo, clauseId, checkId, nonce}
  onLocateClause = null, // 面板→原文：点条款号跳条款树/PDF 页
  onLocateItem = null, // 面板→工作区：点检测项回对齐区并选中
}) {
  useSessionDataVersion(); // 对齐流水线增量更新 check_plans 时重渲染
  const sid = sessionId || (SESSION_LIST.length ? SESSION_LIST[SESSION_LIST.length - 1].id : null);
  const sess = sid ? SESSIONS[sid] : null;

  // 认证修正（切片 4）：保存后 bump editsVersion 重取；浏览器开发模式落空表
  const [edits, setEdits] = useState([]);
  const [editsVersion, setEditsVersion] = useState(0);
  useEffect(() => {
    let cancelled = false;
    db.listCheckpointEdits({ standardNo })
      .then((v) => {
        if (!cancelled) setEdits(v || []);
      })
      .catch(() => {
        if (!cancelled) setEdits([]);
      });
    return () => {
      cancelled = true;
    };
  }, [standardNo, editsVersion]);

  // 行内修正编辑态：{clauseId, checkId, limitText, specText, error}
  const [editRow, setEditRow] = useState(null);
  function startEdit(clauseId, check) {
    setEditRow({
      clauseId,
      checkId: check.id,
      limitText: check.limit_text || "",
      specText: check.spec ? JSON.stringify(check.spec) : "",
      error: "",
    });
  }
  function saveEdit() {
    if (!editRow) return;
    const { clauseId, checkId, limitText, specText } = editRow;
    let spec;
    if (specText.trim()) {
      try {
        spec = JSON.parse(specText);
      } catch {
        setEditRow({ ...editRow, error: "spec 不是合法 JSON" });
        return;
      }
    }
    const args = { standardNo, clauseId, checkId };
    if (limitText.trim()) args.limitText = limitText.trim();
    if (spec != null) args.spec = spec;
    db.saveCheckpointEdit(args)
      .then(() => {
        setEditRow(null);
        setEditsVersion((v) => v + 1);
      })
      .catch((e) => setEditRow({ ...editRow, error: String(e) }));
  }

  const { groups, coverage } = useMemo(() => {
    const plans = sess?.data?.check_plans || [];
    const checks = sess?.data?.verification?.report_to_standard?.checks || [];
    return buildCheckpointCatalog({ clauses, plans, checks, standardNo, edits });
  }, [sess, clauses, standardNo, edits]);

  // 定位聚焦：滚动到对应行并本轮高亮（锚点模式同 App.selectClause）
  const [focusKey, setFocusKey] = useState(null);
  useEffect(() => {
    if (!focus || focus.stdNo !== standardNo) return;
    const key = focus.checkId ? `${focus.clauseId}#${focus.checkId}` : String(focus.clauseId);
    setFocusKey(key);
    const sel = focus.checkId
      ? `[data-anchor="ck:${focus.clauseId}#${focus.checkId}"]`
      : `[data-anchor="ck:${focus.clauseId}"]`;
    const raf = requestAnimationFrame(() => {
      const el = document.querySelector(sel);
      if (el) el.scrollIntoView({ block: "center", behavior: "smooth" });
    });
    return () => cancelAnimationFrame(raf);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus?.nonce, standardNo]);

  if (!sess) {
    return (
      <div className="text-muted-foreground py-10 text-center text-[11.5px]">
        暂无对齐会话（检查点在发起对齐后的检验方案阶段生成）
      </div>
    );
  }
  if (groups.length === 0) {
    return (
      <div className="text-muted-foreground py-10 text-center text-[11.5px]">
        当前会话（{sess.id}）尚无该标准的检查点 —— 完成对齐阶段②后生成
      </div>
    );
  }

  return (
    <div className="flex-1 space-y-3 overflow-y-auto p-4">
      {/* 头部：覆盖度统计（设计 §2.3，查缺方向的验收指标） */}
      <div className="border-border flex flex-wrap items-center gap-x-4 gap-y-1 rounded-md border bg-slate-50 px-3 py-2 text-[11px] tabular-nums">
        <span>
          可测条款 <b>{coverage.testableTotal}</b>
        </span>
        <span>
          有检查点 <b>{coverage.coveredClauses}</b>
        </span>
        <span>
          检查点共 <b>{coverage.totalChecks}</b>
        </span>
        <span className={coverage.lowPlans ? "text-red-600" : "text-muted-foreground"}>
          LLM 兜底 <b>{coverage.lowPlans}</b>
        </span>
        <span className={coverage.certifiedCount ? "text-emerald-700" : "text-muted-foreground"}>
          已认证 <b>{coverage.certifiedCount}</b>
        </span>
        <span className={coverage.gaps.length ? "text-amber-700" : "text-muted-foreground"}>
          覆盖缺口 <b>{coverage.gaps.length}</b>
        </span>
      </div>
      {coverage.gaps.length > 0 && (
        <div className="rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-[10.5px] leading-5 text-amber-800">
          <b>覆盖缺口</b>（可测但本会话未生成检查点，查缺漏检来源）：
          {coverage.gaps.join("、")}
        </div>
      )}

      {/* 主体：条款分组表格 */}
      {groups.map((g) => (
        <div
          key={g.clauseId}
          data-anchor={`ck:${g.clauseId}`}
          className={
            "border-border overflow-hidden rounded-lg border" +
            (focusKey === String(g.clauseId) ? " ring-1 ring-amber-400" : "")
          }
        >
          <div className="border-border flex items-baseline gap-2 border-b bg-slate-50 px-3 py-1.5">
            <button
              className="text-[11.5px] font-semibold tabular-nums enabled:hover:underline"
              title={onLocateClause ? "在条款树/原文中定位该条款" : ""}
              disabled={!onLocateClause}
              onClick={() => onLocateClause && onLocateClause(g.clauseId)}
            >
              条款 {g.clauseId}
            </button>
            <span className="text-muted-foreground min-w-0 truncate text-[10.5px]">{g.title}</span>
            <span className="text-muted-foreground ml-auto flex-none text-[10px] tabular-nums">
              {g.rows.length} 检查点
            </span>
          </div>
          <table className="w-full border-collapse text-[10.5px]">
            <thead>
              <tr className="text-muted-foreground border-border border-b bg-white text-left">
                <th className="w-14 px-2 py-1 font-medium">编号</th>
                <th className="w-16 px-2 py-1 font-medium">类型</th>
                <th className="px-2 py-1 font-medium">判定规则</th>
                <th className="w-20 px-2 py-1 font-medium">执行</th>
                <th className="w-24 px-2 py-1 font-medium">置信</th>
                <th className="w-20 px-2 py-1 font-medium">状态</th>
                <th className="w-12 px-2 py-1 font-medium">操作</th>
              </tr>
            </thead>
            <tbody>
              {g.rows.map((row, i) => {
                const badge = planConfidenceBadge(row.plan);
                const st = checkStatus(row.result);
                const human = formatSpecHuman(row.check.spec);
                const rowKey = `${g.clauseId}#${row.check.id}`;
                const editing =
                  editRow && editRow.clauseId === g.clauseId && editRow.checkId === row.check.id;
                return (
                  <Fragment key={`${row.plan.mapping_key}-${row.check.id || i}`}>
                    <tr
                      data-anchor={row.check.id ? `ck:${rowKey}` : undefined}
                      className={
                        "border-border border-t-0 border-b align-top last:border-b-0" +
                        (focusKey === rowKey ? " bg-amber-50" : "")
                      }
                    >
                      <td className="px-2 py-1.5 font-medium tabular-nums">
                        {row.check.id}
                        {row.plan.item_id != null && onLocateItem && (
                          <button
                            className="text-muted-foreground mt-0.5 block text-[9px] enabled:hover:underline"
                            title="在对齐工作区中选中该检测项"
                            disabled={!onLocateItem}
                            onClick={() => onLocateItem(row.plan.item_id)}
                          >
                            {row.plan.item_id}
                          </button>
                        )}
                      </td>
                      <td className="text-muted-foreground px-2 py-1.5">
                        {checkTypeLabel(row.check.check_type)}
                      </td>
                      <td className="px-2 py-1.5">
                        {human ? (
                          <div>{human}</div>
                        ) : (
                          <div className="text-muted-foreground italic">（无结构化规则）</div>
                        )}
                        {row.check.limit_text && (
                          <details className="text-muted-foreground mt-0.5">
                            <summary className="cursor-pointer text-[9.5px] select-none">
                              解读原文
                            </summary>
                            <div className="mt-0.5 rounded bg-slate-50 px-1.5 py-1 leading-4">
                              {row.check.limit_text}
                            </div>
                          </details>
                        )}
                      </td>
                      <td className="text-muted-foreground px-2 py-1.5">
                        {executorLabel(row.check.executor)}
                        {row.check.row_refs?.length ? ` · ${row.check.row_refs.length}行` : ""}
                      </td>
                      <td className="px-2 py-1.5">
                        <span className={`chip ${badge.cls}`}>{badge.label}</span>
                        {badge.needsReview && (
                          <span className="chip fail ml-1" title="解读为兜底产物，需人工核对">
                            需核对
                          </span>
                        )}
                        {row.certified && (
                          <span
                            className="chip pass ml-1"
                            title={`人工认证${row.check.certified_by ? " · " + row.check.certified_by : ""}${row.check.certified_at ? " · " + String(row.check.certified_at).slice(0, 10) : ""}`}
                          >
                            已认证
                          </span>
                        )}
                      </td>
                      <td className="px-2 py-1.5 whitespace-nowrap">
                        <span
                          className={
                            st.cls === "fail"
                              ? "text-red-600"
                              : st.cls === "warn"
                                ? "text-amber-700"
                                : "text-muted-foreground"
                          }
                        >
                          {st.icon} {st.label}
                        </span>
                      </td>
                      <td className="px-2 py-1.5">
                        {row.check.id && (
                          <button
                            className="text-muted-foreground text-[10px] enabled:hover:underline"
                            title="人工修正此检查点（认证后长期覆盖模板与 LLM 解读）"
                            onClick={() => startEdit(g.clauseId, row.check)}
                          >
                            {row.certified ? "再修正" : "修正"}
                          </button>
                        )}
                      </td>
                    </tr>
                    {editing && (
                      <tr className="bg-slate-50">
                        <td colSpan={7} className="px-3 py-2">
                          <div className="space-y-1.5">
                            <div className="text-muted-foreground text-[9.5px]">
                              修正 {row.check.id}：只提交显式改动的字段；保存后该条目优先于模板与
                              LLM 解读，并重跑对齐后仍生效。
                            </div>
                            <textarea
                              className="border-border w-full rounded border px-1.5 py-1 text-[10.5px]"
                              rows={2}
                              placeholder="解读原文 limit_text（留空不改）"
                              value={editRow.limitText}
                              onChange={(e) =>
                                setEditRow({ ...editRow, limitText: e.target.value, error: "" })
                              }
                            />
                            <textarea
                              className="border-border w-full rounded border px-1.5 py-1 font-mono text-[10.5px]"
                              rows={2}
                              placeholder='结构化规则 spec JSON（留空不改），如 {"op":"le","value":1.5,"unit":"%"}'
                              value={editRow.specText}
                              onChange={(e) =>
                                setEditRow({ ...editRow, specText: e.target.value, error: "" })
                              }
                            />
                            {editRow.error && (
                              <div className="text-[10px] text-red-600">{editRow.error}</div>
                            )}
                            <div className="flex gap-2">
                              <button
                                className="rounded border border-slate-300 px-2 py-0.5 text-[10px] enabled:hover:bg-slate-100"
                                onClick={saveEdit}
                              >
                                保存认证
                              </button>
                              <button
                                className="text-muted-foreground rounded border border-slate-200 px-2 py-0.5 text-[10px]"
                                onClick={() => setEditRow(null)}
                              >
                                取消
                              </button>
                            </div>
                          </div>
                        </td>
                      </tr>
                    )}
                  </Fragment>
                );
              })}
            </tbody>
          </table>
        </div>
      ))}
    </div>
  );
}
