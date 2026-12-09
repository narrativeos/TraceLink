# TraceLink 模块最佳实践审视

> 定位：**跨模块最佳实践审视**——对每个模块对照业界最佳实践，评估符合度 + gap + 演进方向。
> 状态：归档（首轮跨模块最佳实践审视，描述重构 P5 后端化之前的世界）· 最后校验：2026-09-24 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 已知偏差：文中「前端 `llm/` 承担计算」的判定已失效（对齐/验证迁至 `src-tauri/src/alignment/`）；gap 的现行清单与优先级以 `REMEDIATION_PLAN.md` §2 为准。
> 方法：每个模块按「职责 → 最佳实践 → 现状符合度（✅/⚠️/❌）→ 演进」审视。
> 配套：现状字段级 `ARCHITECTURE.md` · 路线图 `REFACTORING_PLAN.md` · 各模块专项设计（见 §0 映射）
> 依据：2026-09-17 代码盘点（`ARCHITECTURE.md` §1-§11 + `src/` / `src-tauri/src/` 目录结构）
> 核实：关键 gap 主张已逐条对照源码确认（标注 `🔍 file:line`），非推测

## 0. 总览（成熟度矩阵）

| 模块                    | 符合度 | 主要 gap                                                                               | 演进 / 路线图                                                             |
| ----------------------- | ------ | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| 整体分层 / 前后端分工   | ⚠️     | embedding 双实现；对齐在前端（关窗中断）                                               | P4 / P5                                                                   |
| 标准导入流水线          | ⚠️     | 阶段顺序；scope/applies_to 碎片化                                                      | P4b                                                                       |
| 报告导入流水线          | ⚠️     | 待检项提取（LLM 文本流 + 表格注入）                                                    | P4b                                                                       |
| 对齐流水线              | ⚠️     | 见 `ALIGNMENT_DESIGN.md`                                                               | P6                                                                        |
| 范围适配                | ⚠️     | 碎片化；双路并行；条款级本体缺位；硬编码词表                                           | P4c                                                                       |
| **预检门禁**            | ✅     | 基本符合（确定性 JDM + 溯源 + 可配置）                                                 | 规则版本管理（可选）                                                      |
| **规则引擎 Zen/JDM**    | ✅     | 基本符合（决策表 + 保守原则 + 单位归一）                                               | 规则测试覆盖（可选）                                                      |
| 断点续跑                | ❌     | 两套独立系统；死代码；粒度粗                                                           | 统一检查点机制                                                            |
| **人工复核闭环**        | ✅     | 基本符合（反馈闭环 + 溯源 + 不污染当前）                                               | 反馈效果度量（可选）                                                      |
| 数据模型                | ⚠️     | 迁移频繁（v37）；表多（30+）                                                           | schema 稳定化                                                             |
| 本体（ontology）        | ⚠️     | 横向关系稀疏（冷启动）；~~关系无置信度~~（✅ M4 P0 ②）；~~无版本管理~~（✅ M4 P1 v39） | 本体治理（`ONTOLOGY_GOVERNANCE_DESIGN.md`，P0 ①② + P1 覆盖度/版本已落地） |
| 前端（src/）            | ⚠️     | `llm/` 职责混杂；`utils/` 大（20+ 文件）                                               | P3 前端重组                                                               |
| Rust 后端（src-tauri/） | ⚠️     | `import/` 大（14 文件）                                                                | P2 Rust 重组                                                              |

> 图例：✅ 高度符合 · ⚠️ 部分符合（有明确 gap）· ❌ 差距大（需重设计）

---

## 1. 整体分层 / 前后端分工

**职责**：UI / 状态 / 对齐引擎 / 领域知识 / 持久化 / Rust 后端六层；前后端按「确定性 vs 非确定性」分工。

**最佳实践**：

- 关注点分离：确定性逻辑（规则/预检/导入）与非确定性逻辑（LLM 对齐）分置
- 单一实现：同一能力不重复实现
- 明确契约：跨边界仅 command / event
- 可测试性：核心逻辑可独立测试

**现状符合度**：

