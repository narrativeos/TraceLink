// ============================================================================
// 解析产物浏览器（parse_artifacts 表 + 盘上产物文件）
// ----------------------------------------------------------------------------
// 回答三个问题：这份 PDF 解析过吗？是谁（哪个服务版本 / tier / 模型）解析的？
// 产物文件还在不在？—— 最后一条必须如实回答：文件被清理后溯源会断，
// 后端会返回 artifacts_present=false + cleanup_note，界面照抄，不粉饰为「失败」。
// ============================================================================
import { useState, useEffect, useCallback } from "react";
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
import { Database, RefreshCw, Loader2 } from "lucide-react";
import { db, isTauri } from "../../persistence";

const short = (s, n = 12) => (s ? (s.length > n ? s.slice(0, n) + "…" : s) : "-");
const baseName = (p) => (p ? String(p).split(/[\\/]/).pop() : "-");

function Row({ label, value, mono }) {
  if (value == null || value === "") return null;
  return (
    <div className="contents">
      <span className="text-muted-foreground">{label}</span>
      <span className={mono ? "mono min-w-0 break-all" : "min-w-0 break-all"}>{String(value)}</span>
    </div>
  );
}

export default function ParseArtifactsDialog({ open, onOpenChange }) {
  const [rows, setRows] = useState(null);
  const [loading, setLoading] = useState(false);
  const [detail, setDetail] = useState(null);
  const [detailLoading, setDetailLoading] = useState(false);

  const load = useCallback(async () => {
    if (!isTauri) return;
    setLoading(true);
    try {
      setRows((await db.listParseArtifacts(200)) || []);
    } catch (e) {
      toast.error("读取解析产物失败：" + (e?.message || e));
      setRows([]);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!open) {
      setDetail(null);
      return;
    }
    load();
  }, [open, load]);

  const openDetail = async (docId) => {
    setDetail({ doc_id: docId });
    setDetailLoading(true);
    try {
      setDetail(await db.getParseArtifact(docId));
    } catch (e) {
      toast.error("读取产物详情失败：" + (e?.message || e));
      setDetail(null);
    } finally {
      setDetailLoading(false);
    }
  };

  const st = detail?.meta || {};
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-2xl">
        <DialogHeader>
          <span className="icon-tile blue">
            <Database size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>解析产物（自持证据）</DialogTitle>
            <DialogDescription>
              产物文件在 ~/.TraceLink/parse，库里存 sha / 版本 / tier / 模型与统计：同一 PDF + 同一
              tier + 同一 Popo 模型可直接复用，不重复解析。
            </DialogDescription>
          </div>
          <Button variant="outline" size="sm" onClick={load} disabled={loading}>
            {loading ? <Loader2 size={13} className="animate-spin" /> : <RefreshCw size={13} />}
            刷新
          </Button>
        </DialogHeader>
        <div className="grid gap-2">
          {rows === null && <div className="text-muted-foreground text-[11px]">读取中…</div>}
          {rows?.length === 0 && (
            <div className="text-muted-foreground text-[11px]">
              尚无解析产物：用「解析 PDF」提交一份（解析只产生产物，不入库标准/报告）
            </div>
          )}
          {(rows || []).map((r) => (
            <div key={r.doc_id} className="list-card">
              <div className="flex items-center gap-2">
                <span
                  className="mono min-w-0 flex-1 truncate text-[12px] font-semibold text-slate-800"
                  title={r.doc_id}
                >
                  {r.doc_id}
                </span>
                <span className={"chip " + (r.artifacts_present ? "green" : "yellow")}>
                  {r.artifacts_present ? "产物在盘" : "产物已清理"}
                </span>
                <span className="chip gray flex-none">
                  {r.endpoint_class === "remote"
                    ? "远端"
                    : r.endpoint_class === "local"
                      ? "本机"
                      : "出境类别未知"}
                </span>
              </div>
              <div className="text-muted-foreground mt-1 text-[10.5px]">
                {baseName(r.pdf_path)} · sha {short(r.sha256)} · tier {r.mineru_tier || "-"} · 模型{" "}
                {r.popo_model || "-"} · {r.node_count} 节点 / {r.grid_count} 表格 ·{" "}
                {String(r.updated_at || "")
                  .slice(0, 19)
                  .replace("T", " ")}
              </div>
              <div className="actions">
                <button className="act-btn primary" onClick={() => openDetail(r.doc_id)}>
                  溯源详情
                </button>
              </div>
            </div>
          ))}

          {detail && (
            <div className="grid gap-1.5 rounded-md border p-3">
              <div className="text-foreground text-xs font-medium">
                溯源详情 · <span className="mono">{detail.doc_id}</span>
              </div>
              {detailLoading && <div className="text-muted-foreground text-[11px]">读取中…</div>}
              {!detailLoading && (
                <>
                  {!detail.artifacts_present && (
                    <div className="text-yellow text-[11px]">
                      {detail.cleanup_note ||
                        "产物文件已清理或丢失：无法复现该次解析（对齐侧溯源会断）"}
                    </div>
                  )}
                  <div className="grid grid-cols-[110px_1fr] gap-x-3 gap-y-1 text-[11px]">
                    <Row label="源文件" value={detail.pdf_path} mono />
                    <Row label="PDF sha256" value={detail.pdf_sha256} mono />
                    <Row label="产物 sha256" value={detail.sha256} mono />
                    <Row label="产物目录" value={detail.artifact_dir} mono />
                    <Row label="结果树文件" value={detail.tree_path} mono />
                    <Row label="MinerU 地址" value={detail.mineru_base} mono />
                    <Row label="MinerU 任务号" value={detail.mineru_job_id} mono />
                    <Row label="MinerU 版本" value={detail.mineru_version} />
                    <Row label="MinerU tier" value={detail.mineru_tier} />
                    <Row label="parse_mode" value={detail.mineru_parse_mode} />
                    <Row label="MinerU 模型" value={detail.mineru_model} />
                    <Row
                      label="MinerU 耗时"
                      value={detail.mineru_duration_ms ? detail.mineru_duration_ms + " ms" : null}
                    />
                    <Row label="Popo 地址" value={detail.popo_base} mono />
                    <Row label="Popo 任务号" value={detail.popo_task_id} mono />
                    <Row label="Popo 模型" value={detail.popo_model} />
                    <Row label="Popo 版本" value={detail.popo_version} />
                    <Row label="数据出境" value={detail.endpoint_class} />
                    <Row label="页面数" value={detail.page_count} />
                    <Row label="节点数" value={detail.node_count} />
                    <Row label="表格数" value={detail.grid_count} />
                    <Row label="定位数" value={detail.location_count} />
                    <Row label="目录条目" value={st.toc_entry_count} />
                    <Row label="块 ID 数" value={st.block_id_count} />
                    <Row
                      label="创建"
                      value={String(detail.created_at || "")
                        .slice(0, 19)
                        .replace("T", " ")}
                    />
                    <Row
                      label="更新"
                      value={String(detail.updated_at || "")
                        .slice(0, 19)
                        .replace("T", " ")}
                    />
                  </div>
                  {detail.artifact_dir && (
                    <div className="text-muted-foreground text-[10.5px]">
                      产物文件：middle_json.json / markdown.md（+
                      mineru_job.json、popo_task.json、popo_result.json 侧车）
                    </div>
                  )}
                </>
              )}
            </div>
          )}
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
