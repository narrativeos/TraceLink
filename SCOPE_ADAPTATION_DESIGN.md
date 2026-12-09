# 范围适配统一（P4c 详细方案）

> 状态：现行（专项设计 · 2026-09-17 P4c，主体已落地）· 最后校验：2026-09-24 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 已知偏差：门控退役双跑（RetirementObservability / `scope_diff_log`）仍在，硬编码路径未完全退役，见 `REMEDIATION_PLAN.md` §5。
> 范围：标准/章/条款「是否适用于该报告」的三级统一机制——统一提取 schema + 统一适配判定 + 硬编码路径退役
> 配套：现状字段级 `ARCHITECTURE.md` §5 · 路线图与验收 `REFACTORING_PLAN.md` P4c · 前置 `IMPORT_PIPELINE_DESIGN.md`（P4b，统一提取 schema 依赖其流水线重排）
> 依据：2026-09-17 代码盘点（`scope.rs` / `chapter_onto` / `annotate.rs` / `clause_onto` / `standardApplicability.js` / `checkOntologyApplicability` / `deriveChapterScope`）

## 1. 背景与问题（A8）

「本标准/章/条款是否适用于该报告」是**一个跨三级的机制**，不是三个独立功能。数据基础 = 本体（实体/属性）提取成果 + 结构化适用对象（applies_to）；判定模式应统一为 **规则判定 → LLM 复核 → 门控（声明标准豁免）**。

现状碎片化（详见 §3/§4）：scope 与 applies_to 在不同阶段、不同 schema 提取互不关联；章节级 applies_to 缺失靠运行时推导；适配侧本体门控与硬编码词表门控双路并行；条款级适用性判定纯字符串匹配、未用本体。

## 2. 统一数据模型（三级 × 四要素）

| 级别   | 范围原文                                          | 结构化适用对象                                                                       | 实体（概念）                 | 属性                           |
| ------ | ------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------- | ------------------------------ |
| 标准级 | `scope_metadata.scope_text`                       | `scope_metadata.covers` / `voltage_class`（独立字段，未统一为 applies_to）           | `standard_ontology` concepts | `standard_ontology` properties |
| 章节级 | `chapter_ontology.scope`（scope_source=declared） | **缺失**（靠运行时 `deriveChapterScope` 推导：条款标注众数 ≥3 条且 ≥60% + 标题兜底） | `chapter_ontology` concepts  | 缺失                           |
| 条款级 | —（trigger_condition 是另一概念）                 | `clauses.applies_to`（适用对象）                                                     | `clause_ontology` links      | `clause_ontology` links        |

> 关键事实：`scope_metadata.covers` / `voltage_class` 是**从本体 concepts/properties 派生**的（scope.rs：covers = 概念名列表，voltage_class = 名称含「电压」的属性值），但适配侧却拿派生字段做硬编码词表匹配——本体是源头，判定却没走本体。

## 3. 提取侧现状（导入流水线，碎片化）

| 级别   | 阶段           | 提取内容                                                            |
| ------ | -------------- | ------------------------------------------------------------------- |
| 标准级 | ② meta         | `scope_note`（一句话概括，**仅 UI 展示，不参与判定**）              |
| 标准级 | ⑥ scope        | scope_text + concepts[] + properties[]（一次 LLM 调用）+ 部分号推导 |
| 章节级 | ⑦ chapter_onto | 章节 scope 原文 + scope_declared + concepts[]（一次 LLM 调用）      |
| 条款级 | ⑤ annotate     | applies_to.适用对象（7 组字段之一）                                 |
| 条款级 | ⑧ clause_onto  | 条款 → 概念/属性谓词边                                              |

**碎片化**：scope（scope_text / scope / scope_note）与 applies_to 在不同阶段、不同 schema 提取，互不关联；章节级有两个来源（chapter_ontology.scope 落库 vs deriveChapterScope 运行时推导），适配侧两处都在用。

## 4. 适配侧现状（对齐流水线，三层门控）

从粗到细三层（每层 not_applicable → 记 unmatched；声明标准豁免）：

