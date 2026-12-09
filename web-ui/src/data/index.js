// 数据索引：纯 DB 数据源（无内置数据）
// 标准 / 报告 / 会话全部来自 SQLite（启动时由 loadPersistedLibraries / loadPersistedSessions 注册进内存注册表）
// 或 LLM 流水线 / 导入弹窗（registerStandard / registerReport / registerSession 注册）
// 标准侧跨会话共享；报告侧与对齐会话按报告区分，通过 S（当前会话）+ switchSession 切换
import { useSyncExternalStore } from "react";
import { APPLIES_TO, deriveChapterScope, normalizeAppliesTo } from "./annotation.js";
import { SESSION_STATUS } from "./sessionStatus.js";

// 会话状态（常量 / 文案 / 谓词）：唯一事实来源，统一再导出
export {
  SESSION_STATUS,
  SESSION_STATUS_LABEL,
  SESSION_INTERRUPTED_LABEL,
  isResumable,
} from "./sessionStatus.js";

// 对齐引擎版本号：会话创建时即写入（失败/中断会话也可追溯引擎版本，避免回退显示 unknown）
export const ENGINE_VERSION = "langgraph-v0.1";

// ---- 标准侧共享索引（由 syncStandardIndex 填充）----
export const stdById = {};

export const no2id = {};

export const clauseByKey = {};

// ---- 标准库 / 报告库（内存注册表：数据资料库面板数据源，跨会话共享）----
// entry: { std|report, imported_at, status }
// 启动时由 loadPersistedLibraries 从 SQLite 全量注册
export const STANDARD_LIBRARY = {};
export const REPORT_LIBRARY = {};

// 导入标准的共享索引同步
export function syncStandardIndex(s) {
  stdById[s.standard_id] = s;
  no2id[s.standard_no] = s.standard_id;
  s.clauses.forEach((c) => {
    clauseByKey[s.standard_id + "#" + c.clause_id] = { std: s, clause: c };
  });
  // LLM 标引的 applies_to 注册进领域标注表，使「适用」筛选生效
  // 加载时归一（维度名 设备类型→适用对象、丢 设备型式/null + 设备词），修正存量标注不一致
  // chapters：由条款标注推导的章级范围（设备专章里懒标「通用」/未标注的条款继承章级）
  const clauses = {};
  s.clauses.forEach((c) => {
    if (c.applies_to) clauses[c.clause_id] = normalizeAppliesTo(c.applies_to);
  });
  APPLIES_TO[s.standard_id] = {
    document: {},
    chapters: deriveChapterScope(s.clauses),
    nullChapter: {},
    clauses,
  };
}

export function registerStandard(std, { imported_at = null, status = "ok" } = {}) {
  STANDARD_LIBRARY[std.standard_id] = {
    std,
    imported_at: imported_at || new Date().toISOString(),
    status,
  };
  syncStandardIndex(std);
  return STANDARD_LIBRARY[std.standard_id];
}

export function registerReport(report, { imported_at = null, status = "ok" } = {}) {
  REPORT_LIBRARY[report.report_no] = {
    report,
    imported_at: imported_at || new Date().toISOString(),
    status,
  };
  return REPORT_LIBRARY[report.report_no];
}

export function removeStandard(standardId) {
  delete STANDARD_LIBRARY[standardId];
}
export function removeReport(reportNo) {
  delete REPORT_LIBRARY[reportNo];
}

export function listStandardLibrary() {
  return Object.entries(STANDARD_LIBRARY).map(([id, e]) => {
    const clauses = e.std.clauses || [];
    const scope = e.std.scope_metadata;
    return {
      standard_id: id,
      standard_no: e.std.standard_no,
      standard_name: e.std.standard_name,
      nature: e.std.nature,
      clause_count: clauses.length,
      testable_count: clauses.filter((c) => c.is_testable_item).length,
      failed_count: clauses.filter((c) => c._annotation_status === "failed").length,
      has_scope: !!scope,
      imported_at: e.imported_at,
      status: e.status,
      // TraceStandard 仓库来源标识（v66 快照列；getStandard 返回，内存库随注册携带）
      trace_standard_snapshot: e.std.trace_standard_snapshot ?? null,
    };
  });
}

