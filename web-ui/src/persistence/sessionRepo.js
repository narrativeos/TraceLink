// ============================================================================
// 会话持久化仓库：桥接 SQLite 与前端 SESSIONS 内存索引
// ============================================================================
import { db, isTauri } from "./db.js";
import { registerSession, registerStandard, registerReport } from "../data/index.js";
import { SESSION_STATUS } from "../data/sessionStatus.js";
import { registerReportOntology } from "../ontology/ingest.js";

/**
 * 应用启动时加载历史会话到内存
 * 返回加载的会话数量
 */
export async function loadPersistedSessions() {
  if (!isTauri) return 0;
  try {
    const sessions = await db.listSessions();
    if (!sessions || !sessions.length) return 0;

    // 启动清理：上次运行残留的 running 会话（前端流水线无法跨重启存活）
    // - 有检查点 → 保持 running（可在「会话历史」/矩阵进度行断点续跑）
    // - 无检查点 → 标记 failed，避免空壳会话被当作进行中展示
    for (const s of sessions) {
      if (s.status !== SESSION_STATUS.RUNNING) continue;
      const cp = await db.loadCheckpoint(s.alignment_id, "pipeline").catch(() => null);
      if (!cp) {
        await db.updateSessionStatus(s.alignment_id, SESSION_STATUS.FAILED).catch(() => {});
        s.status = SESSION_STATUS.FAILED;
        console.info("[persistence] 残留 running 会话无检查点，已标记 failed:", s.alignment_id);
      }
    }

    let count = 0;
    for (const s of sessions) {
      try {
        const full = await db.getSessionFull(s.alignment_id);
        if (!full) continue;

        // 加载关联的标准和报告
        const standards = [];
        for (const sid of full.standard_ids || []) {
          const std = await db.getStandard(sid);
          if (std) standards.push(std);
        }
        const report = full.report_id ? await db.getReport(full.report_id) : null;
        if (!report) continue;

        // 组装 session 数据（与 registerSession 期望的格式一致）
        const sessionData = {
          alignment_session: {
            alignment_id: full.alignment_id,
            created_at: full.created_at,
            engine_version: full.engine_version || "unknown",
            report_id: full.report_id,
            standard_ids: full.standard_ids || [],
            status: full.status || SESSION_STATUS.COMPLETED,
            operator: full.operator || "TraceLink",
            // WP-05 归因快照（v50 起的会话才有；旧会话保持 null，由 attribution.js 显示「未记录」）
            llm_model: full.llm_model ?? null,
            llm_temperature: full.llm_temperature ?? null,
            llm_seed: full.llm_seed ?? null,
            prompt_version: full.prompt_version ?? null,
            llm_endpoint_class: full.llm_endpoint_class ?? null,
            // 送签留痕（审计发现 4）：最近一次 session_signed，无则 null；
            // 摘要带按钮 / 导出预览警示 / 打印页脚签字栏三处据此同源显示
            signature: full.signature ?? null,
          },
          mapping_layer: {
            mappings: full.mappings || [],
            unmatched: {
              standard_clauses_without_match: full.unmatched?.standard_clauses_without_match || [],
              report_items_without_match: full.unmatched?.report_items_without_match || [],
              chapter_gates: full.unmatched?.chapter_gates || [],
            },
          },
          verification: {
            report_to_standard: {
              checks: full.check_results || [],
            },
          },
          // 检验方案（阶段②产物，只读审计）：从 checkpoints 表恢复
          check_plans: await db
            .loadCheckpoint(full.alignment_id, "check_plans")
            .then((cp) => {
              try {
                return cp ? JSON.parse(cp) : [];
              } catch {
                return [];
              }
            })
            .catch(() => []),
          output: {
            traffic_light_matrix: full.matrix || [],
            evidence_chains: full.evidence_chains || [],
            summary: full.summary ? JSON.parse(full.summary) : null,
          },
        };

        registerSession(full.alignment_id, {
          label: full.report_no || full.report_id,
          standards,
          report,
          session: sessionData,
        });
        count++;
      } catch (e) {
        console.warn("[persistence] 加载会话失败:", s.alignment_id, e);
      }
    }
    return count;
  } catch (e) {
    console.warn("[persistence] loadPersistedSessions 失败:", e);
    return 0;
  }
}

/**
 * 应用启动时加载标准库 / 报告库到内存注册表（数据资料库面板数据源）
 * 全量来自 SQLite（无内置数据）
 */
export async function loadPersistedLibraries() {
  if (!isTauri) return;
  try {
    const stds = (await db.listStandards()) || [];
    for (const s of stds) {
      const full = await db.getStandard(s.standard_id);
      if (full) registerStandard(full, { imported_at: s.created_at });
    }
    const rpts = (await db.listReports()) || [];
    for (const r of rpts) {
      const full = await db.getReport(r.report_id);
      if (full) registerReport(full, { imported_at: r.created_at });
    }
  } catch (e) {
    console.warn("[persistence] loadPersistedLibraries 失败:", e);
  }
}

/**
 * 持久化单份标准（标准导入界面用）
 */