- ✅ 确定性（规则/预检/导入）在 Rust，非确定性（LLM 对齐）在前端——分工合理
- ✅ 领域知识（`ontology/`）纯函数（零 LLM/DB）——可独立测试
- ✅ 交接契约清晰（`persistence/db.js` 唯一入口 + `import://progress` 事件）
- ⚠️ **embedding 双实现**（🔍 前端 `src/llm/embeddings.js` fetch 直连 + Rust `import/scope.rs:372` `ensure_concept_embeddings`）——违反单一实现
- ⚠️ **对齐在前端**（关窗中断）——非确定性编排在前端是权衡
- ⚠️ 状态层（`data/` 内存注册表）易失——与持久化分离

**演进**：P4（embedding 单实现）· P5（对齐后台化，可选）

---

## 2. 标准导入流水线

**职责**：标准 PDF → 结构化（10 阶段：meta/toc/scope/annotate/chapter_onto/clause_onto/embedding/finalize）→ 入库。

**最佳实践**：

- 流水线编排：DAG，依赖清晰
- 每阶段幂等 + 检查点
- 结构化输出：schema 校验 + 重试 + 兜底
- 确定性优先：能规则确定的不用 LLM
- 单一事实来源：同一数据不多处提取

**现状符合度**：

- ✅ 阶段级/批级检查点（`import_jobs` / `import_job_batches`）
- ✅ LLM 提取 validate + 重试 ≤1 + finalize 兜底默认值
- ⚠️ **阶段顺序**：table 标准化应在 items 提取前（现状相反）
- ⚠️ **碎片化**：scope（scope_text/scope/scope_note）与 applies_to 在不同阶段、不同 schema 提取，互不关联

**演进**：P4b（导入重排 + 统一提取 schema）· 详见 `IMPORT_PIPELINE_DESIGN.md`

---

## 3. 报告导入流水线

**职责**：报告 PDF → 结构化（含表格提取与标准化）→ 入库。

**最佳实践**：

- 表格结构化：行列角色识别（row_per_item / item_with_dims / merged_item）
- 数据归一：单位 / 维度归一
- 确定性优先：结构化表格驱动，LLM 兜底

**现状符合度**：

- ⚠️ **待检项提取**：LLM 从文本流提取 + 事后表格注入（`section_ref` 模糊匹配脆弱）
- ⚠️ `measured_values` 与源表格可能不一致

**演进**：P4b（待检项结构化：结构化表格驱动 + LLM 降级为列角色标注/非表格兜底）· 详见 `IMPORT_PIPELINE_DESIGN.md` §5.5

---

## 4. 对齐流水线

**职责**：报告↔标准对齐（matching + verification）。

**最佳实践**：先归一再对齐 · 本体锚定 · 确定性优先 LLM 兜底 · 多信号融合置信度 · 溯源 · 人机协同。

**现状符合度**：⚠️ 三路独立并集（单路缺失不崩溃性差）· LLM 是默认非兜底 · 溯源不完整。

**演进**：P6 · **详见 `ALIGNMENT_DESIGN.md`**（本文档不重复）

---

## 5. 范围适配

**职责**：「本标准/章/条款是否适用于该报告」的三级统一机制。

**最佳实践**：

- 统一数据模型（三级 × 四要素）
- 本体锚定（不用硬编码词表）
- 确定性优先（规则判定 → LLM 复核）

**现状符合度**：

- ⚠️ **碎片化提取**：scope 与 applies_to 未整合；章节级 applies_to 缺失靠运行时推导
- ⚠️ **双路并行**：本体门控 vs 硬编码 scope_metadata；概念维度 vs 设备词维度
- ⚠️ **条款级本体缺位**：适用性判定纯字符串匹配，clause_ontology 未用于判定
- ⚠️ **硬编码词表 = 穷人版本体**（EXCLUDABLE_EQUIPMENT / EQUIPMENT_GROUPS / parseVoltageRange）

**演进**：P4c（统一提取 schema + 统一适配判定 + 硬编码路径退役）· 详见 `SCOPE_ADAPTATION_DESIGN.md`

---

## 6. 预检门禁 ✅

**职责**：报告进入条款对齐**之前**的规则前置层（独立旁路，block 只拦「发起对齐」）。

**最佳实践**：

- 规则引擎（决策表）
- 确定性（不用 LLM）
- 可配置（规则启停）
- 溯源（审计依据）

**现状符合度**：