| 级别   | 判定（规则）                                                                                                                                                                                                                                                                     | LLM 复核                                                     | 数据源                                                           |
| ------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ | ---------------------------------------------------------------- |
| 标准级 | ① 领域门控（纯代码）② **本体门控** `checkOntologyApplicability`（standard_ontology vs report_ontology：概念树 equal/祖先/后代 + propertyMatches）③ 回退 **scope_metadata 门控** `checkStandardApplicability`（covers 设备词表双向包含 + parseVoltageRange 电压区间，**硬编码**） | `reviewOntologyApplicability` / `scopeVerdict`（仅设备维度） | 本体优先，硬编码回退                                             |
| 章节级 | 两路并集：a. 设备词收窄 `getExcludedChapterIds`（章标题设备词白名单 + 相关设备组，**硬编码**）b. 声明范围硬门控 `getDeclaredChapterExclusions`（概念维度：chapter_ontology vs report_ontology + P6 语义 soft-pass 0.75；设备词维度：章 scope/标题词表）                          | `reviewChapterExclusions`（批量，每标准一次）                | 概念（本体）+ 设备词（硬编码）并行                               |
| 条款级 | `effectiveMeta` = mergeAppliesTo({}, deriveChapterScope, clause.applies_to) + 章级 union（只增不减）→ `isApplicable`（**纯字符串匹配**：相等/双向包含/「通用」通配）                                                                                                             | —（不适用 → 直接 skipped，不进入匹配）                       | **未用本体**（clause_ontology 只用于候选生成，不用于适用性判定） |

## 5. 差距（统一目标）

1. **提取碎片化**：scope 与 applies_to 未整合（不同阶段、不同 schema）；章节级 applies_to 缺失（靠运行时推导）
2. **双路并行**：标准级本体门控与硬编码 scope_metadata 门控并行（后者回退）；章节级概念维度与设备词维度并行
3. **条款级本体缺位**：适用性判定纯字符串匹配，clause_ontology（L4）vs item_ontology（L5）未用于适用性判定
4. **硬编码词表 = 穷人版本体**：EXCLUDABLE_EQUIPMENT / EQUIPMENT_GROUPS / GENERAL_EQUIPMENT / EQUIPMENT_CANON / parseVoltageRange 都是固定词表/解析规则，其语义应由概念树（kind=equipment + 父子关系）与属性（电压等级 valueType=range）承载

## 6. 目标设计（统一机制）

### 6.1 统一提取（导入侧，三级同 schema，依赖 P4b 流水线重排）

- 每级 scope 记录 = `{ text（范围原文）, applies_to（结构化适用对象）, concepts（实体）, properties（属性） }`，本体为主载体
- 标准级：scope 调用补结构化 applies_to（covers/voltage 统一为 applies_to 维度）
- 章节级：chapter_onto 调用补结构化 applies_to（替代 `deriveChapterScope` 运行时推导，推导保留为回退）
- 条款级：annotate 的 applies_to 与 clause_onto 的 concepts 合并为一次提取（同 schema，交叉校验）

### 6.2 统一适配（对齐侧，三层同判定模式）

```
每级：本体判定（概念树 + 属性，纯规则）
     → not_applicable → LLM 复核（范围原文 + 双侧标引，明确适用才翻案）
     → 仍 not_applicable → 门控（声明标准豁免，记 unmatched / chapter_gates）
     → 回退：字符串匹配（applies_to vs subject，现有 isApplicable，保召回兜底）
```

- 标准级：保留本体门控；硬编码 scope_metadata 路径退役（同 P4 legacy 退役模式：diff 观测 → 退役）
- 章节级：设备词维度并入概念维度（设备词 = 概念 kind=equipment）
- 条款级：**新增** clause_ontology vs item_ontology/report_ontology 本体判定，字符串匹配回退

### 6.3 硬编码路径退役（同 P4 legacy 退役模式）

- 标准级：本体门控 vs scope_metadata 硬编码门控双跑 diff 日志（持久化表，新迁移）→ 连续 N≥5 个真实会话差异率 = 0 → 删 `standardApplicability.js` 硬编码路径
- 章节级：设备词维度并入概念维度（设备词 = 概念 kind=equipment）
- 硬编码词表（EXCLUDABLE_EQUIPMENT / EQUIPMENT_GROUPS / GENERAL_EQUIPMENT / EQUIPMENT_CANON / parseVoltageRange）随路径退役
- 观测期出现差异 → 先修本体标引质量（导入侧），不强行退役

