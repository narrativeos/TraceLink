// PDF 预览对话框：异步生成 PDF 后在 iframe 中预览，用户确认后可保存
import { useState, useEffect, useCallback, useRef } from "react";
import { toast } from "sonner";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Download, Loader2, FileText, X } from "lucide-react";
import { generatePdf, savePdf, exportFileName } from "../utils/exportPdf";
import { S } from "../data";

// 审计 X04：失败原文照登不指向可行动原因 —— 对常见成因归因提示
function errorHint(msg) {
  const m = String(msg || "");
  if (/enospc|no space|space left|磁盘空间/i.test(m)) return "磁盘空间不足，清理后重试。";
  if (/eacces|eperm|permission|denied|权限/i.test(m))
    return "权限不足，检查输出目录与写入权限后重试。";
  return "";
}

/**
 * @param {boolean} open
 * @param {function} onOpenChange
 */
export default function PdfPreviewDialog({ open, onOpenChange, onGoSignOff }) {
  const [phase, setPhase] = useState("idle"); // idle | generating | ready | error
  const [progress, setProgress] = useState({ current: 0, total: 0 });
  const [pdfDataUrl, setPdfDataUrl] = useState(null);
  const [blob, setBlob] = useState(null);
  const [error, setError] = useState(null);
  const [saving, setSaving] = useState(false);
  const [genId, setGenId] = useState(0); // 失败重试：递增即重跑生成（审计 X04：给出可行动的下一步）
  const iframeRef = useRef(null);

  // 打开时开始异步生成
  useEffect(() => {
    if (!open) {
      // 关闭时清理
      setPhase("idle");
      setPdfDataUrl(null);
      setBlob(null);
      setError(null);
      setProgress({ current: 0, total: 0 });
      return;
    }
    let cancelled = false;
    setPhase("generating");
    setProgress({ current: 0, total: 0 });
    setError(null);

    generatePdf((current, total) => {
      if (!cancelled) setProgress({ current, total });
    })
      .then((result) => {
        if (cancelled) return;
        setPdfDataUrl(result.dataUrl);
        setBlob(result.blob);
        setPhase("ready");
      })
      .catch((e) => {
        if (cancelled) return;
        console.error("[PdfPreview] 生成失败:", e);
        setError(e?.message || String(e));
        setPhase("error");
      });

    return () => {
      cancelled = true;
    };
  }, [open, genId]);

  const handleSave = useCallback(async () => {
    if (!blob || saving) return;
    setSaving(true);
    try {
      const result = await savePdf(blob);
      if (result === null) {
        // 用户取消
      } else {
        toast.success("PDF 已保存：" + result);
        onOpenChange(false);
      }
    } catch (e) {
      console.error(e);
      const msg = e?.message || e;
      const hint = errorHint(msg);
      toast.error("保存失败：" + msg + (hint ? " —— " + hint : ""));
    } finally {
      setSaving(false);
    }
  }, [blob, saving, onOpenChange]);

  const handleClose = useCallback(() => {
    onOpenChange(false);
  }, [onOpenChange]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="pdf-preview-dialog flex h-[85vh] max-h-[90vh] w-[85vw] max-w-[90vw] flex-col gap-0 overflow-hidden p-0">
        <DialogHeader className="border-border shrink-0 border-b px-5 pt-4 pb-3">
          <DialogTitle className="flex items-center gap-2 text-sm">
            <FileText size={16} className="text-muted-foreground" />
            PDF 预览
            {phase === "ready" && (
              <span className="text-muted-foreground text-xs font-normal">
                · {exportFileName()}
              </span>
            )}
          </DialogTitle>
          <DialogDescription className="text-xs">
            {phase === "ready" ? "预览完成后点击「保存」导出到磁盘" : ""}
          </DialogDescription>
        </DialogHeader>

        {/* 内容区 */}
        <div className="bg-muted/30 relative min-h-0 flex-1">
          {phase === "generating" && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-3">
              <Loader2 size={28} className="text-muted-foreground animate-spin" />
              <div className="text-muted-foreground text-sm">
                正在生成 PDF
                {progress.total > 0 && (
                  <span className="ml-1 font-mono">
                    {progress.current} / {progress.total} 页
                  </span>
                )}
              </div>
              {/* 进度条 */}
              {progress.total > 0 && (
                <div className="bg-border h-1.5 w-48 overflow-hidden rounded-full">
                  <div
                    className="bg-primary h-full rounded-full transition-all duration-200"
                    style={{ width: `${(progress.current / progress.total) * 100}%` }}
                  />
                </div>
              )}
            </div>
          )}

          {phase === "error" && (
            <div className="text-destructive absolute inset-0 flex flex-col items-center justify-center gap-2 text-sm">
              <X size={24} />
              <span>生成失败：{error}</span>
              {errorHint(error) && (
                <span className="text-muted-foreground text-xs">{errorHint(error)}</span>
              )}
              <Button size="sm" variant="outline" onClick={() => setGenId((v) => v + 1)}>
                重试
              </Button>
            </div>
          )}

          {phase === "ready" && pdfDataUrl && (
            <iframe
              ref={iframeRef}
              src={pdfDataUrl + "#view=FitH"}
              title="PDF 预览"
              className="h-full w-full border-0"
            />
          )}
        </div>

        {/* 未送签警示（审计发现 4 · V01→V03 出路）：提示而非拦截 ——
            单人操作口径，导出可继续，但签字栏空白必须提前告知，不能事后才发现 */}
        {open && S.data?.alignment_session && !S.data.alignment_session.signature && (
          <div className="border-border flex shrink-0 items-center justify-between gap-3 border-t bg-amber-50 px-5 py-2 text-xs text-amber-800">
            <span>本会话尚未送签 · 导出物签字栏将留空（单人可本人自签，留痕即达标）。</span>
            {onGoSignOff && (
              <Button size="sm" variant="outline" onClick={onGoSignOff}>
                去送签
              </Button>
            )}
          </div>
        )}

        <DialogFooter className="border-border shrink-0 gap-2 border-t px-5 py-3">
          <Button variant="ghost" size="sm" onClick={handleClose} disabled={phase === "generating"}>
            关闭
          </Button>
          <Button size="sm" onClick={handleSave} disabled={phase !== "ready" || saving}>
            {saving ? <Loader2 size={13} className="animate-spin" /> : <Download size={13} />}
            {saving ? "保存中…" : "保存 PDF"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
