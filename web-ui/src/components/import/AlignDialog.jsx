// ============================================================================
// 发起对齐对话框：报告列表入口，包装 AlignStep
// ============================================================================
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { GitCompareArrows } from "lucide-react";
import AlignStep from "./AlignStep";

export default function AlignDialog({
  open,
  onOpenChange,
  report,
  onSessionReady,
  onNeedSettings,
  onGoImportStandard,
  // 阶段 D：匹配完成回调（App 层打开匹配确认视图）
  onMatchReady,
}) {
  if (!report) return null;

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-xl">
        <DialogHeader>
          <span className="icon-tile accent">
            <GitCompareArrows size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>发起对齐 · {report.report_no}</DialogTitle>
            <DialogDescription>
              首先检查报告声明的标准是否就位，再按适用对象推荐标准（默认勾选），可增减后确认。
              执行匹配 → 人工确认映射 → 检测项目检验，生成新的对齐会话（不覆盖历史结果）。
              关闭对话框不会中断对齐，进度可在右下角悬浮卡查看。
            </DialogDescription>
          </div>
        </DialogHeader>
        <AlignStep
          key={report.report_no}
          report={report}
          onSessionReady={(id) => {
            onSessionReady?.(id);
            onOpenChange(false);
          }}
          onMatchReady={(id) => {
            onMatchReady?.(id);
            onOpenChange(false);
          }}
          onNeedSettings={onNeedSettings}
          onGoImportStandard={onGoImportStandard}
        />
      </DialogContent>
    </Dialog>
  );
}