export function listReportLibrary() {
  return Object.entries(REPORT_LIBRARY).map(([no, e]) => {
    const items = e.report.test_items || [];
    const withMeasured = items.filter((it) => (it.measured_values || []).length > 0).length;
    const declared = (e.report.declared_standards || []).filter(Boolean);
    return {
      report_no: no,
      product_name: e.report.product_name,
      product_model: e.report.product_model,
      voltage_class: e.report.voltage_class,
      domain_id: e.report.domain_id || null,
      item_count: items.length,
      measured_count: withMeasured,
      declared_count: declared.length,
      declared_standards: declared,
      imported_at: e.imported_at,
      status: e.status,
    };
  });
}

// ---- 会话构建 ----
function buildSession(id, meta, report, reportLayout, session, stds, stdBbox) {
  const data = {
    _meta: meta,
    standard_side: { standards: stds || [] },
    report_side: { report },
    ...session,
  };
  const layout = {
    traceview_version: reportLayout.traceview_version,
    page_size: reportLayout.page_size,
    standard_clause_bbox: stdBbox !== undefined ? stdBbox : {},
    report_item_bbox: reportLayout.report_item_bbox,
  };
  const itemById = {};
  report.test_items.forEach((t) => {
    itemById[t.item_id] = t;
  });

  const mapByClause = {};
  const mapByItem = {};
  data.mapping_layer.mappings.forEach((m) => {
    mapByClause[m.standard_ref.standard_id + "#" + m.standard_ref.clause_id] = m;
    mapByItem[m.report_ref.item_id] = m;
  });

  const matrixByKey = {};
  data.output.traffic_light_matrix.forEach((e) => {
    const sid = no2id[e.standard];
    const m = e.item.match(/\(([^)]+)\)\s*$/);
    if (sid && m) matrixByKey[sid + "#" + m[1]] = e;
  });

  const checksByItem = {};
  if (data.verification?.report_to_standard?.checks) {
    data.verification.report_to_standard.checks.forEach((ch) => {
      (checksByItem[ch.report_item_id] = checksByItem[ch.report_item_id] || []).push(ch);
    });
  }

  // 检验方案索引（阶段②产物，只读审计）：item_id → CheckPlan[]
  const plansByItem = {};
  (data.check_plans || []).forEach((p) => {
    (plansByItem[p.item_id] = plansByItem[p.item_id] || []).push(p);
  });

  return {
    id,
    data,
    layout,
    report,
    itemById,
    mapByClause,
    mapByItem,
    matrixByKey,
    checksByItem,
    plansByItem,
  };
}

// 对齐会话：全部由 LLM 流水线生成（registerSession）或从 SQLite 恢复（loadPersistedSessions）
export const SESSIONS = {};

export const SESSION_LIST = [];

// 当前会话（可变，组件统一从 S 读取；无会话激活时为空对象，App 渲染空状态）
export const S = {};
export function switchSession(id) {
  if (SESSIONS[id]) Object.assign(S, SESSIONS[id]);
}

// 更新会话状态（内存 + 触发 UI 重渲染）：供 Header 呼吸灯 / 状态展示感知 running→终态
export function setSessionStatus(id, status) {
  const sess = SESSIONS[id];
  if (!sess || !sess.data.alignment_session) return;
  sess.data.alignment_session.status = status;
  bumpSessionDataVersion();
}

// 更新送签留痕（内存 + 触发重渲染）：签完即时刷新顶栏按钮/导出预览警示/打印页脚，
// 与 loadPersistedSessions 装载的形状同源（audit_id / ts / actor / detail）
export function setSessionSignature(id, signature) {
  const sess = SESSIONS[id];
  if (!sess || !sess.data.alignment_session) return;
  sess.data.alignment_session.signature = signature;
  bumpSessionDataVersion();
}

