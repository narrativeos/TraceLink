// ============================================================================
// 解析任务提交对话框（只解析不入库）
// ----------------------------------------------------------------------------
// 选 PDF/图片 → 提交 kind='parse' 后台任务（MinerU 解析 + Popo 建树），产物落
// ~/.TraceLink/parse 并把溯源写入 parse_artifacts 表；**不写标准库/报告库**。
// 诚实性：提交前如实显示当前端点与出境状态；远端未开开关时说明「会被拒绝」
// （判据来自后端 net_class，前端不自行猜本机）。
// ============================================================================
import { useState, useEffect } from "react";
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
import { ScanSearch, FolderOpen, Loader2, X } from "lucide-react";
import { db, isTauri } from "../../persistence";
import { loadParseSettings, parseEgressNote } from "../../parse/settings";

const FILE_FILTERS = [{ name: "文档", extensions: ["pdf", "png", "jpg", "jpeg"] }];

export default function ParseImportDialog({ open, onOpenChange, onJobsStarted }) {
  const [files, setFiles] = useState([]); // 选中的绝对路径
  const [settings, setSettings] = useState(null);
  const [submitting, setSubmitting] = useState(false);
  const [force, setForce] = useState(false);

  useEffect(() => {
    if (!open) {
      setFiles([]);
      setSubmitting(false);
      return;
    }
    if (!isTauri) return;
    let cancelled = false;
    loadParseSettings()
      .then((s) => {
        if (!cancelled) setSettings(s);
      })
      .catch((e) => console.warn("[parse] 读取解析设置失败:", e));
    return () => {
      cancelled = true;
    };
  }, [open]);

  const pickFiles = async () => {
    try {
      const { open: openDialog } = await import("@tauri-apps/plugin-dialog");
      const sel = await openDialog({
        multiple: true,
        title: "选择要解析的 PDF / 图片",
        filters: FILE_FILTERS,
      });
      if (!sel) return;
      const paths = Array.isArray(sel) ? sel : [sel];
      setFiles((prev) => Array.from(new Set([...prev, ...paths])));
    } catch (e) {
      toast.error("选择文件失败：" + (e?.message || e));
    }
  };

  const submit = async () => {
    if (!files.length) {
      toast.error("请先选择要解析的文件");
      return;
    }
    setSubmitting(true);
    const failed = [];
    let ok = 0;
    for (const p of files) {
      try {
        await db.startParseJob(p, null, force);
        ok += 1;
      } catch (e) {
        failed.push(`${p.split("/").pop()}：${e?.message || e}`);
      }
    }
    setSubmitting(false);
    if (ok) {
      onJobsStarted?.();
      toast.success(`已提交 ${ok} 个解析任务，进度在「数据资料库 → 导入任务」`);
    }
    if (failed.length) {
      toast.error(`${failed.length} 个提交失败：${failed[0]}`);
      return;
    }
    onOpenChange(false);
  };

  const note = settings ? parseEgressNote(settings) : null;

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-lg">
        <DialogHeader>
          <span className="icon-tile blue">
            <ScanSearch size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>解析 PDF（MinerU + Popo，后台任务）</DialogTitle>
            <DialogDescription>
              自提解析链路：产物落本机 ~/.TraceLink/parse，溯源（sha / 版本 / tier /
              模型）写入数据库。 只产出解析产物，不写入标准库 / 报告库。
            </DialogDescription>
          </div>
        </DialogHeader>
        <div className="grid gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="outline" size="sm" onClick={pickFiles} disabled={submitting}>
              <FolderOpen size={13} /> 选择文件
            </Button>
            <span className="text-muted-foreground text-[11px]">
              支持 pdf / png / jpg（可多选）
            </span>
          </div>
          {files.length > 0 && (
            <div className="max-h-40 overflow-y-auto">
              {files.map((p) => (
                <div
                  key={p}
                  className="border-border/40 flex items-center gap-2 border-b py-1 text-[11px] last:border-0"
                >
                  <span className="min-w-0 flex-1 truncate" title={p}>
                    {p.split("/").pop()}
                  </span>
                  <button
                    className="act-btn"
                    onClick={() => setFiles((prev) => prev.filter((x) => x !== p))}
                  >
                    <X size={12} />
                  </button>
                </div>
              ))}
            </div>
          )}
          <label className="flex cursor-pointer items-start gap-2 text-[11px]">
            <input
              type="checkbox"
              className="mt-1"
              checked={force}
              onChange={(e) => setForce(e.target.checked)}
            />
            <span className="text-foreground">
              忽略已落盘产物，重新解析
              <span className="text-muted-foreground block text-[10.5px]">
                默认复用：同一 PDF sha + 同一 MinerU tier + 同一 Popo 模型 ⇒ 跳过
                MinerU/Popo，不重复消耗配额
              </span>
            </span>
          </label>
          {settings && (
            <div className="text-muted-foreground text-[11px]">
              当前配置：MinerU {settings.mineru_base}（tier {settings.tier || "服务端默认"}）· Popo{" "}
              {settings.popo_base}（模型 {settings.popo_model}）
            </div>
          )}
          {note && (
            <div
              className={
                note.tone === "err"
                  ? "text-red text-[11px]"
                  : note.tone === "warn"
                    ? "text-yellow text-[11px]"
                    : "text-muted-foreground text-[11px]"
              }
            >
              {note.text}
            </div>
          )}
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            取消
          </Button>
          <Button onClick={submit} disabled={submitting || !files.length}>
            {submitting ? <Loader2 size={13} className="animate-spin" /> : <ScanSearch size={13} />}
            开始解析（{files.length}）
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
