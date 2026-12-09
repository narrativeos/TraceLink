// ============================================================================
// 匹配确认视图（UI 重设计 §5.3 阶段 D）
// ----------------------------------------------------------------------------
// 匹配完成后暂停，用户在此核对映射结果：
//   - 映射表：逐条 确认/驳回（复用 A2 人工复核闭环 ReviewControls，带审计）
//   - 未匹配清单：标准条款 / 报告检测项 / 章节门控
//   - 「确认匹配，开始检验」：confirm_match（检查点写确认时间戳 + 审计留痕）
//     → runVerificationStage（Rust 跳过匹配直接验证）
// 也可稍后从工作台横幅「继续检验」重新打开（同一入口）。
// ============================================================================
import { useState } from "react";
import { toast } from "sonner";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import {
  SESSIONS,
  useSessionDataVersion,
  addMapping,
  removeMapping,
  changeMapping,
  updateSessionProgress,
  bumpSessionDataVersion,
} from "../data";
import { db, isTauri } from "../persistence";
import { loadSessionInputs } from "../llm/resume";
import {
  confirmMatch,
  runVerificationStage,
  subscribeAlignmentProgress,
} from "../llm/alignmentLifecycle";
import { startPipelineProgress, finishPipelineProgress } from "../llm/progressStore";
import ReviewControls from "./ReviewControls";

// 补充映射（§5.3 阶段 D「➕ 补充映射」）：对未匹配标准条款手动选一个报告检测项建映射。
// 乐观更新（内存态：加映射 + 从未匹配移除）→ db.addMapping（Rust 落库 + 同步 checkpoint + 重算矩阵）
// → 用回传矩阵重绘；失败回滚内存态。
function SupplementMapping({ sessionId, stdId, clauseId, reportItems }) {
  const [open, setOpen] = useState(false);
  const [itemId, setItemId] = useState("");
  const [saving, setSaving] = useState(false);

  const doAdd = async () => {
    if (!itemId) return;
    setSaving(true);
    const ml = SESSIONS[sessionId]?.data.mapping_layer;
    // 回滚快照：mappings 取副本（addMapping 会 push 同一数组）；unmatched 取引用（addMapping 重新赋值，不改原数组）
    const prevMappings = [...(ml?.mappings || [])];
    const prevUnmatchedArr = ml?.unmatched?.standard_clauses_without_match || [];
    const rollback = () => {
      const s = SESSIONS[sessionId];
      const m2 = s?.data.mapping_layer;
      if (!m2) return;
      m2.mappings = prevMappings;
      if (m2.unmatched) m2.unmatched.standard_clauses_without_match = prevUnmatchedArr;
      s.mapByClause = {};
      s.mapByItem = {};
      m2.mappings.forEach((mm) => {
        if (mm.standard_ref)
          s.mapByClause[mm.standard_ref.standard_id + "#" + mm.standard_ref.clause_id] = mm;
        if (mm.report_ref) s.mapByItem[mm.report_ref.item_id] = mm;
      });
      bumpSessionDataVersion();
    };
    // 1. 乐观更新
    addMapping(sessionId, { standardId: stdId, clauseId: clauseId, itemId, reviewer: "人工" });
    if (!isTauri) {
      toast.warning("浏览器模式：补充映射只记在内存，需在本机 App 内持久化并重算矩阵");
      setSaving(false);
      return;
    }
    try {
      // 2. 持久化 + 重算矩阵（结论只有一个产出口）
      const res = await db.addMapping(sessionId, stdId, clauseId, itemId, "人工", null);
      if (!res || res.added === 0) {
        toast.warning("该映射已存在");
      } else {
        const d = SESSIONS[sessionId]?.data;
        updateSessionProgress(sessionId, {
          output: {
            traffic_light_matrix: res.matrix || [],
            evidence_chains: d?.output?.evidence_chains || [],
            summary: d?.output?.summary || null,
          },
        });
        toast.success("已补充映射");
        setOpen(false);
        setItemId("");
      }
    } catch (e) {
      console.error("[supplement] 补充映射失败:", e);
      rollback();
      toast.error("补充映射失败：" + (e.message || e) + "，已回滚");
    } finally {
      setSaving(false);
    }
  };

  if (!open) {
    return (
      <button
        className="btn-review confirm"
        onClick={() => setOpen(true)}
        disabled={!reportItems.length}
        title={reportItems.length ? "手动选择报告检测项建立映射" : "报告无检测项，无法补充映射"}
      >
        ➕ 补充映射
      </button>
    );
  }
  return (
    <div className="review-reject-form">
      <select value={itemId} onChange={(e) => setItemId(e.target.value)} autoFocus>
        <option value="">选择报告检测项…</option>
        {reportItems.map((t) => (
          <option key={t.item_id} value={t.item_id}>
            {t.item_id} {t.name}
          </option>
        ))}
      </select>
      <button className="btn-review confirm" onClick={doAdd} disabled={!itemId || saving}>
        {saving ? "保存中…" : "确认补充"}
      </button>
      <button
        className="btn-review cancel"
        onClick={() => {
          setOpen(false);
          setItemId("");
        }}
      >
        取消
      </button>
    </div>
  );
}

