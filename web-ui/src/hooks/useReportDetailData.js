// ============================================================================
// useReportDetailData：报告详情（弹窗/页面）的数据加载 + 派生计算 + 事件处理
// ----------------------------------------------------------------------------
// 从 ReportDetailDialog 抽离（P3 重构）：组件只负责渲染，数据逻辑集中于此。
// 封装：检测项列表（排序/过滤/选中/展开）、本体标引（加载/重跑/进度订阅）、
// 会话列表、预检门禁 PDF 文本、声明标准穿透弹框、Tab 状态。
// 与 PDF 分栏联动：接收 usePdfCompare 的 page/setPage/resetSize/pdfUrl 作参数
// （onPageItems 依赖 page、onItemClick 调 setPage、reset 调 resetSize、预检依赖 pdfUrl）。
// 错误隔离：本体标引每分片独立兜底（与 useStandardDetailData 同构）。
// ============================================================================
import { useState, useEffect, useMemo, useCallback } from "react";
import { db, isTauri } from "../persistence";

function itemCmp(a, b) {
  const na = parseInt(String(a).replace(/\D/g, ""), 10) || 0;
  const nb = parseInt(String(b).replace(/\D/g, ""), 10) || 0;
  if (na !== nb) return na - nb;
  return String(a).localeCompare(String(b));
}

