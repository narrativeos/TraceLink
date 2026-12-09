// ============================================================================
// 对齐步骤：发起对齐 → 跑 ③匹配 + ④执行 → 生成对齐会话
// ----------------------------------------------------------------------------
// 方法论流程：
//   Phase 1: 报告声明标准就位检查（声明的标准是否在库中，缺失时告警）
//   Phase 2: 适配标准发现（条款级 + 标准级 scope → 推荐）
//   Phase 3: 用户确认（可增减后开始）
//   Phase 4: 执行（③ 匹配 + ④ 验证）
// 双入口共用：报告导入完成后的对话框内步骤 / 报告列表「发起对齐」。
// 每次对齐生成新会话（不覆盖历史结果）。
// ============================================================================
import { useState, useEffect, useRef } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { isConfigured } from "../../llm/settings";
import { runMatchingStage, subscribeAlignmentProgress } from "../../llm/alignmentLifecycle";
import {
  registerPartialSession,
  listStandardLibrary,
  STANDARD_LIBRARY,
  ENGINE_VERSION,
  SESSION_STATUS,
} from "../../data";
import { db, isTauri } from "../../persistence";
import { startPipelineProgress, finishPipelineProgress } from "../../llm/progressStore";
import { CancelledError } from "../../llm/cancelToken";
import { autoMatchStandards, checkReportReadiness } from "../../utils/standardMatch";
import { confirmDialog } from "../../utils/confirm";
import DeclaredStandardsCheck from "../DeclaredStandardsCheck";
import ImportStages, { useStageRunner } from "./ImportStages";