// 会话排序：按创建时间正序（最早在前、最新在后），保证 reload 恢复的会话与新增会话顺序一致
// created_at 兼容两种格式：DB "YYYY-MM-DD HH:MM:SS"（UTC）与前端 ISO "...Z"
function sessionSortKey(id) {
  const t =
    (SESSIONS[id] &&
      SESSIONS[id].data &&
      SESSIONS[id].data.alignment_session &&
      SESSIONS[id].data.alignment_session.created_at) ||
    "";
  let s = String(t).trim().replace(" ", "T");
  if (!/[zZ]$/.test(s) && !/[+-]\d{2}:?\d{2}$/.test(s)) s += "Z";
  const ms = Date.parse(s);
  return Number.isNaN(ms) ? 0 : ms;
}
function sortSessionListAsc() {
  SESSION_LIST.sort((a, b) => sessionSortKey(a.id) - sessionSortKey(b.id));
}

// 注册 LLM 流水线生成的会话（标准/报告为流水线产出，无版面坐标）
// 若 id 已存在（部分会话），用完整数据覆盖（对齐完成时收尾）
export function registerSession(id, { label, standards: stds, report, session }) {
  const meta = {
    model_name: "标准-报告双向对齐中间映射模型",
    version: "1.2.0",
    scenario: "LLM 流水线生成：" + label,
  };
  const reportLayout = {
    traceview_version: "llm-pipeline（无版面坐标）",
    page_size: { width: 595, height: 842 },
    report_item_bbox: {},
  };
  const built = buildSession(id, meta, report, reportLayout, session, stds, {});
  // 更新标准侧共享索引（跨会话查找 / 适用性判定 / 原文摘录）
  stds.forEach((s) => syncStandardIndex(s));
  if (SESSIONS[id]) {
    // 部分会话已存在：用完整数据覆盖（保持同一对象引用，S 同步刷新）
    const oldData = SESSIONS[id].data;
    Object.assign(SESSIONS[id], built);
    // S 与 SESSIONS[id] 共享 data 引用（switchSession 时 Object.assign 拷贝）；
    // Object.assign 替换了 SESSIONS[id].data 为新对象，S.data 仍指向旧对象，
    // 须同步指向新 data（否则 alignment_session.status 等字段不刷新，
    // 导致恢复完成后「上次运行中断」提示行持续显示）
    if (S.data === oldData) {
      S.data = built.data;
    }
    bumpSessionDataVersion();
    return SESSIONS[id];
  }
  SESSIONS[id] = built;
  SESSION_LIST.push({ id, label });
  sortSessionListAsc();
  return built;
}

// 会话初始化时的 summary：total 类指标（关联标准数 / 强制必检数 / 可选项数）在启动后即可从标准条款统计确定，
// 立即显示；分子类指标（满足 / 缺失 / 待确认 / 覆盖）需匹配 + 验证后确定，置 null 由 UI 显示「…」
// 边界：某类条款 total 为 0 时，对应分子类直接置 0（与 finalize 计算结果一致，避免「…/ 0」）
function buildInitialSummary(stds) {
  const clauses = stds.flatMap((s) => s.clauses || []);
  const mandatoryTotal = clauses.filter((c) => c.requirement_type === "mandatory").length;
  const optionalTotal = clauses.filter((c) => c.requirement_type === "optional").length;
  const conditionalTotal = clauses.filter((c) => c.requirement_type === "conditional").length;
  return {
    overall_conclusion: null,
    confidence: null,
    standards_count: stds.length,
    mandatory_total: mandatoryTotal,
    mandatory_satisfied: mandatoryTotal ? null : 0,
    mandatory_missing: mandatoryTotal ? null : 0,
    conditional_pending: conditionalTotal ? null : 0,
    optional_total: optionalTotal,
    optional_covered: optionalTotal ? null : 0,
  };
}

