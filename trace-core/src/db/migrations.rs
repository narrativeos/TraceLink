/// 数据库 schema（幂等：全部 IF NOT EXISTS）
pub const PART_1: &str = r#"
CREATE TABLE IF NOT EXISTS standards (
    standard_id   TEXT PRIMARY KEY,
    standard_no   TEXT NOT NULL,
    standard_name TEXT NOT NULL,
    nature        TEXT,
    version_status TEXT,
    supersedes    TEXT,
    scope_note    TEXT,
    source_file   TEXT,
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at    TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS clauses (
    clause_id       TEXT NOT NULL,
    standard_id     TEXT NOT NULL REFERENCES standards(standard_id) ON DELETE CASCADE,
    title           TEXT NOT NULL,
    level           INTEGER,
    parent_id       TEXT,
    chapter_id      TEXT,
    chapter_title   TEXT,
    section_id      TEXT,
    section_title   TEXT,
    source_page     INTEGER,
    content         TEXT,
    requirement_type TEXT,
    is_testable_item INTEGER DEFAULT 0,
    trigger_condition TEXT,
    test_requirement TEXT,
    keywords        TEXT,
    applies_to      TEXT,
    annotation_status TEXT DEFAULT 'pending',
    PRIMARY KEY (standard_id, clause_id)
);

CREATE INDEX IF NOT EXISTS idx_clauses_standard ON clauses(standard_id);
CREATE INDEX IF NOT EXISTS idx_clauses_type ON clauses(requirement_type);

CREATE TABLE IF NOT EXISTS reports (
    report_id       TEXT PRIMARY KEY,
    report_no       TEXT NOT NULL,
    product_name    TEXT,
    product_model   TEXT,
    voltage_class   TEXT,
    capacity        TEXT,
    connection_group TEXT,
    tap_type        TEXT,
    installation    TEXT,
    manufacturer    TEXT,
    test_date       TEXT,
    test_env        TEXT,
    declared_standards TEXT,
    front_conclusion TEXT,
    subject         TEXT,
    source_file     TEXT,
    created_at      TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS report_items (
    item_id         TEXT PRIMARY KEY,
    report_id       TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    section_ref     TEXT,
    page_no         INTEGER,
    test_method     TEXT,
    item_conclusion TEXT,
    measured_values TEXT
);

CREATE INDEX IF NOT EXISTS idx_report_items_report ON report_items(report_id);
"#;

pub const PART_2: &str = r#"
CREATE TABLE IF NOT EXISTS sessions (
    alignment_id    TEXT PRIMARY KEY,
    report_id       TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    engine_version  TEXT,
    status          TEXT DEFAULT 'running' CHECK (status IN ('running','completed','failed','cancelled','degraded')),
    operator        TEXT,
    summary         TEXT,
    deleted_at      TEXT
);

CREATE INDEX IF NOT EXISTS idx_sessions_report ON sessions(report_id);
CREATE INDEX IF NOT EXISTS idx_sessions_status ON sessions(status);

CREATE TABLE IF NOT EXISTS session_standards (
    alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    standard_id     TEXT NOT NULL REFERENCES standards(standard_id) ON DELETE CASCADE,
    PRIMARY KEY (alignment_id, standard_id)
);

CREATE TABLE IF NOT EXISTS mappings (
    alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    standard_id     TEXT NOT NULL,
    clause_id       TEXT NOT NULL,
    item_id         TEXT NOT NULL,
    match_type      TEXT,
    similarity_score REAL,
    confidence      TEXT,
    match_evidence  TEXT,
    review_status   TEXT DEFAULT 'pending',
    reviewer        TEXT,
    reviewed_at     TEXT,
    PRIMARY KEY (alignment_id, standard_id, clause_id, item_id)
);

CREATE INDEX IF NOT EXISTS idx_mappings_alignment ON mappings(alignment_id);

CREATE TABLE IF NOT EXISTS unmatched (
    alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    side            TEXT NOT NULL,
    ref_id          TEXT NOT NULL,
    standard_id     TEXT,
    reason          TEXT,
    PRIMARY KEY (alignment_id, side, ref_id)
);

CREATE TABLE IF NOT EXISTS check_results (
    alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    mapping_key     TEXT,
    check_type      TEXT NOT NULL,
    result          TEXT NOT NULL,
    borderline      INTEGER DEFAULT 0,
    measured        TEXT,
    "limit"         TEXT,
    note            TEXT,
    standard_ref    TEXT,
    report_ref      TEXT,
    PRIMARY KEY (alignment_id, mapping_key, check_type)
);

CREATE TABLE IF NOT EXISTS internal_logic (
    alignment_id    TEXT PRIMARY KEY REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    conclusion_vs_data TEXT,
    declared_vs_actual TEXT,
    front_vs_back      TEXT
);
"#;

pub const PART_3: &str = r#"
CREATE TABLE IF NOT EXISTS matrix_rows (
    alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    row_index       INTEGER NOT NULL,
    standard        TEXT NOT NULL,
    item            TEXT NOT NULL,
    requirement_type TEXT,
    status          TEXT NOT NULL,
    reason          TEXT,
    category        TEXT,
    PRIMARY KEY (alignment_id, row_index)
);

-- P2 LLM 判定评测：ground truth 标注表。expected_status 是「这条款应该是什么灯」的
-- 人工标注，用于计算 LLM 判定质量（Precision/Recall/假红率）。standard_no + clause_id
-- 与 matrix_rows 对齐（matrix_rows.standard 是 standard_no，item 括号内是 clause_id）。
CREATE TABLE IF NOT EXISTS eval_labels (
    alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    standard_no     TEXT NOT NULL,
    clause_id       TEXT NOT NULL,
    expected_status TEXT,
    expected_match  INTEGER,
    labeler         TEXT,
    labeled_at      TEXT NOT NULL DEFAULT (datetime('now')),
    note            TEXT,
    PRIMARY KEY (alignment_id, standard_no, clause_id)
);

CREATE TABLE IF NOT EXISTS evidence_chains (
    alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    ev_id           TEXT NOT NULL,
    clause          TEXT,
    report_item     TEXT,
    finding         TEXT,
    standard_location TEXT,
    report_location   TEXT,
    PRIMARY KEY (alignment_id, ev_id)
);

CREATE TABLE IF NOT EXISTS checkpoints (
    thread_id       TEXT NOT NULL,
    checkpoint_ns   TEXT NOT NULL DEFAULT '',
    checkpoint_id   TEXT NOT NULL,
    parent_id       TEXT,
    "values"        TEXT NOT NULL,
    pending_writes  TEXT,
    metadata        TEXT,
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id)
);

CREATE INDEX IF NOT EXISTS idx_checkpoints_thread ON checkpoints(thread_id, created_at);

CREATE TABLE IF NOT EXISTS embeddings (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    collection      TEXT NOT NULL,
    ref_id          TEXT NOT NULL,
    ref_context     TEXT,
    model           TEXT NOT NULL,
    dim             INTEGER NOT NULL,
    vector          BLOB NOT NULL,
    text            TEXT,
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE(collection, ref_id, model)
);

CREATE INDEX IF NOT EXISTS idx_embeddings_collection ON embeddings(collection, model);

CREATE TABLE IF NOT EXISTS settings (
    key             TEXT PRIMARY KEY,
    value           TEXT NOT NULL
);
"#;

/// 完整迁移 SQL（合并三段）
pub fn migrations() -> String {
    format!("{}{}{}", PART_1, PART_2, PART_3)
}

/// 当前 schema 版本
pub const CURRENT_VERSION: i32 = 66;

/// v50 → v51（WP-38 追加式审计）：`audit_log` 表 + 禁改禁删触发器。
///
/// 追加式**由数据库强制**而不是靠应用自觉：一次误操作或一个绕过封装的 command 就能静默改写历史，
/// 而那正是审计要防的那类事（与 WP-05 把「谁走了判定口」变成门禁同一条理由）。
/// 只建表、不动任何既有表，且**不回填历史会话的审计行**（红线 R-I8：「早于 v51 也有审计」是假象）。
/// `sig` 列刻意不建 —— 逐行签名要等 WP-32/37 的身份密钥，而签名输入已是本行 `row_hash`，
/// 届时补一列即可，历史行无需重写（红线 R-I3：只增不改）。
pub const MIGRATION_V51: &str = r#"
CREATE TABLE IF NOT EXISTS audit_log (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    ts          TEXT    NOT NULL,
    actor       TEXT,
    action      TEXT    NOT NULL,
    entity      TEXT    NOT NULL,
    entity_id   TEXT    NOT NULL,
    detail      TEXT    NOT NULL,
    prev_hash   TEXT    NOT NULL,
    row_hash    TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_log_entity ON audit_log(entity, entity_id);
CREATE TRIGGER IF NOT EXISTS audit_log_no_update
BEFORE UPDATE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log 是追加式记录表，禁止 UPDATE（WP-38）');
END;
CREATE TRIGGER IF NOT EXISTS audit_log_no_delete
BEFORE DELETE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log 是追加式记录表，禁止 DELETE（WP-38）');
END;
"#;

// v58 → v59（UI 重设计 §3.3/§4.2/§6.2 阶段 E：导入流水线增强）的 DDL 内联在
// schema.rs 的 `if version < 59` 块（两条独立执行：ALTER 加列 + CREATE import_provenance）。
// 1. `import_jobs.confirmed_stages`：阶段确认状态（JSON 数组 [{stage, at, actor}]）。
// 2. `import_provenance`：导入溯源快照，按 (target_type, target_id) UPSERT，
//    任务完成后写入，存活于自动归档。修订留痕复用 `audit_log`（v51 哈希链）。

/// v51 → v52（WP-09d 复核矩阵改由 Rust 重算）：`unmatched` 增 `covered_by_reference` 列。
///
/// 矩阵的「引用覆盖 → 灰灯」判据（`matrix.rs::push_unmatched_row`）读的是这个字段；复核重算
/// 改成从库里重建 unmatched，字段不存就丢 —— 一次确认动作会把本已被引用标准覆盖的必检条款
/// 重新判成红灯（误报）。只加列，不动既有列与数据（红线 R-I3：只增不改），也不回填。
pub const MIGRATION_V52: &str = r#"
ALTER TABLE unmatched ADD COLUMN covered_by_reference TEXT;
"#;

/// v55 → v56（WP-39 结论快照哈希链）：`conclusion_snapshots` 表 + 禁改禁删触发器。
///
/// 审计链（WP-38 `audit_log`）记的是「谁在何时做了什么动作」，但**结论表本身仍可被直接 UPDATE**
/// —— 一次绕过封装的 `UPDATE matrix_rows SET status='pass'` 不会留下任何审计行，审计链对此失明。
/// 本表对每个会话的**结论数据本身**（8 张结论表）取快照哈希并串链：直接改结论表会让最新快照
/// 与重算值不符，`verify_integrity` 报红。
///
/// 与 `audit_log` 同构：追加式由触发器强制（禁 UPDATE/DELETE）；**不建到 sessions 的 FK**
/// （级联删除会与禁删触发器冲突，且快照是全局链，孤儿行与 audit_log 行为一致）。
/// **不回填历史会话**（红线 R-I8：给旧结论伪造「当时校验过」是假象）。
pub const MIGRATION_V56: &str = r#"
CREATE TABLE IF NOT EXISTS conclusion_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    alignment_id    TEXT    NOT NULL,
    ts              TEXT    NOT NULL,
    snapshot_hash   TEXT    NOT NULL,
    prev_hash       TEXT    NOT NULL,
    row_hash        TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_conclusion_snapshots_alignment ON conclusion_snapshots(alignment_id);
CREATE TRIGGER IF NOT EXISTS conclusion_snapshots_no_update
BEFORE UPDATE ON conclusion_snapshots
BEGIN
    SELECT RAISE(ABORT, 'conclusion_snapshots 是追加式记录表，禁止 UPDATE（WP-39）');
END;
CREATE TRIGGER IF NOT EXISTS conclusion_snapshots_no_delete
BEFORE DELETE ON conclusion_snapshots
BEGIN
    SELECT RAISE(ABORT, 'conclusion_snapshots 是追加式记录表，禁止 DELETE（WP-39）');
END;
"#;

/// v56 → v57（WP-44 RFC 3161 外部时间戳锚点）：`timestamp_anchors` 表 + 禁改禁删触发器。
///
/// 本机哈希链（WP-38/39）只由本机作证：能整段重建本机数据库并重算哈希的人不受链约束。
/// 本表对链头 `row_hash` 向 RFC 3161 TSA 取外部时间戳并回存原始 token —— TSA 只需回答
/// 「此摘要在此时刻已存在」，**只发送摘要、不发送任何文档内容**（与 H3 出境约束不冲突）。
/// `verify_integrity` 据此增「锚点一致性」维度：本机链被整段重建时，锚定的 `row_hash`
/// 从链中消失 ⇒ 报红。这是单机方案唯一能证明「外部世界站在另一边」的控制（D-1b 必做补偿）。
///
/// 与 `audit_log` / `conclusion_snapshots` 同构：追加式由触发器强制（禁 UPDATE/DELETE）。
/// **不回填历史**（红线 R-I8：给旧链伪造「当时锚定过」是假象）。降级路径：无网络 / 无 TSA
/// 时不写行，`verify_integrity` 报「未锚定」而非静默通过。
pub const MIGRATION_V57: &str = r#"
CREATE TABLE IF NOT EXISTS timestamp_anchors (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    anchor_hash TEXT    NOT NULL,
    tsa_url     TEXT    NOT NULL,
    token_der   BLOB    NOT NULL,
    gen_time    TEXT    NOT NULL,
    created_at  TEXT    NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_timestamp_anchors_hash ON timestamp_anchors(anchor_hash);
CREATE TRIGGER IF NOT EXISTS timestamp_anchors_no_update
BEFORE UPDATE ON timestamp_anchors
BEGIN
    SELECT RAISE(ABORT, 'timestamp_anchors 是追加式记录表，禁止 UPDATE（WP-44）');
END;
CREATE TRIGGER IF NOT EXISTS timestamp_anchors_no_delete
BEFORE DELETE ON timestamp_anchors
BEGIN
    SELECT RAISE(ABORT, 'timestamp_anchors 是追加式记录表，禁止 DELETE（WP-44）');
END;
"#;

/// v59 → v60（WP-39 哈希覆盖范围调整 · 方向 a）：`conclusion_snapshots.hash_version` 列。
///
/// 背景：WP-05 整跑确定性核验（2026-10-05，3 次 × 390 行）证明 `matrix_rows` 的结构化结论
/// 字段（status 等）390/390 逐行一致，但 LLM 自由文本（reason）非逐字节可复现（3 行差异）。
/// 决策：哈希链只覆盖**结构化结论字段**，LLM 自由文本证据字段（reason/note/finding/
/// match_evidence/summary）移出哈希 —— 否则哈希链会把「随机措辞」固化成不可争辩的证据（R-I8）。
///
/// `hash_version` 记录每行快照用的哈希规则：1 = 全字段（v56 首发规则），2 = 剔除自由文本
/// （本迁移起的新规则）。存量行 DEFAULT 1（它们确实用 v1 规则算的），`verify_integrity`
/// 按行版本重算 —— 旧会话继续按 v1 校验（不出现一次性假红），新快照按 v2。
/// 只加列、不改任何既有行（R-I3 只增不改）；触发器禁 UPDATE/DELETE 不受影响。
pub const MIGRATION_V60: &str = r#"
ALTER TABLE conclusion_snapshots ADD COLUMN hash_version INTEGER NOT NULL DEFAULT 1;
"#;

// v57 → v58（UI 重设计 §5.3 阶段 D：对齐两阶段）：sessions.status CHECK 约束补充
// 'awaiting_confirm'（匹配完成待人工确认，非 running 也非终态）。
// 注意：本迁移**没有静态 SQL 常量** —— 列定义在 schema.rs 的 migrate() 里动态取自
// PRAGMA table_info(sessions)（v50 已加 llm_* 归因列，且从 v31 等旧版本直升时表上
// 还没有这些列，静态列清单两个方向都会错）。唯一静态部分是 status 的 CHECK 约束。

/// v2 迁移 SQL：多领域支持
pub const MIGRATION_V2: &str = r#"
CREATE TABLE IF NOT EXISTS domains (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    description TEXT,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS domain_suggestions (
    id              TEXT PRIMARY KEY,
    standard_id     TEXT NOT NULL REFERENCES standards(standard_id) ON DELETE CASCADE,
    suggested_domain TEXT NOT NULL,
    confidence      REAL,
    reasoning       TEXT,
    status          TEXT NOT NULL DEFAULT 'pending',
    created_at      TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_domain_suggestions_status ON domain_suggestions(status);
CREATE INDEX IF NOT EXISTS idx_domain_suggestions_std ON domain_suggestions(standard_id);
"#;

/// v3 迁移 SQL：TraceView 产物导入任务（后台任务 + 批级断点续跑）
pub const MIGRATION_V3: &str = r#"
CREATE TABLE IF NOT EXISTS import_jobs (
    job_id             TEXT PRIMARY KEY,
    kind               TEXT NOT NULL,
    source_path        TEXT NOT NULL,
    source_name        TEXT,
    status             TEXT NOT NULL DEFAULT 'queued',
    stage              TEXT,
    stage_detail       TEXT,
    total              INTEGER DEFAULT 0,
    done               INTEGER DEFAULT 0,
    dup_action         TEXT DEFAULT 'overwrite',
    error              TEXT,
    result_standard_id TEXT,
    scope_result       TEXT,
    created_at         TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at         TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS import_job_batches (
    job_id     TEXT NOT NULL REFERENCES import_jobs(job_id) ON DELETE CASCADE,
    batch_idx  INTEGER NOT NULL,
    status     TEXT NOT NULL DEFAULT 'pending',
    result     TEXT,
    error      TEXT,
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (job_id, batch_idx)
);

CREATE INDEX IF NOT EXISTS idx_import_jobs_status ON import_jobs(status);
"#;

/// v4 迁移 SQL：标准-领域多对多绑定（一个标准可绑定多个领域）
pub const MIGRATION_V4: &str = r#"
CREATE TABLE IF NOT EXISTS standard_domains (
    standard_id TEXT NOT NULL REFERENCES standards(standard_id) ON DELETE CASCADE,
    domain_id   TEXT NOT NULL REFERENCES domains(id) ON DELETE CASCADE,
    bound_at    TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (standard_id, domain_id)
);

CREATE INDEX IF NOT EXISTS idx_standard_domains_domain ON standard_domains(domain_id);

-- 回填：将 standards.domain_id 单值归属迁移到多对多绑定表
INSERT OR IGNORE INTO standard_domains (standard_id, domain_id)
SELECT standard_id, domain_id FROM standards WHERE domain_id IS NOT NULL;
"#;

/// v10 迁移 SQL：本体（Ontology）—— 动态概念树 + 属性定义 + 标准/报告本体标引
/// 概念树由 LLM 标引时动态生长（无预置种子），parent_id 表达上下级（电力←变压器←油浸式变压器）。
/// property_id 用空串 '' 作哨兵（表示该标引行是纯概念、无属性约束），避免 NULL 进复合主键。
pub const MIGRATION_V10: &str = r#"
CREATE TABLE IF NOT EXISTS ontology_concepts (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    aliases     TEXT,
    parent_id   TEXT REFERENCES ontology_concepts(id) ON DELETE SET NULL,
    kind        TEXT,
    source      TEXT,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_ontology_concepts_parent ON ontology_concepts(parent_id);
CREATE INDEX IF NOT EXISTS idx_ontology_concepts_name ON ontology_concepts(name);

CREATE TABLE IF NOT EXISTS ontology_properties (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    value_type  TEXT,
    "values"    TEXT,
    unit        TEXT,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS standard_ontology (
    standard_id    TEXT NOT NULL REFERENCES standards(standard_id) ON DELETE CASCADE,
    concept_id     TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
    property_id    TEXT NOT NULL DEFAULT '',
    property_value TEXT,
    PRIMARY KEY (standard_id, concept_id, property_id)
);

CREATE INDEX IF NOT EXISTS idx_standard_ontology_concept ON standard_ontology(concept_id);

CREATE TABLE IF NOT EXISTS report_ontology (
    report_id      TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
    concept_id     TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
    property_id    TEXT NOT NULL DEFAULT '',
    property_value TEXT,
    PRIMARY KEY (report_id, concept_id, property_id)
);

CREATE INDEX IF NOT EXISTS idx_report_ontology_concept ON report_ontology(concept_id);
"#;

/// v11 迁移 SQL：领域是相对抽象的分类概念（行业只是其中一种，如 电力/出版），与本体正交
/// - reports.domain_id：报告所属领域（供对齐时领域门控）
/// - 种子默认领域（电力/出版，行业类领域）
pub const MIGRATION_V11: &str = r#"
INSERT OR IGNORE INTO domains (id, name, description) VALUES
    ('d-power', '电力', '电力行业：输变电、发电、用电设备及试验'),
    ('d-publish', '出版', '出版行业：印刷、装订、纸张及印品质量');
"#;

/// v15 迁移 SQL：层级本体（章节一等公民 + 条款/检测项级标引 + 条款引用边）
/// - standard_chapters：章节一等公民，含独立适配范围（scope_source=declared 才参与章节级硬门控）
/// - chapter_ontology：章节主题概念（L3）
/// - clause_ontology：条款级标引（L4），relation: applies_to | constrains
/// - item_ontology：检测项级标引（L5），relation: measures
/// - clause_relations：条款引用边（L6，规则抽取 references；语义边 v2）
///
/// 注意：clauses 主键为 (standard_id, clause_id)，相关外键用复合引用。
pub const MIGRATION_V15: &str = r#"
CREATE TABLE IF NOT EXISTS standard_chapters (
    standard_id  TEXT NOT NULL REFERENCES standards(standard_id) ON DELETE CASCADE,
    chapter_id   TEXT NOT NULL,
    title        TEXT,
    scope        TEXT,
    scope_source TEXT NOT NULL DEFAULT 'inherited',
    is_testable  INTEGER DEFAULT 0,
    test_mode    TEXT DEFAULT 'clause',
    PRIMARY KEY (standard_id, chapter_id)
);

CREATE TABLE IF NOT EXISTS chapter_ontology (
    standard_id TEXT NOT NULL,
    chapter_id  TEXT NOT NULL,
    concept_id  TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
    PRIMARY KEY (standard_id, chapter_id, concept_id),
    FOREIGN KEY (standard_id, chapter_id) REFERENCES standard_chapters(standard_id, chapter_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_chapter_ontology_concept ON chapter_ontology(concept_id);

CREATE TABLE IF NOT EXISTS clause_ontology (
    standard_id    TEXT NOT NULL,
    clause_id      TEXT NOT NULL,
    concept_id     TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
    property_id    TEXT NOT NULL DEFAULT '',
    property_value TEXT,
    relation       TEXT NOT NULL DEFAULT 'applies_to',
    PRIMARY KEY (standard_id, clause_id, concept_id, property_id, relation),
    FOREIGN KEY (standard_id, clause_id) REFERENCES clauses(standard_id, clause_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_clause_ontology_concept ON clause_ontology(concept_id);

CREATE TABLE IF NOT EXISTS item_ontology (
    item_id        TEXT NOT NULL REFERENCES report_items(item_id) ON DELETE CASCADE,
    concept_id     TEXT NOT NULL REFERENCES ontology_concepts(id) ON DELETE CASCADE,
    property_id    TEXT NOT NULL DEFAULT '',
    property_value TEXT,
    relation       TEXT NOT NULL DEFAULT 'measures',
    PRIMARY KEY (item_id, concept_id, property_id, relation)
);
CREATE INDEX IF NOT EXISTS idx_item_ontology_concept ON item_ontology(concept_id);

CREATE TABLE IF NOT EXISTS clause_relations (
    standard_id    TEXT NOT NULL,
    from_clause_id TEXT NOT NULL,
    to_clause_id   TEXT NOT NULL,
    relation       TEXT NOT NULL DEFAULT 'references',
    PRIMARY KEY (standard_id, from_clause_id, to_clause_id, relation),
    FOREIGN KEY (standard_id, from_clause_id) REFERENCES clauses(standard_id, clause_id) ON DELETE CASCADE,
    FOREIGN KEY (standard_id, to_clause_id) REFERENCES clauses(standard_id, clause_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_clause_relations_to ON clause_relations(to_clause_id);
"#;

/// v17 迁移 SQL：sessions.status CHECK 约束（状态机：running/completed/failed/cancelled）
/// SQLite 不支持 ALTER TABLE ADD CONSTRAINT，用标准「重建表」流程：
/// 建新表 → 拷贝数据（历史非法状态归一化为 failed，保证可恢复）→ 删旧表 → 改名 → 重建索引。
/// 注意：session_standards 外键引用 sessions，重建期间需临时关闭 foreign_keys
/// （PRAGMA foreign_keys 不能在事务内切换，故 pragma 由 migrate() 在事务外执行）。
pub const MIGRATION_V17: &str = r#"
BEGIN;
CREATE TABLE sessions_v17 (
    alignment_id    TEXT PRIMARY KEY,
    report_id       TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    engine_version  TEXT,
    status          TEXT DEFAULT 'running' CHECK (status IN ('running','completed','failed','cancelled')),
    operator        TEXT,
    summary         TEXT
);
INSERT INTO sessions_v17 (alignment_id, report_id, created_at, engine_version, status, operator, summary)
SELECT alignment_id, report_id, created_at, engine_version,
       CASE WHEN status IN ('running','completed','failed','cancelled') THEN status ELSE 'failed' END,
       operator, summary
FROM sessions;
DROP TABLE sessions;
ALTER TABLE sessions_v17 RENAME TO sessions;
CREATE INDEX IF NOT EXISTS idx_sessions_report ON sessions(report_id);
CREATE INDEX IF NOT EXISTS idx_sessions_status ON sessions(status);
COMMIT;
"#;

/// v31 迁移 SQL：sessions.status CHECK 约束补充 'degraded'（质量降级态）
/// 背景：前端质量门控（映射率 < 10%）会把会话终态标记为 degraded，
/// 但 v17 重建的 CHECK 约束只允许 running/completed/failed/cancelled，
/// 导致降级会话持久化时 save_session 违反 CHECK → persistPipelineResult 抛错
/// → 整个会话被标记 failed 且无任何数据落库（sessions/matrix_rows 全空）。
/// 沿用 v17「重建表」流程（SQLite 不支持 ALTER TABLE ADD CONSTRAINT）；
/// 历史行均满足旧约束（旧 ⊂ 新），直接拷贝无需归一化。
pub const MIGRATION_V31: &str = r#"
BEGIN;
CREATE TABLE sessions_v31 (
    alignment_id    TEXT PRIMARY KEY,
    report_id       TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    engine_version  TEXT,
    status          TEXT DEFAULT 'running' CHECK (status IN ('running','completed','failed','cancelled','degraded')),
    operator        TEXT,
    summary         TEXT
);
INSERT INTO sessions_v31 (alignment_id, report_id, created_at, engine_version, status, operator, summary)
SELECT alignment_id, report_id, created_at, engine_version, status, operator, summary
FROM sessions;
DROP TABLE sessions;
ALTER TABLE sessions_v31 RENAME TO sessions;
CREATE INDEX IF NOT EXISTS idx_sessions_report ON sessions(report_id);
CREATE INDEX IF NOT EXISTS idx_sessions_status ON sessions(status);
COMMIT;
"#;

/// v37 迁移 SQL：域跨指标逻辑规则模板（P3 跨指标逻辑校验）
/// - domain_logic_rules：每个域可配置多条跨指标逻辑规则
/// - check_type: ratio_consistency（比值一致性）/ inequality（不等式）/ balance（平衡度）
/// - check_config: JSON，定义具体校验参数
pub const MIGRATION_V37: &str = r#"
CREATE TABLE IF NOT EXISTS domain_logic_rules (
    id            TEXT PRIMARY KEY,
    domain_id     TEXT NOT NULL,
    rule_name     TEXT NOT NULL,
    description   TEXT,
    check_type    TEXT NOT NULL CHECK (check_type IN ('ratio_consistency','inequality','balance')),
    check_config  TEXT NOT NULL,
    severity      TEXT NOT NULL DEFAULT 'block',
    source        TEXT,
    enabled       INTEGER NOT NULL DEFAULT 1,
    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_domain_logic_rules_domain ON domain_logic_rules(domain_id);
"#;

/// v37 种子数据（需 domains 表存在，在 migrate 中条件执行）
pub const MIGRATION_V37_SEED: &str = r#"
INSERT OR IGNORE INTO domain_logic_rules (id, domain_id, rule_name, description, check_type, check_config, severity, source) VALUES
    ('dlr-power-absorption-consistency', 'd-power', '吸收比一致性',
     '报告中的吸收比应等于 R60s/R15s 的计算值（容差±0.05）',
     'ratio_consistency',
     '{"item_pattern":"*绝缘*","numerator_param":"绝缘电阻(60s)","denominator_param":"绝缘电阻(15s)","ratio_param":"吸收比R60s/R15s","tolerance":0.05}',
     'block', 'GB 50150-2016 §19.0.2（吸收比定义）'),
    ('dlr-power-absorption-min', 'd-power', '吸收比物理下限',
     '健康绝缘 R60s≥R15s，吸收比应≥1.0',
     'inequality',
     '{"item_pattern":"*绝缘*","param":"吸收比R60s/R15s","operator":">=","threshold":1.0}',
     'block', 'GB 50150-2016 §19.0.2（绝缘特性）'),
    ('dlr-power-dc-resistance-balance', 'd-power', '直流电阻三相平衡',
     '同分接位置三相直流电阻偏差不应超过2%',
     'balance',
     '{"item_pattern":"*直流电阻*","group_by":"phase","threshold_pct":2.0}',
     'block', 'GB 50150-2016 §8.0.1（三相平衡度）');
"#;

/// v49 迁移 SQL：session_standards.standard_id 外键补 ON DELETE CASCADE
/// 背景：该 FK 原为 NO ACTION（默认），删除被会话引用的标准会 FK 报错，
/// 历史上靠 delete_standard 手动清理 + 标准导入改真 upsert 规避。
/// 补 CASCADE 后删除标准自动清理会话引用，与 alignment_id 端对称。
/// SQLite 不支持 ALTER 外键，沿用 v17/v31「重建表」流程；
/// 拷贝时顺带清理孤儿行（引用已不存在的标准/会话），使新约束真正可执行。
pub const MIGRATION_V49: &str = r#"
BEGIN;
CREATE TABLE session_standards_v49 (
    alignment_id    TEXT NOT NULL REFERENCES sessions(alignment_id) ON DELETE CASCADE,
    standard_id     TEXT NOT NULL REFERENCES standards(standard_id) ON DELETE CASCADE,
    PRIMARY KEY (alignment_id, standard_id)
);
INSERT INTO session_standards_v49 (alignment_id, standard_id)
SELECT alignment_id, standard_id FROM session_standards
WHERE alignment_id IN (SELECT alignment_id FROM sessions)
  AND standard_id IN (SELECT standard_id FROM standards);
DROP TABLE session_standards;
ALTER TABLE session_standards_v49 RENAME TO session_standards;
COMMIT;
"#;
