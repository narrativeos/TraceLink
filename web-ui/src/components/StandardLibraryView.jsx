// ============================================================================
// 标准库视图（标准管理区 · 偏管理）
// ----------------------------------------------------------------------------
// 需求 3：标准侧偏管理页面。展示标准库列表，点击标准打开详情
// （阶段 B 提升为页面，阶段 A 先用 StandardDetailDialog）。
// 数据源：listStandardLibrary()（摘要）+ STANDARD_LIBRARY（完整对象）。
// ============================================================================
import { useState, useEffect } from "react";
import { BookOpen, Plus, Database } from "lucide-react";
import { Button } from "@/components/ui/button";
import { listStandardLibrary, STANDARD_LIBRARY } from "../data";

function fmtTime(iso) {
  if (!iso) return "";
  return iso.slice(0, 16).replace("T", " ");
}

export default function StandardLibraryView({ onOpenStd, onImportStandard, version = 0 }) {
  const [stds, setStds] = useState([]);
  useEffect(() => {
    setStds(listStandardLibrary());
  }, [version]);

  return (
    <div className="panel panel-fill">
      <div className="panel-h">
        <h2>标准库</h2>
        <span className="hint">{stds.length} 份标准 · 点击打开详情</span>
        <div style={{ flex: 1 }} />
        <Button size="sm" onClick={onImportStandard}>
          <Plus size={14} /> 导入标准
        </Button>
      </div>
      <div className="panel-b">
        {stds.length === 0 ? (
          <div className="empty-state">
            <Database size={28} />
            <span className="t1">暂无标准</span>
            <span className="t2">导入检测标准开始对齐</span>
          </div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 8, padding: 8 }}>
            {stds.map((s) => (
              <div
                key={s.standard_id}
                className="list-card"
                onClick={() => onOpenStd(STANDARD_LIBRARY[s.standard_id]?.std)}
              >
                <div className="flex items-center gap-2">
                  <BookOpen size={14} className="text-[var(--muted)]" />
                  <b>{s.standard_no}</b>
                  <span className="hint">{s.standard_name}</span>
                  <div style={{ flex: 1 }} />
                  {s.failed_count > 0 && (
                    <span className="chip amber">{s.failed_count} 标注失败</span>
                  )}
                  <span className={"chip " + (s.has_scope ? "blue" : "gray")}>
                    {s.has_scope ? "有本体" : "无本体"}
                  </span>
                </div>
                <div
                  className="mt-1 flex items-center gap-3"
                  style={{ fontSize: 11, color: "var(--muted)" }}
                >
                  <span>{s.nature || "—"}</span>
                  <span>
                    {s.clause_count} 条款 · {s.testable_count} 可测
                  </span>
                  <span>{fmtTime(s.imported_at)}</span>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
