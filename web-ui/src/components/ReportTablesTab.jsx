// ============================================================================
// 报告详情「表格」Tab：实测值汇总
// 从 ReportDetailDialog 提取（P3a），保持自包含（仅依赖 items prop）
// ============================================================================
import MeasuredTable from "./MeasuredTable";

export default function ReportTablesTab({ items }) {
  const withTables = items.filter(
    (t) => Array.isArray(t.measured_values) && t.measured_values.length > 0
  );
  return (
    <div className="flex-1 space-y-3 overflow-y-auto p-4">
      {withTables.length === 0 ? (
        <div className="text-muted-foreground py-10 text-center text-[11.5px]">无实测值表格</div>
      ) : (
        withTables.map((t) => (
          <div key={t.item_id} className="rounded-md border border-slate-200 p-3">
            <div className="mb-1.5 text-[12px] font-semibold text-slate-700">
              <span className="mr-1.5 font-mono text-[11px] text-slate-400">{t.item_id}</span>
              {t.name}
            </div>
            <MeasuredTable measuredValues={t.measured_values} tableData={t.table_data} />
          </div>
        ))
      )}
    </div>
  );
}