// 注册部分会话（对齐启动时调用）：标准/报告立即可见，映射/矩阵为空，随流水线进度增量填充
export function registerPartialSession(id, { label, standards: stds, report }) {
  if (SESSIONS[id]) return SESSIONS[id]; // 已存在则直接返回
  const meta = {
    model_name: "标准-报告双向对齐中间映射模型",
    version: "1.2.0",
    scenario: "LLM 流水线生成（进行中）：" + label,
  };
  const reportLayout = {
    traceview_version: "llm-pipeline（无版面坐标）",
    page_size: { width: 595, height: 842 },
    report_item_bbox: {},
  };
  const session = {
    alignment_session: {
      alignment_id: id,
      created_at: new Date().toISOString(),
      engine_version: ENGINE_VERSION,
      report_id: report.report_no,
      standard_ids: stds.map((s) => s.standard_id),
      status: SESSION_STATUS.RUNNING,
      operator: "TraceLink LLM 流水线",
    },
    // unmatched 必须是对象形状（与 assembleMatching / loadPersistedSessions 一致），
    // AlignmentWorkspace 概览读 unmatched.report_items_without_match，空数组会导致 un.length 崩溃白屏
    mapping_layer: {
      mappings: [],
      unmatched: { standard_clauses_without_match: [], report_items_without_match: [] },
    },
    verification: null,
    // 初始 summary：total 类指标（关联标准 / 强制必检 / 可选项）初始化即确定，立即可见
    output: { traffic_light_matrix: [], summary: buildInitialSummary(stds) },
  };
  const built = buildSession(id, meta, report, reportLayout, session, stds, {});
  SESSIONS[id] = built;
  SESSION_LIST.push({ id, label });
  sortSessionListAsc();
  stds.forEach((s) => syncStandardIndex(s));
  bumpSessionDataVersion();
  return built;
}

// 增量更新部分会话数据（流水线阶段完成时调用）：就地修改 + 触发 UI 重渲染
// 注意：必须就地修改 SESSIONS[id].data（S 与其共享引用），不可整体替换
export function updateSessionProgress(
  id,
  { mappings, unmatched, verification, output, partialMatrix, check_plans } = {}
) {
  const sess = SESSIONS[id];
  if (!sess) return;
  if (mappings !== undefined) {
    sess.data.mapping_layer.mappings = mappings;
    sess.mapByClause = {};
    sess.mapByItem = {};
    mappings.forEach((m) => {
      if (m.standard_ref)
        sess.mapByClause[m.standard_ref.standard_id + "#" + m.standard_ref.clause_id] = m;
      if (m.report_ref) sess.mapByItem[m.report_ref.item_id] = m;
    });
  }
  if (unmatched !== undefined) {
    sess.data.mapping_layer.unmatched = unmatched;
  }
  if (verification !== undefined) {
    sess.data.verification = verification;
    sess.checksByItem = {};
    if (verification?.report_to_standard?.checks) {
      verification.report_to_standard.checks.forEach((ch) => {
        (sess.checksByItem[ch.report_item_id] = sess.checksByItem[ch.report_item_id] || []).push(
          ch
        );
      });
    }
  }
  if (check_plans !== undefined) {
    sess.data.check_plans = check_plans;
    sess.plansByItem = {};
    (check_plans || []).forEach((p) => {
      (sess.plansByItem[p.item_id] = sess.plansByItem[p.item_id] || []).push(p);
    });
  }
  if (output !== undefined) {
    sess.data.output = output;
    sess.matrixByKey = {};
    output.traffic_light_matrix.forEach((e) => {
      const sid = no2id[e.standard];
      const m = e.item.match(/\(([^)]+)\)\s*$/);
      if (sid && m) sess.matrixByKey[sid + "#" + m[1]] = e;
    });
  }
  // 部分矩阵（匹配完成、验证未开始时）：直接替换 output.traffic_light_matrix
  if (partialMatrix !== undefined) {
    // 保留已有 summary（total 类指标初始化即确定，不应被矩阵更新清空）
    sess.data.output = {
      traffic_light_matrix: partialMatrix,
      summary: sess.data.output.summary || null,
    };
    sess.matrixByKey = {};
    partialMatrix.forEach((e) => {
      const sid = no2id[e.standard];
      const m = e.item.match(/\(([^)]+)\)\s*$/);
      if (sid && m) sess.matrixByKey[sid + "#" + m[1]] = e;
    });
  }
  bumpSessionDataVersion();
}

