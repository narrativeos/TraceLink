// 打印专用版式（PDF 导出）：单栏线性文档流，列举模式
// 数据源为当前会话 S；渲染到屏幕外 #print-root（宽 794px = A4@96dpi），
// exportPdf.js 对该容器逐页截图并切分为 A4 页（见 utils/exportPdf.js）
// 分页控制标记（由 exportPdf.js 消费）：
//   data-pb-avoid = 该元素不跨页切断（表格行 / 分组头 / 指标块）
//   data-pb-before = 该元素不孤悬页底（章节标题 / 表头）
import {
  ReportHeader,
  SummarySection,
  ChapterCoverageSection,
  IssuesSection,
  StandardsSection,
  ReportItemsSection,
  UnmatchedSection,
  DocFooter,
} from "./PrintReportSections";

export default function PrintReport() {
  return (
    <div className="pr-doc">
      <ReportHeader />
      <SummarySection />
      <ChapterCoverageSection />
      <IssuesSection />
      <StandardsSection />
      <ReportItemsSection />
      <UnmatchedSection />
      <DocFooter />
    </div>
  );
}
