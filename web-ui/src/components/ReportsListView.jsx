// 报告列表视图：报告卡片列表（领域标签、检测项统计、操作按钮）
import { FileText, Eye, GitCompareArrows, Trash2 } from "lucide-react";
import {
  ContextMenu,
  ContextMenuTrigger,
  ContextMenuContent,
  ContextMenuItem,
} from "./ui/context-menu";

function fmtTime(iso) {
  if (!iso) return "";
  return iso.slice(0, 16).replace("T", " ");
}

export default function ReportsListView({
  rpts,
  domainNameMap,
  rptRefCount,
  deleting,
  onDetail,
  onAlign,
  onDelete,
}) {
  if (rpts.length === 0) {
    return (
      <div className="empty-state">
        <FileText size={28} />
        <span className="t1">报告库为空</span>
        <span className="t2">点击下方「导入报告」添加</span>
      </div>
    );
  }
  return (
    <>
      {rpts.map((r) => (
        // 右键菜单（HIG Rule 1.4）：与卡片操作按钮同一套命令
        <ContextMenu key={r.report_no}>
          <ContextMenuTrigger asChild>
            <div className="list-card">
              <div className="flex items-start gap-2.5">
                <span className="icon-tile amber">
                  <FileText size={15} />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    <span className="min-w-0 truncate text-[12.5px] font-semibold text-slate-800">
                      {r.report_no}
                    </span>
                  </div>
                  {(r.product_name || r.product_model) && (
                    <div className="text-muted-foreground mt-0.5 truncate text-[11px]">
                      {[r.product_name, r.product_model].filter(Boolean).join(" ")}
                    </div>
                  )}
                </div>
              </div>
              <div className="mt-2 flex flex-wrap items-center gap-1.5 pl-[42px]">
                {r.domain_id && domainNameMap[r.domain_id] && (
                  <span className="chip blue" title="领域">
                    ◈ {domainNameMap[r.domain_id]}
                  </span>
                )}
                <span className="chip gray">{r.item_count} 检测项</span>
                {r.item_count > 0 && r.measured_count < r.item_count && (
                  <span
                    className="chip yellow"
                    title={`${r.item_count - r.measured_count} 项缺少实测值`}
                  >
                    {r.measured_count}/{r.item_count} 有值
                  </span>
                )}
                {r.declared_count > 0 && (
                  <span className="chip blue" title={r.declared_standards?.join("、")}>
                    声明 {r.declared_count} 标准
                  </span>
                )}
                {rptRefCount(r.report_no) > 0 && (
                  <span className="chip blue">{rptRefCount(r.report_no)} 个对齐会话</span>
                )}
                {r.imported_at && (
                  <span className="text-muted-foreground text-[10.5px]">
                    {fmtTime(r.imported_at)}
                  </span>
                )}
              </div>
              <div className="actions">
                <button className="act-btn" onClick={() => onDetail(r)}>
                  <Eye size={12} /> 详情
                </button>
                <button className="act-btn primary" onClick={() => onAlign(r)}>
                  <GitCompareArrows size={12} /> 发起对齐
                </button>
                <button
                  className="act-btn danger"
                  onClick={(e) => onDelete(e, r)}
                  disabled={deleting === r.report_no}
                >
                  <Trash2 size={12} /> {deleting === r.report_no ? "删除中…" : "删除"}
                </button>
              </div>
            </div>
          </ContextMenuTrigger>
          <ContextMenuContent>
            <ContextMenuItem onSelect={() => onDetail(r)}>
              <Eye size={12} /> 查看详情
            </ContextMenuItem>
            <ContextMenuItem onSelect={() => onAlign(r)}>
              <GitCompareArrows size={12} /> 发起对齐
            </ContextMenuItem>
            <ContextMenuItem destructive onSelect={(e) => onDelete(e, r)}>
              <Trash2 size={12} /> 删除报告
            </ContextMenuItem>
          </ContextMenuContent>
        </ContextMenu>
      ))}
    </>
  );
}
