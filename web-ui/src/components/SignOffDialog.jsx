// ============================================================================
// 送签弹窗（V03 · 审计发现 4 · 产品决策 2026-11-21）
// ----------------------------------------------------------------------------
// 单人操作软件：送签是标准环节，可由操作人本人自签，留痕即达标。
// 签字不落新表 —— 留痕 = 向追加式 audit_log（v51 哈希链）追加 session_signed
// 事件（见 sessions.rs sign_session_impl）；禁改禁删、改动可检出。
// 不可撤回；再签 = 追加新留痕（旧留痕仍在链上）。
// 后续接入批签中心 API：只换 Rust 侧签署来源（detail.method 改记 "batch_api"），
// 本弹窗与流程形状不变。
// 入口：顶栏「送签」按钮（R01）与导出预览「去送签」（V01 未送签出路）。
// ============================================================================
import { useMemo, useState } from "react";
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
import { Loader2, PenLine } from "lucide-react";
import { S, setSessionSignature } from "../data";
import { db, isTauri } from "../persistence";
import { formatLocalTime } from "../utils/time";

export default function SignOffDialog({ open, onOpenChange }) {
  const sess = S.data ? S.data.alignment_session : null;
  const [signer, setSigner] = useState("");
  const [signing, setSigning] = useState(false);

  // 结论规模摘要（与 sign_session_impl 写入 detail 的计数同源同形）
  const counts = useMemo(() => {
    const m = (S.data && S.data.output && S.data.output.traffic_light_matrix) || [];
    const c = {};
    for (const r of m) c[r.status] = (c[r.status] || 0) + 1;
    return c;
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  const signature = sess ? sess.signature : null;

  if (!open || !sess) return null;
  const signed = signature || null;

  const handleSign = async () => {
    if (signing) return;
    if (!isTauri) {
      toast("送签需要桌面数据库（浏览器模式不落库）");
      return;
    }
    setSigning(true);
    try {
      const res = await db.signSession(sess.alignment_id, signer.trim() || null);
      setSessionSignature(sess.alignment_id, res);
      toast("已送签 · 签字留痕完成");
      onOpenChange(false);
    } catch (e) {
      toast("送签失败：" + (e?.message || e));
    } finally {
      setSigning(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>送签 · 本人自签</DialogTitle>
          <DialogDescription>
            单人操作模式：送签为标准环节，可由操作人本人自签；留痕即达标。 后续接入批签中心 API
            时仅切换签署来源，流程不变。
          </DialogDescription>
        </DialogHeader>
        <div className="grid gap-2 text-[12.5px]">
          <div className="flex justify-between gap-3">
            <span className="text-muted-foreground">会话</span>
            <span className="truncate text-right font-medium">
              {S.report?.report_no || sess.alignment_id} · 关联标准 {sess.standard_ids?.length || 0}{" "}
              份
            </span>
          </div>
          <div className="flex justify-between gap-3">
            <span className="text-muted-foreground">结论</span>
            <span>
              绿 {counts.green || 0} · 黄 {counts.yellow || 0} · 红 {counts.red || 0}
              {counts.gray ? ` · 灰 ${counts.gray}` : ""}
            </span>
          </div>
          <div className="flex justify-between gap-3">
            <span className="text-muted-foreground">签署方式</span>
            <span>
              本人自签
              <span className="text-muted-foreground ml-1.5 text-[11px]">
                （标准环节 · 后续可切换批签中心 API）
              </span>
            </span>
          </div>
          <div className="flex items-center gap-2">
            <span className="text-muted-foreground flex-none">签署人</span>
            <input
              className="h-7 flex-1 rounded-md border px-2 text-[12.5px]"
              placeholder={`缺省记会话操作人「${sess.operator || "—"}」`}
              value={signer}
              onChange={(e) => setSigner(e.target.value)}
            />
          </div>
          {signed ? (
            <div className="rounded-md border border-green-200 bg-green-50 p-2 text-[12px] text-green-800">
              已送签：{signed.actor || "—"} · {formatLocalTime(signed.ts)} · 留痕 audit_log #
              {signed.audit_id}。签字不可撤回；再次送签 = 追加新留痕。
            </div>
          ) : (
            <p className="text-muted-foreground text-[11.5px]">
              确认即签字：向追加式审计（audit_log 哈希链）写一条 session_signed
              留痕（签署人、时间与结论计数）。不可撤回，可再签（追加）。
            </p>
          )}
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={signing}>
            取消
          </Button>
          <Button onClick={handleSign} disabled={signing}>
            {signing ? <Loader2 size={13} className="animate-spin" /> : <PenLine size={13} />}
            {signed ? "再次送签 · 追加留痕" : "确认签字 · 留痕"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