// 调整映射（§5.3 阶段 D「✏️ 调整映射」）：对已有映射 改配对 / 拆（加项）/ 合（移除）。
// 映射是多对多 (条款, 检测项) 集合：
//   改配对 = 条款从 currentItemId 改配到选中项（删旧对 + 加新对，db.changeMapping 原子）
//   拆·加项 = 条款再加一个检测项（db.addMapping，与补充映射同命令）
//   合·移除 = 删掉当前 (条款, currentItemId) 对（db.removeMapping；条款无其他映射则回到未匹配）
// 乐观更新（内存态深快照）→ db 命令（Rust 落库 + 同步 checkpoint + 重算矩阵）→ 用回传矩阵重绘；失败回滚。
function AdjustMapping({ sessionId, stdId, clauseId, currentItemId, reportItems }) {
  const [open, setOpen] = useState(false);
  const [itemId, setItemId] = useState("");
  const [saving, setSaving] = useState(false);

  // 深快照（changeMapping 会就地改 report_ref，浅拷贝挡不住）
  const snapshot = () => {
    const ml = SESSIONS[sessionId]?.data.mapping_layer;
    return {
      mappings: JSON.parse(JSON.stringify(ml?.mappings || [])),
      unmatched: JSON.parse(JSON.stringify(ml?.unmatched?.standard_clauses_without_match || [])),
    };
  };
  const rollback = (snap) => {
    const s = SESSIONS[sessionId];
    const m2 = s?.data.mapping_layer;
    if (!m2) return;
    m2.mappings = snap.mappings;
    if (m2.unmatched) m2.unmatched.standard_clauses_without_match = snap.unmatched;
    s.mapByClause = {};
    s.mapByItem = {};
    m2.mappings.forEach((mm) => {
      if (mm.standard_ref)
        s.mapByClause[mm.standard_ref.standard_id + "#" + mm.standard_ref.clause_id] = mm;
      if (mm.report_ref) s.mapByItem[mm.report_ref.item_id] = mm;
    });
    bumpSessionDataVersion();
  };
  const applyMatrix = (res) => {
    const d = SESSIONS[sessionId]?.data;
    updateSessionProgress(sessionId, {
      output: {
        traffic_light_matrix: res.matrix || [],
        evidence_chains: d?.output?.evidence_chains || [],
        summary: d?.output?.summary || null,
      },
    });
  };
  const browserOnly = () => {
    toast.warning("浏览器模式：调整映射只记在内存，需在本机 App 内持久化并重算矩阵");
    setSaving(false);
  };

  const doChange = async () => {
    if (!itemId || itemId === currentItemId) return;
    setSaving(true);
    const snap = snapshot();
    changeMapping(sessionId, {
      standardId: stdId,
      clauseId: clauseId,
      oldItemId: currentItemId,
      newItemId: itemId,
      reviewer: "人工",
    });
    if (!isTauri) return browserOnly();
    try {
      const res = await db.changeMapping(
        sessionId,
        stdId,
        clauseId,
        currentItemId,
        itemId,
        "人工",
        null
      );
      if (!res || res.changed === 0) {
        rollback(snap);
        toast.warning("改配对未生效");
      } else {
        applyMatrix(res);
        toast.success("已改配对");
        setOpen(false);
        setItemId("");
      }
    } catch (e) {
      console.error("[adjust] 改配对失败:", e);
      rollback(snap);
      toast.error("改配对失败：" + (e.message || e) + "，已回滚");
    } finally {
      setSaving(false);
    }
  };

  const doSplit = async () => {
    if (!itemId || itemId === currentItemId) return;
    setSaving(true);
    const snap = snapshot();
    addMapping(sessionId, { standardId: stdId, clauseId: clauseId, itemId, reviewer: "人工" });
    if (!isTauri) return browserOnly();
    try {
      const res = await db.addMapping(sessionId, stdId, clauseId, itemId, "人工", null);
      if (!res || res.added === 0) {
        rollback(snap);
        toast.warning("该映射已存在");
      } else {
        applyMatrix(res);
        toast.success("已拆分（加项）");
        setOpen(false);
        setItemId("");
      }
    } catch (e) {
      console.error("[adjust] 拆分失败:", e);
      rollback(snap);
      toast.error("拆分失败：" + (e.message || e) + "，已回滚");
    } finally {
      setSaving(false);
    }
  };

  const doRemove = async () => {
    setSaving(true);
    const snap = snapshot();
    removeMapping(sessionId, { standardId: stdId, clauseId: clauseId, itemId: currentItemId });
    if (!isTauri) return browserOnly();
    try {
      const res = await db.removeMapping(sessionId, stdId, clauseId, currentItemId, "人工", null);
      if (!res || res.removed === 0) {
        rollback(snap);
        toast.warning("该映射不存在");
      } else {
        applyMatrix(res);
        toast.success("已移除映射");
        setOpen(false);
        setItemId("");
      }
    } catch (e) {
      console.error("[adjust] 移除失败:", e);
      rollback(snap);
      toast.error("移除失败：" + (e.message || e) + "，已回滚");
    } finally {
      setSaving(false);
    }
  };

  if (!open) {
    return (
      <button
        className="btn-review"
        onClick={() => setOpen(true)}
        title="改配对 / 拆（加项）/ 合（移除）"
      >
        ✏️ 调整
      </button>
    );
  }
  return (
    <div className="review-reject-form">
      <select value={itemId} onChange={(e) => setItemId(e.target.value)} autoFocus>
        <option value="">选择报告检测项…</option>
        {reportItems.map((t) => (
          <option key={t.item_id} value={t.item_id} disabled={t.item_id === currentItemId}>
            {t.item_id} {t.name}
          </option>
        ))}
      </select>
      <button
        className="btn-review confirm"
        onClick={doChange}
        disabled={!itemId || itemId === currentItemId || saving}
      >
        改配对
      </button>
      <button
        className="btn-review confirm"
        onClick={doSplit}
        disabled={!itemId || itemId === currentItemId || saving}
      >
        拆·加项
      </button>
      <button className="btn-review cancel" onClick={doRemove} disabled={saving}>
        合·移除
      </button>
      <button
        className="btn-review cancel"
        onClick={() => {
          setOpen(false);
          setItemId("");
        }}
        disabled={saving}
      >
        取消
      </button>
    </div>
  );
}