export default function useReportDetailData({ open, report, page, setPage, resetSize, pdfUrl }) {
  // 检测项列表交互状态
  const [filter, setFilter] = useState(""); // 检测项搜索过滤
  const [selected, setSelected] = useState(null); // 选中检测项 item_id
  const [expanded, setExpanded] = useState(null); // 展开详情的检测项 item_id
  const [pdfText, setPdfText] = useState(null); // 预检门禁签字识别：PDF 末页文本
  const [covOpen, setCovOpen] = useState(false); // 声明标准就位检查穿透弹框
  // 顶部主 Tab（阶段 B2）：概览 / 检测项 / 表格 / 原文 / 会话
  const [mainTab, setMainTab] = useState("items"); // overview | items | tables | original | sessions
  const [rightTab, setRightTab] = useState("items"); // items | ontology | sessions
  // 会话列表（该报告的多次对话，需求 4）
  const [sessions, setSessions] = useState([]); // [{alignment_id, report_no, status, created_at, engine_version, standard_count}]
  const [sessionsLoading, setSessionsLoading] = useState(false);
  // 本体标引（右栏「本体」页签）：entries + 概念/属性名称映射
  const [ontology, setOntology] = useState([]); // [{conceptId, propertyId, propertyValue}]
  const [ontologyNames, setOntologyNames] = useState({ concepts: {}, properties: {} });
  const [ontologyLoading, setOntologyLoading] = useState(false);
  // 本体标引状态 + 按需重跑（P4）
  const [ontoStatus, setOntoStatus] = useState(null); // processing | done | failed | empty
  const [ontoRerunning, setOntoRerunning] = useState(false);
  const [ontoProgress, setOntoProgress] = useState("");
  const [itemOnto, setItemOnto] = useState([]); // L5: [{itemId, conceptName, propertyName, relation}]
  const itemOntoByItem = useMemo(() => {
    const m = {};
    for (const l of itemOnto) (m[l.itemId] ||= []).push(l);
    return m;
  }, [itemOnto]);
  useEffect(() => {
    if (!open) {
      resetSize();
      setCovOpen(false);
    }
  }, [open, resetSize]);

  // 加载该报告的对齐会话（多次对话，需求 4）：list_sessions 按 report_id 过滤
  useEffect(() => {
    if (!open || !report?.report_id || !isTauri) return;
    setSessionsLoading(true);
    db.listSessions()
      .then((list) => setSessions((list || []).filter((s) => s.report_id === report.report_id)))
      .catch((e) => console.warn("[ReportDetail] 加载会话失败:", e))
      .finally(() => setSessionsLoading(false));
  }, [open, report?.report_id]);

  // 阶段 E：检测项修订后本地刷新（report 是 prop，无法直接改；用 override 覆盖）
  const [itemsOverride, setItemsOverride] = useState(null);
  const items = useMemo(
    () => itemsOverride || report?.test_items || [],
    [itemsOverride, report?.test_items]
  );
  const handleItemRevised = useCallback(async () => {
    if (!report?.report_id || !isTauri) return;
    try {
      const fresh = await db.getReport(report.report_id);
      if (fresh?.test_items) setItemsOverride(fresh.test_items);
    } catch (e) {
      console.warn("[ReportDetail] 修订后刷新检测项失败:", e);
    }
  }, [report?.report_id]);

  // 排序：page_no 升序（缺失排最后），同页内按检测项编号自然序
  const sorted = useMemo(() => {
    return [...items].sort((a, b) => {
      const pa = a.page_no ?? Infinity;
      const pb = b.page_no ?? Infinity;
      if (pa !== pb) return pa - pb;
      return itemCmp(a.item_id, b.item_id);
    });
  }, [items]);

  const filtered = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return sorted;
    return sorted.filter(
      (t) => t.item_id.toLowerCase().includes(q) || (t.name || "").toLowerCase().includes(q)
    );
  }, [sorted, filter]);

  // 本体标引按概念分组：[{ concept, entries: [{propertyId, propertyValue}] }]
  const ontologyGroups = useMemo(() => {
    const m = new Map();
    for (const e of ontology) {
      if (!m.has(e.conceptId)) m.set(e.conceptId, []);
      m.get(e.conceptId).push(e);
    }
    return [...m.entries()].map(([cid, entries]) => ({
      concept: ontologyNames.concepts[cid] || { id: cid, name: cid },
      entries,
    }));
  }, [ontology, ontologyNames]);

  // 预检门禁签字识别：PDF 就绪后提取末页文本（签字/签章通常在末页）
  useEffect(() => {
    if (!open || !pdfUrl) return;
    let cancelled = false;
    import("../utils/pdfRender")
      .then(({ extractPdfText }) =>
        extractPdfText(pdfUrl).then((t) => {
          if (!cancelled) setPdfText(t);
        })
      )
      .catch((e) => {
        if (!cancelled) console.warn("[ReportDetail] PDF 文本提取失败:", e);
      });
    return () => {
      cancelled = true;
    };
  }, [open, pdfUrl]);

  // 加载本体标引（entries + 概念/属性名称 + 检测项标引）
  // 每分片独立兜底（与 useStandardDetailData 同构）：单分片失败只降级自身，
  // 避免「一个命令失败 → 整体 catch → 本体标引被清空」
  const loadOntology = useCallback(async () => {
    if (!report || !isTauri) return;
    setOntologyLoading(true);
    try {
      const [entries, concepts, properties, itemEntries] = await Promise.all([
        db.getReportOntology(report.report_id).catch((e) => {
          console.warn("[ReportDetail] 报告本体标引加载失败，降级为空:", e);
          return [];
        }),
        db.listOntologyConcepts().catch((e) => {
          console.warn("[ReportDetail] 本体概念列表加载失败，降级为空:", e);
          return [];
        }),
        db.listOntologyProperties().catch((e) => {
          console.warn("[ReportDetail] 本体属性列表加载失败，降级为空:", e);
          return [];
        }),
        db.getItemOntology(report.report_id).catch((e) => {
          console.warn("[ReportDetail] 检测项标引加载失败，降级为空:", e);
          return [];
        }),
      ]);
      console.log(
        "[ReportDetail] loadOntology:",
        report.report_id,
        "entries:",
        (entries || []).length,
        "concepts:",
        (concepts || []).length,
        "properties:",
        (properties || []).length
      );
      const cm = {};
      (concepts || []).forEach((c) => {
        cm[c.id] = c;
      });
      const pm = {};
      (properties || []).forEach((p) => {
        pm[p.id] = p;
      });
      setOntology(entries || []);
      setOntologyNames({ concepts: cm, properties: pm });
      setItemOnto(itemEntries || []);
    } catch (e) {
      console.warn("[ReportDetail] 本体标引加载失败:", e.message);
    } finally {
      setOntologyLoading(false);
    }
  }, [report]);

  // 打开时加载本体标引 + 状态
  useEffect(() => {
    if (!open || !report || !isTauri) return;
    setRightTab("items");
    setOntology([]);
    setOntologyNames({ concepts: {}, properties: {} });
    setItemOnto([]);
    setOntoStatus(report.report_onto_status || null);
    setOntoRerunning(false);
    setOntoProgress("");
    loadOntology();
  }, [open, report, loadOntology]);

  // 打开时拉取最新本体状态（重跑后内存注册表可能过期，避免徽章显示旧状态）
  useEffect(() => {
    if (!open || !report?.report_id || !isTauri) return;
    let cancelled = false;
    db.getReport(report.report_id)
      .then((fresh) => {
        if (!cancelled && fresh) setOntoStatus(fresh.report_onto_status || null);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [open, report?.report_id]);

  // 订阅本体重跑进度（report://ontology-progress）
  useEffect(() => {
    if (!open || !report?.report_id || !isTauri) return;
    let unlisten = null;
    let cancelled = false;
    import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen("report://ontology-progress", (e) => {
          const p = e.payload || {};
          if (p.reportId !== report.report_id) return;
          setOntoStatus(p.status || null);
          setOntoProgress(p.detail || "");
          if (p.status === "done" || p.status === "failed" || p.status === "empty") {
            setOntoRerunning(false);
            loadOntology();
          }
        })
      )
      .then((u) => {
        if (!cancelled) unlisten = u;
      })
      .catch((e) => console.warn("[ReportDetail] 订阅本体进度失败:", e));
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [open, report?.report_id, loadOntology]);

  // 重新标引本体（可重跑的一等步骤）
  const rerunOntology = useCallback(async () => {
    if (!report?.report_id || !isTauri || ontoRerunning) return;
    setOntoRerunning(true);
    setOntoStatus("processing");
    setOntoProgress("启动重新标引…");
    try {
      await db.rerunReportOntology(report.report_id);
    } catch (e) {
      console.warn("[ReportDetail] 重新标引启动失败:", e);
      setOntoRerunning(false);
      setOntoStatus("failed");
      setOntoProgress(`启动失败：${e}`);
    }
  }, [report?.report_id, ontoRerunning]);

  // 本体标引状态 → 徽章（label + chip 颜色）
  const ontoStatusMeta = {
    processing: { label: "标引中", cls: "blue" },
    done: { label: "已完成", cls: "green" },
    failed: { label: "失败", cls: "red" },
    empty: { label: "无标引", cls: "gray" },
  }[ontoStatus] || { label: "未标引", cls: "gray" };

  // 当前 PDF 页上的检测项（右栏联动高亮）
  const onPageItems = useMemo(
    () => new Set(sorted.filter((t) => t.page_no === page).map((t) => t.item_id)),
    [sorted, page]
  );

  // 打开时重置
  // 依赖取 report?.report_id（而非 report 对象）：report 数据更新（如对齐期间增量刷新）
  // 不应清掉用户当前的选中/展开/筛选状态
  useEffect(() => {
    if (!open || !report) return;
    setSelected(null);
    setExpanded(null);
    setFilter("");
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 有意依赖 report_id 而非 report 对象（见上注释）
  }, [open, report?.report_id]);

  // 点击检测项：选中 + 展开 + 跳到对应页
  const onItemClick = useCallback(
    (t) => {
      setSelected(t.item_id);
      setExpanded((prev) => (prev === t.item_id ? null : t.item_id));
      if (t.page_no) setPage(Math.max(1, t.page_no));
    },
    [setPage]
  );

  return {
    // 检测项
    items,
    sorted,
    filtered,
    selected,
    setSelected,
    expanded,
    setExpanded,
    filter,
    setFilter,
    onPageItems,
    onItemClick,
    handleItemRevised,
    // 本体标引
    ontology,
    ontologyNames,
    ontologyLoading,
    ontoStatus,
    ontoRerunning,
    ontoProgress,
    itemOntoByItem,
    ontologyGroups,
    ontoStatusMeta,
    rerunOntology,
    // 会话
    sessions,
    sessionsLoading,
    // 预检门禁
    pdfText,
    // 声明标准穿透
    covOpen,
    setCovOpen,
    // Tab
    mainTab,
    setMainTab,
    rightTab,
    setRightTab,
  };
}
