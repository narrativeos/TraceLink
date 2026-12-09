// ============================================================================
// PDF 页面内容区：查找中 / 未找到 / 加载失败 / 渲染成功 / 加载中
// 从 ReportDetailDialog 拆出（P3）：「检测项」左栏与「原文」Tab 共用
// ============================================================================
import { FileQuestion, Loader2 } from "lucide-react";

export default function PdfPaneContent({ pdfReady, pdfInfo, pageState, page }) {
  if (!pdfReady) {
    return (
      <div className="text-muted-foreground flex h-full items-center justify-center gap-2 text-[12px]">
        <Loader2 size={14} className="animate-spin" /> 正在查找原始 PDF…
      </div>
    );
  }
  if (!pdfInfo || !pdfInfo.exists) {
    return (
      <div className="text-muted-foreground flex h-full flex-col items-center justify-center gap-2 text-center">
        <FileQuestion size={30} className="opacity-40" />
        <div className="text-[12.5px]">未找到原始 PDF</div>
        <div className="max-w-[80%] text-[11px] leading-relaxed">
          {pdfInfo
            ? "源文件路径已记录，但 PDF 文件不存在（可能已被移动或删除）"
            : "未记录原始 PDF 路径（该报告可能未通过 TraceView 导入）"}
        </div>
      </div>
    );
  }
  if (pageState.phase === "ok") {
    return (
      <div className="flex flex-col items-center gap-2">
        <img
          src={pageState.dataUrl}
          alt={`第 ${page} 页`}
          className="border-border border shadow-md"
          style={{ width: "100%", height: "auto" }}
        />
      </div>
    );
  }
  if (pageState.phase === "error") {
    return (
      <div className="text-muted-foreground flex h-full flex-col items-center justify-center gap-2 text-center">
        <FileQuestion size={30} className="opacity-40" />
        <div className="text-[12.5px]">PDF 加载失败</div>
        <div className="max-w-[85%] text-[11px] leading-relaxed break-all">{pageState.reason}</div>
      </div>
    );
  }
  return (
    <div className="text-muted-foreground flex h-full items-center justify-center gap-2 text-[12px]">
      <Loader2 size={14} className="animate-spin" /> 正在加载第 {page} 页…
    </div>
  );
}