- ✅ **代码提特征 → JDM 决策表**（确定性，8 规则，worst 模式）
- ✅ **溯源**（`source` 列：标准号+章节号+条款号）
- ✅ **可配置**（`disabled_rules` 来自 settings）
- ✅ **三态处置**（block/warn/mark）+ 单条 status（pass/warn/block/pending）
- ✅ 与对齐判定层同构（代码提特征 → JDM 定处置）

**评估**：**高度符合最佳实践**——TraceLink 做得最好的模块之一。

**演进**：基本无需大改。可选：规则版本管理（JDM 内嵌常量随代码走，可考虑版本化以便审计追溯）。

---

## 7. 规则引擎 Zen/JDM ✅

**职责**：检验判定（§4 执行阶段）与预检门禁（§6）共用的规则内核（Zen Engine + JDM 决策表）。

**最佳实践**：

- 决策表（JDM，hitPolicy）
- 确定性
- 保守原则（无法判定 → pending，绝不硬判）
- 单位归一
- 最差原则（多候选取最严重）

**现状符合度**：

- ✅ **JDM 决策表**（inputNode → decisionTableNode → outputNode，hitPolicy=first）
- ✅ **保守原则**（unit_ok=false / val=null / missing>0 → pending）
- ✅ **单位归一**（`unit.rs`，移植 tableNorm.js UNIT_TABLE，兼容 μ 两种 Unicode 变体）
- ✅ **最差原则选行**（fail 优先；多 fail 取超最多；非 fail 取最贴近限值）
- ✅ **执行器分层**（zen / legacy code / LLM）+ 灰度开关（dual/zen/legacy）
- ✅ 特征预计算（`features.rs`，ZEN 表达式只做「特征值 vs 限值」）

**评估**：**高度符合最佳实践**——设计原则清晰（保守、确定性、可灰度）。

**演进**：基本无需大改。可选：规则测试覆盖（JDM 决策表的边界用例回归）。

---

## 8. 断点续跑 ❌

**职责**：导入 / 对齐中断后恢复。

**最佳实践**：

- 单一检查点机制（不两套）
- 幂等恢复
- 细粒度（节点级，非流水线级）
- 无死代码

**现状符合度**：

- ❌ **两套独立系统**（A 导入 Rust 阶段级/批级 · B 对齐前端状态）——互不相通，违反单一机制
- ⚠️ **粒度粗**：对齐检查点是**流水线状态级**（标准级/章节级/阶段级），非图节点级——图一次性跑完（`.compile()` 无 checkpointer）
- ❌ **死代码**：`TauriSqliteSaver`（checkpointSaver.js）实现了 LangGraph 接口但**未接线**（重构 P1 删除）
- ⚠️ 取消协作式（`cancelToken.throwIfCancelled()` 只在批次/章节/阶段边界生效，不打断进行中的 LLM 调用）——可接受但需注意
- ⚠️ 检查点信任判定复杂（增量/旧式/中途三态，中途需清空下游产物重跑）

**演进**：

1. **统一检查点机制**（A/B 合一，单一 checkpoint 协议）
2. **清理死代码**（`TauriSqliteSaver` 未接线，P1 已删则确认）
3. **细粒度**（若 P5 对齐后台化，则图节点级 checkpointer 自然引入）

> 注：两套系统的根因是「导入在 Rust、对齐在前端」的分层（§1）。若 P5 对齐后台化落地，两套系统可自然统一。

---

## 9. 人工复核闭环 ✅

**职责**：AI 初审 → 人工复核（确认/驳回）→ 反馈反哺系统。

**最佳实践**：

- human-in-the-loop
- 反馈闭环（反哺系统，越用越准）
- 溯源
- 不污染当前会话（只影响下次）

**现状符合度**：

- ✅ **反馈闭环**：确认 → 沉淀概念边（`review_concept_links`）/ 补标引（item_onto/clause_onto）；驳回 → 负例（`review_negatives`）
- ✅ **反哺下次**：prefilter 中概念边并入 + 负例排除（只影响「下一次」对齐，不回改当前会话）
- ✅ **溯源**：概念边带 scope（standard_id 或 global）
- ✅ **best-effort**：沉淀失败不阻断复核主流程

**评估**：**符合最佳实践**——闭环设计完整（确认/驳回 → 沉淀 → 反哺）。

