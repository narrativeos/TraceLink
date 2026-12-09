// ============================================================================
// 报告详情「概览」Tab：元数据 + 检测项统计 + 声明标准 + 导入溯源
// 从 ReportDetailDialog 提取（P3a），保持自包含（仅依赖 report + items props）
// ============================================================================
import ImportProvenancePanel from "./import/ImportProvenancePanel";

export default function ReportOverviewTab({ report, items }) {
  return (
    <div className="flex-1 space-y-3 overflow-y-auto p-4">
      <div className="grid grid-cols-2 gap-3">
        <div className="rounded-md border border-slate-200 p-3">
          <div className="text-muted-foreground mb-1 text-[10.5px]">报告信息</div>
          <div className="text-[12.5px] font-semibold text-slate-800">
            {report?.report_no || "—"}
          </div>
          <div className="mt-1 text-[11.5px] text-slate-600">
            {[report?.product_name, report?.product_model].filter(Boolean).join(" · ") || "—"}
          </div>
          {report?.manufacturer && (
            <div className="text-muted-foreground mt-0.5 text-[11px]">
              制造商：{report.manufacturer}
            </div>
          )}
          {report?.voltage_class && (
            <div className="text-muted-foreground mt-0.5 text-[11px]">
              电压等级：{report.voltage_class}
            </div>
          )}
          {report?.test_date && (
            <div className="text-muted-foreground mt-0.5 text-[11px]">
              试验日期：{report.test_date}
            </div>
          )}
        </div>
        <div className="rounded-md border border-slate-200 p-3">
          <div className="text-muted-foreground mb-1 text-[10.5px]">检测项统计</div>
          <div className="text-[12.5px] text-slate-700">{items.length} 个检测项</div>
          <div className="text-muted-foreground mt-0.5 text-[11px]">
            有页码：{items.filter((t) => t.page_no).length} · 有结论：
            {items.filter((t) => t.item_conclusion).length}
          </div>
          <div className="text-muted-foreground mt-0.5 text-[11px]">
            声明标准：{(report?.declared_standards || []).filter(Boolean).length} 项
          </div>
        </div>
      </div>
      {report?.subject && (
        <div className="rounded-md border border-slate-200 p-3">
          <div className="text-muted-foreground mb-1 text-[10.5px]">检测对象</div>
          <div className="text-[11.5px] text-slate-700">{report.subject}</div>
        </div>
      )}
      {(report?.declared_standards || []).filter(Boolean).length > 0 && (
        <div className="rounded-md border border-slate-200 p-3">
          <div className="text-muted-foreground mb-1 text-[10.5px]">声明执行标准</div>
          <div className="mt-1 flex flex-wrap gap-1.5">
            {(report?.declared_standards || []).filter(Boolean).map((s, i) => (
              <span key={i} className="chip blue text-[10.5px]">
                {s}
              </span>
            ))}
          </div>
        </div>
      )}
      {/* 阶段 E：导入溯源（流水线阶段 + 确认状态 + 修订历史，存活于自动归档） */}
      {report?.report_id && (
        <div className="rounded-md border border-slate-200 p-3">
          <div className="text-muted-foreground mb-1 text-[10.5px]">导入溯源</div>
          <ImportProvenancePanel
            targetType="report"
            targetId={report.report_id}
            itemNames={Object.fromEntries((items || []).map((t) => [t.item_id, t.name]))}
          />
        </div>
      )}
    </div>
  );
}
