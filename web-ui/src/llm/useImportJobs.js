// ============================================================================
// useImportJobs：后台导入任务订阅（初始列表 + 进度事件 + 完成联动）
// 从 App.jsx 提取（P3c），封装导入任务的完整生命周期
// 依赖：db / isTauri / registerStandard / registerReport / toast
// 回调：onLibraryChanged（任务完成后刷新标准库/报告库）
// ============================================================================
import { useState, useEffect } from "react";
import { toast } from "sonner";
import { onEvent } from "../persistence/transport.js";
import { db, isTauri } from "../persistence";
import { registerStandard, registerReport } from "../data";

export function useImportJobs({ onLibraryChanged }) {
  const [importJobs, setImportJobs] = useState([]);

  useEffect(() => {
    if (!isTauri) return;
    let unlisten = null;
    let cancelled = false;
    (async () => {
      try {
        const jobs = await db.listImportJobs();
        if (!cancelled && jobs?.length) {
          // 启动清理：已完成且标准已在库的任务自动删除记录（上次崩溃/强退的残留）。
          // 标准列表是导入结果的唯一展示，避免「导入任务」区与标准列表重复显示同一标准。
          const kept = [];
          for (const j of jobs) {
            if (j.status === "completed" && j.result_standard_id) {
              try {
                const std = await db.getStandard(j.result_standard_id);
                if (std) {
                  await db.deleteImportJob(j.job_id);
                  continue;
                }
              } catch (e) {
                console.warn("[ImportJobs] 启动清理：标准存在性检查失败，保留任务记录:", e);
              }
            }
            if (j.status === "completed" && j.result_report_id) {
              try {
                const rpt = await db.getReport(j.result_report_id);
                if (rpt) {
                  await db.deleteImportJob(j.job_id);
                  continue;
                }
              } catch (e) {
                console.warn("[ImportJobs] 启动清理：报告存在性检查失败，保留任务记录:", e);
              }
            }
            kept.push(j);
          }
          setImportJobs(kept);
        }
        unlisten = await onEvent("import://progress", (payload) => {
          const job = payload;
          if (!job?.job_id) return;
          setImportJobs((prev) => {
            const i = prev.findIndex((j) => j.job_id === job.job_id);
            if (i >= 0) {
              const next = [...prev];
              next[i] = job;
              return next;
            }
            return [job, ...prev];
          });
          // 任务完成：把新标准注册进内存标准库（关窗期间完成的，重启后由 loadPersistedLibraries 恢复）
          if (job.status === "completed" && job.result_standard_id) {
            (async () => {
              try {
                const std = await db.getStandard(job.result_standard_id);
                if (std) {
                  registerStandard(std);
                  onLibraryChanged?.();
                  toast.success("标准导入完成：" + (std.standard_no || job.source_name));
                  // v19 章节校验：test_mode='clause' 且 testable_count=0 → 提示（'chapter' 模式不警告）
                  try {
                    const chapters = await db.getStandardChapters(job.result_standard_id);
                    const emptyChs = (chapters || []).filter(
                      (c) =>
                        c.clause_count > 0 && c.testable_count === 0 && c.test_mode !== "chapter"
                    );
                    if (emptyChs.length > 0) {
                      const names = emptyChs
                        .slice(0, 3)
                        .map((c) => c.title || c.chapterId)
                        .join("、");
                      const more = emptyChs.length > 3 ? ` 等 ${emptyChs.length} 章` : "";
                      toast.warning(`${emptyChs.length} 个章节无可检测条款：${names}${more}`);
                    }
                  } catch (e) {
                    console.warn("[ImportJobs] 章节校验跳过:", e);
                  }
                  // v18 条款质量检查：clause_id 格式异常 / 可测条款缺标题
                  try {
                    const { checkClauseQuality } = await import("../utils/chapterCompare");
                    const quality = checkClauseQuality({
                      clauses: std.clauses || [],
                      chapters: [],
                    });
                    const warns = quality.issues.filter((i) => i.level === "warn");
                    if (warns.length > 0) {
                      toast.warning(`条款质量：${warns.length} 个异常（${warns[0].msg}）`);
                    }
                  } catch (e) {
                    console.warn("[ImportJobs] 条款质量检查跳过:", e);
                  }
                  // scope/本体标引由后端流水线 scope 阶段完成，此处不重复抽取；
                  // 若该阶段失败/跳过（scope_metadata 为空），由启动期兜底补全在下次启动时处理。
                  // 自动归档：标准已入库，删除任务记录，由下方「标准列表」接管展示
                  try {
                    await db.deleteImportJob(job.job_id);
                    setImportJobs((prev) => prev.filter((x) => x.job_id !== job.job_id));
                  } catch (e) {
                    console.warn("[ImportJobs] 标准任务记录归档失败（下次启动重试）:", e);
                  }
                }
              } catch (err) {
                console.warn("[App] 导入完成联动失败:", err);
              }
            })();
          }
          // 任务完成：把新报告注册进内存报告库
          if (job.status === "completed" && job.result_report_id) {
            (async () => {
              try {
                const rpt = await db.getReport(job.result_report_id);
                if (rpt) {
                  registerReport(rpt);
                  onLibraryChanged?.();
                  toast.success("报告导入完成：" + (rpt.report_no || job.source_name));
                  // 自动归档：报告已入库，删除任务记录，由下方「报告列表」接管展示
                  try {
                    await db.deleteImportJob(job.job_id);
                    setImportJobs((prev) => prev.filter((x) => x.job_id !== job.job_id));
                  } catch (e) {
                    console.warn("[ImportJobs] 报告任务记录归档失败（下次启动重试）:", e);
                  }
                }
              } catch (err) {
                console.warn("[App] 报告导入完成联动失败:", err);
              }
            })();
          }
        });
      } catch (err) {
        console.warn("[App] 导入任务订阅失败:", err);
      }
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [onLibraryChanged]);

  return { importJobs, setImportJobs };
}