## 7. 验收标准

- `eval --strict` 绿 + 真实数据对齐冒烟（映射率 / 红绿灯矩阵不劣化）
- 硬编码路径退役后：代码库无残留引用；42 个前端测试同步更新（applicability 相关测试改测统一判定入口）

## 8. 范围外 / 开放问题

- **统一提取 schema 依赖 P4b**（流水线重排）：本方案 §6.1 的「三级同 schema 提取」建立在 P4b 重排后的 ontology 阶段上，P4b 未落地前 P4c 提取侧无法独立实施
- **对齐流水线 Rust 后台化**属 P5（可选），不在本文档范围
- 开放：章节级 applies_to 的 LLM 提取质量（替代 `deriveChapterScope` 推导）需在观测期验证，推导保留为回退

## 9. 工作量评估 + 优先级

| 项                                                                                  | 规模 | 工作量 | 优先级       |
| ----------------------------------------------------------------------------------- | ---- | ------ | ------------ |
| 统一提取 schema（三级同 schema：text/applies_to/concepts/properties，依赖 M2 重排） | 中   | 2-3 天 | P0           |
| 标准级统一适配（保留本体门控 + 硬编码 scope_metadata 路径退役）                     | 中   | 1-2 天 | P1           |
| 章节级统一适配（设备词维度并入概念维度）                                            | 中   | 1-2 天 | P1           |
| 条款级本体判定（新增 clause_ontology vs item_ontology/report_ontology）             | 中   | 2-3 天 | P1           |
| 硬编码路径退役（双跑 diff 日志持久化表 + 词表退役，含新迁移）                       | 中   | 2-3 天 | P2（观察期） |

**小计**：

- **P0**（统一提取 schema）：2-3 天
- **P1**（三层统一适配）：4-7 天
- **P2**（硬编码退役，观察期）：2-3 天
- **全做**：8-13 天

**优先级逻辑**：

- **P0 先行**：统一提取 schema——M3 基础，依赖 M2（流水线重排后的 ontology 阶段）
- **P1**：三层统一适配——核心价值（门控数据源统一，本体 vs 硬编码单轨）
- **P2**：硬编码退役——需观察期（双跑 diff 连续 N≥5 真实会话差异率=0），不阻塞

**依赖**：

- M3 依赖 M2（统一提取 schema 建立在 M2 重排后的 ontology 阶段上，M2 未落地前 M3 提取侧无法独立实施）

---

## 实施状态（P4c 观测基础设施已落地）

### 已落地

| 阶段  | 内容                                                                           | 位置                                                       |
| ----- | ------------------------------------------------------------------------------ | ---------------------------------------------------------- |
| P4c-1 | 统一提取 schema：`scope` / `chapter_onto` 补 `applies_to`                      | `import/scope.rs`、`import/chapter_onto.rs`                |
| P4c-2 | `scope_diff_log` 表（v42）                                                     | `db/schema.rs`                                             |
| P4c-3 | scope diff 命令：`log_scope_diff` / `list_scope_diff_log` / `scope_diff_stats` | `db/scope_diff.rs`                                         |
| P4c-4 | 标准级门控双跑接线（本体门控 vs 硬编码门控）                                   | `llm/pipeline.js` Phase 2                                  |
| P4c-5 | v43：`is_diff` 列 + **全量**比较记录                                           | `db/schema.rs`、`db/scope_diff.rs`                         |
| P4c-6 | v44：`zen_diff_log.is_diff`（同类缺陷）+ 退役观测面板                          | `db/zen_diff.rs`、`components/RetirementObservability.jsx` |

### 关键教训：diff 观测表必须记录**全量比较**

初版（P4c-2/P4.2）只在两侧 verdict 不一致时写行，导致：

1. 表内无分母 → `diff_rate = diff/total` 恒为 100%；
2. 「零差异会话」与「未运行会话」不可区分。

两者叠加使「连续 N≥5 会话差异率=0」的退役判据**永远无法满足**（且不会报错，
只是永远显示"未达标"）。修正：`is_diff` 列 + 每次比较都写行，判据看
`clean_sessions`（逐会话各自零差异），而非会被稀释的全局均值。

### 判据的可验证形态