**演进**：基本无需大改。可选：**反馈效果度量**（沉淀后召回/精度是否提升，量化闭环价值）。

---

## 10. 数据模型

**职责**：表 → 写入方 → 读取方（schema v37，30+ 表）。

**最佳实践**：

- 单一事实来源
- 清晰读写分离
- 迁移管理（只增不改）
- schema 稳定性（迁移频率可控）

**现状符合度**：

- ✅ **迁移链只增不改**（v1–v37，重构红线 I2）
- ✅ **清晰的表 → 写入方 → 读取方**（`ARCHITECTURE.md` §11）
- ⚠️ **迁移频繁**：v37（37 次迁移）——schema 仍在快速演进
- ⚠️ **复杂度高**：30+ 表，跨导入/对齐/预检/复核多域

**演进**：

1. **schema 稳定化**：功能收敛后减少迁移频率（当前处于快速迭代期，可接受）
2. **数据流文档**：§11 已有，保持更新
3. 可选：按域分 schema（导入域/对齐域/预检域/复核域），降低耦合

---

## 11. 本体（ontology）⚠️

**职责**：概念树（parentId 层级）+ 属性 + 关系边——对齐/范围适配的**语义锚点**。

**最佳实践**：

- 本体/知识图谱：概念层级（is-a）+ 关系（part_of/measures/related_to）
- 版本管理
- 可扩展（新概念/关系）
- 对称性（报告侧也贡献关系）
- 质量治理（覆盖度/一致性）

**现状符合度**：

- ✅ 概念树（parentId 层级）+ 属性 + 关系边
- ✅ **纯函数**（`ontology/` 零 LLM/DB，可独立测试）
- ⚠️ **横向关系稀疏**（冷启动）：scope 提取依赖 LLM（范围文本未必体现）+ ~~`plan.js` 关系一端缺失即丢弃~~（✅ **M4 P0 已修**：`resolveOrPlaceholder` 缺失端建占位概念保留关系，🔍 落点已随 WP-09b 迁至 `src-tauri/src/import/scope.rs:1040` `resolve_or_placeholder` —— 前端那份规划器已删除，全仓只剩 Rust 一处）+ 复核沉淀为空（`ALIGNMENT_AUDIT.md` 根因之一）
- ✅ **关系无置信度**（已解决，v38 迁移）：`concept_relations` 已加 confidence/source 列（`db/ontology.rs:519` `ConceptRelation` 含 confidence/source）——LLM 提取(0.7) / 复核(0.9) / 手动(1.0) 三源区分
- ✅ **版本管理**（已落地，v39 迁移）：`ontology_concepts`/`concept_relations` 加 version + updated_at + `ontology_provenance` 溯源表（create/update/delete，actor=source，JSON 快照）
- ✅ **覆盖度含关系**（已落地）：`coverage.js` 加 `relationDensity`（密度+孤立概念）+ `orphanRelations`（孤立关系）+ `sideContribution`（对称性度量）

> 注：报告侧**可**对称提取 + 保存 relations（`registerReportOntology` + `sessionRepo` 传 relations），`source_side` 列（v40）追踪领域侧贡献，`sideContribution` 度量标准侧 vs 报告侧对称性。

**演进**（详见 `ONTOLOGY_GOVERNANCE_DESIGN.md`）：

1. **修复关系丢失**：一端缺失时建占位概念（不丢弃）。原在 `plan.js`，**该前端副本已随 WP-09b 删除**，唯一实现在 Rust `import/scope.rs`
2. **关系置信度 + 来源**：✅ **已落地**（v38 迁移）——`concept_relations` 加 confidence/source 列，LLM(0.7)/复核(0.9)/手动(1.0) 三源区分
3. **覆盖度扩展**：✅ **已落地**——关系密度（`relationDensity`）+ 孤立关系检测（`orphanRelations`）+ 对称性度量（`sideContribution` + v40 `source_side`）
4. **版本管理**：✅ **已落地**（v39 迁移）——version + updated_at + `ontology_provenance` 溯源；⏳ 对齐侧自动建议 + 批量关系挖掘
5. 与 P6（对齐最佳实践）协同：本体锚定是对齐的第一信号，本体质量决定对齐上限

---

## 12. 前端（src/）⚠️

