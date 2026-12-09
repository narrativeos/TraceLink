# 本体治理设计（M4）

> 定位：M4 本体治理专项设计——提升本体质量（横向关系密度 + 可追溯 + 版本 + 质量度量），从而提升对齐上限（concept 路）。
> 状态：部分过期（2026-09-17 M4 专项 · P0② 置信度/来源 + P1 覆盖度/版本/对称性已落地）· 最后校验：2026-09-24 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 已知偏差：横向关系建议与批量挖掘仍未实现，连带 A6（本体关系稀疏 ⇒ concept 路上限受限），工单见 `REMEDIATION_PLAN.md` WP-20。
> **WP-09b 更正（2026-09-24，覆盖本文中所有 `plan.js` 指针）**：本体规划**前端那份实现已删除** —— `src/ontology/plan.js` 现在只剩 `conceptId` / `propertyId` 两个 id 派生函数（供「本体管理」弹窗手工建条目时用，与 Rust `derive_id` 逐字符一致，口径由 `tests/fixtures/plan_ontology.json` 的 ids 段钉住）。规划的唯一实现是 `src-tauri/src/import/scope.rs::plan_ontology`，前端经命令 `plan_scope_ontology` 调用它。故下文 §1.1 表格里的「`planOntology`（plan.js）」、§1.2 第 1 条与 §4 修复表里的 plan.js 行号，**读作同名的 Rust 函数**（`resolveOrPlaceholder` → `scope.rs:1040` `resolve_or_placeholder`）；这些条目记的是 2026-09-17 的 as-is 与当时的修复，事实仍成立，只是落点搬了。
> 依据：2026-09-17 代码盘点（`ontology.js` / `plan.js` / `ingest.js` / `coverage.js` + `db/ontology.rs` + `scope.rs` / `report_ingest.rs`）
> 配套：`BEST_PRACTICES_REVIEW.md` §11（本体 gap）· `DEVELOPMENT_PLAN.md`（M4）· `ALIGNMENT_DESIGN.md`（M5，本体锚定）

## 1. 现状（代码事实）

### 1.1 横向关系（`concept_relations`）产生路径

| 来源         | 路径                                                                                                | 现状                      |
| ------------ | --------------------------------------------------------------------------------------------------- | ------------------------- |
| 标准侧 scope | `scope.rs` → `planOntology`（plan.js）→ `saveConceptRelations`                                      | ✅ 有                     |
| 报告侧 scope | `report_ingest.rs` → `registerReportOntology`（ingest.js）→ `planOntology` → `saveConceptRelations` | ✅ 有（与标准侧**对称**） |
| 复核沉淀     | `save_review_feedback`（ontology.rs）→ `review_concept_links`（带 scope + confidence）              | ✅ 有                     |

> **修正**：报告侧**也**提取 + 保存 relations（`report_ingest.rs` 有 from/to 概念名，`registerReportOntology` 调 `saveConceptRelations`），与标准侧对称——**非**"只 measures 边"。`BEST_PRACTICES_REVIEW.md` §11 的"报告侧不对称"表述不准确，已修正。

### 1.2 关键限制（代码事实，🔍 已对照源码确认）

1. **plan.js 关系丢失**（🔍 `src/ontology/plan.js:122`）：`from`/`to` 概念必须已在 index 中（`existingConcepts` 或本次 `scope.concepts`），**一端缺失即丢弃**（`if (fromConcept && toConcept && …)` 不满足则不 push）——LLM 提取的关系若引用 scope.concepts 之外的概念，静默丢失
2. **关系无置信度**（✅ **已解决**，v38 迁移）：`concept_relations` 已加 `confidence` + `source` 列（`db/ontology.rs:519` `ConceptRelation` 含 confidence/source；`schema.rs` v38 迁移）——LLM 提取(0.7) / 复核(0.9) / 手动(1.0) 三源区分
3. **覆盖度不含关系**（✅ **部分解决**，M4 P1）：`coverage.js` 已加 `relationDensity`（关系密度 + 孤立概念）+ `orphanRelations`（孤立关系检测）；对称性度量待做（需 source-side 追踪）
4. **无版本管理**：`ontology_concepts` 无 version 字段，本体演进无追踪
5. **孤儿检测不完整**（🔍 `src/ontology/coverage.js:58` `orphanConceptIds`）：只测"无标引引用的概念"，不测"孤立关系"（关系一端概念被删）