`scope_diff_stats` / `zen_diff_stats` 返回：
`total`（比较次数，即分母）、`diff_count`、`diff_rate`、`sessions`、
`recent_sessions[{session_id,total,diffs}]`、`clean_sessions`。
本体通道另有 `abstained`（`ontology_detail` 前缀 `[gated=false]` 的弃权行数）——
弃权高说明本体标引覆盖不足，属"未覆盖"而非"判错"，评估退役时须与实质差异分开看。

面板入口：设置 → 退役观测（`clean_sessions ≥ 5` 时提示"达标，可评估退役"）。

### 实施进度（P1 三层统一适配）

- **条款级本体判定**：✅ 已实现（`3204216`，见下「条款级本体判定 · 设计」）。
- **章节级统一适配（设备词维度并入概念维度）**：✅ 已实现（`e4b6a37`，见下「章节级统一适配 · 设计」）。
- **标准级统一适配**：本体门控已存在；「硬编码 scope_metadata 路径退役」属 P2。
- 以上均需一次真实对齐会话做端到端验证（无 GUI/LLM 环境）。
- **P2 硬编码退役**：需真实会话数据积累后按上述判据评估（`clean_sessions ≥ 5`）。

---

## P4c P1 · 条款级本体判定 · 设计（实现中）

### 现状（报告侧条款门控）

`matchingGraph.js::prefilter` 对每条可检条款做**纯字符串匹配**门控：
`isApplicable(effectiveMeta(clause), subject)`（`effectiveMeta` = 章级 union + 条款级 applies_to，
`isApplicable` = 维度 key-value 相等/双向包含/「通用」通配）。**不命中 → 直接 skip，LLM 看不到该条款。**
概念中介候选（`conceptIndex`/`clauseConceptMap`/`itemConceptMap`）已存在，但只用于**候选生成**，
**未用于适用性门控**——即 clause_ontology（L4）与 item/report_ontology（L5）的概念关系不参与「该条款是否适用」的判定。

### 可用数据（prefilter 内已就绪）

| 数据                         | 来源                                     | 形状                                                                                      |
| ---------------------------- | ---------------------------------------- | ----------------------------------------------------------------------------------------- |
| `standard.clauseOnto`        | `db.getClauseOntology`                   | `[{clauseId, conceptId, conceptName, propertyId, propertyName, propertyValue, relation}]` |
| `report.itemOnto`            | `db.getItemOntology`                     | `[{itemId, itemName, conceptId, conceptName, propertyName, relation}]`                    |
| `report.ontologyEntries`     | `db.getReportOntology`                   | `[{conceptId, propertyId, propertyValue}]`                                                |
| `conceptIndex`               | `buildConceptIndex(concepts, relations)` | 概念树索引（equal/祖先/后代）                                                             |
| `matchConcepts(index, a, b)` | `ontology.js`                            | `{matched, pairs:[{stdId,repId,relation}]}`                                               |

### 设计：召回保持的并集（ontology 为增量召回路，字符串为召回下限）

**核心原则**：prefilter 是**偏召回**粗筛（假阴性代价更高——漏掉条款 LLM 根本看不到；假阳性由匹配 LLM 过滤）。
故本体判定**不做硬门控**，而是**增量召回路**：条款保留条件 = `字符串命中 OR 本体命中`（并集），
**永不劣于基线**（不会把字符串能召回的条款漏掉），只可能**新增**字符串漏掉、但概念树能命中的条款。

1. **报告概念集** `reportConceptIds` = `itemOnto` 全部 conceptId ∪ `ontologyEntries` 全部 conceptId（循环外算一次）。
2. **纯函数** `clauseOntologyApplicable(conceptIndex, clauseConceptIds, reportConceptIds)` → `{decided, matched, pairs}`：
   - `conceptIndex` 为空 / `clauseConceptIds` 为空 / `reportConceptIds` 为空 → `{decided:false}`（**回退**：数据不全，交给字符串）。
   - 否则 `matchConcepts(...)` → `{decided:true, matched, pairs}`。