export default function MatchConfirmDialog({ sessionId, open, onOpenChange, onVerified }) {
  useSessionDataVersion(); // 复核动作（ReviewControls）改映射后重渲染
  const [verifying, setVerifying] = useState(false);
  const [error, setError] = useState(null);

  const sess = sessionId ? SESSIONS[sessionId] : null;
  if (!open || !sess) return null;

  const data = sess.data;
  const mappings = data.mapping_layer?.mappings || [];
  const unmatched = data.mapping_layer?.unmatched || {};
  const stdNo = (id) =>
    (data.standard_side.standards.find((s) => s.standard_id === id) || {}).standard_no || id;
  const item = (itemId) => (sess.report?.test_items || []).find((t) => t.item_id === itemId);

  const doConfirm = async () => {
    setVerifying(true);
    setError(null);
    const loadingId = toast.loading("匹配已确认，正在执行检验…");
    const token = startPipelineProgress(sess.report?.report_no || sessionId, sessionId);
    const stopProgress = subscribeAlignmentProgress(sessionId, token);
    try {
      // 1. 确认留痕（检查点 match_confirmed_at + 审计 + 状态 awaiting_confirm）
      await confirmMatch(sessionId);
      // 2. 续跑检验（数据取自 DB；Rust 检查点 phase=match_confirmed ⇒ 跳过匹配直接验证）
      const { standards, report } = await loadSessionInputs(sessionId);
      await runVerificationStage({ id: sessionId, standards, report });
      toast.success("检验完成：对齐会话已生成", { id: loadingId });
      onVerified?.(sessionId);
      onOpenChange(false);
    } catch (e) {
      console.error(e);
      toast.error("检验失败：" + (e.message || e), { id: loadingId });
      setError(e.message || String(e));
    } finally {
      stopProgress();
      finishPipelineProgress(token);
      setVerifying(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(v) => {
        if (verifying) return; // 检验进行中不允许关闭（进度订阅会丢失）
        onOpenChange(v);
      }}
    >
      <DialogContent className="w-2xl">
        <DialogHeader>
          <DialogTitle>确认匹配结果</DialogTitle>
          <DialogDescription>
            匹配已完成：{mappings.length} 条映射。可逐条确认 / 驳回（驳回需填原因，留审计），
            确认后开始检测项目检验。
          </DialogDescription>
        </DialogHeader>

        <div className="grid gap-3">
          {/* 映射表 */}
          <div className="grid gap-1.5">
            <div className="field-label">映射结果（{mappings.length} 条）</div>
            {mappings.length === 0 ? (
              <div className="alert amber">
                没有生成任何映射。可能原因：标准/报告本体未标引、领域不匹配。建议检查标引后重新对齐。
              </div>
            ) : (
              <div className="list-box max-h-80 overflow-y-auto">
                <table className="matrix">
                  <tbody>
                    {mappings.map((m) => {
                      // key 含 item_id：拆（一条款多映射）后同条款多行不冲突
                      const key =
                        m.standard_ref.standard_id +
                        "#" +
                        m.standard_ref.clause_id +
                        "#" +
                        m.report_ref.item_id;
                      const it = item(m.report_ref.item_id);
                      return (
                        <tr key={key}>
                          <td style={{ width: 110 }}>{stdNo(m.standard_ref.standard_id)}</td>
                          <td style={{ width: 64 }}>第{m.standard_ref.clause_id}条</td>
                          <td style={{ color: "var(--muted)" }}>
                            {it ? it.item_id + " " + it.name : m.report_ref.item_id}
                          </td>
                          <td style={{ width: 70 }}>
                            <span
                              className={"chip " + (m.confidence === "high" ? "green" : "yellow")}
                            >
                              {m.confidence || "—"}
                            </span>
                          </td>
                          <td style={{ whiteSpace: "nowrap" }}>
                            <AdjustMapping
                              sessionId={sessionId}
                              stdId={m.standard_ref.standard_id}
                              clauseId={m.standard_ref.clause_id}
                              currentItemId={m.report_ref.item_id}
                              reportItems={sess.report?.test_items || []}
                            />
                          </td>
                          <td>
                            <ReviewControls m={m} />
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </div>

          {/* 未匹配清单 */}
          {(unmatched.standard_clauses_without_match?.length > 0 ||
            unmatched.report_items_without_match?.length > 0 ||
            unmatched.chapter_gates?.length > 0) && (
            <div className="grid gap-1.5">
              <div className="field-label">未匹配项</div>
              <div className="list-box max-h-40 overflow-y-auto text-sm">
                {(unmatched.standard_clauses_without_match || []).map((u) => (
                  <div
                    key={"sc" + u.standard_id + "#" + u.clause_id}
                    className="flex flex-wrap items-center gap-2 px-1.5 py-0.5"
                  >
                    <span className="chip red">标准条款</span> {stdNo(u.standard_id)} 第
                    {u.clause_id}条
                    {u.reason ? <span className="text-muted-foreground">：{u.reason}</span> : null}
                    <SupplementMapping
                      sessionId={sessionId}
                      stdId={u.standard_id}
                      clauseId={u.clause_id}
                      reportItems={sess.report?.test_items || []}
                    />
                  </div>
                ))}
                {(unmatched.report_items_without_match || []).map((u, i) => {
                  const it = item(u.item_id);
                  return (
                    <div key={"ri" + i} className="px-1.5 py-0.5">
                      <span className="chip yellow">报告项</span> {it ? it.name : u.item_id}
                      {u.reason ? (
                        <span className="text-muted-foreground">：{u.reason}</span>
                      ) : null}
                    </div>
                  );
                })}
                {(unmatched.chapter_gates || []).map((g, i) => (
                  <div key={"cg" + i} className="px-1.5 py-0.5">
                    <span className="chip gray">章节门控</span> {g.standard_id} 第{g.chapter_id}章
                    {g.reason ? <span className="text-muted-foreground">：{g.reason}</span> : null}
                  </div>
                ))}
              </div>
            </div>
          )}

          {error && <div className="alert red">{error}</div>}

          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => onOpenChange(false)} disabled={verifying}>
              稍后确认
            </Button>
            <Button onClick={doConfirm} disabled={verifying}>
              {verifying ? "检验执行中…" : "确认匹配，开始检验"}
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
