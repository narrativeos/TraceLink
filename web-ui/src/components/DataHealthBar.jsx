import { useState, useEffect, useCallback } from "react";
import { BookOpen, FileText, ClipboardCheck, AlertTriangle } from "lucide-react";
import { db, isTauri } from "../persistence";

// 数据健康总览（UI 重设计 §6.3）：让「数据层每一步进展」在顶层可见。
// 单一 DB 命令 get_data_health 聚合四指标（DB 是唯一事实源，前端只展示）：
//   标准库 N（M 本体完整）· 报告库 K（J 已对齐）· 待复核 X · 导入失败 Y
// 点击跳对应区域；version（库/会话变更）变化时重新拉取。浏览器模式无 DB，不渲染。
export default function DataHealthBar({ onAreaChange, onOpenLibrary, version }) {
  const [health, setHealth] = useState(null);

  const load = useCallback(async () => {
    if (!isTauri) return;
    try {
      const h = await db.getDataHealth();
      if (h) setHealth(h);
    } catch (e) {
      console.error("[health] 数据健康加载失败:", e);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load, version]);

  if (!health) return null;

  return (
    <div className="hdr-health">
      <span className="health-label">数据健康</span>
      <button
        type="button"
        className="health-item"
        onClick={() => onAreaChange("standard")}
        title="查看标准管理区"
      >
        <BookOpen size={12} />
        标准库 {health.standards}
        <span className="health-sub">{health.standards_ontology_done} 本体完整</span>
      </button>
      <button
        type="button"
        className="health-item"
        onClick={() => onAreaChange("report")}
        title="查看报告工作台"
      >
        <FileText size={12} />
        报告库 {health.reports}
        <span className="health-sub">{health.reports_aligned} 已对齐</span>
      </button>
      <button
        type="button"
        className="health-item"
        onClick={() => onAreaChange("report")}
        title="待复核映射（在对齐会话中逐条复核）"
      >
        <ClipboardCheck size={12} />
        待复核 {health.pending_reviews}
      </button>
      <button
        type="button"
        className={"health-item" + (health.import_failed > 0 ? " warn" : "")}
        onClick={onOpenLibrary}
        title="查看数据资料库（导入任务）"
      >
        <AlertTriangle size={12} />
        导入失败 {health.import_failed}
      </button>
    </div>
  );
}
