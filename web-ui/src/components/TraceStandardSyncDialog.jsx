// ============================================================================
// TraceStandard 仓库同步面板
// ----------------------------------------------------------------------------
// 把 TraceStandard 仓库（标准基线唯一权威来源）同步进本地库：
//   读 registry → 四步校验（SPEC §5）→ 增量入库（快照对账，未变即跳过）
//   → 溯源 + 审计（SPEC §9）。
// 嵌在「数据资料库」头部（act-btn 入口），弹窗形态，与 ParseSettingsPanel 同哲学：
// 命令真源在 Rust（import/trace_standard.rs），面板只渲染后端视图 + 触发同步。
// 诚实性约束：
//   · 仓库路径默认读后端缺省（TRACESTANDARD_HOME / ~/.TraceStandard），不自行猜；
//   · 部分失败逐条列出（标准号 + 原因），不笼统说「同步失败」；
//   · 跳过 = 快照未变的既有标准，明确显示数量，不与「新同步」混算。
// ============================================================================
import { useState, useEffect, useCallback } from "react";
import { toast } from "sonner";
import { RefreshCw, Database, BookOpen } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { db, isTauri } from "../persistence";
import { registerStandard } from "../data";

export default function TraceStandardSyncDialog({ open, onOpenChange, onSynced }) {
  const [status, setStatus] = useState(null); // { repoRoot, repoExists, syncedCount, synced[] }
  const [repoPath, setRepoPath] = useState("");
  const [syncing, setSyncing] = useState(false);
  const [result, setResult] = useState(null); // { synced, skipped, failed[], repoRoot }

  const loadStatus = useCallback(async () => {
    if (!isTauri) return;
    try {
      const s = await db.traceStandardStatus();
      setStatus(s);
      setRepoPath((p) => p || s?.repoRoot || "");
    } catch (e) {
      console.warn("[TraceStandardSync] 状态读取失败:", e);
    }
  }, []);

  useEffect(() => {
    if (open) {
      setResult(null);
      loadStatus();
    }
  }, [open, loadStatus]);

  const handleSync = async () => {
    if (!isTauri || syncing) return;
    setSyncing(true);
    setResult(null);
    try {
      const r = await db.syncTraceStandard(repoPath.trim() || undefined);
      setResult(r);
      if (r.synced > 0) {
        // 同步进内存标准库：按快照列重新拉取仓库来源标准（status.synced 即该集合）
        const fresh = await db.traceStandardStatus();
        for (const s of fresh?.synced ?? []) {
          try {
            const std = await db.getStandard(s.standard_id);
            if (std) registerStandard(std);
          } catch (e) {
            console.warn("[TraceStandardSync] 内存注册失败:", e);
          }
        }
        onSynced?.();
        toast.success(
          `TraceStandard 同步完成：新同步 ${r.synced} 个，跳过 ${r.skipped} 个（快照未变）`
        );
      } else {
        toast.info(`TraceStandard 无新内容：跳过 ${r.skipped} 个（快照未变）`);
      }
      if (r.failed?.length > 0) {
        toast.warning(`${r.failed.length} 个标准校验未过（未入库），详见面板`);
      }
      loadStatus();
    } catch (e) {
      toast.error("同步失败：" + (e?.message || e));
    } finally {
      setSyncing(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-xl">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Database size={15} /> TraceStandard 仓库同步
          </DialogTitle>
          <DialogDescription className="text-[11.5px]">
            标准基线（标准原文 + 校验方法/限值）的唯一权威来源。同步 = 读注册表 → 校验（manifest
            哈希 / 文件清单 / 派生 ID / 条数）→ 增量入库（快照未变即跳过）→ 溯源 +
            审计留痕。不覆盖本地 TraceView 导入的标准（快照对账只认仓库来源）。
          </DialogDescription>
        </DialogHeader>

        {/* 仓库路径 */}
        <div className="space-y-2">
          <label className="field-label">仓库路径</label>
          <input
            className="field-input w-full"
            placeholder="留空 = 缺省（TRACESTANDARD_HOME / ~/.TraceStandard）"
            value={repoPath}
            onChange={(e) => setRepoPath(e.target.value)}
            disabled={syncing}
          />
          {status && (
            <div className="text-muted-foreground text-[10.5px]">
              缺省位置：{status.repoRoot}
              {status.repoExists ? (
                <span className="chip green ml-2">存在</span>
              ) : (
                <span className="chip red ml-2">不存在</span>
              )}
              {status.syncedCount > 0 && (
                <span className="ml-2">本地已登记 {status.syncedCount} 个仓库来源标准</span>
              )}
            </div>
          )}
        </div>

        {/* 已同步清单 */}
        {status?.synced?.length > 0 && (
          <div className="space-y-1">
            <div className="field-label">已同步标准</div>
            <div className="max-h-40 space-y-1 overflow-y-auto rounded-md border p-2">
              {status.synced.map((s) => (
                <div key={s.standard_id} className="flex items-center gap-2 text-[11px]">
                  <BookOpen size={11} className="text-muted-foreground flex-none" />
                  <span className="flex-1 truncate">
                    {s.standard_no}
                    {s.standard_name ? ` · ${s.standard_name}` : ""}
                  </span>
                  <span className="text-muted-foreground" title="manifest 快照（对账依据）">
                    {s.snapshot?.slice(0, 8)}…
                  </span>
                </div>
              ))}
            </div>
          </div>
        )}

        {/* 同步结果 */}
        {result && (
          <div className="space-y-2 rounded-md border p-3">
            <div className="text-[11.5px]">
              新同步 <b>{result.synced}</b> · 跳过（快照未变） <b>{result.skipped}</b>
              {result.failed?.length > 0 && (
                <>
                  {" · "}校验未过 <b className="text-red-600">{result.failed.length}</b>
                </>
              )}
            </div>
            {result.failed?.length > 0 && (
              <div className="max-h-32 space-y-1 overflow-y-auto">
                {result.failed.map((f) => (
                  <div key={f.standard_id} className="text-[10.5px] text-red-700">
                    <span className="font-mono">{f.standard_id}</span>：{f.reason}
                  </div>
                ))}
              </div>
            )}
          </div>
        )}

        <DialogFooter>
          <Button
            variant="outline"
            size="sm"
            onClick={() => onOpenChange(false)}
            disabled={syncing}
          >
            关闭
          </Button>
          <Button size="sm" onClick={handleSync} disabled={syncing || !status?.repoExists}>
            <RefreshCw size={12} className={syncing ? "animate-spin" : ""} />
            {syncing ? "同步中…" : "立即同步"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