3. **门控改造**（prefilter 主循环）：
   ```
   const stringOk = isApplicable(meta, subject);
   const onto = clauseOntologyApplicable(conceptIndex, clauseConceptMap.get(clause.clause_id), reportConceptIds);
   const ontoOk = onto.decided && onto.matched;
   if (!stringOk && !ontoOk) { skipped.push({clause_id, reason: "不适用：" + applicabilityReason(meta, subject)}); continue; }
   // 保留为候选；applicability = stringOk && ontoOk ? "both" : ontoOk ? "ontology" : "string"
   ```
4. **可观测**：每条保留条款记 `applicability`（string/ontology/both）进 pair 元数据（UI 溯源 + 度量「本体增量召回率」，呼应 P4c 观测主题）。轻量，无新表。
   - **UI 溯源已接线**：`assembleMatching` 把条款级 `applicability` 透传到每条 mapping 的 `match_evidence`（JSON blob，无新迁移）；`TraceSection` 证据链加「适用性」chip（`ontology`/`both` 蓝色高亮 = 本体增量召回，`string` 灰色 = 基线）。与既有 `candidate_source` chip 同位同源。

### 保守原则（对齐标准级门控）

- 本体数据不全（该条款无 clauseOnto / 报告无概念标引）→ `decided=false` → 纯字符串回退。
- 章节虚拟条款（`CH:<id>`）无 clauseOnto → 天然回退字符串（用其 scope 文本）。
- 概念树匹配复用 `matchConcepts`（equal/祖先/后代），与标准级门控同口径。

### 改动文件

1. `src/utils/conceptCandidates.js`：新增纯函数 `collectReportConceptIds(itemOnto, ontologyEntries)` + `clauseOntologyApplicable(conceptIndex, clauseConceptIds, reportConceptIds)`。
2. `src/llm/graphs/matchingGraph.js`：循环外算 `reportConceptIds`；主循环门控改并集；pair 记 `applicability`；`assembleMatching`（导出供单测）把 `applicability` 透传到 `match_evidence`。
3. `src/components/TraceSection.jsx`：证据链加「适用性」chip（ontology/both 高亮）。
4. `tests/test-concept-candidates.mjs`：新增纯函数单测（equal/祖先命中、无交集不命中、数据不全回退、空降级）。
5. `tests/test-applicability-trace.mjs`：`assembleMatching` 透传 `applicability` 单测（string/ontology/both + 无字段不污染）。

### 风险

- 纯增量召回（并集），**不引入假阴性**；最坏情况 = 与基线一致（本体路全 `decided=false`）。
- 概念树误判（同概念名不同义）可能**增加假阳性**，由匹配 LLM 过滤（prefilter 既有假设）。
- 无 LLM/DB 环境：纯函数可单测；端到端需一次真实对齐会话验证「本体增量召回」是否生效。

---

## P4c P1 · 章节级统一适配（设备词维度并入概念维度）· 设计（实现中）

### 现状（章节级收窄，两路并集）

`pipeline.js` Phase 3 对章节做**两路并集**收窄（排除章节 → 其可测条款记未匹配）：

- **路 a** `getExcludedChapterIds`（`standardApplicability.js`）：设备词收窄——章标题设备词白名单
  `EXCLUDABLE_EQUIPMENT` + 相关设备组 `EQUIPMENT_GROUPS`（**硬编码**），与报告 subject 设备
  `isRelatedEquipment || 字符串包含` 不匹配 → 排除（覆盖**全部**章节）。
- **路 b** `getDeclaredChapterExclusions`（`chapterGate.js`）〔WP-08 退役：该 JS 复刻件生产零调用，双路并行只剩 Rust `alignment/gating.rs` 一路〕：仅 `scope_source='declared'` 章节，
  **两维度**（任一命中即排除）：
  1. **概念维度**：`chapter_ontology` 概念 vs 报告概念，`matchConcepts`（equal/祖先/后代）+ P6 语义 soft-pass；
  2. **设备词维度**：章 scope/标题设备词白名单 + `isRelatedEquipment`（**硬编码**，与路 a 重复）。

**问题**：设备词维度是「穷人版本体」——`EQUIPMENT_GROUPS`（变压器/电抗器相关）+ 字符串包含，
其语义应由概念树承载（设备词 = 概念 `kind=equipment`，相关关系 = 树边/横向边）。且 `EQUIPMENT_GROUPS`/
`isRelatedEquipment` 在路 a / 路 b **重复定义**。