export async function persistStandard(std) {
  if (!isTauri) return;
  // 保留已有 pdf_path（对齐流水线 upsert 不应清空导入时持久化的 PDF 路径）
  const existing = await db.getStandard(std.standard_id);
  const pdfPath = std.pdf_path || existing?.pdf_path || null;
  await db.saveStandard({
    standard_id: std.standard_id,
    standard_no: std.standard_no,
    standard_name: std.standard_name,
    nature: std.nature || null,
    version_status: std.version_status || null,
    supersedes: std.supersedes || null,
    scope_note: std.scope_note || null,
    scope_metadata: std.scope_metadata || null,
    source_file: std.source_file || existing?.source_file || null,
    pdf_path: pdfPath,
  });
  if (std.clauses?.length) {
    // ClauseDTO 使用 #[serde(rename_all = "camelCase")]，字段须为 camelCase
    await db.saveClauses(
      std.standard_id,
      std.clauses.map((c) => ({
        clauseId: c.clause_id,
        title: c.title,
        level: c.level,
        parentId: c.parent_id,
        chapterId: c.chapter_id,
        chapterTitle: c.chapter_title,
        sectionId: c.section_id,
        sectionTitle: c.section_title,
        sourcePage: c.source_page,
        content: c.content,
        requirementType: c.requirement_type,
        isTestableItem: c.is_testable_item,
        triggerCondition: c.trigger_condition,
        testRequirement: c.test_requirement,
        keywords: c.keywords,
        appliesTo: c.applies_to,
        annotationStatus: c._annotation_status || "ok",
      }))
    );
  }
}

/**
 * 持久化单份报告（报告导入界面用）
 */
export async function persistReport(report) {
  if (!isTauri) return;
  // TraceView 导入的报告 report_id 为 RPT- 派生 ID（≠ report_no）
  const reportId = report.report_id || report.report_no;
  // 保留已有 pdf_path / source_file（对齐流水线 upsert 不应清空导入时持久化的路径）
  const existing = await db.getReport(reportId);
  const pdfPath = report.pdf_path || existing?.pdf_path || null;
  const sourceFile = report.source_file || existing?.source_file || null;
  await db.saveReport({
    report_id: reportId,
    report_no: report.report_no,
    product_name: report.product_name,
    product_model: report.product_model,
    voltage_class: report.voltage_class,
    capacity: report.capacity,
    connection_group: report.connection_group,
    tap_type: report.tap_type,
    installation: report.installation,
    manufacturer: report.manufacturer,
    test_date: report.test_date,
    received_date: report.received_date,
    report_date: report.report_date,
    test_env: report.test_env,
    declared_standards: report.declared_standards,
    front_conclusion: report.front_conclusion,
    subject: report.subject,
    source_file: sourceFile,
    domain_id: report.domain_id || null,
    pdf_path: pdfPath,
  });
  if (report.test_items?.length) {
    await db.saveReportItems(reportId, report.test_items);
  }
  // 本体标引（报告主体 concepts/properties → report_ontology；本体树独立于领域）
  if (report.concepts?.length || report.properties?.length) {
    try {
      // M4 P1 对称性度量：报告侧也传 relations（若 LLM 提取了），使报告侧能贡献横向关系
      await registerReportOntology(reportId, {
        concepts: report.concepts,
        properties: report.properties,
        relations: report.relations,
      });
    } catch (e) {
      console.warn("[persistReport] 报告本体标引失败（非致命）:", e.message);
    }
  }
}

/**
 * 流水线完成后持久化完整结果
 */
export async function persistPipelineResult(alignmentId, { standards, report, session }) {
  if (!isTauri) return;
  try {
    // 1. 持久化标准
    for (const std of standards) {
      await persistStandard(std);
    }

    // 2. 持久化报告
    await persistReport(report);

    // 3. 持久化会话
    const summary = session.output?.summary;
    await db.saveSession({
      alignmentId: alignmentId,
      reportId: report.report_id || report.report_no,
      engineVersion: session.alignment_session?.engine_version || null,
      status: session.alignment_session?.status || SESSION_STATUS.COMPLETED,
      operator: session.alignment_session?.operator || null,
      summary: summary || null,
      standardIds: standards.map((s) => s.standard_id),
    });

    // 4. 持久化映射
    const mappings = session.mapping_layer?.mappings || [];
    if (mappings.length) {
      await db.saveMappings(alignmentId, mappings);
    }

    // 5. 持久化未匹配
    const unmatched = session.mapping_layer?.unmatched;
    if (unmatched) {
      await db.saveUnmatched(alignmentId, unmatched);
    }

    // 6. 持久化检查结果
    const checks = session.verification?.report_to_standard?.checks || [];
    if (checks.length) {
      await db.saveCheckResults(alignmentId, checks);
    }

    // 6b. 持久化检验方案（阶段②产物，只读审计；复用 checkpoints 表，免 DB 迁移）
    const checkPlans = session.check_plans || [];
    if (checkPlans.length) {
      await db.saveCheckpoint(alignmentId, "check_plans", JSON.stringify(checkPlans));
    }

    // 7. 持久化红绿灯矩阵
    const matrix = session.output?.traffic_light_matrix || [];
    if (matrix.length) {
      await db.saveMatrix(alignmentId, matrix);
    }

    // 8. 持久化证据链
    const chains = session.output?.evidence_chains || [];
    if (chains.length) {
      await db.saveEvidenceChains(alignmentId, chains);
    }

    console.info("[persistence] 会话已持久化:", alignmentId);
  } catch (e) {
    console.error("[persistence] persistPipelineResult 失败:", e);
    // 上抛给调用方：AlignStep 需据此提示用户（避免 DB 残留 running 而 UI 假装成功）
    throw e;
  }
}
