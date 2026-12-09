use super::migrations::*;

/// 带版本管理的迁移函数
/// - 读取 PRAGMA user_version
/// - 若低于 CURRENT_VERSION，执行迁移并更新版本号
/// - 幂等：重复调用安全
pub fn migrate(conn: &rusqlite::Connection) -> Result<(), rusqlite::Error> {
    let version: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;

    if version < 1 {
        // v0 → v1: 初始 schema
        conn.execute_batch(&migrations())?;
        conn.execute_batch("PRAGMA user_version = 1;")?;
        eprintln!("[TraceLink] Schema 迁移: v{} → v1", version);
    }

    if version < 2 {
        // v1 → v2: 多领域支持
        conn.execute_batch(MIGRATION_V2)?;
        // standards 表增加 domain_id 列（ALTER TABLE 不支持 IF NOT EXISTS，用 catch）
        let _ = conn.execute(
            "ALTER TABLE standards ADD COLUMN domain_id TEXT REFERENCES domains(id) ON DELETE SET NULL",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 2;")?;
        eprintln!("[TraceLink] Schema 迁移: v{} → v2（多领域）", version);
    }

    if version < 3 {
        // v2 → v3: TraceView 产物导入任务
        conn.execute_batch(MIGRATION_V3)?;
        conn.execute_batch("PRAGMA user_version = 3;")?;
        eprintln!("[TraceLink] Schema 迁移: v{} → v3（导入任务）", version);
    }

    if version < 4 {
        // v3 → v4: 标准-领域多对多绑定
        conn.execute_batch(MIGRATION_V4)?;
        conn.execute_batch("PRAGMA user_version = 4;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v4（标准-领域多对多）",
            version
        );
    }

    if version < 5 {
        // v4 → v5: 导入任务标准元数据 LLM 提取 checkpoint
        // （ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等）
        let _ = conn.execute("ALTER TABLE import_jobs ADD COLUMN meta_result TEXT", []);
        conn.execute_batch("PRAGMA user_version = 5;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v5（标准元数据提取 checkpoint）",
            version
        );
    }

    if version < 6 {
        // v5 → v6: 导入任务目录（TOC）LLM 标准化 checkpoint
        let _ = conn.execute("ALTER TABLE import_jobs ADD COLUMN toc_result TEXT", []);
        conn.execute_batch("PRAGMA user_version = 6;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v6（目录标准化 checkpoint）",
            version
        );
    }

    if version < 7 {
        // v6 → v7: 导入任务报告结果 ID（TraceView 报告导入，kind='report'）
        let _ = conn.execute(
            "ALTER TABLE import_jobs ADD COLUMN result_report_id TEXT",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 7;")?;
        eprintln!("[TraceLink] Schema 迁移: v{} → v7（报告导入任务）", version);
    }

    if version < 8 {
        // v7 → v8: 校验结果数值复核标记（LLM pass 但代码比对疑似超限 → 矩阵「待复核」黄灯）
        let _ = conn.execute(
            "ALTER TABLE check_results ADD COLUMN numeric_warning INTEGER DEFAULT 0",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 8;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v8（校验数值复核标记）",
            version
        );
    }
    if version < 9 {
        // v8 → v9: 标准级 scope 结构化元数据（JSON），导入时由 LLM 从「范围/总则」章抽取，
        // 供标准级适用性核验引用；NULL 表示尚未抽取（旧标准待回填）
        let _ = conn.execute("ALTER TABLE standards ADD COLUMN scope_metadata TEXT", []);
        conn.execute_batch("PRAGMA user_version = 9;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v9（标准级 scope 元数据）",
            version
        );
    }

    if version < 10 {
        // v9 → v10: 本体（Ontology）—— 动态概念树 + 属性 + 标准/报告本体标引
        conn.execute_batch(MIGRATION_V10)?;
        conn.execute_batch("PRAGMA user_version = 10;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v10（本体 Ontology）",
            version
        );
    }

    if version < 11 {
        // v10 → v11: 领域（相对抽象的分类概念，与本体正交）+ 报告领域 + 种子领域
        // （ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等）
        let _ = conn.execute(
            "ALTER TABLE reports ADD COLUMN domain_id TEXT REFERENCES domains(id) ON DELETE SET NULL",
            [],
        );
        conn.execute_batch(MIGRATION_V11)?;
        conn.execute_batch("PRAGMA user_version = 11;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v11（领域 + 报告领域）",
            version
        );
    }

    if version < 12 {
        // v11 → v12: 导入任务阶段日志（实际执行过的阶段键 JSON 数组，按序）
        // 前端流水线可视化据此准确渲染「已跳过」阶段（如 TOC 为空时跳过 toc 阶段）
        let _ = conn.execute("ALTER TABLE import_jobs ADD COLUMN stage_log TEXT", []);
        conn.execute_batch("PRAGMA user_version = 12;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v12（导入任务阶段日志）",
            version
        );
    }

    if version < 13 {
        // v12 → v13: 导入任务范围/本体标引 checkpoint（断点续跑复用已抽取的 scope_metadata）
        let _ = conn.execute("ALTER TABLE import_jobs ADD COLUMN scope_result TEXT", []);
        conn.execute_batch("PRAGMA user_version = 13;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v13（范围/本体标引 checkpoint）",
            version
        );
    }

    if version < 14 {
        // v13 → v14: 导入任务阶段成果（JSON：stage 键 → 成果对象），
        // 报告导入五阶段流水线（meta/toc/toc_check/items）的可视化展示数据
        let _ = conn.execute("ALTER TABLE import_jobs ADD COLUMN artifacts TEXT", []);
        conn.execute_batch("PRAGMA user_version = 14;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v14（导入任务阶段成果）",
            version
        );
    }

    if version < 15 {
        // v14 → v15: 层级本体（章节一等公民 + 条款/检测项级标引 + 条款引用边）
        // （ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等）
        conn.execute_batch(MIGRATION_V15)?;
        let _ = conn.execute("ALTER TABLE report_items ADD COLUMN chapter_id TEXT", []);
        let _ = conn.execute("ALTER TABLE report_items ADD COLUMN chapter_title TEXT", []);
        let _ = conn.execute(
            "ALTER TABLE import_jobs ADD COLUMN clause_onto_result TEXT",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 15;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v15（层级本体：章节/条款/检测项标引 + 引用边）",
            version
        );
    }

    if version < 16 {
        // v15 → v16: 表格结构化数据（popo table_data 直存，绕过 LLM 提取）
        let _ = conn.execute("ALTER TABLE report_items ADD COLUMN table_data TEXT", []);
        conn.execute_batch("PRAGMA user_version = 16;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v16（表格结构化数据 table_data）",
            version
        );
    }

    if version < 17 {
        // v16 → v17: sessions.status CHECK 约束（重建表，见 MIGRATION_V17）
        // PRAGMA foreign_keys 不受事务回滚保护，无论成败都恢复 ON
        conn.execute_batch("PRAGMA foreign_keys=off;")?;
        let result = conn.execute_batch(MIGRATION_V17);
        conn.execute_batch("PRAGMA foreign_keys=on;")?;
        result?;
        conn.execute_batch("PRAGMA user_version = 17;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v17（sessions.status CHECK 约束）",
            version
        );
    }

    if version < 18 {
        // v17 → v18: standard_chapters 增强为独立章节实体
        // 新增 level（层级）/ seq（文档序）/ clause_count / testable_count（统计）
        // （ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等；表不存在时静默跳过）
        let _ = conn.execute(
            "ALTER TABLE standard_chapters ADD COLUMN level INTEGER DEFAULT 1",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE standard_chapters ADD COLUMN seq INTEGER DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE standard_chapters ADD COLUMN clause_count INTEGER DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE standard_chapters ADD COLUMN testable_count INTEGER DEFAULT 0",
            [],
        );
        let _ = conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_std_chapters_seq ON standard_chapters(standard_id, seq);",
        );
        conn.execute_batch("PRAGMA user_version = 18;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v18（章节实体增强：level/seq/统计）",
            version
        );
    }

    if version < 19 {
        // v18 → v19: 章节可检性（is_testable + test_mode）
        // test_mode: 'clause'=条款级（每条款是独立试验项）/ 'chapter'=章节级（整体是一个要求）/ 'none'=不可检
        let _ = conn.execute(
            "ALTER TABLE standard_chapters ADD COLUMN is_testable INTEGER DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE standard_chapters ADD COLUMN test_mode TEXT DEFAULT 'clause'",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 19;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v19（章节可检性 is_testable/test_mode）",
            version
        );
    }

    if version < 20 {
        // v19 → v20: 预存检验方案模板（clause_check_templates）
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS clause_check_templates (
                standard_id   TEXT NOT NULL REFERENCES standards(standard_id) ON DELETE CASCADE,
                clause_id     TEXT NOT NULL,
                check_index   INTEGER NOT NULL DEFAULT 0,
                check_type    TEXT NOT NULL,
                limit_text    TEXT NOT NULL,
                spec_template TEXT,
                executor_hint TEXT DEFAULT 'auto',
                source        TEXT DEFAULT 'import',
                PRIMARY KEY (standard_id, clause_id, check_index)
            );
            CREATE INDEX IF NOT EXISTS idx_check_tpl_clause ON clause_check_templates(standard_id, clause_id);",
        )?;
        conn.execute_batch("PRAGMA user_version = 20;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v20（预存检验方案模板 clause_check_templates）",
            version
        );
    }

    if version < 21 {
        // v20 → v21: 检验方案实体（verification_plans）
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS verification_plans (
                plan_id       TEXT PRIMARY KEY,
                session_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
                standard_id   TEXT NOT NULL,
                clause_id     TEXT NOT NULL,
                item_id       TEXT NOT NULL,
                mapping_key   TEXT NOT NULL,
                plan_type     TEXT NOT NULL DEFAULT 'clause',
                checks        TEXT NOT NULL,
                status        TEXT NOT NULL DEFAULT 'pending',
                result        TEXT,
                evidence      TEXT,
                plan_source   TEXT DEFAULT 'template',
                created_at    TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at    TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX IF NOT EXISTS idx_vp_session ON verification_plans(session_id);
            CREATE INDEX IF NOT EXISTS idx_vp_mapping ON verification_plans(mapping_key, item_id);",
        )?;
        conn.execute_batch("PRAGMA user_version = 21;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v21（检验方案实体 verification_plans）",
            version
        );
    }

    if version < 22 {
        // v21 → v22: 条款/章节角色标注
        conn.execute_batch("ALTER TABLE clauses ADD COLUMN clause_role TEXT DEFAULT 'general';")?;
        // standard_chapters 可能不存在（旧版本 DB），防御性检查
        let has_chapters: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='standard_chapters'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            > 0;
        if has_chapters {
            conn.execute_batch(
                "ALTER TABLE standard_chapters ADD COLUMN chapter_role TEXT DEFAULT 'general';",
            )?;
        }
        conn.execute_batch("PRAGMA user_version = 22;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v22（条款/章节角色标注 clause_role/chapter_role）",
            version
        );
    }

    if version < 23 {
        // v22 → v23: 概念描述（ontology_concepts.description）—— 一句话定义，提升 LLM 对齐准确率
        let _ = conn.execute(
            "ALTER TABLE ontology_concepts ADD COLUMN description TEXT",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 23;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v23（概念描述 description）",
            version
        );
    }

    if version < 24 {
        // v23 → v24: 概念横向关系（concept_relations）—— part_of/measures/related_to
        // 补充 parent_id 上下级之外的横向语义边（绕组 part_of 变压器、击穿电压 measures 绝缘油）
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS concept_relations (
                from_concept_id TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
                to_concept_id   TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
                relation        TEXT NOT NULL,
                PRIMARY KEY (from_concept_id, to_concept_id, relation)
            );
            CREATE INDEX IF NOT EXISTS idx_concept_relations_from ON concept_relations(from_concept_id);
            CREATE INDEX IF NOT EXISTS idx_concept_relations_to ON concept_relations(to_concept_id);",
        )?;
        conn.execute_batch("PRAGMA user_version = 24;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v24（概念横向关系 concept_relations）",
            version
        );
    }

    if version < 25 {
        // v24 → v25: 人工复核闭环（A2）—— mappings 增加 review_note（驳回原因 / 复核备注）
        // 复核状态/复核人/复核时间列已存在（review_status/reviewer/reviewed_at），此处补备注列
        let _ = conn.execute("ALTER TABLE mappings ADD COLUMN review_note TEXT", []);
        conn.execute_batch("PRAGMA user_version = 25;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v25（人工复核备注 mappings.review_note）",
            version
        );
    }

    if version < 26 {
        // v25 → v26: 复核反馈沉淀（A2 方向1）—— 带溯源的概念关系边 + 独立溯源表
        // 设计原则（不合并概念）：
        //   - 不碰 ontology_concepts.aliases（那是无条件等价合并，"主变"会被永久焊死到"主变压器"）
        //   - review_concept_links：复核确认沉淀的概念关系边，走粗 scope（standard_id）+ 置信度，两端概念保持独立
        //   - review_provenance：独立溯源表（谁/何时/为何/上下文/产物），支撑"保留溯源依据"
        //   - 标引（clause_ontology/item_ontology）走细（clause_id/item_id 级），复用现有表，溯源记到 review_provenance
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS review_concept_links (
                from_concept_id TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
                to_concept_id   TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
                relation        TEXT NOT NULL DEFAULT 'related_to',
                scope           TEXT NOT NULL DEFAULT 'global',
                confidence      REAL NOT NULL DEFAULT 1.0,
                provenance_id   TEXT,
                PRIMARY KEY (from_concept_id, to_concept_id, relation, scope)
            );
            CREATE INDEX IF NOT EXISTS idx_rcl_from ON review_concept_links(from_concept_id);
            CREATE INDEX IF NOT EXISTS idx_rcl_to ON review_concept_links(to_concept_id);
            CREATE INDEX IF NOT EXISTS idx_rcl_scope ON review_concept_links(scope);

            CREATE TABLE IF NOT EXISTS review_provenance (
                id            TEXT PRIMARY KEY,
                alignment_id  TEXT NOT NULL,
                standard_id   TEXT NOT NULL,
                clause_id     TEXT NOT NULL,
                report_id     TEXT,
                item_id       TEXT,
                action        TEXT NOT NULL,
                target_type   TEXT,
                target_ref    TEXT,
                reviewer      TEXT,
                reviewed_at   TEXT NOT NULL DEFAULT (datetime('now')),
                note          TEXT,
                confidence    REAL
            );
            CREATE INDEX IF NOT EXISTS idx_rp_alignment ON review_provenance(alignment_id);
            CREATE INDEX IF NOT EXISTS idx_rp_clause ON review_provenance(standard_id, clause_id);",
        )?;
        conn.execute_batch("PRAGMA user_version = 26;")?;
        eprintln!("[TraceLink] Schema 迁移: v{} → v26（复核反馈沉淀 review_concept_links + review_provenance）", version);
    }

    if version < 27 {
        // v26 → v27: 修复 verification_plans 的坏外键。
        // 早期版本建表时 sessions 主键还是 session_id，FK 写成 REFERENCES sessions(session_id)；
        // 后来 sessions 主键改名为 alignment_id（重建表），但 verification_plans 的 FK 未同步，
        // 导致「foreign key mismatch - verification_plans referencing sessions」，
        // 在 PRAGMA foreign_keys=ON 下任何涉及该表的语句（含导入流水线）都会 prepare 失败。
        // 修复：检测坏 FK，重建表并改为 REFERENCES sessions(alignment_id)（保留数据）。
        let needs_fix: bool = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='verification_plans'",
                [],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .map(|sql| sql.contains("REFERENCES sessions(session_id)"))
            .unwrap_or(false);
        if needs_fix {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE verification_plans_new (
                     plan_id       TEXT PRIMARY KEY,
                     session_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
                     standard_id   TEXT NOT NULL,
                     clause_id     TEXT NOT NULL,
                     item_id       TEXT NOT NULL,
                     mapping_key   TEXT NOT NULL,
                     plan_type     TEXT NOT NULL DEFAULT 'clause',
                     checks        TEXT NOT NULL,
                     status        TEXT NOT NULL DEFAULT 'pending',
                     result        TEXT,
                     evidence      TEXT,
                     plan_source   TEXT DEFAULT 'template',
                     created_at    TEXT NOT NULL DEFAULT (datetime('now')),
                     updated_at    TEXT NOT NULL DEFAULT (datetime('now'))
                 );
                 INSERT INTO verification_plans_new
                     (plan_id, session_id, standard_id, clause_id, item_id, mapping_key,
                      plan_type, checks, status, result, evidence, plan_source, created_at, updated_at)
                     SELECT plan_id, session_id, standard_id, clause_id, item_id, mapping_key,
                            plan_type, checks, status, result, evidence, plan_source, created_at, updated_at
                     FROM verification_plans;
                 DROP TABLE verification_plans;
                 ALTER TABLE verification_plans_new RENAME TO verification_plans;
                 CREATE INDEX IF NOT EXISTS idx_vp_session ON verification_plans(session_id);
                 CREATE INDEX IF NOT EXISTS idx_vp_mapping ON verification_plans(mapping_key, item_id);
                 COMMIT;",
            )?;
            eprintln!("[TraceLink] Schema 迁移: v{} → v27（修复 verification_plans 坏外键 → sessions(alignment_id)）", version);
        }
        conn.execute_batch("PRAGMA user_version = 27;")?;
    }

    if version < 28 {
        // v27 → v28: 条款本体补跑失败计数（防止 LLM 持续失败时前端无限重试）
        let _ = conn.execute(
            "ALTER TABLE standards ADD COLUMN clause_onto_fail_count INTEGER DEFAULT 0",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 28;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v28（条款本体补跑失败计数）",
            version
        );
    }

    if version < 29 {
        // v28 → v29: PDF 绝对路径持久化（standards.pdf_path / reports.pdf_path）
        // TraceView 导入时解析 project.json 的 PdfPath 并直接存储，
        // 避免项目文件夹移动/删除后 PDF 预览失效。
        let _ = conn.execute("ALTER TABLE standards ADD COLUMN pdf_path TEXT", []);
        let _ = conn.execute("ALTER TABLE reports ADD COLUMN pdf_path TEXT", []);
        conn.execute_batch("PRAGMA user_version = 29;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v29（PDF 路径持久化 pdf_path）",
            version
        );
    }

    if version < 30 {
        // v29 → v30: 条款本体标引状态（standards.clause_onto_status）
        // 启动兜底原先以「clause_ontology 有无数据」作为唯一完成判据：
        // LLM 成功但返回 0 边（或无可测条款）时不写数据 → 每次重启都重新触发补全，无限循环。
        // 状态语义：NULL = 未尝试（或失败，可重试）；'done' = 有标引数据；'empty' = 已尝试但无可标引内容。
        let _ = conn.execute(
            "ALTER TABLE standards ADD COLUMN clause_onto_status TEXT",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 30;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v30（条款本体标引状态 clause_onto_status）",
            version
        );
    }

    if version < 31 {
        // v30 → v31: sessions.status CHECK 约束补充 'degraded'（重建表，见 MIGRATION_V31）
        // PRAGMA foreign_keys 不受事务回滚保护，无论成败都恢复 ON（同 v17）
        conn.execute_batch("PRAGMA foreign_keys=off;")?;
        let result = conn.execute_batch(MIGRATION_V31);
        conn.execute_batch("PRAGMA foreign_keys=on;")?;
        result?;
        conn.execute_batch("PRAGMA user_version = 31;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v31（sessions.status CHECK 补充 degraded）",
            version
        );
    }

    if version < 32 {
        // v31 → v32: 报告本体标引状态（reports.report_onto_status / report_onto_fail_count）
        // 报告导入 ⑤ 本体阶段失败（LLM 超时/空结果）时 report_ontology 为空，
        // 本体标引状态（导入时写入；详情「重新标引」重跑时更新，防无限重试）
        //（同 v28/v30 条款侧模式：'done' = 有标引数据；'empty' = 已尝试但无可标引内容；
        //  NULL = 未尝试或失败可重试；fail_count ≥ 3 停止，需人工重置）。
        let _ = conn.execute("ALTER TABLE reports ADD COLUMN report_onto_status TEXT", []);
        let _ = conn.execute(
            "ALTER TABLE reports ADD COLUMN report_onto_fail_count INTEGER DEFAULT 0",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 32;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v32（报告本体标引状态 report_onto_status）",
            version
        );
    }

    if version < 33 {
        // v32 → v33: 检验方案模板 JDM 决策表列（Zen 规则引擎）
        // 判定规则从私有 CheckSpec 解释执行升级为 JDM（JSON Decision Model）：
        // 模板生成/运行时编译 CheckSpec → JDM 决策表存 jdm 列，
        // 求值走 Rust zen-engine（确定性、微秒级、可审计）。
        // 存量模板 jdm 为空时由 get_check_templates 惰性回填（编译失败保留旧路径）。
        let _ = conn.execute("ALTER TABLE clause_check_templates ADD COLUMN jdm TEXT", []);
        conn.execute_batch("PRAGMA user_version = 33;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v33（检验模板 JDM 决策表 clause_check_templates.jdm）",
            version
        );
    }

    if version < 34 {
        // v33 → v34: 预检门禁结果表（Pre-flight Gate）
        // 报告进入条款对齐前的规则前置层：完整性/格式/标准时效性等预检，
        // 处置三态：block（拦截，阻断对齐）/ warn（预警）/ mark（标记不合格）。
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS preflight_results (
                id         TEXT PRIMARY KEY,
                report_id  TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
                rule       TEXT NOT NULL,
                severity   TEXT NOT NULL,
                status     TEXT NOT NULL,
                detail     TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX IF NOT EXISTS idx_preflight_report ON preflight_results(report_id);",
        )?;
        conn.execute_batch("PRAGMA user_version = 34;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v34（预检门禁结果 preflight_results）",
            version
        );
    }

    if version < 35 {
        // v34 → v35: 预检规则审计来源 + 标准过渡期截止日
        // 1) preflight_results 增加 source 列（标准号+章节号+条款号，审计可解释）
        // 2) standards 增加 transition_end_date 列（过渡期截止日，新旧版本并存自动识别）
        // ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等（列已存在但 user_version 落后时不 panic）
        let _ = conn.execute("ALTER TABLE preflight_results ADD COLUMN source TEXT", []);
        // standards 表在部分中间版本测试中可能不存在，防御性检查
        let has_standards: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='standards'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has_standards > 0 {
            let _ = conn.execute(
                "ALTER TABLE standards ADD COLUMN transition_end_date TEXT",
                [],
            );
        }
        conn.execute_batch("PRAGMA user_version = 35;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v35（预检 source + 标准 transition_end_date）",
            version
        );
    }

    // v35 → v36: 时间逻辑校验所需日期字段
    // reports 增加 received_date（接收日）和 report_date（报告日）
    if version < 36 {
        // ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等（列已存在但 user_version 落后时不 panic）
        let _ = conn.execute("ALTER TABLE reports ADD COLUMN received_date TEXT", []);
        let _ = conn.execute("ALTER TABLE reports ADD COLUMN report_date TEXT", []);
        conn.execute_batch("PRAGMA user_version = 36;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v36（reports received_date + report_date）",
            version
        );
    }

    if version < 37 {
        conn.execute_batch(MIGRATION_V37)?;
        // 种子数据仅在 domains 表存在时执行（迁移测试可能无此表）
        let has_domains: bool = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name='domains'")
            .and_then(|mut s| s.exists([]))
            .unwrap_or(false);
        if has_domains {
            let _ = conn.execute_batch(MIGRATION_V37_SEED);
        }
        conn.execute_batch("PRAGMA user_version = 37;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v37（域跨指标逻辑规则模板）",
            version
        );
    }

    if version < 38 {
        // v37 → v38: 概念关系置信度 + 来源（M4 P0 ②）—— 区分 LLM 提取 / 人工确认
        // confidence: LLM 提取=0.7 / 复核确认=0.9 / 手动=1.0；source: llm/manual/review
        // ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等
        let _ = conn.execute(
            "ALTER TABLE concept_relations ADD COLUMN confidence REAL DEFAULT 0.7",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE concept_relations ADD COLUMN source TEXT DEFAULT 'llm'",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 38;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v38（概念关系置信度+来源）",
            version
        );
    }

    if version < 39 {
        // v38 → v39: 本体版本管理（M4 P1）—— 概念/关系加 version + updated_at + 变更溯源表
        // version 追踪演进次数，updated_at 追踪最后修改时间；ontology_provenance 记录谁/何时/变更内容
        // ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等
        let _ = conn.execute(
            "ALTER TABLE ontology_concepts ADD COLUMN version INTEGER NOT NULL DEFAULT 1",
            [],
        );
        let _ = conn.execute("ALTER TABLE ontology_concepts ADD COLUMN updated_at TEXT NOT NULL DEFAULT (datetime('now'))", []);
        let _ = conn.execute(
            "ALTER TABLE concept_relations ADD COLUMN version INTEGER NOT NULL DEFAULT 1",
            [],
        );
        let _ = conn.execute("ALTER TABLE concept_relations ADD COLUMN updated_at TEXT NOT NULL DEFAULT (datetime('now'))", []);
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS ontology_provenance (
                id            TEXT PRIMARY KEY,
                target_type   TEXT NOT NULL,
                target_ref    TEXT NOT NULL,
                action        TEXT NOT NULL,
                actor         TEXT,
                note          TEXT,
                snapshot      TEXT,
                created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f', 'now'))
            );
            CREATE INDEX IF NOT EXISTS idx_ontology_provenance_target ON ontology_provenance(target_type, target_ref);",
        )?;
        conn.execute_batch("PRAGMA user_version = 39;")?;
        eprintln!("[TraceLink] Schema 迁移: v{} → v39（本体版本管理 version/updated_at + ontology_provenance）", version);
    }

    if version < 40 {
        // v39 → v40: 概念关系领域侧追踪（M4 P1 对称性度量）—— source_side 区分 standard/report/manual
        // 区别于 source（llm/manual/review 来源）：source_side 追踪"哪个领域侧贡献了这条关系"，
        // 用于标准侧 vs 报告侧关系贡献比（对称性度量）。
        // ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等
        let _ = conn.execute(
            "ALTER TABLE concept_relations ADD COLUMN source_side TEXT DEFAULT 'standard'",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 40;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v40（概念关系领域侧 source_side）",
            version
        );
    }

    if version < 42 {
        // v41 → v42: 标准级适配门控 diff 日志（P4c 退役观测）
        // 本体门控 vs 硬编码 scope_metadata 门控双跑差异记录
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS scope_diff_log (
                id            INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id    TEXT,
                standard_id   TEXT NOT NULL,
                standard_no   TEXT,
                ontology_verdict TEXT NOT NULL,
                hardcoded_verdict TEXT NOT NULL,
                ontology_detail TEXT,
                hardcoded_detail TEXT,
                is_diff       INTEGER NOT NULL DEFAULT 0,
                created_at    TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX IF NOT EXISTS idx_scope_diff_session ON scope_diff_log(session_id);
            CREATE INDEX IF NOT EXISTS idx_scope_diff_std ON scope_diff_log(standard_id);
            CREATE INDEX IF NOT EXISTS idx_scope_diff_created ON scope_diff_log(created_at);",
        )?;
        conn.execute_batch("PRAGMA user_version = 42;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v42（scope_diff_log 持久化表）",
            version
        );
    }

    if version < 43 {
        // v42 → v43: scope_diff_log 增加 is_diff —— 记录**全部**比较而非仅差异
        // 只写差异行会导致无分母、diff_rate 恒为 100%，无法支撑「N≥5 会话 0% 差异」退役判据。
        // ALTER TABLE 不支持 IF NOT EXISTS，用 catch 保证幂等
        let _ = conn.execute(
            "ALTER TABLE scope_diff_log ADD COLUMN is_diff INTEGER NOT NULL DEFAULT 1",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 43;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v43（scope_diff_log.is_diff 全量比较）",
            version
        );
    }

    if version < 45 {
        // v44 → v45: 补全任务表（P2 补全后端化：maintenance worker 进度落库，可追溯/可恢复）
        // 每类补全（scope/clause_onto/chapter_onto/report_onto）每轮一个 job 行；
        // 中断后重启重新派生候选重跑（补全幂等），旧行保留为历史
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS backfill_jobs (
                job_id         TEXT PRIMARY KEY,
                kind           TEXT NOT NULL,
                status         TEXT NOT NULL DEFAULT 'queued',
                total          INTEGER NOT NULL DEFAULT 0,
                done           INTEGER NOT NULL DEFAULT 0,
                current_target TEXT,
                last_target_id TEXT,
                error          TEXT,
                created_at     TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at     TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX IF NOT EXISTS idx_backfill_jobs_kind ON backfill_jobs(kind);",
        )?;
        conn.execute_batch("PRAGMA user_version = 45;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v45（backfill_jobs 补全任务表）",
            version
        );
    }

    if version < 46 {
        // v45 → v46: 规则引擎只保留 zen —— 删除 legacy 灰度期的 zen_diff_log 对比表
        // （legacy 执行器与 dual 对比日志已退役；scope_diff_log 保留，scope 门控退役观测进行中）
        conn.execute_batch(
            "DROP TABLE IF EXISTS zen_diff_log;
             DROP INDEX IF EXISTS idx_zen_diff_session;
             DROP INDEX IF EXISTS idx_zen_diff_created;",
        )?;
        conn.execute_batch("PRAGMA user_version = 46;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v46（删除 zen_diff_log，规则引擎只保留 zen）",
            version
        );
    }

    if version < 47 {
        // v46 → v47: 标准本体标引统一状态（standards.standard_onto_status）
        // 与报告侧 report_onto_status 同构：processing/done/failed/empty，
        // 供标准详情展示本体标引状态 + 按需「重新标引」重跑。
        let has_standards: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='standards'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has_standards > 0 {
            let _ = conn.execute(
                "ALTER TABLE standards ADD COLUMN standard_onto_status TEXT",
                [],
            );
        }
        conn.execute_batch("PRAGMA user_version = 47;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v47（标准本体标引统一状态 standard_onto_status）",
            version
        );
    }

    if version < 48 {
        // v47 → v48: 删除 backfill_jobs 补全任务表（启动期后台补全已移除）
        // 本体标引改为导入时完成 + 详情按需重跑（rerun_*_ontology），不再需要补全任务表。
        conn.execute_batch(
            "DROP INDEX IF EXISTS idx_backfill_jobs_kind;
             DROP TABLE IF EXISTS backfill_jobs;",
        )?;
        conn.execute_batch("PRAGMA user_version = 48;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v48（删除 backfill_jobs，启动期后台补全已移除）",
            version
        );
    }

    if version < 49 {
        // v48 → v49: session_standards.standard_id 外键补 ON DELETE CASCADE（重建表，见 MIGRATION_V49）
        // 删除标准自动清理会话引用，不再依赖 delete_standard 手动清理；顺带清理历史孤儿行。
        // 守卫：三表齐备才重建（真实库 v1 起必有；部分测试库无这些表，同 v47 模式）
        let has_all: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('session_standards','sessions','standards')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has_all == 3 {
            // PRAGMA foreign_keys 不受事务回滚保护，无论成败都恢复 ON（同 v17/v31）
            conn.execute_batch("PRAGMA foreign_keys=off;")?;
            let result = conn.execute_batch(MIGRATION_V49);
            conn.execute_batch("PRAGMA foreign_keys=on;")?;
            result?;
        }
        conn.execute_batch("PRAGMA user_version = 49;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v49（session_standards.standard_id 补 ON DELETE CASCADE）",
            version
        );
    }

    if version < 50 {
        // v49 → v50（WP-05 结论确定性与归因）：sessions 增当次 LLM 归因快照五列。
        // 逐列查在否再 ALTER：一则幂等（重复迁移不炸），二则部分测试库没有 sessions 表。
        let has_sessions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='sessions'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has_sessions == 1 {
            for (col, decl) in [
                ("llm_model", "TEXT"),
                ("llm_temperature", "REAL"),
                ("llm_seed", "INTEGER"),
                ("prompt_version", "TEXT"),
                ("llm_endpoint_class", "TEXT"),
            ] {
                let has: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM pragma_table_info('sessions') WHERE name = ?1",
                        [col],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if has == 0 {
                    conn.execute_batch(&format!(
                        "ALTER TABLE sessions ADD COLUMN {} {};",
                        col, decl
                    ))?;
                }
            }
        }
        conn.execute_batch("PRAGMA user_version = 50;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v50（sessions 增 LLM 归因快照：model / temperature / seed / prompt_version / endpoint_class）",
            version
        );
    }

    if version < 51 {
        // v50 → v51（WP-38）：追加式审计表。只建新表，不碰任何既有表，历史会话不回填审计行。
        conn.execute_batch(MIGRATION_V51)?;
        conn.execute_batch("PRAGMA user_version = 51;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v51（audit_log 追加式审计表 + 禁改禁删触发器）",
            version
        );
    }

    if version < 52 {
        // v51 → v52（WP-09d）：unmatched 增 covered_by_reference 列（矩阵「引用覆盖 → 灰灯」判据的落库端）。
        // ALTER 无 IF NOT EXISTS：列已存在（重复迁移）或表尚未建出（只建了部分 schema 的迁移测试库）
        // 时跳过即可，与本文件其它加列写法一致。
        let _ = conn.execute(MIGRATION_V52, []);
        conn.execute_batch("PRAGMA user_version = 52;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v52（unmatched.covered_by_reference：复核重算不丢引用覆盖灰灯）",
            version
        );
    }

    if version < 53 {
        // v52 → v53: 修复 v39 迁移中 ontology_concepts.updated_at 列缺失
        // 根因：SQLite ALTER TABLE ADD COLUMN 不允许非空表使用 DEFAULT (expression)，
        // v39 时 ontology_concepts 已有数据 → 静默失败（let _ 吞错），concept_relations 当时为空 → 成功。
        // 修复：先加可空列，再回填，保证幂等。表不存在时跳过（迁移测试库可能只建了部分 schema）。
        let table_exists: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='ontology_concepts'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0)
            > 0;
        if table_exists {
            let has_col: bool = conn
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info('ontology_concepts') WHERE name='updated_at'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0)
                > 0;
            if !has_col {
                conn.execute(
                    "ALTER TABLE ontology_concepts ADD COLUMN updated_at TEXT",
                    [],
                )
                .map_err(|e| {
                    rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(1),
                        Some(format!("v53 加列失败: {}", e)),
                    )
                })?;
                conn.execute(
                    "UPDATE ontology_concepts SET updated_at = COALESCE(created_at, datetime('now')) WHERE updated_at IS NULL",
                    [],
                )?;
                eprintln!("[TraceLink] v53: 补加 ontology_concepts.updated_at 列并回填");
            }
        }
        conn.execute_batch("PRAGMA user_version = 53;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v53（修复 ontology_concepts.updated_at 缺失）",
            version
        );
    }

    if version < 54 {
        // v53 → v54（WP-2 置信度治理）：概念关系边加 status/corroborations/last_confirmed_at，
        // 并新建 concept_relation_sources 追踪「哪些独立来源佐证了这条边」（多源佐证去重）。
        // 全自动本体维护无人在环，置信度即质量门禁：
        //   - status：active / pruned（剪枝后的边召回时排除）
        //   - corroborations：独立来源数（多源佐证提升置信度）
        //   - last_confirmed_at：最后再确认时间（时间衰减依据）
        // ALTER 无 IF NOT EXISTS：列已存在（重复迁移）或表尚未建出（部分 schema 的迁移测试库）
        // 时静默跳过，与本文件其它加列写法一致（v39/v40 同款）。
        let _ = conn.execute(
            "ALTER TABLE concept_relations ADD COLUMN source_ref TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE concept_relations ADD COLUMN status TEXT NOT NULL DEFAULT 'active'",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE concept_relations ADD COLUMN corroborations INTEGER NOT NULL DEFAULT 1",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE concept_relations ADD COLUMN last_confirmed_at TEXT",
            [],
        );
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS concept_relation_sources (
                from_concept_id TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
                to_concept_id   TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
                relation        TEXT NOT NULL,
                source          TEXT NOT NULL,
                source_side     TEXT NOT NULL DEFAULT 'standard',
                source_ref      TEXT NOT NULL DEFAULT '',
                first_seen_at   TEXT NOT NULL DEFAULT (datetime('now')),
                last_seen_at    TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (from_concept_id, to_concept_id, relation, source_side, source_ref)
            );
            CREATE INDEX IF NOT EXISTS idx_crs_edge ON concept_relation_sources(from_concept_id, to_concept_id, relation);",
        )?;
        conn.execute_batch("PRAGMA user_version = 54;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v54（概念关系置信度治理 status/corroborations + concept_relation_sources）",
            version
        );
    }

    if version < 55 {
        // v54 → v55（WP-20 偏离①处置）：追溯重算存量概念关系边的 status。
        // v54 前写入的自动边（mined / llm_optimize 等）当时「写入即 active」直接进召回；
        // 与 save_concept_relations_impl 的新判定对齐 —— 单源（corroborations<2）且非人工/导入 LLM
        // 来源的边降为 pending（召回排除，待人工复核），把存量自动边纳入安全网。
        // 只降不升：多源（≥2）边与 manual/review/llm 边保持 active；pruned 边不动（幂等）。
        // 部分迁移测试库从高版本起步、跳过 v24（concept_relations 未建出）→ 表不存在时静默跳过
        // （与 v54 加列的 `let _` 防御写法一致）；真实库表恒存在，正常计数。
        let n = conn
            .execute(
                "UPDATE concept_relations
                 SET status = 'pending', updated_at = datetime('now')
                 WHERE COALESCE(status, 'active') = 'active'
                   AND COALESCE(source, 'llm') NOT IN ('manual', 'review', 'llm')
                   AND COALESCE(corroborations, 1) < 2",
                [],
            )
            .unwrap_or(0);
        conn.execute_batch("PRAGMA user_version = 55;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v55（追溯重算存量自动关系边 status：单源非人工边 active→pending，{} 条）",
            version, n
        );
    }

    if version < 56 {
        // v55 → v56（WP-39 结论快照哈希链）：conclusion_snapshots 表 + 禁改禁删触发器。
        // 对结论数据本身取快照哈希串链，直接 UPDATE 结论表可被 verify_integrity 检出。
        conn.execute_batch(MIGRATION_V56)?;
        conn.execute_batch("PRAGMA user_version = 56;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v56（结论快照哈希链）",
            version
        );
    }

    if version < 57 {
        // v56 → v57（WP-44 RFC 3161 外部时间戳锚点）：timestamp_anchors 表 + 禁改禁删触发器。
        // 对链头 row_hash 取外部时间戳并回存原始 token，抵住「本机链只由本机作证」的上限。
        conn.execute_batch(MIGRATION_V57)?;
        conn.execute_batch("PRAGMA user_version = 57;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v57（RFC 3161 外部时间戳锚点）",
            version
        );
    }

    if version < 58 {
        // v57 → v58（UI 重设计 §5.3 阶段 D）：sessions.status 增加 'awaiting_confirm'
        // （匹配完成待人工确认，非 running 也非终态）。重建表，同 v17/v31 需临时关 foreign_keys
        // （session_standards 等外键引用 sessions，重建期间开着会级联删子表数据）。
        // 列定义**动态**取自 PRAGMA table_info：v50 已给 sessions 加 llm_* 归因列，且从
        // v31 等旧版本直升时表上还没有这些列 —— 静态列清单两个方向都会错（拷丢列 / 拷不存在的列）。
        // 唯一静态部分是 status 列的 CHECK 约束（本迁移的目的）。
        // 守卫：sessions 表不存在（如 v31_to_v32 测试库只建了 reports）→ 跳过重建，
        // 但仍须升版本并**继续后续迁移**（v59+），不能早退 return（会漏掉新迁移）。
        let has_sessions: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='sessions'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .unwrap_or(false);
        if has_sessions {
            conn.execute_batch("PRAGMA foreign_keys=off;")?;
            let result = (|| -> rusqlite::Result<()> {
                let col_defs: Vec<String> = {
                    let mut stmt = conn.prepare("PRAGMA table_info(sessions)")?;
                    let rows = stmt.query_map([], |r| {
                        Ok((
                            r.get::<_, String>(1)?, // name
                            r.get::<_, String>(2)?, // type
                            r.get::<_, i32>(3)?,    // notnull
                            r.get::<_, i32>(5)?,    // pk
                        ))
                    })?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()?
                    .into_iter()
                    .map(|(name, col_type, notnull, pk)| {
                        let mut def = format!("    {name} {col_type}");
                        if pk == 1 {
                            def.push_str(" PRIMARY KEY");
                        }
                        if notnull == 1 && pk != 1 {
                            def.push_str(" NOT NULL");
                        }
                        if name == "created_at" {
                            def.push_str(" DEFAULT (datetime('now'))");
                        }
                        if name == "status" {
                            def.push_str(
                                " DEFAULT 'running' CHECK (status IN ('running','completed','failed','cancelled','degraded','awaiting_confirm'))",
                            );
                        }
                        if name == "report_id" {
                            def.push_str(" REFERENCES reports(report_id) ON DELETE CASCADE");
                        }
                        def
                    })
                    .collect()
                };
                let cols: Vec<String> = col_defs
                    .iter()
                    .map(|d| d.split_whitespace().next().unwrap_or("").to_string())
                    .collect();
                let col_list = cols.join(", ");
                conn.execute_batch(&format!(
                "BEGIN;\nCREATE TABLE sessions_v58 (\n{}\n);\nINSERT INTO sessions_v58 ({col_list}) SELECT {col_list} FROM sessions;\nDROP TABLE sessions;\nALTER TABLE sessions_v58 RENAME TO sessions;\nCREATE INDEX IF NOT EXISTS idx_sessions_report ON sessions(report_id);\nCREATE INDEX IF NOT EXISTS idx_sessions_status ON sessions(status);\nCOMMIT;",
                col_defs.join(",\n")
            ))
            })();
            conn.execute_batch("PRAGMA foreign_keys=on;")?;
            result.map_err(|e| {
                rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
                    Some(format!("v58 迁移失败: {e}")),
                )
            })?;
            eprintln!(
                "[TraceLink] Schema 迁移: v{} → v58（会话状态 awaiting_confirm）",
                version
            );
        }
        conn.execute_batch("PRAGMA user_version = 58;")?;
    }

    if version < 59 {
        // v58 → v59（UI 重设计阶段 E）：import_jobs.confirmed_stages + import_provenance 表。
        // 两条独立执行（不用 execute_batch：ALTER 失败会中断建表）。
        // ALTER 无 IF NOT EXISTS：列已存在（重复迁移）或 import_jobs 表尚未建出（只建了部分
        // schema 的迁移测试库）时跳过即可，与本文件其它加列写法一致。
        let _ = conn.execute(
            "ALTER TABLE import_jobs ADD COLUMN confirmed_stages TEXT",
            [],
        );
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS import_provenance (
                target_type      TEXT NOT NULL,
                target_id        TEXT NOT NULL,
                job_id           TEXT,
                source_name      TEXT,
                stage_log        TEXT,
                artifacts        TEXT,
                confirmed_stages TEXT,
                created_at       TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at       TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (target_type, target_id)
            );",
        )?;
        conn.execute_batch("PRAGMA user_version = 59;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v59（导入阶段确认 + 溯源快照 import_provenance）",
            version
        );
    }

    if version < 60 {
        // v59 → v60（WP-39 哈希覆盖范围调整 · 方向 a）：conclusion_snapshots 加 hash_version 列。
        // 哈希链自此只覆盖结构化结论字段，LLM 自由文本证据字段移出哈希（见 MIGRATION_V60 注释）。
        // ALTER 非幂等：列已存在（重复迁移）或表尚未建出（只建了部分 schema 的迁移测试库）时
        // 跳过即可，与本文件其它加列写法一致（v59 同款 `let _ =` 容错）。
        let _ = conn.execute_batch(MIGRATION_V60);
        conn.execute_batch("PRAGMA user_version = 60;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v60（结论快照哈希加 hash_version：自由文本证据字段移出哈希）",
            version
        );
    }

    if version < 61 {
        // v60 → v61（P0 判定语义结构化）：matrix_rows 加 category 列。
        // category 是「为什么是这个灯」的结构化枚举（over_limit/pending_verify/borderline/
        // needs_review/compliant/data_anomaly/verifying/not_applicable/unmatched/rejected），
        // 从 reason 前缀提升为独立字段，供前端分类（去正则）+ 评测统计 + 哈希链 v3。
        // 旧数据留 NULL：前端兼容回退正则解析 reason 前缀（见 data.js）。
        // ALTER 非幂等：列已存在或表未建出（部分 schema 的迁移测试库）时跳过（v59/v60 同款容错）。
        let _ = conn.execute("ALTER TABLE matrix_rows ADD COLUMN category TEXT", []);
        conn.execute_batch("PRAGMA user_version = 61;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v61（matrix_rows 加 category 结构化判定类别）",
            version
        );
    }

    if version < 62 {
        // v61 → v62（P2 LLM 判定评测）：eval_labels 表（ground truth 标注）。
        // CREATE TABLE IF NOT EXISTS 幂等（新库建表已含，旧库升级时建出）。
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS eval_labels (
                alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
                standard_no     TEXT NOT NULL,
                clause_id       TEXT NOT NULL,
                expected_status TEXT,
                expected_match  INTEGER,
                labeler         TEXT,
                labeled_at      TEXT NOT NULL DEFAULT (datetime('now')),
                note            TEXT,
                PRIMARY KEY (alignment_id, standard_no, clause_id)
            );",
        )?;
        conn.execute_batch("PRAGMA user_version = 62;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v62（eval_labels 判定评测标注表）",
            version
        );
    }

    if version < 63 {
        // v62 → v63（完善统计）：llm_usage 表（LLM/embedding 调用用量落库）。
        // 此前 usage 只进 blog 日志（进程内存），重启即失；本表把每次调用的
        // token/耗时持久化，供状态栏/进度卡实时展示与历史聚合查询。
        // CREATE TABLE IF NOT EXISTS 幂等（与 v62 同款写法）。
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS llm_usage (
                id                INTEGER PRIMARY KEY AUTOINCREMENT,
                ts                TEXT NOT NULL DEFAULT (datetime('now')),
                model             TEXT NOT NULL,
                channel           TEXT NOT NULL CHECK (channel IN ('chat','embedding')),
                prompt_tokens     INTEGER NOT NULL DEFAULT 0,
                completion_tokens INTEGER NOT NULL DEFAULT 0,
                total_tokens      INTEGER NOT NULL DEFAULT 0,
                duration_ms       INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_llm_usage_ts ON llm_usage(ts);",
        )?;
        conn.execute_batch("PRAGMA user_version = 63;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v63（llm_usage 调用用量落库）",
            version
        );
    }

    if version < 64 {
        // v63 → v64（解析链路直连 WP-B）：`parse_artifacts` 表 + 任务/结果表的产物引用列。
        // 一行 = 一份自持解析产物（MinerU middle_json + Popo tree），带：
        //   · 复现归因：mineru_version / mineru_tier / mineru_parse_mode / mineru_model / sha256
        //   · 去重复用：(sha256, mineru_tier, popo_model) 索引 —— 命中即跳过解析，不重复消耗配额
        //   · 出境归因：endpoint_class（local/remote），解析通道同样要能回答「全文外送过没有」
        // 产物本体存文件（~/.TraceLink/parse/<doc_id>/），库里只存路径 + 哈希：库备份轻，
        // 产物清理后 `artifacts_present()` 能如实回答「无法复现」（O2：默认保留 + 手动清理）。
        // standards/reports 的 artifact_id 是 P1 适配层的落点，本次先把列建出来（只增不改）。
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS parse_artifacts (
                doc_id             TEXT PRIMARY KEY,
                pdf_path           TEXT NOT NULL,
                pdf_sha256         TEXT NOT NULL,
                artifact_dir       TEXT NOT NULL,
                sha256             TEXT NOT NULL,
                mineru_base        TEXT,
                mineru_job_id      TEXT,
                mineru_version     TEXT,
                mineru_tier        TEXT,
                mineru_parse_mode  TEXT,
                mineru_model       TEXT,
                mineru_duration_ms INTEGER NOT NULL DEFAULT 0,
                popo_base          TEXT,
                popo_task_id       TEXT,
                popo_model         TEXT,
                popo_version       TEXT,
                tree_path          TEXT,
                page_count         INTEGER NOT NULL DEFAULT 0,
                node_count         INTEGER NOT NULL DEFAULT 0,
                grid_count         INTEGER NOT NULL DEFAULT 0,
                location_count     INTEGER NOT NULL DEFAULT 0,
                endpoint_class     TEXT,
                meta               TEXT,
                created_at         TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at         TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX IF NOT EXISTS idx_parse_artifacts_reuse
                ON parse_artifacts(sha256, mineru_tier, popo_model);",
        )?;
        // ALTER 非幂等：列已存在（重复迁移）或表尚未建出（部分 schema 的迁移测试库）时跳过
        // （v59/v60/v61 同款容错）。
        for sql in [
            "ALTER TABLE import_jobs ADD COLUMN mineru_job_id TEXT",
            "ALTER TABLE import_jobs ADD COLUMN popo_task_id TEXT",
            "ALTER TABLE import_jobs ADD COLUMN artifact_dir TEXT",
            "ALTER TABLE standards ADD COLUMN artifact_id TEXT",
            "ALTER TABLE reports ADD COLUMN artifact_id TEXT",
        ] {
            let _ = conn.execute(sql, []);
        }
        conn.execute_batch("PRAGMA user_version = 64;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v64（parse_artifacts 解析产物表 + 产物引用列）",
            version
        );
    }

    if version < 65 {
        // v64 → v65（桌面规范 · HIG「破坏性操作必须可撤销」）：sessions.deleted_at 软删除标记。
        // 删除会话从「删行」改为「打标」：子表与检查点原地保留，撤销 = 清标记（restore_session）；
        // list_sessions / 数据健康统计按本列过滤。审计仍记 session_delete/session_restore 两类事件。
        // ALTER 非幂等：列已存在（新库 PART_1 已含 / 重复迁移）时跳过（v59/v60/v61 同款容错）。
        let _ = conn.execute("ALTER TABLE sessions ADD COLUMN deleted_at TEXT", []);
        conn.execute_batch("PRAGMA user_version = 65;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v65（sessions.deleted_at 软删除标记）",
            version
        );
    }

    if version < 66 {
        // v65 → v66（TraceStandard 消费通道 · SPEC §9）：standards.trace_standard_snapshot 快照列。
        // 值 = 该标准从 TraceStandard 仓库同步时的 manifest_sha256（内容寻址快照）。
        // 增量对账依据：快照 = 当前 registry 哈希 ⇒ 跳过（幂等）；不等 ⇒ 重新入库。
        // 本地 TraceView 导入的标准此列为 NULL（不受仓库管理，冲突判定不覆盖它）。
        // ALTER 非幂等：列已存在时跳过（v59/v60/v61 同款容错）。
        let _ = conn.execute(
            "ALTER TABLE standards ADD COLUMN trace_standard_snapshot TEXT",
            [],
        );
        conn.execute_batch("PRAGMA user_version = 66;")?;
        eprintln!(
            "[TraceLink] Schema 迁移: v{} → v66（标准 TraceStandard 快照对账列）",
            version
        );
    }

    if version > CURRENT_VERSION {
        eprintln!(
            "[TraceLink] 警告: 数据库版本 v{} 高于应用支持版本 v{}",
            version, CURRENT_VERSION
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真实 DB 迁移（开发工具）：设 TRACELINK_DB 环境变量时，对真实库执行幂等迁移
    /// （与 app 启动同一代码路径）。未设环境变量时跳过（exit 0），不影响 CI。
    /// 用法：TRACELINK_DB="$HOME/.TraceLink/tracelink.db" cargo test migrate_real_db -- --nocapture
    #[test]
    fn migrate_real_db_if_env_set() {
        let path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB，跳过真实库迁移");
                return;
            }
        };
        let conn = rusqlite::Connection::open(&path).expect("无法打开真实 DB");
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .unwrap();
        let before: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        migrate(&conn).expect("真实库迁移失败");
        let after: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        let tables: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name IN ('standard_chapters','chapter_ontology','clause_ontology','item_ontology','clause_relations')")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        println!(
            "真实库迁移: {} → v{}（层级表: {}）",
            path,
            after,
            tables.len()
        );
        assert!(after >= before);
        assert_eq!(after, CURRENT_VERSION);
        for t in [
            "standard_chapters",
            "chapter_ontology",
            "clause_ontology",
            "item_ontology",
            "clause_relations",
        ] {
            assert!(tables.contains(&t.to_string()), "缺少表 {}", t);
        }
    }

    /// v26 → v27 迁移：修复 verification_plans 的坏外键（REFERENCES sessions(session_id) → sessions(alignment_id)）
    #[test]
    fn test_migration_v26_to_v27_fix_bad_fk() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        // 构造 v26 库：sessions 主键已改名 alignment_id，但 verification_plans 的 FK 仍是旧的 session_id
        // （建表时 foreign_keys=OFF，SQLite 允许引用不存在的列，仅 DML / foreign_key_check 时才校验）
        conn.execute_batch(
            "CREATE TABLE reports (report_id TEXT PRIMARY KEY);
             CREATE TABLE sessions (
                 alignment_id    TEXT PRIMARY KEY,
                 report_id       TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
                 created_at      TEXT NOT NULL DEFAULT (datetime('now')),
                 engine_version  TEXT,
                 status          TEXT DEFAULT 'running' CHECK (status IN ('running','completed','failed','cancelled')),
                 operator        TEXT,
                 summary         TEXT
             );
             CREATE TABLE verification_plans (
                 plan_id TEXT PRIMARY KEY,
                 session_id TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
                 standard_id TEXT NOT NULL,
                 clause_id TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 mapping_key TEXT NOT NULL,
                 plan_type TEXT NOT NULL DEFAULT 'clause',
                 checks TEXT NOT NULL,
                 status TEXT NOT NULL DEFAULT 'pending',
                 result TEXT,
                 evidence TEXT,
                 plan_source TEXT DEFAULT 'template',
                 created_at TEXT NOT NULL DEFAULT (datetime('now')),
                 updated_at TEXT NOT NULL DEFAULT (datetime('now'))
             );
             PRAGMA user_version = 26;",
        )
        .unwrap();
        // 坏 FK 下 foreign_key_check 应报错（复现真实库症状）
        assert!(
            conn.execute_batch("PRAGMA foreign_key_check;").is_err(),
            "坏 FK 应导致 foreign_key_check 失败"
        );
        // 执行迁移
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        // 验证 FK 已修复
        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='verification_plans'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            sql.contains("REFERENCES sessions(alignment_id)"),
            "FK 应修复为 alignment_id: {}",
            sql
        );
        assert!(
            !sql.contains("REFERENCES sessions(session_id)"),
            "不应再有坏 FK"
        );
        // foreign_key_check 应通过
        conn.execute_batch("PRAGMA foreign_key_check;").unwrap();
        let ver: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, CURRENT_VERSION); // 迁移到最新版本（v32: 报告本体标引状态）
    }

    /// v30 → v31 迁移：sessions.status CHECK 约束补充 'degraded'（重建表）
    /// 回归背景：质量门控把会话标记 degraded 后 save_session 违反旧 CHECK，
    /// 导致降级会话持久化失败、整个会话被标记 failed 且无数据落库。
    #[test]
    fn test_migration_v30_to_v31_degraded_status() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v30 库：sessions 为 v17 重建后的旧 CHECK（不含 degraded）
        conn.execute_batch(
            "CREATE TABLE reports (report_id TEXT PRIMARY KEY);
             CREATE TABLE sessions (
                 alignment_id    TEXT PRIMARY KEY,
                 report_id       TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
                 created_at      TEXT NOT NULL DEFAULT (datetime('now')),
                 engine_version  TEXT,
                 status          TEXT DEFAULT 'running' CHECK (status IN ('running','completed','failed','cancelled')),
                 operator        TEXT,
                 summary         TEXT
             );
             CREATE INDEX idx_sessions_report ON sessions(report_id);
             CREATE INDEX idx_sessions_status ON sessions(status);
             INSERT INTO reports (report_id) VALUES ('r1');
             INSERT INTO sessions (alignment_id, report_id, status) VALUES ('a1','r1','completed');
             PRAGMA user_version = 30;",
        )
        .unwrap();
        // 旧约束下写 degraded 应失败（复现真实库症状）
        assert!(
            conn.execute(
                "UPDATE sessions SET status='degraded' WHERE alignment_id='a1'",
                []
            )
            .is_err(),
            "旧 CHECK 应拒绝 degraded"
        );

        // 执行迁移
        migrate(&conn).unwrap();

        let ver: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, CURRENT_VERSION);
        // 约束已更新
        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='sessions'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(sql.contains("'degraded'"), "CHECK 应包含 degraded: {}", sql);
        // 历史数据保留
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE alignment_id='a1' AND status='completed'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        // degraded 可写入
        conn.execute(
            "UPDATE sessions SET status='degraded' WHERE alignment_id='a1'",
            [],
        )
        .unwrap();
        let st: String = conn
            .query_row(
                "SELECT status FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(st, "degraded");
        // 非法状态仍被拒绝
        assert!(conn
            .execute(
                "UPDATE sessions SET status='paused' WHERE alignment_id='a1'",
                []
            )
            .unwrap_err()
            .to_string()
            .contains("CHECK"));
        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v31 → v32 迁移：reports 表补充本体标引状态列（report_onto_status / report_onto_fail_count）
    /// 回归背景：报告导入 ⑤ 本体阶段失败时 report_ontology 为空且无启动兜底，
    /// 报告详情「本体」tab 永远为 0；v32 状态列支撑启动兜底候选判定 + 防无限重试。
    #[test]
    fn test_migration_v31_to_v32_report_onto_status() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v31 库：reports 无状态列
        conn.execute_batch(
            "CREATE TABLE reports (report_id TEXT PRIMARY KEY, report_no TEXT NOT NULL);
             INSERT INTO reports (report_id, report_no) VALUES ('r1', 'RPT-1');
             PRAGMA user_version = 31;",
        )
        .unwrap();

        // 执行迁移
        migrate(&conn).unwrap();

        let ver: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, CURRENT_VERSION);
        // 状态列已添加，默认值正确（status NULL / fail_count 0）
        let (st, fc): (Option<String>, i64) = conn
            .query_row(
                "SELECT report_onto_status, COALESCE(report_onto_fail_count, 0) FROM reports WHERE report_id='r1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(st, None);
        assert_eq!(fc, 0);
        // 状态可写入
        conn.execute(
            "UPDATE reports SET report_onto_status='done', report_onto_fail_count=0 WHERE report_id='r1'",
            [],
        )
        .unwrap();
        let st: String = conn
            .query_row(
                "SELECT report_onto_status FROM reports WHERE report_id='r1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(st, "done");
        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v63 → v64 迁移：`parse_artifacts` 表 + 复用索引 + 产物引用列 + 版本号 + 幂等。
    /// 钉住的口子：解析证据本体存文件，库里那一行才是「谁在什么版本/tier/模型下解析的」。
    /// 老库升级后如果这张表或这些列不存在，解析链路会在写库时 `no such table` ——
    /// 用户看到的是「导入失败」，而真正缺的是溯源容器（升级路径必须自己证明）。
    #[test]
    fn test_migration_v63_to_v64_parse_artifacts() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v63 库：只建解析链路要引用的那几张表，没有 parse_artifacts
        conn.execute_batch(
            "CREATE TABLE import_jobs (job_id TEXT PRIMARY KEY, kind TEXT, status TEXT);
             CREATE TABLE standards (standard_id TEXT PRIMARY KEY);
             CREATE TABLE reports (report_id TEXT PRIMARY KEY, report_no TEXT NOT NULL);
             INSERT INTO reports (report_id, report_no) VALUES ('r1', 'RPT-1');
             PRAGMA user_version = 63;",
        )
        .unwrap();

        migrate(&conn).unwrap();

        let ver: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, CURRENT_VERSION);

        // 产物行可写可读（真实形状：路径 + 哈希 + 复现归因，产物本体在文件里）
        conn.execute(
            "INSERT INTO parse_artifacts
             (doc_id, pdf_path, pdf_sha256, artifact_dir, sha256, mineru_tier, popo_model, node_count, endpoint_class)
             VALUES ('d1', '/tmp/a.pdf', 'psha', '/tmp/parse/d1', 'asha', 'standard', 'mineru', 12, 'local')",
            [],
        )
        .unwrap();
        let (node, tier, created): (i64, String, String) = conn
            .query_row(
                "SELECT node_count, mineru_tier, created_at FROM parse_artifacts WHERE doc_id='d1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(node, 12);
        assert_eq!(tier, "standard");
        assert!(
            !created.is_empty(),
            "created_at 应有默认值（归因时间不能空）"
        );

        // 复用索引存在：去重复用靠它，缺了就是每次全表扫（且 (sha,tier,model) 命中语义不再受保护）
        let idx: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_parse_artifacts_reuse'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(idx, 1, "缺复用索引 ⇒ 去重查询退化成全表扫");

        // 产物引用列已加到任务/结果表（P1 适配层落点）
        for (table, col) in [
            ("import_jobs", "mineru_job_id"),
            ("import_jobs", "popo_task_id"),
            ("import_jobs", "artifact_dir"),
            ("standards", "artifact_id"),
            ("reports", "artifact_id"),
        ] {
            let has: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
                    [col],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            assert_eq!(has, 1, "{table} 缺列 {col}");
        }

        // 幂等：重复迁移不报错（列已存在时 ALTER 必须被容错）
        migrate(&conn).unwrap();
    }

    /// v2 → v3 迁移：导入任务表创建 + 版本号更新 + 幂等
    #[test]
    fn test_migration_v2_to_v3() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v2 库（含 v1→v2 迁移添加的 standards.domain_id 列）
        conn.execute_batch(&migrations()).unwrap();
        conn.execute_batch(MIGRATION_V2).unwrap();
        conn.execute("ALTER TABLE standards ADD COLUMN domain_id TEXT", [])
            .unwrap();
        conn.execute_batch("PRAGMA user_version = 2;").unwrap();

        // 执行迁移
        migrate(&conn).unwrap();

        // 验证 v3 表（migrate 会一路迁到 CURRENT_VERSION）
        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        let tables: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name IN ('import_jobs','import_job_batches')")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        assert!(tables.contains(&"import_jobs".to_string()));
        assert!(tables.contains(&"import_job_batches".to_string()));

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();

        // 任务行 + 批次 checkpoint 基本读写
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, status) VALUES ('t1','standard','/x','queued')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO import_job_batches (job_id, batch_idx, status, result) VALUES ('t1', 0, 'done', '[1,2]')",
            [],
        )
        .unwrap();
        let result: String = conn
            .query_row(
                "SELECT result FROM import_job_batches WHERE job_id='t1' AND batch_idx=0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(result, "[1,2]");
        // 级联删除
        conn.execute("DELETE FROM import_jobs WHERE job_id='t1'", [])
            .unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM import_job_batches", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    /// v4 → v5 迁移：import_jobs.meta_result 列 + 版本号更新 + 幂等
    #[test]
    fn test_migration_v4_to_v5() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v4 库
        conn.execute_batch(&migrations()).unwrap();
        conn.execute_batch(MIGRATION_V2).unwrap();
        conn.execute("ALTER TABLE standards ADD COLUMN domain_id TEXT", [])
            .unwrap();
        conn.execute_batch(MIGRATION_V3).unwrap();
        conn.execute_batch(MIGRATION_V4).unwrap();
        conn.execute_batch("PRAGMA user_version = 4;").unwrap();

        // 执行迁移
        migrate(&conn).unwrap();

        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);

        // meta_result 列存在且可读写
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, status) VALUES ('t1','standard','/x','queued')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE import_jobs SET meta_result=?1 WHERE job_id='t1'",
            [r#"{"standard_no":"GB/T 1-2000","standard_name":"测试"}"#],
        )
        .unwrap();
        let meta: String = conn
            .query_row(
                "SELECT meta_result FROM import_jobs WHERE job_id='t1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(meta.contains("GB/T 1-2000"));

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v5 → v6 迁移：import_jobs.toc_result 列 + 版本号更新 + 幂等
    #[test]
    fn test_migration_v5_to_v6() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v5 库
        conn.execute_batch(&migrations()).unwrap();
        conn.execute_batch(MIGRATION_V2).unwrap();
        conn.execute("ALTER TABLE standards ADD COLUMN domain_id TEXT", [])
            .unwrap();
        conn.execute_batch(MIGRATION_V3).unwrap();
        conn.execute_batch(MIGRATION_V4).unwrap();
        conn.execute("ALTER TABLE import_jobs ADD COLUMN meta_result TEXT", [])
            .unwrap();
        conn.execute_batch("PRAGMA user_version = 5;").unwrap();

        // 执行迁移
        migrate(&conn).unwrap();

        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);

        // toc_result 列存在且可读写
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, status) VALUES ('t1','standard','/x','queued')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE import_jobs SET toc_result=?1 WHERE job_id='t1'",
            [r#"[{"idx":0,"no":"1","title":"范围","level":1}]"#],
        )
        .unwrap();
        let toc: String = conn
            .query_row(
                "SELECT toc_result FROM import_jobs WHERE job_id='t1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(toc.contains("范围"));

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v7 → v8 迁移：check_results.numeric_warning 列 + 版本号更新 + 幂等
    #[test]
    fn test_migration_v7_to_v8() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v7 库
        conn.execute_batch(&migrations()).unwrap();
        conn.execute_batch(MIGRATION_V2).unwrap();
        conn.execute("ALTER TABLE standards ADD COLUMN domain_id TEXT", [])
            .unwrap();
        conn.execute_batch(MIGRATION_V3).unwrap();
        conn.execute_batch(MIGRATION_V4).unwrap();
        conn.execute("ALTER TABLE import_jobs ADD COLUMN meta_result TEXT", [])
            .unwrap();
        conn.execute("ALTER TABLE import_jobs ADD COLUMN toc_result TEXT", [])
            .unwrap();
        conn.execute(
            "ALTER TABLE import_jobs ADD COLUMN result_report_id TEXT",
            [],
        )
        .unwrap();
        conn.execute_batch("PRAGMA user_version = 7;").unwrap();

        // 执行迁移
        migrate(&conn).unwrap();

        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);

        // numeric_warning 列存在
        let has_col: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('check_results') WHERE name='numeric_warning'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has_col, 1);

        // 读写：默认 0，可置 1
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id) VALUES ('a1','r1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO check_results (alignment_id, check_type, result, numeric_warning) VALUES ('a1','限值比对','pass',1)",
            [],
        )
        .unwrap();
        let w: i32 = conn
            .query_row(
                "SELECT numeric_warning FROM check_results WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(w, 1);

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v9 → v10 迁移：本体四表（概念树 + 属性 + 标准/报告标引）+ 版本号更新 + 幂等
    #[test]
    fn test_migration_v9_to_v10() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v9 库
        conn.execute_batch(&migrations()).unwrap();
        conn.execute_batch(MIGRATION_V2).unwrap();
        conn.execute("ALTER TABLE standards ADD COLUMN domain_id TEXT", [])
            .unwrap();
        conn.execute_batch(MIGRATION_V3).unwrap();
        conn.execute_batch(MIGRATION_V4).unwrap();
        conn.execute("ALTER TABLE import_jobs ADD COLUMN meta_result TEXT", [])
            .unwrap();
        conn.execute("ALTER TABLE import_jobs ADD COLUMN toc_result TEXT", [])
            .unwrap();
        conn.execute(
            "ALTER TABLE import_jobs ADD COLUMN result_report_id TEXT",
            [],
        )
        .unwrap();
        conn.execute(
            "ALTER TABLE check_results ADD COLUMN numeric_warning INTEGER DEFAULT 0",
            [],
        )
        .unwrap();
        conn.execute("ALTER TABLE standards ADD COLUMN scope_metadata TEXT", [])
            .unwrap();
        conn.execute_batch("PRAGMA user_version = 9;").unwrap();

        // 执行迁移
        migrate(&conn).unwrap();

        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);

        // 本体四表存在
        let tables: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name IN ('ontology_concepts','ontology_properties','standard_ontology','report_ontology')")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        assert!(tables.contains(&"ontology_concepts".to_string()));
        assert!(tables.contains(&"ontology_properties".to_string()));
        assert!(tables.contains(&"standard_ontology".to_string()));
        assert!(tables.contains(&"report_ontology".to_string()));

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();

        // 概念树：电力 ← 变压器 ← 油浸式变压器（parent_id 层级）
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, parent_id, kind, source) VALUES ('c-power','电力',NULL,'system','llm')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, parent_id, kind, source) VALUES ('c-transformer','变压器','c-power','equipment','llm')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, parent_id, kind, source, aliases) VALUES ('c-oil','油浸式变压器','c-transformer','equipment','llm','[\"主变\"]')",
            [],
        )
        .unwrap();

        // 属性：电压等级（有序枚举）
        conn.execute(
            "INSERT INTO ontology_properties (id, name, value_type, \"values\", unit) VALUES ('p-voltage','电压等级','ordered_enum','[\"10kV\",\"110kV\",\"750kV\"]','kV')",
            [],
        )
        .unwrap();

        // 标准标引：覆盖变压器（纯概念）+ 油浸式变压器（带电压属性）
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','测试标准')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO standard_ontology (standard_id, concept_id, property_id) VALUES ('s1','c-transformer','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO standard_ontology (standard_id, concept_id, property_id, property_value) VALUES ('s1','c-oil','p-voltage','≤750kV')",
            [],
        )
        .unwrap();

        // 报告标引
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_ontology (report_id, concept_id, property_id, property_value) VALUES ('r1','c-oil','p-voltage','110kV')",
            [],
        )
        .unwrap();

        // 标准 s1 有 2 条标引
        let n_std: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM standard_ontology WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_std, 2);

        // 纯概念行的 property_id 是空串
        let pid: String = conn
            .query_row(
                "SELECT property_id FROM standard_ontology WHERE standard_id='s1' AND concept_id='c-transformer'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pid, "");

        // 报告属性值可读
        let pv: String = conn
            .query_row(
                "SELECT property_value FROM report_ontology WHERE report_id='r1' AND concept_id='c-oil'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pv, "110kV");

        // 级联删除：删标准 → 标准标引消失
        conn.execute("DELETE FROM standards WHERE standard_id='s1'", [])
            .unwrap();
        let n_after: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM standard_ontology WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_after, 0);
    }

    /// v14 → v15 迁移：层级本体五表（章节/章节标引/条款标引/检测项标引/引用边）
    /// + report_items 章节归属 + import_jobs checkpoint + 级联删除 + 幂等
    #[test]
    fn test_migration_v14_to_v15() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v14 库
        conn.execute_batch(&migrations()).unwrap();
        conn.execute_batch(MIGRATION_V2).unwrap();
        conn.execute("ALTER TABLE standards ADD COLUMN domain_id TEXT", [])
            .unwrap();
        conn.execute_batch(MIGRATION_V3).unwrap();
        conn.execute_batch(MIGRATION_V4).unwrap();
        conn.execute("ALTER TABLE import_jobs ADD COLUMN meta_result TEXT", [])
            .unwrap();
        conn.execute("ALTER TABLE import_jobs ADD COLUMN toc_result TEXT", [])
            .unwrap();
        conn.execute(
            "ALTER TABLE import_jobs ADD COLUMN result_report_id TEXT",
            [],
        )
        .unwrap();
        conn.execute(
            "ALTER TABLE check_results ADD COLUMN numeric_warning INTEGER DEFAULT 0",
            [],
        )
        .unwrap();
        conn.execute("ALTER TABLE standards ADD COLUMN scope_metadata TEXT", [])
            .unwrap();
        conn.execute_batch(MIGRATION_V10).unwrap();
        conn.execute("ALTER TABLE reports ADD COLUMN domain_id TEXT", [])
            .unwrap();
        conn.execute_batch(MIGRATION_V11).unwrap();
        conn.execute("ALTER TABLE import_jobs ADD COLUMN stage_log TEXT", [])
            .unwrap();
        // 注：scope_result 已在基础 schema（v1）中
        conn.execute("ALTER TABLE import_jobs ADD COLUMN artifacts TEXT", [])
            .unwrap();
        conn.execute_batch("PRAGMA user_version = 14;").unwrap();

        migrate(&conn).unwrap();

        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);

        // 层级本体五表存在
        let tables: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name IN ('standard_chapters','chapter_ontology','clause_ontology','item_ontology','clause_relations')")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        for t in [
            "standard_chapters",
            "chapter_ontology",
            "clause_ontology",
            "item_ontology",
            "clause_relations",
        ] {
            assert!(tables.contains(&t.to_string()), "缺少表 {}", t);
        }

        // report_items 章节归属列
        let cols: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(report_items)").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        assert!(cols.contains(&"chapter_id".to_string()));
        assert!(cols.contains(&"chapter_title".to_string()));

        // import_jobs checkpoint 列
        let job_cols: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(import_jobs)").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        assert!(job_cols.contains(&"clause_onto_result".to_string()));

        // 级联删除：删标准 → 条款标引消失（复合外键）
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','测试标准')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, kind, source) VALUES ('c-t','变压器','equipment','llm')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title) VALUES ('7.1','s1','试验要求')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clause_ontology (standard_id, clause_id, concept_id, property_id, relation) VALUES ('s1','7.1','c-t','','constrains')",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM standards WHERE standard_id='s1'", [])
            .unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM clause_ontology WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v16 → v17 迁移：sessions.status CHECK 约束（重建表）+ 历史非法状态归一化
    #[test]
    fn test_migration_v16_to_v17() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v16 库：基础 schema 的 sessions 表换成无 CHECK 的旧表（模拟真实 v16 库）
        conn.execute_batch(&migrations()).unwrap();
        conn.execute_batch(
            "DROP TABLE sessions;
             CREATE TABLE sessions (
                 alignment_id    TEXT PRIMARY KEY,
                 report_id       TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
                 created_at      TEXT NOT NULL DEFAULT (datetime('now')),
                 engine_version  TEXT,
                 status          TEXT DEFAULT 'running',
                 operator        TEXT,
                 summary         TEXT
             );
             CREATE INDEX idx_sessions_report ON sessions(report_id);
             CREATE INDEX idx_sessions_status ON sessions(status);",
        )
        .unwrap();
        conn.execute_batch("PRAGMA user_version = 16;").unwrap();

        // 种子数据：合法状态 / 非法状态 / NULL 状态 + 外键行（验证重建不丢引用）
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','测试标准')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R-001')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('a1','r1','completed'), ('a2','r1','paused'), ('a3','r1',NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_standards (alignment_id, standard_id) VALUES ('a1','s1')",
            [],
        )
        .unwrap();

        // 执行迁移（16 → 17）
        migrate(&conn).unwrap();

        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);

        // 数据保留 + 非法状态/NULL 归一化为 failed（CASE 的 ELSE 分支兜住 NULL，迁移后无 NULL 残留）
        let statuses: Vec<(String, Option<String>)> = {
            let mut stmt = conn
                .prepare("SELECT alignment_id, status FROM sessions ORDER BY alignment_id")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        assert_eq!(
            statuses,
            vec![
                ("a1".to_string(), Some("completed".to_string())),
                ("a2".to_string(), Some("failed".to_string())),
                ("a3".to_string(), Some("failed".to_string())),
            ]
        );

        // 外键行未丢失
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM session_standards WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);

        // 索引已重建
        let indexes: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT name FROM sqlite_master WHERE type='index' AND tbl_name='sessions' AND name LIKE 'idx_%'")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        assert!(indexes.contains(&"idx_sessions_report".to_string()));
        assert!(indexes.contains(&"idx_sessions_status".to_string()));

        // CHECK 生效：写非法状态被拒绝
        let err = conn
            .execute(
                "UPDATE sessions SET status='paused' WHERE alignment_id='a1'",
                [],
            )
            .unwrap_err();
        assert!(err.to_string().contains("CHECK"));

        // foreign_keys 已恢复 ON：级联删除生效
        conn.execute("DELETE FROM reports WHERE report_id='r1'", [])
            .unwrap();
        let n2: i64 = conn
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n2, 0);

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v48 → v49 迁移：session_standards.standard_id 补 ON DELETE CASCADE（重建表）
    #[test]
    fn test_migration_v48_to_v49_session_standards_fk() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // 构造 v48 库：session_standards 换回旧定义（standard_id 无 ON DELETE，模拟真实 v48 库）
        conn.execute_batch(&migrations()).unwrap();
        conn.execute_batch(
            "DROP TABLE session_standards;
             CREATE TABLE session_standards (
                 alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
                 standard_id     TEXT NOT NULL REFERENCES standards(standard_id),
                 PRIMARY KEY (alignment_id, standard_id)
             );",
        )
        .unwrap();
        conn.execute_batch("PRAGMA user_version = 48;").unwrap();

        // 种子数据：合法引用 ×2 + 孤儿行（标准/会话已不存在）
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准一'),('s2','GB/T 2','标准二')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('a1','r1','completed')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_standards (alignment_id, standard_id) VALUES ('a1','s1'),('a1','s2')",
            [],
        )
        .unwrap();
        // 模拟历史孤儿行（FK 关闭窗口期产生的脏数据）
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        conn.execute(
            "INSERT INTO session_standards (alignment_id, standard_id) VALUES ('a1','s-gone'),('a-gone','s1')",
            [],
        )
        .unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();

        migrate(&conn).unwrap();

        // 表定义已带 ON DELETE CASCADE（standard_id 端）
        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='session_standards'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            sql.contains("REFERENCES standards(standard_id) ON DELETE CASCADE"),
            "standard_id FK 应带 ON DELETE CASCADE: {}",
            sql
        );

        // 孤儿行已清理，合法行保留
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM session_standards", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2, "孤儿行应被清理，合法行保留");

        // 删除标准 → session_standards 行自动级联（旧定义会 FK 报错）
        conn.execute("DELETE FROM standards WHERE standard_id='s1'", [])
            .unwrap();
        let n2: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM session_standards WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n2, 0, "删除标准应级联清理 session_standards");
        // 会话本身保留（只删引用）
        let s: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(s, 1, "会话不得被删除");

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v49 → v50（WP-05）：sessions 增 LLM 归因快照五列（model / temperature / seed /
    /// prompt 版本 / 端点类别）。历史记录必须保持 NULL —— 归因只能来自产出该结论的那一次运行，
    /// 用「当前设置」回填等于给历史伪造归因（红线 R-I8），比没有归因更糟。
    #[test]
    fn test_migration_v49_to_v50_adds_llm_attribution_columns() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(&migrations()).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('legacy','r1','completed')",
            [],
        )
        .unwrap();
        conn.execute_batch("PRAGMA user_version = 49;").unwrap();

        migrate(&conn).unwrap();

        // 本测试钉的是「v49→v50 这一步加了哪五列」，不是「现在最新是 v50」——
        // 后者会被每一次迁移撞红（WP-38 升到 v51 时即撞），那是噪音不是信号。
        // 判据取迁移后的实际库版本（运行时值）：拿常量断言常量等于没有断言。
        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(ver >= 50, "v50 归因列应已被迁移覆盖，实际库版本 v{}", ver);
        assert_eq!(ver, CURRENT_VERSION as i64);
        let mut stmt = conn
            .prepare("SELECT name FROM pragma_table_info('sessions')")
            .unwrap();
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        for c in [
            "llm_model",
            "llm_temperature",
            "llm_seed",
            "prompt_version",
            "llm_endpoint_class",
        ] {
            assert!(cols.iter().any(|x| x == c), "sessions 缺少归因列 {}", c);
        }
        let filled: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions
                 WHERE llm_model IS NOT NULL OR llm_temperature IS NOT NULL
                    OR llm_seed IS NOT NULL OR prompt_version IS NOT NULL
                    OR llm_endpoint_class IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            filled, 0,
            "历史会话的归因列被回填了（不得用当前设置伪造归因）"
        );

        // 幂等：重复迁移不报错（列已存在时不得 ALTER 二次添加）
        migrate(&conn).unwrap();
    }

    /// v57 → v58（UI 重设计 §5.3 阶段 D）：sessions.status CHECK 补充 'awaiting_confirm'。
    /// 钉三件事：① 重建表不丢 v50 归因列（动态列拷贝）；② 子表外键行不丢（foreign_keys 保护）；
    /// ③ CHECK 生效：awaiting_confirm 可写、非法状态仍被拒。
    #[test]
    fn test_migration_v57_to_v58_awaiting_confirm_status() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(&migrations()).unwrap();
        // 先迁到 v57（v50 加归因列），再造 v57 时代的存量数据
        conn.execute_batch("PRAGMA user_version = 49;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status, llm_model, llm_seed) VALUES ('a1','r1','completed','gpt-x',42)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute(
            "INSERT INTO session_standards (alignment_id, standard_id) VALUES ('a1','s1')",
            [],
        )
        .unwrap();
        conn.execute_batch("PRAGMA user_version = 57;").unwrap();

        // 只跑 v58 这一步
        migrate(&conn).unwrap();

        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ver, CURRENT_VERSION as i64);
        // ① 归因列保留且数据不丢
        let (model, seed): (Option<String>, Option<i64>) = conn
            .query_row(
                "SELECT llm_model, llm_seed FROM sessions WHERE alignment_id='a1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(model.as_deref(), Some("gpt-x"), "重建表丢了 llm_model");
        assert_eq!(seed, Some(42), "重建表丢了 llm_seed");
        // ② 子表外键行不丢
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM session_standards WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "重建 sessions 级联删了 session_standards");
        // ③ CHECK：awaiting_confirm 可写、非法状态被拒
        conn.execute(
            "UPDATE sessions SET status='awaiting_confirm' WHERE alignment_id='a1'",
            [],
        )
        .unwrap();
        let st: String = conn
            .query_row(
                "SELECT status FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(st, "awaiting_confirm");
        assert!(conn
            .execute(
                "UPDATE sessions SET status='paused' WHERE alignment_id='a1'",
                []
            )
            .unwrap_err()
            .to_string()
            .contains("CHECK"));
        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v50 → v51（WP-38）：追加式审计表 `audit_log`。钉三件事，缺一不可：
    ///  ① 表与链字段齐备（`prev_hash` / `row_hash` 是 WP-39/44 的输入，缺列则整条信任链无落点）；
    ///  ② **UPDATE / DELETE 被数据库本身拒绝** —— 追加式若只靠"应用代码不去调用 UPDATE"的自觉，
    ///     一次误操作或一个绕过封装的 command 就能静默改写历史，而那正是审计要防的那类事；
    ///  ③ 迁移**不得给既有会话回填审计行** —— 造出"早于 v51 也有审计"的假象比没有审计更糟
    ///     （红线 R-I8，与 v50 不回填归因同一条理由）。
    #[test]
    fn test_migration_v50_to_v51_creates_append_only_audit_log() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(&migrations()).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('legacy','r1','completed')",
            [],
        )
        .unwrap();
        conn.execute_batch("PRAGMA user_version = 50;").unwrap();

        migrate(&conn).unwrap();

        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(ver >= 51, "本迁移要把库版本推到 v51 及以上，实际 v{}", ver);
        assert_eq!(ver, CURRENT_VERSION as i64, "库版本应等于 CURRENT_VERSION");
        let mut stmt = conn
            .prepare("SELECT name FROM pragma_table_info('audit_log')")
            .unwrap();
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        for c in [
            "id",
            "ts",
            "actor",
            "action",
            "entity",
            "entity_id",
            "detail",
            "prev_hash",
            "row_hash",
        ] {
            assert!(cols.iter().any(|x| x == c), "audit_log 缺少列 {}", c);
        }

        // ② 追加式：写一条，再改它 / 删它，两条都必须被拒
        crate::db::audit::record(
            &conn,
            &crate::db::audit::AuditEvent {
                actor: Some("tester".into()),
                action: "session_save".into(),
                entity: "sessions".into(),
                entity_id: "legacy".into(),
                detail: serde_json::json!({ "status": "completed" }),
            },
        )
        .unwrap();
        let upd = conn
            .execute("UPDATE audit_log SET action='伪造' WHERE id=1", [])
            .err();
        let msg = upd
            .map(|e| e.to_string())
            .unwrap_or_else(|| "<未报错>".into());
        assert!(
            msg.contains("追加式"),
            "UPDATE audit_log 应被数据库拒绝，实际：{}",
            msg
        );
        let del = conn.execute("DELETE FROM audit_log WHERE id=1", []).err();
        let msg = del
            .map(|e| e.to_string())
            .unwrap_or_else(|| "<未报错>".into());
        assert!(
            msg.contains("追加式"),
            "DELETE audit_log 应被数据库拒绝，实际：{}",
            msg
        );

        // ③ 除显式写入的那一条外，迁移不得给历史数据补审计行
        let others: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action <> 'session_save'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(others, 0, "迁移给历史数据回填了审计行");

        // 幂等：重复迁移不报错
        migrate(&conn).unwrap();
    }

    /// v51 → v52（WP-09d）：`unmatched.covered_by_reference`。
    ///
    /// 钉的是**为什么非加不可**：矩阵的「引用覆盖 → 灰灯」判据读的是这个字段，而复核重算改成
    /// 从库里读 unmatched 重建。字段不落库，一次人工复核就会把「已被引用标准覆盖、本就不该单列
    /// 检测项」的必检条款重新判成红灯 —— 误报会把用户推向「绕过复核」，比少一条灰度更糟。
    /// 与 v50/v51 同理：只加列、不回填（历史会话的该字段无从考证，NULL 就是 NULL）。
    #[test]
    fn test_migration_v51_to_v52_adds_covered_by_reference_column() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(&migrations()).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('legacy','r1','completed')",
            [],
        )
        .unwrap();
        conn.execute_batch("PRAGMA user_version = 51;").unwrap();

        migrate(&conn).unwrap();

        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(ver >= 52, "本迁移要把库版本推到 v52 及以上，实际 v{}", ver);
        assert_eq!(ver, CURRENT_VERSION as i64, "库版本应等于 CURRENT_VERSION");
        let mut stmt = conn
            .prepare("SELECT name FROM pragma_table_info('unmatched')")
            .unwrap();
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        assert!(
            cols.iter().any(|x| x == "covered_by_reference"),
            "unmatched 缺少引用覆盖列，实际列：{:?}",
            cols
        );
        // 历史行不回填
        conn.execute(
            "INSERT INTO unmatched (alignment_id, side, ref_id, standard_id, reason) VALUES ('legacy','standard','4.2','s1','必检项缺失')",
            [],
        )
        .unwrap();
        let not_null: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM unmatched WHERE covered_by_reference IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(not_null, 0, "引用覆盖列不得被回填");
        // 幂等：重复迁移不得二次 ALTER
        migrate(&conn).unwrap();
    }

    /// v54 → v55：追溯重算存量自动关系边 status（单源非人工边 active→pending；多源/manual 保持 active；幂等）
    #[test]
    fn test_migration_v54_to_v55_recomputes_auto_edge_status() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute_batch(&migrations()).unwrap();
        migrate(&conn).unwrap(); // 先推到 v55，确保 status/corroborations 列存在

        for id in ["c-a", "c-b", "c-c", "c-d", "c-e", "c-f"] {
            conn.execute(
                "INSERT INTO ontology_concepts (id, name, kind, source) VALUES (?1, ?2, 'generic', 'llm')",
                rusqlite::params![id, id],
            )
            .unwrap();
        }
        // 模拟 v54 前「写入即 active」的存量边
        conn.execute(
            "INSERT INTO concept_relations (from_concept_id, to_concept_id, relation, confidence, source, status, corroborations) VALUES
             ('c-a','c-b','equal',0.5,'mined','active',1),
             ('c-c','c-d','equal',0.6,'mined','active',2),
             ('c-e','c-f','related_to',0.75,'llm_optimize','active',1),
             ('c-a','c-c','part_of',1.0,'manual','active',1)",
            [],
        )
        .unwrap();

        // 回退到 v54，触发 v55 数据迁移
        conn.execute_batch("PRAGMA user_version = 54;").unwrap();
        migrate(&conn).unwrap();

        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            ver, CURRENT_VERSION as i64,
            "库版本应等于 CURRENT_VERSION (v55)"
        );

        let get = |c: &rusqlite::Connection, from: &str, to: &str, rel: &str| -> String {
            c.query_row(
                "SELECT COALESCE(status,'active') FROM concept_relations WHERE from_concept_id=?1 AND to_concept_id=?2 AND relation=?3",
                rusqlite::params![from, to, rel],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(
            get(&conn, "c-a", "c-b", "equal"),
            "pending",
            "单源 mined 边应降 pending"
        );
        assert_eq!(
            get(&conn, "c-e", "c-f", "related_to"),
            "pending",
            "单源 llm_optimize 边应降 pending"
        );
        assert_eq!(
            get(&conn, "c-c", "c-d", "equal"),
            "active",
            "多源 mined 边应保持 active"
        );
        assert_eq!(
            get(&conn, "c-a", "c-c", "part_of"),
            "active",
            "manual 边应保持 active"
        );

        // 幂等：重复迁移不再改动
        conn.execute_batch("PRAGMA user_version = 54;").unwrap();
        migrate(&conn).unwrap();
        assert_eq!(
            get(&conn, "c-a", "c-b", "equal"),
            "pending",
            "幂等：已 pending 的边不再变"
        );
    }

    /// v55 → v56：conclusion_snapshots 表 + 禁改禁删触发器（WP-39 结论快照哈希链）
    #[test]
    fn test_migration_v55_to_v56_creates_conclusion_snapshots() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute_batch(&migrations()).unwrap();
        // 回退到 v55，触发 v56 迁移
        conn.execute_batch("PRAGMA user_version = 55;").unwrap();
        migrate(&conn).unwrap();

        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            ver, CURRENT_VERSION as i64,
            "库版本应等于 CURRENT_VERSION (v56)"
        );

        // 表存在
        let has_table: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='conclusion_snapshots'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has_table, 1, "conclusion_snapshots 表应存在");

        // 2 个禁改禁删触发器
        let triggers: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='trigger' AND tbl_name='conclusion_snapshots'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(triggers, 2, "应有 2 个禁改禁删触发器");

        // 追加式由数据库强制：UPDATE / DELETE 被触发器拒绝
        conn.execute(
            "INSERT INTO conclusion_snapshots (alignment_id, ts, snapshot_hash, prev_hash, row_hash)
             VALUES ('a1', '2026-01-01T00:00:00Z', 'h', '0', 'r')",
            [],
        )
        .unwrap();
        assert!(
            conn.execute(
                "UPDATE conclusion_snapshots SET snapshot_hash='x' WHERE id=1",
                []
            )
            .is_err(),
            "UPDATE 应被触发器拒绝"
        );
        assert!(
            conn.execute("DELETE FROM conclusion_snapshots WHERE id=1", [])
                .is_err(),
            "DELETE 应被触发器拒绝"
        );
    }

    /// v59 → v60：conclusion_snapshots 加 hash_version 列（WP-39 哈希覆盖范围调整 · 方向 a）。
    /// 真机升级语义：v59 库的存量 v1 快照行（无 hash_version 列）经 `ALTER TABLE … DEFAULT 1`
    /// 回填为 1（按 v1 规则校验不假红），新快照写 2。
    /// 完整迁移到 v60 后，「不指定 hash_version 的插入」与「存量行被 ALTER 回填」走同一 DEFAULT，
    /// 故以之验证回填语义；再验 record_snapshot 写 v2。
    #[test]
    fn test_migration_v59_to_v60_adds_hash_version() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();

        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            ver, CURRENT_VERSION as i64,
            "库版本应等于 CURRENT_VERSION (v61)"
        );

        // hash_version 列存在且 DEFAULT 1：不指定该列的插入（等价 v59 存量行被 ALTER 回填）得 1
        conn.execute(
            "INSERT INTO conclusion_snapshots (alignment_id, ts, snapshot_hash, prev_hash, row_hash)
             VALUES ('a1', '2026-01-01T00:00:00Z', 'h', '0', 'r')",
            [],
        )
        .unwrap();
        let hv: i64 = conn
            .query_row(
                "SELECT hash_version FROM conclusion_snapshots WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            hv, 1,
            "不指定 hash_version 的插入应得默认 1（等价存量行回填）"
        );

        // 新快照按当前版本写入（record_snapshot 用 CURRENT_SNAPSHOT_HASH_VERSION，现为 v3）
        super::super::snapshot::record_snapshot(&conn, "a1").unwrap();
        let hv2: i64 = conn
            .query_row(
                "SELECT hash_version FROM conclusion_snapshots WHERE id = 2",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            hv2, 3,
            "新快照 hash_version 应为 3（CURRENT_SNAPSHOT_HASH_VERSION = V3）"
        );
    }

    /// v61 → v62（P2 LLM 判定评测）：eval_labels 表建出且可用。
    /// 迁移用 CREATE TABLE IF NOT EXISTS（幂等），新库建表已含、旧库升级时建出。
    #[test]
    fn test_migration_v61_to_v62_adds_eval_labels() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();

        let ver: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            ver, CURRENT_VERSION as i64,
            "库版本应等于 CURRENT_VERSION (v62)"
        );

        // eval_labels 表存在（列齐全）
        let cols: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(eval_labels)").unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(1)).unwrap();
            rows.collect::<Result<Vec<_>, _>>().unwrap()
        };
        for expected in [
            "alignment_id",
            "standard_no",
            "clause_id",
            "expected_status",
            "expected_match",
            "labeler",
            "labeled_at",
            "note",
        ] {
            assert!(
                cols.contains(&expected.to_string()),
                "eval_labels 缺列 {expected}"
            );
        }

        // 表可用：插入 + 读取（需先有 session 满足外键）
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1', 'RPT-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('a1', 'r1', 'completed')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO eval_labels (alignment_id, standard_no, clause_id, expected_status)
             VALUES ('a1', 'GB/T 1', '5.2', 'red')",
            [],
        )
        .unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM eval_labels WHERE alignment_id = 'a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "eval_labels 应可插入并读取");
    }
}