### 可用数据

- `ontology_concepts` 有 `kind` 列；设备概念已存在（`c-transformer` kind=equipment，parent=c-power；
  `c-oil` 油浸式变压器 kind=equipment，parent=c-transformer）。
- `buildConceptIndex` 建 `byName`（名称+别名 → id）；`findConcept(index, name)` 按名称/别名查概念（含 `.kind`）。
- `matchConcepts(index, a, b)`：equal/祖先/后代匹配。

### 设计：设备词 → 设备概念，概念树匹配为主 + 硬编码回退（并集，保召回）

**核心**：设备词维度不再独立用硬编码判相关，而是把设备词映射为 `kind=equipment` 概念，走概念树匹配
（与概念维度同口径）；概念树映射不全（缺设备概念）→ 回退硬编码相关组 + 字符串包含。**并集语义**：
概念树命中 OR 硬编码命中 → 相关（放行），**永不劣于基线**（不引入假阴性）。

1. **去重**：`EQUIPMENT_GROUPS` + `isRelatedEquipment` 移入 `annotation.js`（设备词领域层，导出），
   路 a / 路 b 改 import（消除重复定义）。
2. **纯函数**（`conceptCandidates.js`）：
   - `equipmentConceptId(index, word)`：设备词 → 设备概念 id（`findConcept` 按名称/别名，仅 `kind=equipment`）；无 → null。
   - `equipmentRelated(index, chapterWords, subjectWords)` → bool（true=相关放行）：
     - 任一侧空 → true（无设备信号，放行，与基线一致）；
     - 概念树：两侧设备词映射为设备概念，`matchConcepts` 命中 → true；
     - 回退：硬编码 `isRelatedEquipment || 字符串包含` 命中 → true；
     - 皆不命中 → false（可排除）。
3. **接线**：
   - 路 b `getDeclaredChapterExclusions` 设备词维度：`matches` 改 `equipmentRelated(index, specific, subjectCanon)`（`index` 已建）。
   - 路 a `getExcludedChapterIds(std, report, conceptIndex)`：新增可选 `conceptIndex` 参数，`matches` 改 `equipmentRelated(...)`；`pipeline.js` 传 `buildConceptIndex(ontologySnapshot.concepts)`。

### 保守原则

- 并集（概念树 OR 硬编码）→ 只可能**更宽松**（多放行），**不引入假阴性**；最坏 = 与基线一致（概念树全不命中）。
- 概念树**兄弟关系**（变压器/电抗器同为电力子节点）`matchConcepts` 不命中 → 由硬编码 `EQUIPMENT_GROUPS` 兜底（并集保召回）。
- 设备词无对应设备概念 → 该词跳过概念树匹配，回退硬编码（保守）。
- 仅 `kind=equipment` 概念参与（材料/通用主题概念不触发设备维度）。

### 改动文件

1. `src/data/annotation.js`：导出 `EQUIPMENT_GROUPS` + `isRelatedEquipment`（去重）。
2. `src/utils/conceptCandidates.js`：新增 `equipmentConceptId` + `equipmentRelated`（纯函数）。
3. `src/utils/chapterGate.js`〔WP-08 已整文件退役，此步随该复刻件失效〕：删本地 `EQUIPMENT_GROUPS`/`isRelatedEquipment`；设备词维度改用 `equipmentRelated`。
4. `src/utils/standardApplicability.js`：删本地重复；`getExcludedChapterIds` 加 `conceptIndex` 参数，改用 `equipmentRelated`。
5. `src/llm/pipeline.js`：`getExcludedChapterIds` 传概念索引。
6. `tests/test-concept-candidates.mjs`：新增 `equipmentConceptId`/`equipmentRelated` 单测（设备概念命中/兄弟回退/无概念回退/空放行）。

### 风险

- 并集保召回，**不引入假阴性**；行为只可能更宽松（多放行章节），由后续 LLM 匹配过滤。
- 概念树缺设备概念（标引覆盖不足）→ 全走硬编码回退 = 基线（无退化）。
- 端到端需一次真实对齐会话验证「设备词经概念树匹配」是否生效（尤其兄弟设备靠硬编码兜底的情形）。

- M3 是 M5（对齐）的前置（门控数据源统一，消除双轨）
