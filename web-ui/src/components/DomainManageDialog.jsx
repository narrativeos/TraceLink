// ============================================================================
// 领域管理弹窗：全局领域库维护（新建 / 删除领域）
// 领域是相对抽象的分类概念（行业只是其中一种，如 电力 / 出版），与本体（概念树）正交
// 与「标注领域归属」弹窗分离：那里只管绑定关系，这里管领域本身
// 入口：数据资料库面板头部「领域管理」按钮
// ============================================================================
import { useState, useEffect } from "react";
import { toast } from "sonner";
import { db, isTauri } from "../persistence";
import { confirmDialog } from "../utils/confirm";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Tag, Trash2, Plus, Loader2 } from "lucide-react";

export default function DomainManageDialog({ open, onOpenChange, onChanged }) {
  const [domains, setDomains] = useState([]);
  const [usage, setUsage] = useState({}); // domainName → 绑定标准数
  const [newName, setNewName] = useState("");
  const [creating, setCreating] = useState(false);
  const [deleting, setDeleting] = useState(null); // 正在删除的 domainId

  const loadAll = async () => {
    const [ds, sd] = await Promise.all([db.listDomains(), db.listStandardDomains()]);
    setDomains(ds || []);
    const m = {};
    (sd || []).forEach((it) => {
      if (it.domainName) m[it.domainName] = (m[it.domainName] || 0) + 1;
    });
    setUsage(m);
  };

  useEffect(() => {
    if (open && isTauri) {
      setNewName("");
      loadAll().catch((e) => {
        console.warn("[DomainManage] 领域列表加载失败:", e);
      });
    }
  }, [open]);

  if (!open) return null;

  const handleCreate = async () => {
    const name = newName.trim();
    if (!name) {
      toast.error("请输入领域名称");
      return;
    }
    if (domains.some((d) => d.name === name)) {
      toast.error("已存在同名领域");
      return;
    }
    setCreating(true);
    try {
      const id = "domain-" + name.replace(/\s+/g, "-").toLowerCase();
      await db.createDomain(id, name, "手动创建");
      toast.success(`已创建领域「${name}」`);
      setNewName("");
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("创建失败：" + (e.message || String(e)));
    } finally {
      setCreating(false);
    }
  };

  const handleDelete = async (d) => {
    const count = usage[d.name] || 0;
    const msg = count
      ? `「${d.name}」正被 ${count} 个标准绑定，删除后这些绑定将被清除。确定删除？`
      : `确定删除领域「${d.name}」？此操作不可恢复。`;
    if (!(await confirmDialog(msg))) return;
    setDeleting(d.id);
    try {
      await db.deleteDomain(d.id);
      toast.success(`已删除领域「${d.name}」`);
      await loadAll();
      onChanged?.();
    } catch (e) {
      toast.error("删除失败：" + (e.message || String(e)));
    } finally {
      setDeleting(null);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-md">
        <DialogHeader>
          <span className="icon-tile accent">
            <Tag size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>领域管理</DialogTitle>
            <DialogDescription>
              维护全局领域库（领域是相对抽象的分类概念，行业只是其中一种，如 电力 / 出版）：新建 /
              删除领域
            </DialogDescription>
          </div>
        </DialogHeader>
        <div className="grid gap-3">
          {/* 新建领域 */}
          <div>
            <div className="field-label">新建领域</div>
            <div className="flex gap-1.5">
              <input
                className="field-input min-w-0 flex-1"
                placeholder="输入领域名称（如 电力、出版）…"
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && newName.trim()) handleCreate();
                }}
              />
              <Button
                size="sm"
                variant="outline"
                className="flex-none"
                onClick={handleCreate}
                disabled={creating || !newName.trim()}
              >
                {creating ? <Loader2 size={13} className="animate-spin" /> : <Plus size={13} />}{" "}
                创建
              </Button>
            </div>
          </div>

          {/* 全部领域 */}
          <div>
            <div className="field-label">全部领域（{domains.length}）</div>
            {domains.length === 0 ? (
              <div className="text-muted-foreground/70 py-1 text-[11px]">
                暂无领域，请在上方新建
              </div>
            ) : (
              <div className="grid max-h-64 gap-1.5 overflow-y-auto pr-0.5">
                {domains.map((d) => (
                  <div
                    key={d.id}
                    className="border-border flex items-center gap-2 rounded-lg border px-3 py-2"
                  >
                    <Tag size={13} className="text-muted-foreground flex-none" />
                    <span className="min-w-0 flex-1 truncate text-xs text-slate-700">{d.name}</span>
                    {d.description && (
                      <span className="text-muted-foreground/70 max-w-[32%] truncate text-[10.5px]">
                        {d.description}
                      </span>
                    )}
                    <span className="chip gray flex-none" title="绑定该领域的标准数">
                      {usage[d.name] || 0} 个标准
                    </span>
                    <button
                      type="button"
                      title={`删除领域「${d.name}」`}
                      className="text-muted-foreground/60 hover:text-red flex h-6 w-6 flex-none items-center justify-center rounded-md transition-colors hover:bg-slate-100 disabled:opacity-50"
                      onClick={() => handleDelete(d)}
                      disabled={deleting === d.id}
                    >
                      {deleting === d.id ? (
                        <Loader2 size={12} className="animate-spin" />
                      ) : (
                        <Trash2 size={12} />
                      )}
                    </button>
                  </div>
                ))}
              </div>
            )}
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
