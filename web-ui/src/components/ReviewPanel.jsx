import { S, listPendingReviews, clauseByKey } from "../data";

// 人工复核闭环（A2）：待复核队列
// 列出 review.status === "pending" 的映射（AI 初审产物），点击行打开溯源抽屉，
// 在抽屉内查看证据后确认 / 驳回（带原因）。无待复核项时不渲染。
export default function ReviewPanel({ session, onSelectClause }) {
  if (!session) return null;
  const pending = listPendingReviews(session);
  if (!pending.length) return null;

  const stdNo = (id) =>
    (S.data.standard_side.standards.find((s) => s.standard_id === id) || {}).standard_no || id;

  return (
    <div className="section review-panel" style={{ marginBottom: 8 }}>
      <div style={{ fontSize: 11, color: "var(--muted)", margin: "0 2px 4px" }}>
        待人工复核（AI 初审）：<b>{pending.length}</b> 条 · 点击行溯源，在抽屉内确认 / 驳回
      </div>
      <table className="matrix">
        <tbody>
          {pending.map((m) => {
            const key = m.standard_ref.standard_id + "#" + m.standard_ref.clause_id;
            const info = clauseByKey[key];
            const item = S.itemById[m.report_ref.item_id];
            return (
              <tr
                key={key}
                className="review-row"
                onClick={() => onSelectClause(key)}
                style={{ cursor: "pointer" }}
                title="点击查看溯源证据并复核"
              >
                <td style={{ width: 130 }}>{stdNo(m.standard_ref.standard_id)}</td>
                <td style={{ width: 70 }}>第{m.standard_ref.clause_id}条</td>
                <td>{info?.clause?.title || m.standard_ref.clause_id}</td>
                <td style={{ color: "var(--muted)" }}>
                  {item ? item.item_id + " " + item.name : "—"}
                </td>
                <td style={{ width: 60 }}>
                  <span className={"chip " + (m.confidence === "high" ? "green" : "yellow")}>
                    {m.confidence}
                  </span>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
