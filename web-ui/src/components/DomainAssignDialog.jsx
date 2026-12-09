// ============================================================================
// 领域标注弹窗：维护「标准 ↔ 领域」绑定关系（一个标准可绑定多个领域）
// 领域是相对抽象的分类概念（行业只是其中一种，如 电力 / 出版），与本体（概念树）正交
// - 已绑定领域：可解除绑定
// - 未绑定领域：凸显展示，点击追加绑定
// - 新建领域：快捷方式，创建后立即绑定到当前标准
// 领域本身的新建 / 删除请在「领域管理」界面操作
// 入口：数据资料库标准列表「领域」按钮
// ============================================================================
import { useState, useEffect, useCallback } from "react";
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
import { Tag, X, Plus, Loader2 } from "lucide-react";

export default function DomainAssignDialog({ open, onOpenChange, standard, onAssigned }) {
  const [domains, setDomains] = useState([]);
  const [boundIds, setBoundIds] = useState([]); // 当前标准已绑定的 domainId 列表
  const [busy, setBusy] = useState(null); // 正在绑定 / 解除的 domainId
  const [newName, setNewName] = useState("");
  const [creating, setCreating] = useState(false);

  const loadAll = useCallback(async () => {
    const [ds, sd] = await Promise.all([db.listDomains(), db.listStandardDomains()]);
    setDomains(ds || []);
    setBoundIds(
      (sd || []).filter((it) => it.standardId === standard.standard_id).map((it) => it.domainId)
    );
  }, [standard]);

  useEffect(() => {
    if (open && isTauri) {
      setNewName("");
      loadAll().catch((e) => {
        console.warn("[DomainAssign] 领域列表加载失败:", e);
      });
    }
  }, [open, loadAll]);

  if (!open || !standard) return null;

  const bound = domains.filter((d) => boundIds.includes(d.id));
  const unbound = domains.filter((d) => !boundIds.includes(d.id));

  // 追加绑定
  const handleBind = async (d) => {
    setBusy(d.id);
    try {
      await db.assignDomain(standard.standard_id, d.id);
      toast.success(`已绑定「${d.name}」`);
      setBoundIds((prev) => (prev.includes(d.id) ? prev : [...prev, d.id]));
      onAssigned?.();
    } catch (e) {
      toast.error("绑定失败：" + (e.message || String(e)));
    } finally {
      setBusy(null);
    }
  };

  // 解除绑定
  const handleUnbind = async (d) => {
    setBusy(d.id);
    try {
      await db.unbindDomain(standard.standard_id, d.id);
      toast.success(`已解除「${d.name}」`);
      setBoundIds((prev) => prev.filter((id) => id !== d.id));
      onAssigned?.();
    } catch (e) {
      toast.error("解除绑定失败：" + (e.message || String(e)));
    } finally {
      setBusy(null);
    }
  };

  // 新建领域快捷方式：创建后立即绑定到当前标准
  const handleCreateAndBind = async () => {
    const name = newName.trim();
    if (!name) {
      toast.error("请输入领域名称");
      return;
    }
    setCreating(true);
    try {
      let domainId = domains.find((d) => d.name === name)?.id;
      if (!domainId) {
        domainId = "domain-" + name.replace(/\s+/g, "-").toLowerCase();
        await db.createDomain(domainId, name, "手动创建");
      }
      await db.assignDomain(standard.standard_id, domainId);
      toast.success(`已创建并绑定「${name}」`);
      setNewName("");
      await loadAll();
      onAssigned?.();
    } catch (e) {
      toast.error("操作失败：" + (e.message || String(e)));
    } finally {
      setCreating(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-md">
        <DialogHeader>
          <span className="icon-tile blue">
            <Tag size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>标注领域归属</DialogTitle>
            <DialogDescription>{standard.standard_no} · 选择已有领域或新建</DialogDescription>
          </div>
        </DialogHeader>
        <div className="grid gap-3">
          {/* 已绑定领域（可解除绑定） */}
          <div>
            <div className="field-label">已绑定领域（{bound.length}）</div>
            {bound.length === 0 ? (
              <div className="text-muted-foreground/70 py-1 text-[11px]">
                尚未绑定领域，请在下方追加绑定或新建
              </div>
            ) : (
              <div className="grid gap-1.5">
                {bound.map((d) => (
                  <div
                    key={d.id}
                    className="border-border-brand bg-brand-soft flex items-center gap-2 rounded-lg border px-3 py-2"
                  >
                    <Tag size={13} className="text-brand flex-none" />
                    <span className="text-brand min-w-0 flex-1 truncate text-xs font-semibold">
                      {d.name}
                    </span>
                    {d.description && (
                      <span className="text-muted-foreground/70 max-w-[38%] truncate text-[10.5px]">
                        {d.description}
                      </span>
                    )}
                    <button
                      type="button"
                      title={`解除与「${d.name}」的绑定`}
                      className="text-brand/70 hover:text-red flex h-6 w-6 flex-none items-center justify-center rounded-md transition-colors hover:bg-slate-100 disabled:opacity-50"
                      onClick={() => handleUnbind(d)}
                      disabled={busy === d.id}
                    >
                      {busy === d.id ? (
                        <Loader2 size={12} className="animate-spin" />
                      ) : (
                        <X size={13} />
                      )}
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* 未绑定领域（凸显，点击追加绑定） */}
          <div>
            <div className="field-label">未绑定领域（{unbound.length}）· 点击追加绑定</div>
            {unbound.length === 0 ? (
              <div className="text-muted-foreground/70 py-1 text-[11px]">
                {domains.length === 0 ? "暂无领域，请在下方新建" : "所有领域均已绑定"}
              </div>
            ) : (
              <div className="grid max-h-48 gap-1.5 overflow-y-auto pr-0.5">
                {unbound.map((d) => (
                  <button
                    key={d.id}
                    type="button"
                    className="border-border-brand bg-brand-soft/50 hover:bg-brand-soft w-full rounded-lg border border-dashed px-3 py-2 text-left transition-colors disabled:opacity-50"
                    onClick={() => handleBind(d)}
                    disabled={busy === d.id}
                  >
                    <span className="flex items-center gap-1.5">
                      {busy === d.id ? (
                        <Loader2 size={12} className="text-brand flex-none animate-spin" />
                      ) : (
                        <Plus size={12} className="text-brand flex-none" />
                      )}
                      <span className="truncate text-xs text-slate-700">{d.name}</span>
                      {d.description && (
                        <span className="text-muted-foreground/70 truncate text-[10.5px]">
                          {d.description}
                        </span>
                      )}
                    </span>
                  </button>
                ))}
              </div>
            )}
          </div>

          {/* 新建领域快捷方式（创建即绑定） */}
          <div>
            <div className="field-label">新建领域</div>
            <div className="flex gap-1.5">
              <input
                className="field-input min-w-0 flex-1"
                placeholder="输入新领域名称（如 电力、出版）…"
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && newName.trim()) handleCreateAndBind();
                }}
              />
              <Button
                size="sm"
                variant="outline"
                className="flex-none"
                onClick={handleCreateAndBind}
                disabled={creating || !newName.trim()}
              >
                {creating ? <Loader2 size={13} className="animate-spin" /> : <Plus size={13} />}{" "}
                创建并绑定
              </Button>
            </div>
          </div>
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            关闭
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
