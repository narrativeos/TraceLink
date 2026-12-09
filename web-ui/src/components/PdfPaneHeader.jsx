// ============================================================================
// PDF 浏览导航条：上一页/下一页/跳页/文件名
// 从 ReportDetailDialog 拆出（P3）：「检测项」左栏与「原文」Tab 共用
// ============================================================================
import { ChevronLeft, ChevronRight } from "lucide-react";

export default function PdfPaneHeader({
  page,
  numPages,
  gotoPage,
  jumpInput,
  setJumpInput,
  pdfInfo,
}) {
  return (
    <div className="border-border flex flex-none items-center gap-1.5 border-b bg-white px-3 py-2">
      <span className="mr-1 text-[11px] font-semibold text-slate-500">原文 PDF</span>
      <button
        className="act-btn"
        onClick={() => gotoPage(page - 1)}
        disabled={page <= 1}
        title="上一页"
      >
        <ChevronLeft size={13} />
      </button>
      <span className="min-w-[52px] text-center text-[11px] text-slate-600 tabular-nums">
        {page} / {numPages || "…"}
      </span>
      <button
        className="act-btn"
        onClick={() => gotoPage(page + 1)}
        disabled={numPages > 0 && page >= numPages}
        title="下一页"
      >
        <ChevronRight size={13} />
      </button>
      <input
        className="field-input h-6 w-14 px-1.5 text-center text-[11px]"
        placeholder="跳页"
        value={jumpInput}
        onChange={(e) => setJumpInput(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            gotoPage(jumpInput);
            setJumpInput("");
          }
        }}
      />
      {pdfInfo?.fileName && (
        <span
          className="text-muted-foreground ml-auto max-w-[38%] truncate text-[10.5px]"
          title={pdfInfo.path}
        >
          {pdfInfo.fileName}
        </span>
      )}
    </div>
  );
}
