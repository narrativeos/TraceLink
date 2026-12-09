// ============================================================================
// 领域建议弹窗：流水线完成后展示 LLM 的领域分类建议
// 领域是相对抽象的分类概念（行业只是其中一种，如 电力 / 出版），与本体（概念树）正交
// 用户可接受 / 拒绝 / 手动选择其他领域
// ============================================================================
import { useState, useEffect } from "react";
import { toast } from "sonner";
import { db, isTauri } from "../persistence";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Check, X, Sparkles } from "lucide-react";

export default function DomainSuggestionDialog({ open, onOpenChange, suggestions, onResolved }) {
  const [domains, setDomains] = useState([]);
  const [selected, setSelected] = useState({}); // { suggestionId: domainId }
  const [resolving, setResolving] = useState(false);

  useEffect(() => {
    if (open && isTauri) {
      db.listDomains()
        .then(setDomains)
        .catch(() => {});
    }
  }, [open]);

  if (!open || !suggestions?.length) return null;

  const handleAccept = async (sug) => {
    setResolving(true);
    try {
      // 如果建议的领域不存在，先创建
      let domainId = "domain-" + sug.suggestedDomain.replace(/\s+/g, "-").toLowerCase();
      const existing = domains.find((d) => d.name === sug.suggestedDomain);
      if (!existing) {
        await db.createDomain(domainId, sug.suggestedDomain, "由 LLM 自动创建");
        setDomains((prev) => [...prev, { id: domainId, name: sug.suggestedDomain }]);
      } else {
        domainId = existing.id;
      }
      await db.resolveDomainSuggestion(sug.id, true, domainId);
      await db.assignDomain(sug.standardId, domainId);
      toast.success(`已归入「${sug.suggestedDomain}」`);
      onResolved?.(sug.id);
    } catch (e) {
      toast.error("操作失败：" + (e.message || String(e)));
    } finally {
      setResolving(false);
    }
  };

  const handleReject = async (sug) => {
    setResolving(true);
    try {
      await db.resolveDomainSuggestion(sug.id, false, null);
      toast.info("已拒绝建议");
      onResolved?.(sug.id);
    } catch (e) {
      toast.error("操作失败：" + (e.message || String(e)));
    } finally {
      setResolving(false);
    }
  };

  const handleManualAssign = async (sug, domainId) => {
    if (!domainId) return;
    setResolving(true);
    try {
      await db.resolveDomainSuggestion(sug.id, true, domainId);
      await db.assignDomain(sug.standardId, domainId);
      const d = domains.find((x) => x.id === domainId);
      toast.success(`已归入「${d?.name || domainId}」`);
      onResolved?.(sug.id);
    } catch (e) {
      toast.error("操作失败：" + (e.message || String(e)));
    } finally {
      setResolving(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-md">
        <DialogHeader>
          <span className="icon-tile accent">
            <Sparkles size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>领域归属建议</DialogTitle>
            <DialogDescription>
              流水线完成后 LLM
              给出的领域分类建议（领域是相对抽象的分类概念，行业只是其中一种），可接受 / 拒绝 /
              手动调整。
            </DialogDescription>
          </div>
        </DialogHeader>
        <div className="grid gap-3">
          {suggestions.map((sug) => (
            <div key={sug.id} className="list-card">
              <div className="text-muted-foreground mb-2 text-xs">{sug.standardId}</div>
              {/* 归入领域：突出显示的色块 */}
              <div className="bg-brand-soft mb-2 flex items-center gap-2 rounded-lg px-3 py-2">
                <span className="text-brand truncate text-[15px] font-bold">
                  {sug.suggestedDomain}
                </span>
                {sug.confidence != null && (
                  <span className="chip blue flex-none">
                    置信度 {(sug.confidence * 100).toFixed(0)}%
                  </span>
                )}
              </div>
              {sug.reasoning && (
                <div className="text-muted-foreground/70 mb-2 text-xs">“{sug.reasoning}”</div>
              )}
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => handleAccept(sug)}
                  disabled={resolving}
                >
                  <Check size={14} className="mr-1" /> 接受
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => handleReject(sug)}
                  disabled={resolving}
                >
                  <X size={14} className="mr-1" /> 拒绝
                </Button>
                {domains.length > 0 && (
                  <select
                    className="field-input ml-auto text-xs"
                    value={selected[sug.id] || ""}
                    onChange={(e) => {
                      setSelected((prev) => ({ ...prev, [sug.id]: e.target.value }));
                      if (e.target.value) handleManualAssign(sug, e.target.value);
                    }}
                  >
                    <option value="">手动选择…</option>
                    {domains.map((d) => (
                      <option key={d.id} value={d.id}>
                        {d.name}
                      </option>
                    ))}
                  </select>
                )}
              </div>
            </div>
          ))}
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={onOpenChange}>
            关闭
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
