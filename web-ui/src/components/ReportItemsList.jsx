// ============================================================================
// 报告详情 - 检测项列表：编号/名称/页码/结论 + 展开（方法/实测/所测）
// 从 ReportDetailDialog 拆出（P3）
// 阶段 E：展开区加「修订」入口（识别错误修订 + 留痕，revise_report_item）
// ============================================================================
import { useState } from "react";
import MeasuredTable from "./MeasuredTable";
import ReviseItemDialog from "./import/ReviseItemDialog";

export default function ReportItemsList({
  filtered,
  selected,
  expanded,
  onPageItems,
  itemOntoByItem,
  onItemClick,
  reportId,
  onRevised,
}) {
  const [reviseItem, setReviseItem] = useState(null);
  return (
    <>
      {filtered.map((t) => {
        const measured = Array.isArray(t.measured_values) ? t.measured_values : [];
        return (
          <div
            key={t.item_id}
            className={
              "cmp-row" +
              (selected === t.item_id ? " sel" : "") +
              (onPageItems.has(t.item_id) ? " on-page" : "")
            }
            onClick={() => onItemClick(t)}
          >
            <div className="flex items-center gap-2">
              <span className="w-14 flex-none font-mono text-[11px] text-slate-400">
                {t.item_id}
              </span>
              <span className="flex-1 truncate text-[12.5px] text-slate-700" title={t.name}>
                {t.name}
              </span>
              {t.page_no ? (
                <span className="chip blue flex-none">P.{t.page_no}</span>
              ) : (
                <span className="chip gray flex-none">无页码</span>
              )}
              {t.item_conclusion && (
                <span className="chip green max-w-16 flex-none truncate" title={t.item_conclusion}>
                  {t.item_conclusion}
                </span>
              )}
            </div>
            {expanded === t.item_id && (
              <div className="mt-1.5 mb-1 space-y-1 pl-16 text-[11.5px] leading-relaxed">
                {t.test_method && (
                  <div className="text-slate-600">
                    <span className="text-slate-400">方法：</span>
                    {t.test_method}
                  </div>
                )}
                {measured.length > 0 && (
                  <div>
                    <span className="text-slate-400">实测：</span>
                    <MeasuredTable measuredValues={measured} tableData={t.table_data} />
                  </div>
                )}
                {!t.test_method && measured.length === 0 && (
                  <div className="text-slate-400">（无方法 / 实测值）</div>
                )}
                {(itemOntoByItem[t.item_id] || []).length > 0 && (
                  <div className="flex flex-wrap gap-1">
                    <span className="self-center text-slate-400">所测：</span>
                    {itemOntoByItem[t.item_id].map((l, i) => (
                      <span
                        key={i}
                        className="chip blue text-[10px]"
                        title="measures（检测项 → 概念）"
                      >
                        {l.conceptName || l.conceptId}
                        {l.propertyName ? ` · ${l.propertyName}` : ""}
                      </span>
                    ))}
                  </div>
                )}
                {/* 阶段 E：识别错误修订入口 */}
                {reportId && (
                  <div className="pt-0.5">
                    <button
                      className="chip blue cursor-pointer text-[10px] hover:opacity-80"
                      onClick={(e) => {
                        e.stopPropagation();
                        setReviseItem(t);
                      }}
                    >
                      ✎ 修订（留痕）
                    </button>
                  </div>
                )}
              </div>
            )}
          </div>
        );
      })}
      {filtered.length === 0 && (
        <div className="text-muted-foreground py-10 text-center text-[11.5px]">无匹配检测项</div>
      )}
      <ReviseItemDialog
        open={!!reviseItem}
        item={reviseItem}
        reportId={reportId}
        onOpenChange={(v) => !v && setReviseItem(null)}
        onRevised={onRevised}
      />
    </>
  );
}