// 人工复核闭环（A2）：就地更新单条映射的复核状态（纯状态，无 I/O；持久化由调用方 db.updateMappingReview 负责）
// mapByClause / mapByItem 与 mappings 数组共享同一对象引用，就地改 review 字段即可同步
// 返回被更新的映射对象（未找到返回 null）
export function updateMappingReview(id, { standardId, clauseId, itemId, status, reviewer, note }) {
  const sess = SESSIONS[id];
  if (!sess || !sess.data.mapping_layer) return null;
  const m = (sess.data.mapping_layer.mappings || []).find(
    (x) =>
      x.standard_ref?.standard_id === standardId &&
      x.standard_ref?.clause_id === clauseId &&
      x.report_ref?.item_id === itemId
  );
  if (!m) return null;
  m.review = {
    status,
    reviewer: reviewer || null,
    reviewed_at: new Date().toISOString(),
    note: note || null,
  };
  bumpSessionDataVersion();
  return m;
}

// 人工补充映射（§5.3 阶段 D「➕ 补充映射」）：对未匹配条款手动建映射（纯状态，无 I/O；
// 持久化由调用方 db.addMapping 负责）。同时把该条款从未匹配清单移除 —— 与 Rust 侧一致：
// 矩阵去重对同一条款保留最严重状态，不删未匹配行则补的映射会被红行盖住。
// 返回新建的映射对象（已存在返回 null）。
export function addMapping(id, { standardId, clauseId, itemId, reviewer, note }) {
  const sess = SESSIONS[id];
  if (!sess || !sess.data.mapping_layer) return null;
  const mappings = sess.data.mapping_layer.mappings || [];
  const exists = mappings.some(
    (x) =>
      x.standard_ref?.standard_id === standardId &&
      x.standard_ref?.clause_id === clauseId &&
      x.report_ref?.item_id === itemId
  );
  if (exists) return null;
  const m = {
    standard_ref: { standard_id: standardId, clause_id: clauseId },
    report_ref: { item_id: itemId },
    match_type: "manual",
    confidence: "high",
    match_evidence: { source: "manual", note: note || "人工补充映射" },
    review: {
      status: "confirmed",
      reviewer: reviewer || "人工",
      reviewed_at: new Date().toISOString(),
      note: note || null,
    },
  };
  mappings.push(m);
  sess.data.mapping_layer.mappings = mappings;
  // 从未匹配清单移除该条款
  const unmatched = sess.data.mapping_layer.unmatched;
  if (unmatched?.standard_clauses_without_match) {
    unmatched.standard_clauses_without_match = unmatched.standard_clauses_without_match.filter(
      (u) => !(u.standard_id === standardId && u.clause_id === clauseId)
    );
  }
  // 重建索引（与 updateSessionProgress 的 mappings 分支同口径）
  sess.mapByClause = {};
  sess.mapByItem = {};
  mappings.forEach((mm) => {
    if (mm.standard_ref)
      sess.mapByClause[mm.standard_ref.standard_id + "#" + mm.standard_ref.clause_id] = mm;
    if (mm.report_ref) sess.mapByItem[mm.report_ref.item_id] = mm;
  });
  bumpSessionDataVersion();
  return m;
}

// 重建会话的映射索引（mapByClause / mapByItem），与 addMapping / updateSessionProgress 同口径
function rebuildMappingIndexes(sess) {
  const mappings = sess.data.mapping_layer.mappings || [];
  sess.mapByClause = {};
  sess.mapByItem = {};
  mappings.forEach((mm) => {
    if (mm.standard_ref)
      sess.mapByClause[mm.standard_ref.standard_id + "#" + mm.standard_ref.clause_id] = mm;
    if (mm.report_ref) sess.mapByItem[mm.report_ref.item_id] = mm;
  });
}

// 调整映射·移除（§5.3 阶段 D「✏️ 调整映射」的「合/移除」）：删一个 (条款, 检测项) 映射对。
// 条款若无其他映射则加回未匹配清单（与 Rust remove_mapping 同口径）。返回 true=删了 / null=不存在。
export function removeMapping(id, { standardId, clauseId, itemId }) {
  const sess = SESSIONS[id];
  if (!sess || !sess.data.mapping_layer) return null;
  const mappings = sess.data.mapping_layer.mappings || [];
  const idx = mappings.findIndex(
    (x) =>
      x.standard_ref?.standard_id === standardId &&
      x.standard_ref?.clause_id === clauseId &&
      x.report_ref?.item_id === itemId
  );
  if (idx < 0) return null;
  mappings.splice(idx, 1);
  sess.data.mapping_layer.mappings = mappings;
  // 条款若无其他映射 → 加回未匹配清单
  const stillMapped = mappings.some(
    (x) => x.standard_ref?.standard_id === standardId && x.standard_ref?.clause_id === clauseId
  );
  const unmatched = sess.data.mapping_layer.unmatched;
  if (!stillMapped && unmatched) {
    const list =
      unmatched.standard_clauses_without_match || (unmatched.standard_clauses_without_match = []);
    if (!list.some((u) => u.standard_id === standardId && u.clause_id === clauseId)) {
      list.push({ standard_id: standardId, clause_id: clauseId, reason: "人工移除映射后无匹配" });
    }
  }
  rebuildMappingIndexes(sess);
  bumpSessionDataVersion();
  return true;
}