### 1.3 冷启动限制（`ARCHITECTURE.md` §4）

- 新标准/报告时横向关系稀疏（scope 文本未必体现 + 复核沉淀为空）
- concept 路主要靠**祖先/equal 关系**（依赖概念对齐质量）+ 语义 fallback（`conceptSemanticScore` 封顶 0.4）

## 2. 最佳实践（本体 / 知识图谱治理）

1. **关系密度**：横向关系（part_of/measures/related_to）足够密，冷启动不弱
2. **多源贡献**：scope 提取 + 复核沉淀 + 对齐建议 + 批量挖掘
3. **可追溯**：每条关系有来源（llm/manual/review）+ 置信度
4. **版本管理**：本体演进可追踪（谁/何时/为何）
5. **质量度量**：覆盖度（概念 + 关系）+ 孤儿/孤立检测 + 对称性
6. **可扩展**：手动维护 + 批量导入 + 自动建议（人工确认）

---

## 3. 设计

### 3.1 横向关系扩展（提升密度）

**① 修复 plan.js 关系丢失**（P0）✅ 已完成：

- 现状：`from`/`to` 概念不在 index → 丢弃
- 改：一端缺失时**创建占位概念**（`source=llm`，待人工确认），关系保留——不静默丢失
- 影响：`planOntology` 纯函数，可单测
- ✅ 实现：`resolveOrPlaceholder`（🔍 `src/ontology/plan.js:120`）——缺失端建占位概念（id 从 name 派生、`source=llm`）进 `toUpsert`；自环 / 非法类型 / 空端点名仍丢弃。单测 `tests/test-concept-relations.mjs`（34 断言全过）

**② 关系置信度 + 来源**（P0）✅ 已完成：

- `concept_relations` 加 `confidence`（0-1）+ `source`（llm/manual/review）列（v38 迁移）
- 默认值：LLM 提取 = 0.7 / 复核确认 = 0.9 / 手动 = 1.0
- 与 `review_concept_links` 的 confidence 口径对齐
- ✅ 实现：v38 迁移（`schema.rs`）加列；`ConceptRelation` struct 加字段（serde default 向后兼容）；`plan.js` LLM 关系带 0.7/llm、`OntologyManageDialog` 手动关系带 1.0/manual。Rust `test_concept_relations` + 前端 `concept-relations` 单测覆盖

**③ 对齐侧自动建议**（P2）：

- 对齐时发现的语义相近概念对（`conceptSemanticScore` 高但无关系边）→ 生成**关系建议**
- 人工确认 → 沉淀为 `concept_relations`（source=review, confidence=0.9）
- 不自动建边（保守，避免污染本体）

**④ 批量关系挖掘**（P2）：

- 基于 embedding 相似度，批量发现候选关系（相似度 > 阈值）
- 生成候选清单，人工批量确认
- 依赖 M6（embedding 单实现）稳定后

### 3.2 对称性（报告侧）

- 现状：报告侧**已**提取 + 保存 relations（对称，§1.1）
- 强化：报告侧 scope 提取 prompt 强化 relations 提取（与标准侧 `scope.rs` 的 relations schema 一致）
- 度量：对称性指标（标准侧 vs 报告侧关系贡献比，§3.4）

### 3.3 版本管理（✅ 已落地，v39 迁移）

- ✅ `ontology_concepts` / `concept_relations` 加 `version` + `updated_at`（v39 迁移；upsert 改 ON CONFLICT 保留 created_at，**仅实质变更时 version+1**，幂等重导入不增噪）
- ✅ 变更溯源：`ontology_provenance` 表（谁/何时/变更内容；actor=source，snapshot=JSON 快照；create/update/delete 三类动作）
- ✅ 概念 id 仍从 name 确定性派生（`conceptId(name)`，跨标准一致），version 只追踪演进
- 🔍 `db/ontology.rs` `upsert_ontology_concepts_impl` / `delete_ontology_concept_impl` / `list_ontology_provenance_impl`；前端 `db.listOntologyProvenance`

