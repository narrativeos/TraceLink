// 人工复核闭环（A2）：确认 / 驳回（带原因）
// ----------------------------------------------------------------------------
// WP-09d：红绿灯矩阵**不再在前端重算**。复核动作提交给 Rust，由它按同一套判据
// （src-tauri/src/alignment/matrix.rs）重算矩阵、落库、留审计，并把重算结果回传；
// 前端只做乐观 UI（按钮立即变）+ 失败回滚。此前这里克隆了一份矩阵构建算法，
// 等于给结论开了第二个口径，且那条路径不改库、不产审计（见 REMEDIATION_PLAN.md §3.1 B1）。
// 该克隆件已删除，并由 alignment/matrix.rs 的反克隆门禁禁止前端重新出现同名实现。
import { useState } from "react";
import { toast } from "sonner";
import { S, updateMappingReview, updateSessionProgress } from "../data";
import { db, isTauri } from "../persistence";

const REVIEW_LABEL = { pending: "待复核", confirmed: "已确认", rejected: "已驳回" };
const REVIEW_CLASS = { pending: "yellow", confirmed: "green", rejected: "red" };

// 内存态写一条映射的复核结论（乐观更新与回滚共用）
function writeReview(m, status, reviewer, note) {
  return updateMappingReview(S.id, {
    standardId: m.standard_ref.standard_id,
    clauseId: m.standard_ref.clause_id,
    itemId: m.report_ref.item_id,
    status,
    reviewer,
    note,
  });
}

// Rust 回传的重算结果写进会话（updateSessionProgress 整体替换 output，需显式带回其余两段）
function applyRecomputedMatrix(matrix) {
  const d = S.data;
  if (!d) return;
  updateSessionProgress(S.id, {
    output: {
      traffic_light_matrix: matrix,
      evidence_chains: d.output?.evidence_chains || [],
      summary: d.output?.summary || null,
    },
  });
}

export default function ReviewControls({ m }) {
  const [rejecting, setRejecting] = useState(false);
  const [note, setNote] = useState("");
  const [saving, setSaving] = useState(false);
  const status = m.review?.status || "pending";

  const doReview = async (newStatus, newNote) => {
    const { standard_ref, report_ref } = m;
    const prev = {
      status,
      reviewer: m.review?.reviewer || null,
      note: m.review?.note || null,
    };
    const rollback = () => writeReview(m, prev.status, prev.reviewer, prev.note);
    // 1. 乐观更新：按钮与「人工复核」标签立即变，灯色等 Rust
    writeReview(m, newStatus, "人工", newNote || null);
    setSaving(true);
    if (!isTauri) {
      // 浏览器预览没有 Rust 判定口，矩阵无从重算 —— 如实说明而不是前端偷偷算一份
      toast.warning("浏览器模式：复核只记在内存，红绿灯矩阵需在本机 App 内重算");
      setSaving(false);
      setRejecting(false);
      setNote("");
      return;
    }
    try {
      const res = await db.updateMappingReview(
        S.id,
        standard_ref.standard_id,
        standard_ref.clause_id,
        report_ref.item_id,
        newStatus,
        "人工",
        newNote || null
      );
      if (!res || res.updated === 0) {
        rollback();
        toast.warning("未找到该映射，复核已回滚");
      } else {
        applyRecomputedMatrix(res.matrix || []);
        // 反馈沉淀（A2 方向1）：确认时沉淀带溯源的概念关系/标引（不合并概念，反哺匹配）
        if (newStatus === "confirmed") {
          try {
            const fb = await db.saveReviewFeedback(
              S.id,
              standard_ref.standard_id,
              standard_ref.clause_id,
              S.report?.report_id || S.report?.report_no || null,
              report_ref.item_id,
              "confirm",
              "人工",
              newNote || null
            );
            const msg =
              {
                concept_link: `已沉淀概念关联 ${fb.linkFrom}—${fb.linkTo}（带溯源）`,
                item_onto: `已补检测项标引（${fb.annotations[0] || ""}）`,
                clause_onto: `已补条款标引（${fb.annotations[0] || ""}）`,
                already_linked: "概念已关联，已记录复核",
                none: "已记录复核（无概念锚点）",
              }[fb.actionTaken] || "已记录复核";
            toast.success(msg);
          } catch (e) {
            console.error("[review] 反馈沉淀失败:", e);
            // 沉淀失败不阻断复核主流程
          }
        }
      }
    } catch (e) {
      console.error("[review] 复核持久化失败:", e);
      rollback();
      toast.error("复核保存失败：" + (e.message || e) + "，已回滚");
    } finally {
      setSaving(false);
      setRejecting(false);
      setNote("");
    }
  };

  return (
    <div className="review-controls">
      <span className={"chip " + REVIEW_CLASS[status]}>人工复核：{REVIEW_LABEL[status]}</span>
      {m.review?.reviewer && <span className="chip gray">复核人 {m.review.reviewer}</span>}
      {m.review?.note && (
        <span className="chip gray" title={m.review.note}>
          备注：{m.review.note}
        </span>
      )}
      {saving && <span className="chip gray">重算矩阵中…</span>}
      {status !== "confirmed" && (
        <button
          className="btn-review confirm"
          disabled={saving}
          onClick={() => doReview("confirmed", null)}
        >
          ✓ 确认
        </button>
      )}
      {status !== "rejected" && !rejecting && (
        <button className="btn-review reject" disabled={saving} onClick={() => setRejecting(true)}>
          ✗ 驳回
        </button>
      )}
      {rejecting && (
        <div className="review-reject-form">
          <input
            value={note}
            onChange={(e) => setNote(e.target.value)}
            placeholder="驳回原因（如：条款不适用本设备）"
            autoFocus
            onKeyDown={(e) => {
              if (e.key === "Enter") doReview("rejected", note);
            }}
          />
          <button className="btn-review reject" onClick={() => doReview("rejected", note)}>
            确认驳回
          </button>
          <button
            className="btn-review cancel"
            onClick={() => {
              setRejecting(false);
              setNote("");
            }}
          >
            取消
          </button>
        </div>
      )}
    </div>
  );
}