**职责**：UI 组件 + 对齐引擎编排 + 领域知识 + 持久化封装。

**最佳实践**：

- 组件化
- 状态管理（单一数据源）
- 关注点分离（目录职责清晰）
- 可测试

**现状符合度**：

- ✅ 组件化（`components/`，含 import/ 子目录）
- ⚠️ **`llm/` 职责混杂**：对齐引擎 + 编排（alignmentLifecycle/pipeline）+ 配置（settings）+ hooks（useCostStats/useSessionResume）+ 业务（checkPlan/scopeVerdict）混在一处（20+ 文件）
- ⚠️ **`utils/` 过大**：20+ 文件（applicability/candidateSet/chapterGate/conceptCandidates/tableCheck/tableNorm...），职责跨对齐/表格/元数据
  〔WP-08 更新：本条写于盘点时；其中 `applicability` / `chapterGate` 属生产零调用，已退役。文件数与归属现由 `tests/test-reachability.mjs` + `scripts/doc-facts.mjs` 执法，不再靠本表〕
- ⚠️ 状态层（`data/` 内存注册表）易失

**演进**：P3 前端重组（`llm/` 按职责拆分：引擎/编排/配置/hooks；`utils/` 按域归组：对齐/表格/元数据）

---

## 13. Rust 后端（src-tauri/）⚠️

**职责**：数据存取（db/）+ 导入流水线（import/）+ 规则引擎（rules/）+ 预检（preflight.rs）。

**最佳实践**：

- 模块化（职责清晰）
- 错误处理（统一错误类型）
- 测试
- 并发安全

**现状符合度**：

- ✅ 模块化（db/import/rules/preflight 四域）
- ✅ 规则引擎独立（rules/：compile/evaluate/features/unit）
- ⚠️ **`import/` 过大**：14 文件（annotate/blog/chapter_onto/clause_onto/clause_refs/jobs/llm/meta/report_ingest/scope/toc/traceview）——按阶段拆分但缺统一编排层
- ⚠️ 错误处理 / 测试覆盖需确认

**演进**：P2 Rust 重组（`import/` 拆分 + 统一编排层；确认错误处理一致性 + 测试覆盖）

---

## 14. 演进优先级汇总

### 已在路线图（`REFACTORING_PLAN.md`）

| 模块 gap                                    | 路线图     |
| ------------------------------------------- | ---------- |
| embedding 双实现                            | P4         |
| 对齐在前端（关窗中断）                      | P5（可选） |
| 标准/报告导入（阶段顺序 + 待检项 + 碎片化） | P4b        |
| 范围适配（碎片化 + 双路 + 硬编码）          | P4c        |
| 对齐（多信号融合 + 本体锚定 + 溯源）        | P6         |
| 前端 `llm/`/`utils/` 职责混杂               | P3         |
| Rust `import/` 过大                         | P2         |

### 建议新增（不在现有路线图）

| 模块 gap                                         | 建议                                                                          | 优先级          |
| ------------------------------------------------ | ----------------------------------------------------------------------------- | --------------- |
| **断点续跑两套系统**                             | 统一检查点机制（依赖 P5 对齐后台化自然统一）                                  | 中（随 P5）     |
| **本体治理**（横向稀疏 + 关系无置信度 + 无版本） | 关系丢失修复 + 置信度 + 覆盖度 + 版本（详见 `ONTOLOGY_GOVERNANCE_DESIGN.md`） | 中（M4，随 P6） |
| **数据模型稳定化**                               | 功能收敛后减少迁移频率；可选按域分 schema                                     | 低（长期）      |
| **规则测试覆盖**（预检/规则引擎）                | JDM 决策表边界用例回归                                                        | 低（质量加固）  |
| **反馈效果度量**（复核闭环）                     | 沉淀后召回/精度量化                                                           | 低（可选）      |

### 结论

- **做得好（✅）**：预检门禁、规则引擎、人工复核——确定性 + 保守 + 闭环，是 TraceLink 的架构亮点，应保持。
- **需演进（⚠️）**：导入/范围适配/对齐（已有专项设计 P4b/P4c/P6）· 本体/数据模型/前端/Rust（结构性 gap）。
- **需重设计（❌）**：断点续跑（两套系统）——根因在前后端分层，随 P5 自然统一。