### 3.4 质量度量（覆盖度治理）

扩展 `coverage.js`（纯函数，可单测）：

- **概念覆盖度**（已有）：标引率 + 未标引条款 + 未覆盖概念
- **关系密度**（✅ 已落地）：`relationDensity`——每概念横向关系数（perConcept）+ 全局关系数 + 孤立概念（isolatedConcepts）
- **孤立关系检测**（✅ 已落地）：`orphanRelations`——关系一端概念不存在（数据一致性）
- **对称性度量**（✅ 已落地）：`sideContribution`——标准侧 vs 报告侧关系贡献比（v40 迁移加 `source_side` 列追踪领域侧 standard/report/manual，区别于 `source` 来源 llm/manual/review）

输出：✅ 已落地——`OntologyManageDialog` 顶部健康度条（概念/关系/密度 + 孤立概念/关系告警）。

---

## 4. 工作量评估

| 项                                                   | 规模 | 工作量 | 优先级 |
| ---------------------------------------------------- | ---- | ------ | ------ |
| 修复 plan.js 关系丢失（占位概念）                    | 小   | 1 天   | P0     |
| 关系置信度 + source 列（含新迁移）                   | 中   | 1-2 天 | P0     |
| 覆盖度扩展（关系密度 + 孤立检测 + 对称性）           | 中   | 2 天   | P0     |
| ✅ 版本管理（version + ontology_provenance，含迁移） | 中   | 2-3 天 | P1     |
| 报告侧 prompt 强化（relations 提取）                 | 小   | 0.5 天 | P1     |
| 对齐侧自动建议（含 UI 确认）                         | 大   | 3-5 天 | P2     |
| 批量关系挖掘（含 embedding 批处理）                  | 大   | 3-5 天 | P2     |

**小计**：

- **P0**（M5 前置）：4-5 天
- **P1**（治理基础）：2.5-3.5 天
- **P2**（持续优化）：6-10 天
- **全做**：12-19 天

> 工作量基于代码盘点估算（纯函数改动小、含迁移的中、含 UI/embedding 的大），实际以实施为准。

## 5. 优先级（M4 内部）

- **P0（M5 前置，先做）**：修复关系丢失 + 置信度列 + 覆盖度扩展——**直接提升 concept 路质量**，成本低
- **P1**：版本管理 + 报告侧 prompt——治理基础
- **P2**：自动建议 + 批量挖掘——持续优化，**可后置到 M5 之后**（不阻塞对齐）

## 6. 与 M5（对齐）的关系

- **M4 P0 是 M5 的前置**：concept 路质量（关系密度 + 置信度）决定对齐上限（`ALIGNMENT_DESIGN.md` §4 本体锚定）
- **M4 P2 可后置**：自动建议 + 批量挖掘是对齐后的持续优化，不阻塞 M5
- 建议：**M4 P0 与 M2/M3 并行**（本体侧 vs 导入侧，文件无交集），M5 前完成

## 7. 验收标准

- **关系丢失修复**：构造 from/to 一端缺失的关系 → 创建占位概念（不丢弃），`planOntology` 单测覆盖
- **置信度**：`concept_relations` 有 `confidence` + `source` 列，LLM/复核/手动三源区分
- **覆盖度**：关系密度 + 孤立关系检测 + 对称性度量（`coverage.js` 单测）
- **版本**：概念/关系变更可追踪（`ontology_provenance`）
- **对称性**：报告侧 relations 提取与标准侧一致（prompt 对齐）

## 8. 范围外

- **本体合并（概念去重）**：现状"不合并概念"是有意设计（`review_provenance` 溯源，避免"主变"被永久焊死到"主变压器"），不在 M4 范围
- **本体学习（自动构建概念树）**：大工程（需 ML），不在 M4 范围
- **跨领域本体**：换领域换本体数据（`ontology.js` 设计原则），不在 M4 范围