// 调整映射·改配对（§5.3 阶段 D「✏️ 调整映射」的「改配对」）：条款从 oldItemId 改配到 newItemId。
// 新对已存在则只删旧对（去重）；否则改 report_ref.item_id。返回 true=改了 / null=旧映射不存在。
export function changeMapping(id, { standardId, clauseId, oldItemId, newItemId, reviewer, note }) {
  const sess = SESSIONS[id];
  if (!sess || !sess.data.mapping_layer) return null;
  const mappings = sess.data.mapping_layer.mappings || [];
  const idx = mappings.findIndex(
    (x) =>
      x.standard_ref?.standard_id === standardId &&
      x.standard_ref?.clause_id === clauseId &&
      x.report_ref?.item_id === oldItemId
  );
  if (idx < 0) return null;
  const newExists = mappings.some(
    (x) =>
      x.standard_ref?.standard_id === standardId &&
      x.standard_ref?.clause_id === clauseId &&
      x.report_ref?.item_id === newItemId
  );
  if (newExists) {
    mappings.splice(idx, 1);
  } else {
    mappings[idx].report_ref = { item_id: newItemId };
    mappings[idx].match_evidence = { source: "manual", note: note || "人工改配对" };
    mappings[idx].review = {
      status: "confirmed",
      reviewer: reviewer || "人工",
      reviewed_at: new Date().toISOString(),
      note: note || null,
    };
  }
  sess.data.mapping_layer.mappings = mappings;
  rebuildMappingIndexes(sess);
  bumpSessionDataVersion();
  return true;
}

// 待复核映射列表（A2 复核工作台数据源）：过滤 review.status === "pending"
export function listPendingReviews(id) {
  const sess = SESSIONS[id];
  if (!sess || !sess.data.mapping_layer) return [];
  return (sess.data.mapping_layer.mappings || []).filter(
    (m) => (m.review?.status || "pending") === "pending"
  );
}

// ---- 会话数据版本：驱动对齐页面在流水线运行期间动态重渲染 ----
let sessionDataVersion = 0;
const sessionDataListeners = new Set();
export function bumpSessionDataVersion() {
  sessionDataVersion += 1;
  sessionDataListeners.forEach((l) => l());
}
/** 获取当前数据版本号（非 React 环境可用，用于缓存失效判断） */
export function getSessionDataVersion() {
  return sessionDataVersion;
}
export function useSessionDataVersion() {
  return useSyncExternalStore(
    (cb) => {
      sessionDataListeners.add(cb);
      return () => sessionDataListeners.delete(cb);
    },
    () => sessionDataVersion
  );
}

// 标准原文摘录：优先用条款内嵌的判定口径（来自真实解析的 accept_criteria）
export function stdExcerpt(key) {
  const info = clauseByKey[key];
  if (!info) return "";
  const { std, clause } = info;
  const limits = clause.test_requirement && clause.test_requirement.limits;
  if (limits && limits.length) {
    const parts = limits.slice(0, 2).map((l) => l.accept_criteria);
    return (
      std.standard_no +
      " 第" +
      clause.clause_id +
      "条：" +
      parts.join("；") +
      (limits.length > 2 ? " 等" + limits.length + "项判定" : "")
    );
  }
  if (clause.content) {
    return std.standard_no + " 第" + clause.clause_id + "条：" + clause.content;
  }
  return std.standard_no + " 第" + clause.clause_id + "条（" + clause.title + "）：见标准原文";
}
