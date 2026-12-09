// ============================================================================
// 标准导入界面：TraceView 产物（后台任务）
// ----------------------------------------------------------------------------
// 扫描 ~/.TraceView 项目 → 预检 → 提交后台导入任务（可关窗，
//   进度在「数据资料库 → 导入任务」查看，支持断点续跑）。
// 导入统一走 Rust 后端流水线（scope/standard_onto/chapter_onto/clause_onto/
// clause_relations/check_templates 全阶段），前端不再保留 JSON 前台导入。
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
import { BookOpen, FolderOpen, ScanSearch, Loader2, FileText } from "lucide-react";
import { isConfigured } from "../llm/settings";
import { db } from "../persistence";

export default function StandardImportDialog({
  open,
  onOpenChange,
  droppedPaths,
  onDroppedConsumed,
  onImportAsOther,
  onNeedSettings,
  onLibraryChanged,
}) {
  // ---- TraceView 产物（后台导入任务）----
  const [projects, setProjects] = useState([]); // 预检结果 [{path, name, ok, error, standard_no, clause_count, dup}]
  const [scanning, setScanning] = useState(false);
  const [tvChecked, setTvChecked] = useState({}); // path -> bool
  const [tvAction, setTvAction] = useState({}); // path -> 'overwrite' | 'skip'
  const [tvSubmitting, setTvSubmitting] = useState(false);

  // 弹窗打开：清空上次结果。只跟 open 联动 —— 拖入路径被消费清空时不能连带抹掉预检结果。
  useEffect(() => {
    if (!open) return;
    setProjects([]);
    setTvChecked({});
    setTvAction({});
  }, [open]);

  // 拖拽导入（HIG）：由窗口 drop 打开时直接预检拖入的路径；预检后即通知父组件清空，
  // 使这份输入只生效一次（否则陈旧路径会在后续每次打开弹窗时重跑预检）。
  useEffect(() => {
    if (!open || !droppedPaths?.length) return;
    precheckPaths(droppedPaths);
    onDroppedConsumed?.();
  }, [open, droppedPaths, onDroppedConsumed]);

  const precheckPaths = async (paths) => {
    if (!paths?.length) return;
    setScanning(true);
    try {
      const pre = await db.precheckTraceviewImport(paths);
      setProjects(pre || []);
      // 默认全部不勾选，由用户按状态标记勾选（绿✓ 可导入 / 灰✓ 已导入 / 黄 导入中）
      setTvChecked({});
      setTvAction({});
    } catch (e) {
      toast.error("预检失败：" + (e.message || e));
    } finally {
      setScanning(false);
    }
  };

  const scanTv = async () => {
    setScanning(true);
    try {
      const list = await db.scanTraceviewProjects();
      if (!list?.length) {
        setProjects([]);
        toast.info("~/.TraceView 下未找到 TraceView 项目");
        return;
      }
      await precheckPaths(list.map((p) => p.path));
    } catch (e) {
      toast.error("扫描失败：" + (e.message || e));
      setScanning(false);
    }
  };

  const pickTvFolder = async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const sel = await open({
        directory: true,
        multiple: true,
        title: "选择 TraceView 项目文件夹",
      });
      if (!sel) return;
      const paths = (Array.isArray(sel) ? sel : [sel]).map((p) => p.replace(/\/+$/, ""));
      await precheckPaths(paths);
    } catch (e) {
      toast.error("选择文件夹失败：" + (e.message || e));
    }
  };

  const tvTodo = projects.filter(
    (p) => p.ok && tvChecked[p.path] && (tvAction[p.path] || "overwrite") !== "skip"
  );

  // 全选 / 反选（仅作用于预检通过的项目）
  const tvSelectable = projects.filter((p) => p.ok);
  const tvCheckedCount = tvSelectable.filter((p) => tvChecked[p.path]).length;
  const tvAllChecked = tvSelectable.length > 0 && tvCheckedCount === tvSelectable.length;
  const tvDupCount = projects.filter((p) => p.ok && p.dup).length;
  // 拖拽导入按当前区域猜类型 —— 整批预检都失败时，多半是把报告产物拖进了标准区（反之亦然）
  const allPrecheckFailed = projects.length > 0 && projects.every((p) => !p.ok);
  const firstPrecheckError = projects.find((p) => p.error)?.error || "";
  const toggleTvAll = () => {
    if (tvAllChecked) {
      setTvChecked({});
    } else {
      setTvChecked(Object.fromEntries(tvSelectable.map((p) => [p.path, true])));
      if (tvDupCount > 0) {
        toast.warning(`包含 ${tvDupCount} 项已导入标准，提交后将覆盖已有数据`);
      }
    }
  };

  // 勾选单项：已导入 / 导入中 时弹出提醒
  const onTvCheck = (p, checked) => {
    if (checked && p.job_active) {
      toast.warning("该项目已有导入任务进行中，请等待完成或先取消任务后再提交");
      return; // 阻止勾选，避免重复提交同一项目
    }
    if (checked && p.dup) {
      toast.warning(`该标准已导入（${p.standard_no}），提交后将覆盖已有数据`);
    }
    setTvChecked((prev) => ({ ...prev, [p.path]: checked }));
  };

  const startTv = async () => {
    if (!isConfigured()) {
      onNeedSettings?.();
      return;
    }
    if (!tvTodo.length) {
      toast.error("没有可导入的 TraceView 项目（均已跳过或预检失败）");
      return;
    }
    setTvSubmitting(true);
    try {
      const ids = await db.startStandardImportJob(
        tvTodo.map((p) => ({ path: p.path, dupAction: tvAction[p.path] || "overwrite" }))
      );
      onOpenChange(false);
      onLibraryChanged?.();
      toast.success(
        `已提交 ${ids.length} 个导入任务，后台执行中。可在「数据资料库 → 导入任务」查看进度`
      );
    } catch (e) {
      toast.error("提交失败：" + (e.message || e));
    } finally {
      setTvSubmitting(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-lg">
        <DialogHeader>
          <span className="icon-tile blue">
            <BookOpen size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>导入标准（后台任务）</DialogTitle>
            <DialogDescription>
              从 TraceView 产物导入，后台执行
              标准标引（含本体/章节/条款标引、条款关系、检验模板）后存入标准库，跨会话共享，供报告对齐时选用。
            </DialogDescription>
          </div>
        </DialogHeader>
        <div className="grid gap-3">
          <div>
            <div className="field-label">TraceView 项目目录</div>
            <div className="flex flex-wrap items-center gap-2">
              <Button variant="outline" size="sm" onClick={scanTv} disabled={scanning}>
                {scanning ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <ScanSearch size={13} />
                )}
                扫描 ~/.TraceView
              </Button>
              <Button variant="outline" size="sm" onClick={pickTvFolder} disabled={scanning}>
                <FolderOpen size={13} /> 选择文件夹
              </Button>
              <span className="text-muted-foreground text-xs">
                项目目录 = 含 project.json 的文件夹（popo / mineru 产物）
              </span>
            </div>
          </div>
          {projects.length > 0 && (
            <>
              <div className="flex items-center gap-2" style={{ marginBottom: 4 }}>
                <button
                  className="pick"
                  onClick={toggleTvAll}
                  disabled={tvSubmitting || !tvSelectable.length}
                >
                  {tvAllChecked ? "反选" : "全选"}
                </button>
                <span className="text-muted-foreground text-xs">
                  已选 {tvCheckedCount} / {tvSelectable.length} 项
                </span>
                {tvDupCount > 0 && <span className="chip gray">已导入 {tvDupCount} 项</span>}
              </div>
              <div className="list-box">
                {projects.map((p) => {
                  const isRpt = !!p.is_report;
                  return (
                    <div key={p.path} className="row" style={isRpt ? { opacity: 0.6 } : undefined}>
                      <input
                        type="checkbox"
                        checked={isRpt ? false : !!tvChecked[p.path]}
                        disabled={isRpt || !p.ok || tvSubmitting}
                        onChange={(e) => onTvCheck(p, e.target.checked)}
                      />
                      {isRpt ? (
                        <FileText size={13} className="text-muted-foreground flex-none" />
                      ) : p.error ? (
                        <span className="text-red">✕</span>
                      ) : p.job_active ? (
                        <Loader2 size={13} className="text-yellow animate-spin" />
                      ) : p.dup ? (
                        <span className="text-muted-foreground">✓</span>
                      ) : (
                        <span className="text-green">✓</span>
                      )}
                      <span className="text-foreground flex-1 truncate">
                        {p.name}
                        {p.ok && (
                          <span className="meta">
                            {" "}
                            · {p.standard_no} · {p.clause_count} 条款
                          </span>
                        )}
                      </span>
                      {isRpt ? (
                        <>
                          <span className="chip gray flex-none">报告</span>
                          <span className="text-muted-foreground max-w-52 truncate text-xs">
                            {p.error}
                          </span>
                        </>
                      ) : (
                        <>
                          {p.error && (
                            <span className="text-red max-w-52 truncate text-xs">{p.error}</span>
                          )}
                          {p.job_active && <span className="chip yellow flex-none">导入中</span>}
                          {!p.error && p.dup && (
                            <span className="flex flex-none items-center gap-1">
                              <span className="chip gray">已导入</span>
                              <button
                                className={
                                  "pick" +
                                  ((tvAction[p.path] || "overwrite") === "overwrite" ? " on" : "")
                                }
                                onClick={() =>
                                  setTvAction((prev) => ({ ...prev, [p.path]: "overwrite" }))
                                }
                                disabled={tvSubmitting}
                              >
                                覆盖
                              </button>
                              <span className="text-muted-foreground text-xs">/</span>
                              <button
                                className={"pick" + (tvAction[p.path] === "skip" ? " on" : "")}
                                onClick={() =>
                                  setTvAction((prev) => ({ ...prev, [p.path]: "skip" }))
                                }
                                disabled={tvSubmitting}
                              >
                                跳过
                              </button>
                            </span>
                          )}
                        </>
                      )}
                    </div>
                  );
                })}
              </div>
            </>
          )}
          {!projects.length && !scanning && (
            <div className="text-muted-foreground text-xs">
              点击「扫描」自动发现 ~/.TraceView 下的 TraceView 项目，或手动选择项目文件夹。
            </div>
          )}
          <div className="alert blue">
            提交后任务在后台执行，可立即关闭窗口。进度在「数据资料库 →
            导入任务」查看，中断后可断点续跑。
          </div>
        </div>
        {/* 拖拽导入（HIG：出错要给出路）：整批预检都失败 ⇒ 大概率拖进了另一类产物，给一键切换 */}
        {allPrecheckFailed && onImportAsOther && (
          <div
            className="mt-3 flex items-center gap-2 rounded-md border p-2 text-[11.5px]"
            style={{ borderColor: "var(--border)", background: "var(--surface2)" }}
          >
            <span className="text-muted-foreground min-w-0 flex-1 truncate">
              这些目录不像标准产物{firstPrecheckError ? `：${firstPrecheckError}` : ""}
            </span>
            <button
              className="act-btn flex-none"
              onClick={() => onImportAsOther(projects.map((p) => p.path))}
            >
              改按报告导入
            </button>
          </div>
        )}
        <DialogFooter>
          <Button onClick={startTv} disabled={tvSubmitting || !tvTodo.length}>
            {tvSubmitting ? "提交中…" : `开始后台导入（${tvTodo.length} 项）`}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
