// ============================================================================
// 报告库视图（报告工作台 · 主界面）
// ----------------------------------------------------------------------------
// 需求 4：报告是日常场景，报告工作台是主界面。展示报告库列表，
// 点击报告打开详情（阶段 B 提升为页面，阶段 A 先用 ReportDetailDialog）。
// 数据源：listReportLibrary()（摘要）+ REPORT_LIBRARY（完整对象）。
// ============================================================================
import { useState, useEffect } from "react";
import { FileText, Plus, Database, GitCompareArrows } from "lucide-react";
import { Button } from "@/components/ui/button";
import { listReportLibrary, REPORT_LIBRARY } from "../data";

function fmtTime(iso) {
  if (!iso) return "";
  return iso.slice(0, 16).replace("T", " ");
}

export default function ReportLibraryView({ onOpenReport, onImportReport, onAlign, version = 0 }) {
  const [rpts, setRpts] = useState([]);
  useEffect(() => {
    setRpts(listReportLibrary());
  }, [version]);

  return (
    <div className="panel panel-fill">
      <div className="panel-h">
        <h2>报告库</h2>
        <span className="hint">{rpts.length} 份报告 · 点击打开详情</span>
        <div style={{ flex: 1 }} />
        <Button size="sm" onClick={onImportReport}>
          <Plus size={14} /> 导入报告
        </Button>
      </div>
      <div className="panel-b">
        {rpts.length === 0 ? (
          <div className="empty-state">
            <Database size={28} />
            <span className="t1">暂无报告</span>
            <span className="t2">导入检测报告开始对齐</span>
          </div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 8, padding: 8 }}>
            {rpts.map((r) => (
              <div
                key={r.report_no}
                className="list-card"
                onClick={() => onOpenReport(REPORT_LIBRARY[r.report_no]?.report)}
              >
                <div className="flex items-center gap-2">
                  <FileText size={14} className="text-[var(--muted)]" />
                  <b>{r.report_no}</b>
                  {r.product_name && (
                    <span className="hint">
                      {r.product_name}
                      {r.product_model ? " " + r.product_model : ""}
                    </span>
                  )}
                  <div style={{ flex: 1 }} />
                  <span className={"chip " + (r.status === "ok" ? "green" : "gray")}>
                    {r.status === "ok" ? "已导入" : r.status}
                  </span>
                </div>
                <div
                  className="mt-1 flex items-center gap-3"
                  style={{ fontSize: 11, color: "var(--muted)" }}
                >
                  {r.voltage_class && <span>{r.voltage_class}</span>}
                  <span>
                    {r.item_count} 检测项 · {r.measured_count} 有实测
                  </span>
                  {r.declared_count > 0 && <span>{r.declared_count} 声明标准</span>}
                  <span>{fmtTime(r.imported_at)}</span>
                  <div style={{ flex: 1 }} />
                  {/* 首页直达发起对齐（审计发现 2）：高频起点不再绕道资料库浮层 */}
                  {onAlign && REPORT_LIBRARY[r.report_no]?.report && (
                    <Button
                      variant="outline"
                      size="sm"
                      style={{ fontSize: 11, height: 22, padding: "0 8px" }}
                      onClick={(e) => {
                        e.stopPropagation();
                        onAlign(REPORT_LIBRARY[r.report_no].report);
                      }}
                    >
                      <GitCompareArrows size={12} /> 发起对齐
                    </Button>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
