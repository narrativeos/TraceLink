// ============================================================================
// 持久化层：Tauri invoke 封装（所有 DB 操作统一入口）
// ----------------------------------------------------------------------------
// 开发模式（浏览器中无 Tauri）时降级为 no-op，不影响 UI 调试。
// ============================================================================
// WP-3：传输层抽象（Tauri invoke ↔ HTTP fetch）。桌面端行为与拆分前一致。
import { call, isTauri } from "./transport.js";

export const db = {
  // ---- 原始 invoke（带 Tauri 检查，供 settings 等模块直接使用）----
  invoke: (cmd, args) => call(cmd, args),
  // ---- 标准 ----
  saveStandard: (standard) => call("save_standard", { standard }),
  saveClauses: (standardId, clauses) => call("save_clauses", { standardId, clauses }),
  getStandard: (standardId) => call("get_standard", { standardId }),
  listStandards: () => call("list_standards"),
  deleteStandard: (standardId) => call("delete_standard", { standardId }),
  // 标准原始 PDF 路径（详情「原文对照」：source_file → project.json → PdfPath）
  getStandardPdfPath: (standardId) => call("get_standard_pdf_path", { standardId }),
  // ---- TraceStandard 仓库（标准基线唯一权威来源，SPEC §9）----
  // 同步 = 读 registry → 四步校验 → 增量入库（快照对账，未变即跳过）→ 溯源 + 审计
  syncTraceStandard: (repo) => call("sync_trace_standard", { repo }),
  traceStandardStatus: (repo) => call("trace_standard_status", { repo }),

  // ---- 报告 ----
  saveReport: (report) => call("save_report", { report }),
  saveReportItems: (reportId, items) => call("save_report_items", { reportId, items }),
  getReport: (reportId) => call("get_report", { reportId }),
  // 报告原始 PDF 路径（详情「原文对照」：source_file → project.json → PdfPath）
  getReportPdfPath: (reportId) => call("get_report_pdf_path", { reportId }),
  listReports: () => call("list_reports"),
  deleteReport: (reportId) => call("delete_report", { reportId }),

  // ---- 会话 ----
  saveSession: (args) => call("save_session", args),
  saveMappings: (alignmentId, mappings) => call("save_mappings", { alignmentId, mappings }),
  // 人工复核闭环（A2）：更新单条映射的复核状态/复核人/备注。
  // WP-09d：返回 { updated, matrix } —— matrix 是 Rust 按同一套判据重算出的红绿灯矩阵，
  // 前端直接渲染它，不再本地克隆一份矩阵算法（结论只有一个产出口）。
  updateMappingReview: (alignmentId, standardId, clauseId, itemId, status, reviewer, note) =>
    call("update_mapping_review", {
      alignmentId,
      standardId,
      clauseId,
      itemId,
      status,
      reviewer,
      note,
    }),
  // 人工补充映射（§5.3 阶段 D「➕ 补充映射」）：对未匹配条款手动选一个已有报告检测项建映射。
  // 返回 { added, matrix }：added=0 表示该映射已存在；matrix 是 Rust 重算的红绿灯矩阵。
  addMapping: (alignmentId, standardId, clauseId, itemId, reviewer, note) =>
    call("add_mapping", {
      alignmentId,
      standardId,
      clauseId,
      itemId,
      reviewer,
      note,
    }),
  // 调整映射·移除（§5.3 阶段 D「✏️ 调整映射」的「合/移除」）：删一个 (条款, 检测项) 映射对。
  // 返回 { removed, matrix }：removed=0 表示该映射不存在；matrix 是 Rust 重算的红绿灯矩阵。
  removeMapping: (alignmentId, standardId, clauseId, itemId, reviewer, note) =>
    call("remove_mapping", { alignmentId, standardId, clauseId, itemId, reviewer, note }),
  // 调整映射·改配对（§5.3 阶段 D「✏️ 调整映射」的「改配对」）：条款从 oldItemId 改配到 newItemId。
  // 返回 { changed, matrix }：changed=0 表示 old==new 或旧映射不存在；matrix 是 Rust 重算的红绿灯矩阵。
  changeMapping: (alignmentId, standardId, clauseId, oldItemId, newItemId, reviewer, note) =>
    call("change_mapping", {
      alignmentId,
      standardId,
      clauseId,
      oldItemId,
      newItemId,
      reviewer,
      note,
    }),
  saveUnmatched: (alignmentId, unmatched) => call("save_unmatched", { alignmentId, unmatched }),
  saveCheckResults: (alignmentId, checks) => call("save_check_results", { alignmentId, checks }),
  saveMatrix: (alignmentId, rows) => call("save_matrix", { alignmentId, rows }),
  saveEvidenceChains: (alignmentId, chains) =>
    call("save_evidence_chains", { alignmentId, chains }),
  listSessions: () => call("list_sessions"),
  // 数据健康总览（UI 重设计 §6.3）：{ standards, standards_ontology_done, reports, reports_aligned, pending_reviews, import_failed }
  getDataHealth: () => call("get_data_health"),
  getSessionFull: (alignmentId) => call("get_session_full", { alignmentId }),
  updateSessionStatus: (alignmentId, status) =>
    call("update_session_status", { alignmentId, status }),
  deleteSession: (alignmentId) => call("delete_session", { alignmentId }),
  // 送签 · 自签留痕（审计发现 4 · 产品决策 2026-11-21）：本人自签写 audit_log session_signed；
  // 后续接批签中心 API 只换 Rust 侧实现来源，此处接口形状不变
  signSession: (alignmentId, signer) =>
    call("sign_session_cmd", { alignmentId, signer: signer ?? null }),
  getSessionSignature: (alignmentId) => call("latest_session_signature", { alignmentId }),
  // 桌面规范（HIG：删除可撤销）：软删除的逆操作，清 deleted_at 标记原样恢复
  restoreSession: (alignmentId) => call("restore_session", { alignmentId }),
  // 菜单项可用性联动（HIG Rule 1.3）：如 setMenuCommandEnabled("export_pdf", !!session)
  setMenuCommandEnabled: (id, enabled) => call("set_menu_command_enabled", { id, enabled }),
  // 对齐两阶段（UI 重设计 §5.3 阶段 D）：确认匹配（检查点写确认时间戳 + 审计 + 状态 awaiting_confirm）
  confirmMatch: (alignmentId) => call("confirm_match", { alignmentId }),
  // 读取对齐阶段（打开会话时驱动阶段条 / 待确认横幅）：{ phase, match_confirmed_at }
  getAlignmentPhase: (alignmentId) => call("get_alignment_phase", { alignmentId }),
  // WP-39 结论快照哈希链完整性校验：结论自上次落库后是否被改动（≠ 结论可复现，见 capability.js）
  verifyIntegrity: () => call("verify_integrity"),
  // WP-44 RFC 3161 外部时间戳锚点：向 TSA 取当前链头时间戳并回存（降级：TSA 不可达时抛错，不静默通过）
  requestTimestampAnchor: (tsaUrl) => call("request_timestamp_anchor", { tsaUrl }),

  // ---- LangGraph 检查点 ----
  checkpointPut: (args) => call("checkpoint_put", args),
  checkpointPutWrites: (args) => call("checkpoint_put_writes", args),
  checkpointGetTuple: (args) => call("checkpoint_get_tuple", args),
  checkpointList: (args) => call("checkpoint_list", args),
  checkpointDeleteThread: (threadId) => call("checkpoint_delete_thread", { threadId }),
  // ---- 检查点认证修正（CHECKPOINT_PANEL_DESIGN 切片 4）----
  saveCheckpointEdit: (args) => call("save_checkpoint_edit", args),
  listCheckpointEdits: (args) => call("list_checkpoint_edits", args),
  // 流水线中间状态（pipeline.js saveState / resume.js 断点续跑用）
  saveCheckpoint: (threadId, checkpointNs, checkpoint) =>
    call("checkpoint_put", { threadId, checkpointNs, checkpoint, metadata: null, newWrites: null }),
  loadCheckpoint: (threadId, checkpointNs) =>
    call("checkpoint_get_tuple", { threadId, checkpointNs, checkpointId: null }),
  deleteCheckpoints: (threadId) => call("checkpoint_delete_thread", { threadId }),

  // ---- 向量 ----
  // upsert：(collection, refId, vector, meta) → 构造 Rust 命令参数。
  // meta 可含 model（嵌入模型，缺省 "unknown"）/ title|name（text 字段）；其余序列化为 ref_context。
  upsertEmbedding: (collection, refId, vector, meta) =>
    call("upsert_embedding", {
      collection,
      refId,
      model: (meta && meta.model) || "unknown",
      dim: (vector || []).length,
      vector: vector || [],
      text: (meta && (meta.title || meta.name)) || null,
      refContext: meta ? JSON.stringify(meta) : null,
    }),
  vectorSearch: (collection, queryVector, topK) =>
    call("vector_search", { collection, queryVector, topK }),
  getEmbedding: (args) => call("get_embedding", args),
  deleteEmbedding: (args) => call("delete_embedding", args),
  listCollectionEmbeddings: (collection) => call("list_collection_embeddings", { collection }),

  // ---- 文件管理 ----
  saveSourceFile: (filename, content) => call("save_source_file", { filename, content }),
  backupDatabase: () => call("backup_database"),
  verifyBackup: (path) => call("verify_backup", { path }),
  listBackups: () => call("list_backups"),
  getDataDir: () => call("get_data_dir"),

  // ---- 后台导入任务（TraceView 产物）----
  scanTraceviewProjects: () => call("scan_traceview_projects"),
  precheckTraceviewImport: (paths) => call("precheck_traceview_import", { paths }),
  precheckTraceviewReportImport: (paths) => call("precheck_traceview_report_import", { paths }),
  startStandardImportJob: (items) => call("start_standard_import_job", { items }),
  startReportImportJob: (items) => call("start_report_import_job", { items }),
  resumeImportJob: (jobId) => call("resume_import_job", { jobId }),
  cancelImportJob: (jobId) => call("cancel_import_job", { jobId }),
  deleteImportJob: (jobId) => call("delete_import_job", { jobId }),
  listImportJobs: () => call("list_import_jobs"),
  getImportJob: (jobId) => call("get_import_job", { jobId }),
  // 阶段 E：导入流水线增强（阶段确认 + 检测项修订 + 溯源/修订时间线）
  confirmImportStage: (jobId, stage, actor) =>
    call("confirm_import_stage", { jobId, stage, actor }),
  reviseReportItem: (reportId, itemId, field, newValue, note, actor) =>
    call("revise_report_item", { reportId, itemId, field, newValue, note, actor }),
  getImportRevisions: (targetType, targetId) =>
    call("get_import_revisions", { targetType, targetId }),
  getImportProvenance: (targetType, targetId) =>
    call("get_import_provenance", { targetType, targetId }),

  // ---- 解析链路（自提 MinerU / Popo：产物自持 + 溯源落库）----
  // 设置不回传 apiKey 明文，只回传 has_mineru_api_key + secret_storage（红线 R-I8）
  getParseSettings: () => call("get_parse_settings"),
  saveParseSettings: (settings) => call("save_parse_settings", { settings }),
  // 探活：服务没起不报命令错，返回 {mineru:{ok:false,error},popo:{...}}，UI 给可操作提示
  probeParseServices: () => call("probe_parse_services"),
  // 只解析不入库：kind='parse' 走 import_jobs 队列 ⇒ 进度/取消/续跑沿用既有机制
  startParseJob: (pdfPath, docName, force) => call("start_parse_job", { pdfPath, docName, force }),
  listParseArtifacts: (limit) => call("list_parse_artifacts", { limit }),
  getParseArtifact: (docId) => call("get_parse_artifact", { docId }),

  // ---- 领域 ----
  listDomains: () => call("list_domains"),
  createDomain: (id, name, description) => call("create_domain", { id, name, description }),
  deleteDomain: (id) => call("delete_domain", { id }),
  assignDomain: (standardId, domainId) => call("assign_domain", { standardId, domainId }),
  unbindDomain: (standardId, domainId) => call("unbind_domain", { standardId, domainId }),
  saveDomainSuggestion: (id, standardId, suggestedDomain, confidence, reasoning) =>
    call("save_domain_suggestion", { id, standardId, suggestedDomain, confidence, reasoning }),
  resolveDomainSuggestion: (suggestionId, accepted, domainId) =>
    call("resolve_domain_suggestion", { suggestionId, accepted, domainId }),
  listPendingSuggestions: () => call("list_pending_suggestions"),
  listStandardDomains: () => call("list_standard_domains"),

  // ---- 本体（Ontology：动态概念树 + 属性 + 标准/报告标引）----
  listOntologyConcepts: () => call("list_ontology_concepts"),
  upsertOntologyConcepts: (concepts) => call("upsert_ontology_concepts", { concepts }),
  deleteOntologyConcept: (id) => call("delete_ontology_concept", { id }),
  listOntologyProperties: () => call("list_ontology_properties"),
  upsertOntologyProperties: (properties) => call("upsert_ontology_properties", { properties }),
  deleteOntologyProperty: (id) => call("delete_ontology_property", { id }),
  saveStandardOntology: (standardId, entries) =>
    call("save_standard_ontology", { standardId, entries }),
  getStandardOntology: (standardId) => call("get_standard_ontology", { standardId }),
  // 重新标引标准本体（可重跑的一等步骤，worker 线程异步执行 scope→chapter→clause）
  rerunStandardOntology: (standardId) => call("rerun_standard_ontology", { standardId }),
  // 对齐前本体体检：返回「有可测条款但 0 条标引边」的标准（WP-11 C2，实况核查，不看状态列）
  checkOntologyIntegrity: (standardIds) => call("check_ontology_integrity", { standardIds }),
  saveReportOntology: (reportId, entries) => call("save_report_ontology", { reportId, entries }),
  getReportOntology: (reportId) => call("get_report_ontology", { reportId }),
  // 重新标引报告本体（可重跑的一等步骤，worker 线程异步执行）
  rerunReportOntology: (reportId) => call("rerun_report_ontology", { reportId }),
  getConceptReferences: (conceptId) => call("get_concept_references", { conceptId }),
  mergeOntologyConcepts: (sourceId, targetId) =>
    call("merge_ontology_concepts", { sourceId, targetId }),
  getReferencedConceptIds: () => call("get_referenced_concept_ids"),
  listConceptRelations: () => call("list_concept_relations"),
  getScaleMetrics: () => call("db_scale_metrics"),
  saveConceptRelations: (relations) => call("save_concept_relations", { relations }),
  deleteConceptRelation: (fromConceptId, toConceptId, relation) =>
    call("delete_concept_relation", { fromConceptId, toConceptId, relation }),
  // WP-20 偏离处理：mined 边人工复核（pending→active）/ 驳回 / 一键回滚
  acceptConceptRelation: (fromConceptId, toConceptId, relation) =>
    call("accept_concept_relation", { fromConceptId, toConceptId, relation }),
  rejectConceptRelation: (fromConceptId, toConceptId, relation) =>
    call("reject_concept_relation", { fromConceptId, toConceptId, relation }),
  clearMinedEdges: () => call("clear_mined_edges"),
  listOntologyProvenance: (targetType, targetRef) =>
    call("list_ontology_provenance", { targetType, targetRef }),
  // 本体标引规划（全仓唯一一份实现：import/scope.rs::plan_ontology）。只规划不写库，
  // 写入仍走上面带版本与溯源的 upsert/save 命令。
  planScopeOntology: (scope) => call("plan_scope_ontology", { scope }),

  // ---- 复核反馈沉淀（A2 方向1：带溯源的概念关系边 + 独立溯源表，不合并概念）----
  saveReviewFeedback: (
    alignmentId,
    standardId,
    clauseId,
    reportId,
    itemId,
    action,
    reviewer,
    note
  ) =>
    call("save_review_feedback", {
      alignmentId,
      standardId,
      clauseId,
      reportId,
      itemId,
      action,
      reviewer,
      note,
    }),
  listReviewConceptLinks: (standardId) => call("list_review_concept_links", { standardId }),
  listReviewNegatives: (standardId) => call("list_review_negatives", { standardId }),

  // ---- 层级本体（v15：章节 / 条款 / 检测项 / 引用边）----
  getStandardChapters: (standardId) => call("get_standard_chapters", { standardId }),
  getClauseOntology: (standardId) => call("get_clause_ontology", { standardId }),
  getItemOntology: (reportId) => call("get_item_ontology", { reportId }),
  getClauseRelations: (standardId) => call("get_clause_relations", { standardId }),

  // ---- 预存检验方案模板（v20）----
  getCheckTemplates: (standardId, clauseId) =>
    call("get_check_templates", { standardId, clauseId }),
  saveCheckTemplates: (standardId, clauseId, templates, source) =>
    call("save_check_templates", { standardId, clauseId, templates, source }),
  generateCheckTemplates: (standardId) => call("generate_check_templates", { standardId }),

  // ---- Zen 规则引擎（v33：JDM 决策表确定性求值）----
  // 编译 CheckSpec → JDM 决策表 JSON
  compileCheckSpec: (spec) => call("compile_check_spec_cmd", { spec }),

  // ---- 预检门禁（v34：对齐前规则前置层）----
  // 跑 P1 预检（完整性/格式/标准时效性）并落库
  // signatureOk：前端从 PDF 文本识别的签字状态（null=未提供，跳过签字特征）
  runPreflight: (reportId, signatureOk) => call("run_preflight_cmd", { reportId, signatureOk }),
  listPreflightResults: (reportId) => call("list_preflight_results", { reportId }),

  // ---- 检验方案实体（v21）----
  saveVerificationPlan: (plan) => call("save_verification_plan", { plan }),
  saveVerificationPlans: (plans) => call("save_verification_plans", { plans }),
  getVerificationPlans: (sessionId) => call("get_verification_plans", { sessionId }),
  updateVerificationPlan: (planId, status, result, evidence) =>
    call("update_verification_plan", { planId, status, result, evidence }),
  deleteVerificationPlans: (sessionId) => call("delete_verification_plans", { sessionId }),
};

export { isTauri };