export default function AlignStep({
  report,
  onSessionReady,
  onSkip,
  onGoImportStandard,
  onNeedSettings,
  onRunningChange,
  // 阶段 D：匹配完成回调（打开匹配确认视图；确认后由确认视图续跑检验）
  onMatchReady,
}) {
  const library = listStandardLibrary();
  // 自动匹配：报告声明执行的标准（强信号）+ 适用报告 subject 的标准（与匹配预筛同口径）。
  // 自动匹配到的默认勾选，用户可增减后确认；无匹配时回退全选（保持原有行为）
  const matchInfo = autoMatchStandards(
    report,
    library.map((s) => ({
      standard_id: s.standard_id,
      standard_no: s.standard_no,
      clauses: STANDARD_LIBRARY[s.standard_id]?.std?.clauses || [],
      scope_metadata: STANDARD_LIBRARY[s.standard_id]?.std?.scope_metadata || null,
    }))
  );
  const autoIds = [...matchInfo.keys()];
  // 报告数据就绪检查：检测项数据完整度（无实测值的项验证时必然 pending）
  const reportReadiness = checkReportReadiness(report);
  // 排序权重：报告声明 > 适用 > 其他（自动匹配的排前面）
  const matchRank = (s) => {
    const m = matchInfo.get(s.standard_id);
    return m ? (m.declared ? 2 : 1) : 0;
  };
  const [selectedIds, setSelectedIds] = useState(
    () => new Set(autoIds.length ? autoIds : library.map((s) => s.standard_id))
  );
  // 标准较多时支持按 标准号/名称 过滤（不区分大小写）
  const [query, setQuery] = useState("");
  const [error, setError] = useState(null);
  const { stages, running, setRunning, now, setStages } = useStageRunner();

  // 全局进度：右下角悬浮卡展示（对话框关闭后仍可见；回调层写入，不依赖组件状态）
  const tokenRef = useRef(null);

  useEffect(() => {
    onRunningChange?.(running);
  }, [running, onRunningChange]);

  const toggle = (id) =>
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  const selectAll = () => setSelectedIds(new Set(library.map((s) => s.standard_id)));
  const clearAll = () => setSelectedIds(new Set());
  const q = query.trim().toLowerCase();
  const visible = q
    ? library.filter(
        (s) =>
          (s.standard_no || "").toLowerCase().includes(q) ||
          (s.standard_name || "").toLowerCase().includes(q)
      )
    : library;

  const start = async () => {
    if (!isConfigured()) {
      onNeedSettings?.();
      return;
    }
    if (!selectedIds.size) {
      toast.error("请至少选择 1 份标准");
      return;
    }
    // 预检门禁拦截：block 时确认后才允许继续
    if (isTauri && report.report_id) {
      try {
        let pfResults = await db.listPreflightResults(report.report_id);
        // 无缓存结果时先跑一次预检（用户可能直接从列表发起对齐，未经过报告详情）
        if (!pfResults || pfResults.length === 0) {
          pfResults = await db.runPreflight(report.report_id, null);
        }
        const blocked = (pfResults || []).filter((r) => r.status === "block");
        if (blocked.length > 0) {
          const reasons = blocked.map((r) => `${r.rule}: ${r.detail}`).join("；");
          const proceed = await confirmDialog(
            `预检门禁拦截（${blocked.length} 项）：\n\n${reasons}\n\n是否强制继续对齐？`
          );
          if (!proceed) return;
        }
      } catch (e) {
        console.warn("[preflight] 预检读取失败，不阻断对齐:", e);
      }
    }
    // 本体完整性体检（WP-11 C2）：有可测条款却 0 条标引边的标准，本阶段本体路召回静默为 0。
    // 判据取库内实况而非 clause_onto_status（历史库里状态可能仍是级联清空前的 done）。
    // 不阻断：词面/条款路仍可对齐，只是范围会偏窄，故提示后可继续。
    if (isTauri && report.report_id) {
      try {
        const incomplete = await db.checkOntologyIntegrity([...selectedIds]);
        if (incomplete && incomplete.length) {
          toast.warning(
            `本体标引不完整：${incomplete
              .map((s) => s.standard_no)
              .join(
                "、"
              )} 有可测条款但 0 条标引边，本体路召回会缺失（可在标准详情「重新标引本体」后重跑）`
          );
        }
      } catch (e) {
        console.warn("[ontology-integrity] 体检失败，不阻断对齐:", e);
      }
    }
    setRunning(true);
    setError(null);
    setStages([]);
    let stopProgress = null;
    try {
      const stds = library
        .filter((s) => selectedIds.has(s.standard_id))
        .map((s) => STANDARD_LIBRARY[s.standard_id].std);
      const id = "llm-" + Date.now().toString(36);
      // 全局进度：右下角悬浮卡展示（对话框关闭后仍可见）
      tokenRef.current = startPipelineProgress(report.report_no, id);
      // 实时披露：UI 由进度事件通道驱动（节流在 Rust 侧，见 alignmentProgress）；
      // 进度事件携带 stage/status → 同步驱动全局进度卡
      stopProgress = subscribeAlignmentProgress(id, tokenRef.current);
      // 创建会话记录（running 状态，完成后由生命周期更新）
      if (isTauri) {
        await db.saveSession({
          alignmentId: id,
          // TraceView 导入的报告 report_id 为 RPT- 派生 ID（≠ report_no）；sessions.report_id 外键引用 reports(report_id)
          reportId: report.report_id || report.report_no,
          // 引擎版本在创建时即已知（运行代码的版本）：失败/中断会话重启后也不会显示 unknown
          engineVersion: ENGINE_VERSION,
          status: SESSION_STATUS.RUNNING,
          operator: "TraceLink LLM 流水线",
          summary: null,
          standardIds: stds.map((s) => s.standard_id),
        });
      }
      // 注册部分会话 + 激活：对齐页面立即可查看，结果随流水线进度动态更新（逐渐披露）
      registerPartialSession(id, { label: report.report_no, standards: stds, report });
      onSessionReady?.(id);
      // 阶段 D：阶段一 匹配（生命周期统一：状态标记 / 持久化 / 失败诊断，见 alignmentLifecycle）；
      // 完成后暂停（检查点 phase=match_confirmed，会话状态 awaiting_confirm），
      // 打开匹配确认视图，由用户确认后续跑检验（MatchConfirmDialog → runVerificationStage）
      await runMatchingStage({ id, standards: stds, report });
      toast.success("匹配完成：请核对映射结果后确认");
      onMatchReady?.(id);
    } catch (e) {
      console.error(e);
      const cancelled = e instanceof CancelledError;
      // 对话框可能已关闭（setError 失效），用 toast 保证结果可见
      if (cancelled) toast.info("对齐已取消");
      else toast.error("对齐失败：" + (e.message || e));
      setError(cancelled ? "对齐已取消" : e.message || String(e));
    } finally {
      stopProgress?.();
      setRunning(false);
      finishPipelineProgress(tokenRef.current);
    }
  };

  return (
    <div className="grid gap-3">
      {/* Phase 1: 报告声明标准就位检查（统一展示组件，与报告详情 chip 穿透弹框同源） */}
      <DeclaredStandardsCheck report={report} onImportStandard={onGoImportStandard} />
      {/* Phase 1b: 报告数据就绪检查 */}
      {reportReadiness.total > 0 && reportReadiness.missingMeasured.length > 0 && (
        <div className="grid gap-1.5">
          <div className="field-label flex items-center gap-2">
            报告检测项数据
            <span className="chip gray">{reportReadiness.total} 项</span>
            <span className="chip green">{reportReadiness.withMeasured} 有实测值</span>
            <span className="chip yellow">{reportReadiness.missingMeasured.length} 缺实测值</span>
          </div>
          <div className="text-muted-foreground px-1.5 text-xs">
            缺少实测值的检测项在验证阶段将标记为「待核验」（黄灯），不影响其他项的判定。
          </div>
        </div>
      )}
      {/* Phase 2+3: 选择要对齐的标准（推荐 + 自选） */}
      <div className="field-label flex flex-wrap items-center gap-2">
        选择要对齐的标准（{selectedIds.size}/{library.length}）
        {autoIds.length > 0 ? (
          <span className="chip blue">已自动匹配 {autoIds.length} 份</span>
        ) : (
          <span className="chip gray">未自动匹配，默认全选</span>
        )}
      </div>
      {library.length === 0 ? (
        <div className="alert amber">
          <span>标准库暂无标准，请先导入标准后再发起对齐。</span>
          {onGoImportStandard && (
            <div>
              <Button size="sm" variant="outline" onClick={onGoImportStandard}>
                去导入标准
              </Button>
            </div>
          )}
        </div>
      ) : (
        <>
          <div className="flex items-center gap-2">
            <input
              className="field-input min-w-0 flex-1"
              placeholder="搜索标准号 / 名称…"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              disabled={running}
            />
            <Button size="sm" variant="ghost" onClick={selectAll} disabled={running}>
              全选
            </Button>
            <Button size="sm" variant="ghost" onClick={clearAll} disabled={running}>
              清空
            </Button>
          </div>
          {visible.length === 0 ? (
            <div className="alert amber">未找到匹配「{query.trim()}」的标准。</div>
          ) : (
            <div className="list-box">
              {[...visible]
                .sort((a, b) => matchRank(b) - matchRank(a))
                .map((s) => {
                  const m = matchInfo.get(s.standard_id);
                  return (
                    <label
                      key={s.standard_id}
                      className="flex cursor-pointer items-center gap-2 rounded px-1.5 py-1 text-sm hover:bg-slate-50"
                    >
                      <input
                        type="checkbox"
                        className="accent-brand"
                        checked={selectedIds.has(s.standard_id)}
                        onChange={() => toggle(s.standard_id)}
                        disabled={running}
                      />
                      <span className="text-foreground">{s.standard_no}</span>
                      {m?.declared && <span className="chip blue">声明</span>}
                      {!m?.declared && m?.applicable && <span className="chip gray">推荐</span>}
                      {!m && selectedIds.has(s.standard_id) && (
                        <span className="chip green">自选</span>
                      )}
                      {s.standard_name && (
                        <span className="text-muted-foreground truncate text-xs">
                          {s.standard_name}
                        </span>
                      )}
                      <span className="text-muted-foreground flexShrink-0 ml-auto text-xs">
                        {s.clause_count} 条款 · {s.testable_count} 可检
                      </span>
                    </label>
                  );
                })}
            </div>
          )}
        </>
      )}
      <ImportStages stages={stages} now={now} />
      {error && <div className="alert red">{error}</div>}
      <div className="flex justify-end gap-2">
        {onSkip && !running && (
          <Button variant="ghost" onClick={onSkip}>
            仅保存报告
          </Button>
        )}
        <Button onClick={start} disabled={running || !library.length || selectedIds.size === 0}>
          {running
            ? "对齐执行中…"
            : `开始对齐（${selectedIds.size} 份标准 · ${report.test_items?.length || 0} 项检测）`}
        </Button>
      </div>
    </div>
  );
}
