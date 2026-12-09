// ============================================================================
// 导入修订时间线（UI 重设计 §3.3 增强 3：修订留痕）
// ----------------------------------------------------------------------------
// 展示 get_import_revisions 返回的 { item_revisions, stage_confirms }：
//   - 检测项修订：谁 / 何时 / 字段 / 原值 → 新值 / 备注
//   - 阶段确认：谁 / 何时 / 确认了哪个阶段
// 数据来自 audit_log（v51 哈希链，append-only），只读展示。
// ============================================================================
import { formatLocalTime } from "../../utils/time";

const FIELD_LABEL = {
  name: "名称",
  test_method: "试验方法",
  measured_values: "实测值",
  item_conclusion: "结论",
};

function parseDetail(s) {
  try {
    return typeof s === "string" ? JSON.parse(s) : s || {};
  } catch {
    return {};
  }
}

export default function RevisionTimeline({ revisions, itemNames }) {
  const items = revisions?.item_revisions || [];
  const confirms = revisions?.stage_confirms || [];
  if (!items.length && !confirms.length) {
    return <div className="text-muted-foreground py-2 text-[11px]">暂无修订 / 确认记录</div>;
  }
  return (
    <div className="grid gap-1.5">
      {items.map((r, i) => {
        const d = parseDetail(r.detail);
        const name = itemNames?.[r.entity_id] || r.entity_id;
        return (
          <div key={"ir" + i} className="border-border/40 rounded border px-2 py-1 text-[11px]">
            <div className="flex items-center gap-1.5">
              <span className="chip blue flex-none">修订</span>
              <span className="min-w-0 flex-1 truncate" title={name}>
                {name}
              </span>
              <span className="text-muted-foreground flex-none tabular-nums">
                {formatLocalTime(r.ts)}
              </span>
            </div>
            <div className="mt-0.5 text-slate-700">
              {FIELD_LABEL[d.field] || d.field}：
              <span className="text-muted-foreground line-through">{d.from || "（空）"}</span>
              {" → "}
              <span className="font-medium">{d.to || "（空）"}</span>
            </div>
            {(d.note || r.actor) && (
              <div className="text-muted-foreground mt-0.5">
                {r.actor ? r.actor + " · " : ""}
                {d.note || ""}
              </div>
            )}
          </div>
        );
      })}
      {confirms.map((r, i) => {
        const d = parseDetail(r.detail);
        return (
          <div key={"sc" + i} className="border-border/40 rounded border px-2 py-1 text-[11px]">
            <div className="flex items-center gap-1.5">
              <span className="chip green flex-none">确认</span>
              <span className="min-w-0 flex-1">阶段「{d.stage}」</span>
              <span className="text-muted-foreground flex-none tabular-nums">
                {formatLocalTime(r.ts)}
              </span>
            </div>
            {r.actor && <div className="text-muted-foreground mt-0.5">{r.actor}</div>}
          </div>
        );
      })}
    </div>
  );
}
