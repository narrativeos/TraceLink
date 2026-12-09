# 导入流水线重设计（P4b 详细方案）

> 状态：现行（专项设计 · 2026-09-17 P4b，主体已落地）· 最后校验：2026-09-24 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 已知偏差：mineru 回退路径仍未经真实扫描件验证（阻塞在 WP-13 真实报告入库）。
> 范围：标准 + 报告导入流水线的阶段重排、本体提取顺序、mineru 回退、报告侧表格标准化前移
> 配套：现状字段级文档 `ARCHITECTURE.md` §2/§3 · 路线图与验收 `REFACTORING_PLAN.md` P4b · 范围适配统一 `SCOPE_ADAPTATION_DESIGN.md`（P4c）
> 依据：2026-09-17 代码盘点（`jobs.rs` / `report_ingest.rs` / `traceview.rs` / 前端表格工具链）

## 1. 背景与问题（A9）

现状导入流水线（标准 + 报告）与目标设计不符：
- **标准侧**：meta/annotate 先于结构标准化与本体提取；规则提取未分类驱动（全部条款一把梭）
- **报告侧**：meta 先于结构校验；本体为单次报告级调用（未按章节）；**检测项由 LLM 从含表格 HTML 的文本流提取**（非结构化表格），measured_values 与结构化 `table_data` 事后模糊注入、不对账；表格数据导入侧无标准化（原始 blob 落库，双端各解析一次）
- **双侧**：popo 硬依赖，无 mineru 回退（traceview.rs 头注释「页码兜底」未实现，mineru 零引用）

后果：结构不稳时后续阶段返工；非可测条款也做规则提取浪费 LLM 调用；表格关联脆弱且 measured_values 与结构化表格不对账；popo 缺失即任务失败。

## 2. 设计原则：本体提取顺序的依赖分析

顺序由两类依赖严格约束，不是自由排列：

### 2.1 词表依赖（自上而下，硬约束）
每级本体提取的 prompt 都带「已有本体 digest」（`smart_digest`：小本体全量 / 大本体向量 top-k），子级概念要**对齐复用父级概念**（避免重复建概念、保持概念树一致）。所以**父级必须先注册**：
- 标准侧：`scope`（标准级）→ `chapter_onto`（章节级）→ `clause_onto`（条款级）
- 报告侧：`report_onto`（报告级）→ `chapter_onto`（章节级）

代码印证：`chapter_onto::extract_chapters` 接收 scope 的 `doc_concepts`；`clause_onto` 读 `ontology_concepts` 现有概念。乱序（如 clause 先于 chapter）→ 子级看不到父级新概念，对齐漂移。

### 2.2 数据依赖（自下而上，硬约束）
某些提取需要**其他阶段产出的数据**：
- 报告侧 `item_onto`（measures 边：检测项→所测概念）**需要检测项名称** → 必须在 `items` 之后
- 标准侧 `clause_onto` 现状依赖 `is_testable_item`（来自分类），目标设计改为**对全部条款执行**，该依赖被消除 → 可纯自上而下

### 2.3 一句话原则
**概念词表自上而下（父先子后、子对齐复用父）；依赖下游数据的边放到数据产出之后。**

附带收益：
- **对齐质量**：top-down 让子级看到父级刚注册的概念，`smart_digest` 内容最新，概念树最一致
- **失败隔离**：每个本体子阶段独立 checkpoint（`scope_result` / `clause_onto_result`；chapter_onto 续跑重跑），某级失败不拖累其他级
- **成本**：classify 与 clause_onto 解耦后可并行；measures 边只在有检测项时跑

## 3. 标准侧目标流水线

**现状顺序**：parse → meta → toc → toc_check → annotate → scope → chapter_onto → clause_onto → embed → finalize

**目标顺序**（结构 → 元数据 → 本体 → 分类 → 分类驱动提取）：

| # | 阶段 | 内容 | 变更理由 |
|---|---|---|---|
| 0 | `parse` | popo_result.json 为主；**popo 缺失/不完整时 fallback 到 mineru content_list**（text_level → 层级、page_idx → 页码重建条款树） | 现状：popo 硬依赖（缺失/未完成 → 任务直接失败）；mineru 未接线（traceview.rs 头注释「页码兜底」未实现） |
| 1 | `structure`（toc + toc_check） | **文档结构标准化**：对齐章节与条款的层次结构 | 提为首个 LLM 阶段：后续所有阶段依赖稳定的层级结构 |
| 2 | `meta` | 标准元数据（编号/名称/性质/时效/代替/范围概括） | 从现状第 1 位移到 structure 之后：元数据校正（编号/名称）基于稳定结构，校正后的值喂给本体提取 prompt |
| 3 | `ontology`（scope + chapter_onto + clause_onto） | **本体提取**：标准/章节/条款级概念 + 属性 + 范围（见 SCOPE_ADAPTATION_DESIGN.md）。条款级与 applies_to 合并为一次提取，**对全部条款执行**（现状 clause_onto 只抽 `is_testable_item=1`；因本阶段在 classify 之前，该过滤不再可用，且条款级适用性判定本就不限于可测条款） | 提前：本体为分类与范围适配提供概念词表 |
| 4 | `classify` | **章节与条款分类**：requirement_type / is_testable_item / clause_role | 从 annotate 拆出：分类是规则提取的前置 |
| 5 | `extract`（annotate，分类驱动） | **按分类提取元数据和规则**：可测条款 → limits/test_method；条件条款 → trigger_condition；全部 → applies_to/keywords | 分类驱动：非可测条款不做规则提取，省 LLM 调用 |
| 6 | `embed` / `finalize` | 向量 + 入库 + 完整性校验 + 领域分类 | 不变 |

**本体内部顺序（自上而下）**：`scope → chapter_onto → clause_onto`——每级提取都带「已有本体 digest」（`smart_digest`），父级概念先注册、子级对齐复用，避免重复建概念、保证概念树一致。`classify` 与 `clause_onto` 相互独立（clause_onto 对全部条款、不依赖分类），可并行；为保持「本体提取」阶段内聚，归为同一阶段。

## 4. 报告侧目标流水线

**现状顺序**：parse → meta → toc/toc_check → items → finalize(内存) → ontology → save → embed → done

**目标顺序**（结构 → 元数据 → 按章节本体 → 检测项 → 表格标准化，与标准侧同构）：

| # | 阶段 | 内容 | 变更理由 |
|---|---|---|---|
| 0 | `parse` | popo 结构解析为主（全文 + 章节结构 + 表格节点）；**popo 缺失/不完整时 fallback 到 mineru**（与标准侧同策略） | 现状：popo 硬依赖（缺失/未完成 → 任务直接失败）；mineru 未接线 |
| 1 | `structure`（toc + toc_check） | **章节结构标准化**：标题补齐 / 章号连续性 / 页码沿用 / 正文非空 / 标题唯一 | 提为首个结构阶段：meta / ontology / items 均依赖稳定章节结构 |
| 2 | `meta` | 报告元数据 16 字段（设备参数 / 主题 / 结论 / 三个日期） | 结构稳定后提取；元数据喂给本体提取 prompt |
| 3 | `ontology`（按章节） | **按章节提取本体**：报告级 + 章节级概念 / 属性（与标准侧 chapter_onto 对齐，见 SCOPE_ADAPTATION_DESIGN.md 统一模型） | 现状单次报告级调用 → 按章节，概念粒度更细、可复用 |
| 4 | `table`（表格标准化） | `tableParse` 双源校验 → StandardTable（columns 带 dim/measure 角色 + rows 带 dims/values），纯代码 | **前移到 items 之前**：检测项从 StandardTable 结构化提取（见 §5.5） |
| 5 | `items`（基于结构化成果） | 检测项从 StandardTable.rows 结构化提取（列角色标注 + 行→检测项）+ LLM 兜底非表格文本项 | **反转现状**：表格为检测项主来源，LLM 降级为列角色标注 + 非表格兜底（见 §5.5） |
| 6 | `item_onto` | 检测项 measures 边（item→concept，依赖 items 产出） | measures 边需 item 名故在 items 后 |
| 7 | `embed` | 检测项向量 | — |
| 8 | `finalize` | 入库 + 完整性校验 + 状态落库 | — |

**本体内部顺序**：概念**自上而下**（`report_onto → chapter_onto`，父先子后对齐复用，同标准侧）；**measures 边（`item_onto`）必须在 `items` 之后**——它需要检测项名称（数据依赖），而概念词表只需元数据 + 章节文本（无 items 依赖），故概念提前、measures 边靠后。

## 5. 表格数据的提取与标准化（报告特有）

### 5.1 现状
（`traceview.rs::extract_tables` + `jobs.rs` 表格注入）
1. **提取**：parse 遍历 popo tree 收集 `table` 节点 → 取 `table_data` 子节点 `{ title, headers[], rows[] }`；`section_ref` = 最近祖先标题（level 1-3）
2. **分片**：`chunk_text` 表格感知（边界落 `<table>...</table>` 内 → 扩展到表格闭合，避免拦腰切断产生「有名称无实测值」空壳项 + 孤立子指标项）
3. **注入**：finalize 后按 `section_ref` **模糊匹配**（`ts.contains(item_section) || item_section.contains(ts)`）把 `table_data` 原样挂到 `item.table_data`，且 `find` 只取第一张匹配表
4. **落库**：`report_items.table_data` 存原始 JSON blob

### 5.2 现状问题
- **关联脆弱**：section_ref 子串匹配会误配（章节「3」匹配「3.1」）；同章节多张表时 `find` 只取第一张，其余丢失
- **导入侧无标准化**：`table_data` 原样透传落库（headers/rows 来自 popo）；标准化发生在**对齐/校验侧按需解析**，导入与校验各解析一次、语义可能漂移
- **未与 measured_values 对账**：LLM 从含表格 HTML 的文本抽 `measured_values`，结构化 `table_data` 只是附加 blob，两者不互校——LLM 抽错/漏抽无法用结构化表格纠正

### 5.3 已有基础（前端表格工具链，纯代码无 LLM，现仅对齐/校验侧消费）
- `utils/tableParse.js::parsePopoTable`：popo table 节点 → **StandardTable**（`columns[]` 带 dim/measure 角色 + 单位 + 相别、`rows[] { dims, values }`、conditions/notes 分离、**双源校验** HTML 完整性 × structured rows）
- `utils/tableNorm.js::normalizeTable`：`measured_values [{param,unit,value}]` → label + dims 维度拆分（规则词表：分接/相/侧/时间点/电压等级）+ `UNIT_TABLE` 单位归一
- `utils/tableType.js::classifyTable`：结构分型 scalar / embedded / grid / record（决定展示与校验策略）
- 消费方：`checkPlan.js` / `verificationGraph.js`（双管线）/ `zenTable.js` / `dataAnomaly.js`（grid 确定性异常检测，0 LLM）

### 5.4 目标设计（复用现有工具链，标准化前移到导入阶段）
1. **标准化前移**：`tableParse` 双源校验标准化移植到导入阶段（Rust 侧），`report_items.table_data` 落库**标准化后**的 StandardTable（非原始 blob）；对齐侧各消费方直接读库，消除重复解析与双端语义漂移
2. **稳健关联**：表格→检测项从「section_ref 子串匹配」升级为「章节 + 文档位置 + 表标题语义」三重定位；同章节多表按文档顺序就近归属（不再 `find` 只取第一张）
3. **回填/校验 measured_values**：用标准化表格**回填** LLM 漏抽的实测值、**校验** LLM 抽错的值（结构化表格为准）；冲突记录 provenance（来源=表格 vs LLM）供复核；`tableNorm` 的维度拆分与单位归一直接复用
4. **下游收益**：checkPlan / verificationGraph / zenTable / dataAnomaly 全部消费标准化表——前移后这些路径读库即用，grid 异常检测（0 LLM）在导入完成时即可预跑

### 5.5 基于结构化成果的待检项提取（重设计）

**动机**：现状检测项由 LLM 从「含表格 HTML 的文本流」语义提取，结构化 `table_data` 事后用 `section_ref` 模糊匹配注入（§5.2 三痛点：关联脆弱 / 双端重复解析 / measured_values 不对账）。**重设计反转数据流**：让结构化表格成为检测项的**主来源**，LLM 降级为辅助。

**核心思路**：检测项的**骨架**（name + measured_values + 结论 + 标准值）来自 `table_data` 的 `headers[]/rows[]`（确定性），LLM 只做三件事：① 表格列角色标注（大部分可规则化）② 非表格文本检测项兜底 ③ 概念对齐。

**提取流程**：

**Step 1 — 表格型检测项（结构化主路径）**
对每张 `table_data`（`{ title, headers[], rows[] }`）：

**1a. 列角色标注**：判定每个 header 的角色——
- 规则词表优先：`检测项目/试验项目/项目/名称`→item；`标准值/标准/限值/要求`→standard；`实测值/实测/测量值/结果`→measured；`单位`→unit；`结论/判定/是否合格`→conclusion；`分接/相/侧/时间/电压等级`→dim
- 规则未命中 → LLM 轻量标注（一次调用标注整表列角色；或复用 `tableParse` 的 dim/measure 角色判定）

**1b. rows 粒度综合决策**（每行=一个检测项 vs 一个子指标 vs 跨行合并）——**多信号分级判定，规则优先 + LLM 兜底**：
- **信号**：① 列角色（有无 item 列 / dim 列）② 表结构（行数 vs 唯一 item 值数 / rowspan 合并）③ 表标题语义
- **Level 1 规则确定**（命中即定，不调 LLM）：
  - 有 item 列 + 无 dim 列 + item 值唯一 → `row_per_item`（每行一个检测项）
  - 有 item 列 + 有 dim 列（相/分接/侧/时间）→ `item_with_dims`（item 列分组，dim 列拆子指标，measured_values 按 dim 标注）
  - item 列重复 / rowspan 合并 → `merged_item`（按 item 分组，跨行合并子指标）
- **Level 2 LLM 兜底**：无明确 item 列，或规则信号冲突（如 dim 列存在但 item 值也重复）→ LLM 看表头 + 前 3 行判定粒度 + 分组键
- **输出**：`granularity ∈ {row_per_item, item_with_dims, merged_item}` + 分组键 + 子指标维度

**1c. 行→检测项**（按 1b 粒度）：
- `row_per_item`：每行 → 1 检测项 `{ name(item 列), measured_values[](measured 列 + unit 列), standard_value, item_conclusion }`
- `item_with_dims` / `merged_item`：按 item 分组 → 1 检测项，`measured_values[]` 聚合组内各行的 `{ param: dim 值, value, unit }`
- `section_ref` = 表格的 `section_ref`（**天然对齐**，无需模糊匹配）

**Step 2 — 文本型检测项（LLM 兜底，非表格部分）**
- 章节文本**剔除表格区域**后，LLM 提取纯文本检测项（如「外观检查：合格」这类无表格的结论）
- 判定规则同现状（含实测数据/检查结论的真实检测项，排除总则/签名/总体结论）
- 范围缩小：只处理非表格文本，避免与表格型重复

**Step 3 — 合并 + 去重 + 概念对齐**
- 表格型 + 文本型合并；按归一化名称去重（**表格型优先**，measured_values 以结构化表格为准）
- 概念对齐：检测项 name → 本体概念（`item_onto` measures 边，依赖 ontology 阶段，见 §4 阶段 6）
- RI 编号

**与 §5.4 表格标准化的关系**：§5.4 的「标准化前移」（`tableParse` → StandardTable）是**基础**；本设计在其上让 **StandardTable.rows（带 dim/measure 角色）直接驱动检测项提取**——不只是落库 + 事后回填，而是提取的主来源。数据流：`tableParse` 标准化 → StandardTable → 检测项从 rows 结构化提取 → measured_values 与表格**同源**。

**收益**：
- 检测项骨架来自结构化表格（确定性），LLM 只标注列角色 + 兜底非表格项
- measured_values 与表格同源（天然一致），**无需事后对账**
- 表格→检测项天然对齐（同表 rows），**消除 `section_ref` 模糊匹配**
- LLM 调用减少（列角色可规则化，非表格文本范围缩小）

**边界 / 开放问题**：
- **复杂表头**（多级表头 / 合并单元格）：`tableParse` 的 StandardTable 已处理 dim/measure 拆分；合并单元格需 popo 的 rowspan/colspan 信息
- **rows 粒度**：见 1b 综合决策（列角色 + 表结构 + 表标题多信号分级，规则优先 + LLM 兜底）
- **非表格项识别**：纯文本结论的检测项（无表格），LLM 兜底
- **表标题语义**：表标题（如「绕组直流电阻测量记录」）辅助检测项 name 规范化

## 6. mineru 回退设计（双侧）

> **2026-10-18 更新：本节已被取代，未开工即作废。** 实测：`traceview.rs:1289 mineru_page_map` 零调用（本节从未接线）；且上游已代际变化（MinerU 3.x → 4.0 扁平 `middle_json.json`、Popo 输出 `{blocks,toc}`），「从 TraceView 产物里找 mineru 兜底」的前提不再成立。新方案（TraceLink 自提 MinerU/Popo 任务 + 自持产物）见 `PARSE_PIPELINE_DESIGN.md`。以下内容保留作历史参照。

- **触发**：`popo/popo_result.json` 缺失，或 `status != completed` / `result.status != success`
- **标准侧**：从 mineru `content_list` 重建条款树（`text_level` → 层级、`page_idx` → 页码）
- **报告侧**：从 mineru `content_list` 重建章节结构 + 全文
- **日志**：任务日志记录解析来源（popo / mineru），供审计与问题定位
- **纯增量**：popo 存在且完成时行为完全不变（回退只在 popo 缺失/不完整时启用）

## 7. checkpoint 兼容
- `import_jobs` / `import_job_batches` 阶段名变化 → 新任务用新阶段名，旧任务 checkpoint 按旧名读取（**向后兼容读，不做数据迁移**）
- 本体子阶段独立 checkpoint：`scope_result` / `clause_onto_result`（标准）/ `scope_result`（报告，与标准共用列）；chapter_onto 无 checkpoint（单次调用，续跑重跑）
- 报告 items 批 checkpoint 保持 v2 格式 `{"v":2, "items":[...]}`

## 8. 验收标准
- **标准重导**：同一标准重导，条款树 / 本体标引 / 分类结果与旧流水线 diff 一致；LLM 调用次数下降（规则提取只针对可测条款）
- **报告重导**：同一报告重导，检测项 / 元数据 / 本体标引与旧流水线 diff 一致；`table_data` 落库为 StandardTable，与对齐侧 `parsePopoTable` 现解析结果 diff 一致；**表格型检测项的 measured_values 与 StandardTable.rows 同源一致**（非 LLM 抽取），文本型检测项有 provenance 标记（来源=表格 vs 文本 LLM）
- **手工冒烟**：标准 + 报告导入（含续跑 / 取消）+ 对齐冒烟（洛口主变报告 × GB50150，表格双管线 check 不劣化）
- **mineru 回退**：构造 popo 缺失的项目目录（标准 + 报告各一）→ mineru 回退成功导入

## 9. 范围外 / 开放问题
- **范围适配统一**（scope/applicability 三级机制）属 P4c，见 `SCOPE_ADAPTATION_DESIGN.md`；本文档的本体顺序为 P4c 的前置（P4c 依赖 P4b）
- **对齐流水线 Rust 后台化**属 P5（可选），不在本文档范围
- 开放：报告侧 `chapter_onto` 的 checkpoint 策略（现状无，续跑重跑）是否需要在重排时补 checkpoint 列

## 10. 工作量评估 + 优先级

| 项 | 规模 | 工作量 | 优先级 |
|---|---|---|---|
| 标准侧流水线重排（structure/meta/ontology/classify/extract 顺序调整） | 中 | 2-3 天 | P0 |
| 报告侧流水线重排（structure/meta/ontology/items 顺序调整） | 中 | 2-3 天 | P0 |
| 表格标准化前移（`tableParse` → StandardTable 落库，双端各解析一次 → 导入侧一次） | 中 | 2-3 天 | P0 |
| 基于结构化成果的待检项提取（列角色标注 + rows 粒度综合决策 + 行→检测项） | 大 | 3-5 天 | P0 |
| checkpoint 兼容（阶段名变化，向后兼容读，不做数据迁移） | 小 | 0.5-1 天 | P0 |
| ~~mineru 回退（双侧，popo 缺失/不完整 fallback）~~ | — | — | **作废**（从未接线；上游已代际变化，见 `PARSE_PIPELINE_DESIGN.md`） |
| classify 拆分 + 分类驱动提取（非可测条款不做规则提取） | 中 | 1-2 天 | P1 |

**小计**：
- **P0**（核心重排 + 待检项结构化）：9-14 天
- **P1**（mineru 回退 + 分类驱动）：3-5 天
- **全做**：12-19 天

**优先级逻辑**：
- **P0 先行**：流水线重排 + 表格标准化 + 待检项结构化——M2 核心价值（改善上游数据质量），且是 M3（统一提取 schema）+ M5（对齐）的前置
- **P1 可后置**：mineru 回退（健壮性）+ 分类驱动（省 LLM 调用）——不阻塞核心价值

**依赖**：
- M2 依赖 M1（结构重组：`jobs.rs` 2880 行拆分后再重排，否则改动风险高）

---

## 报告侧 ontology 阶段拆分（P4b 重排的最后一段，✅ 已完成）

> **状态**：已实施。`report_ingest.rs` 新增 `extract_report_concepts`（A 段：`concepts`+`properties`，不依赖检测项）与 `extract_item_measures`（B 段：`item_concepts`，concept 必须来自「A 段概念名 + 已有本体概念名」清单）；`report_pipeline.rs` 将 A 段前移到 `meta` 之后、`items` 之前，B 段留在报告入库 + 概念入库之后。检查点复用 `import_jobs.scope_result`，加 `concepts_done` / `measures_done` 两个标志位（无新迁移），断点续跑按标志分别恢复。保留 `extract_report_ontology`（合并版）供 `backfill_report_ontology` 启动兜底。`cargo test` 179 通过（含新增 `test_split_concepts_and_measures_prompts`），`vite build` 通过。**待人工验证**：一次真实报告导入（无 GUI 环境）。

### 为什么此前只做了标准侧
标准侧 P4b-1/P4b-2 已重排为
`parse → structure(toc/toc_check) → meta → ontology → annotate → merge → embed → finalize`。

报告侧目前仍是 `… → items → finalize → ontology → register → embed`，
`ontology` 无法前移的唯一原因：报告 ontology 的 LLM 提示词把三类产出混在**一次**调用里
（`report_ingest.rs::ontology_prompt`）：

| 产出 | 依赖 | 可否前移 |
|------|------|----------|
| `concepts`（设备/部件概念 + parent/aliases） | 仅需 meta + 正文 | ✅ |
| `properties`（电压等级/额定容量/制造厂…） | 仅需 meta + 正文 | ✅ |
| `item_concepts`（measures 边：检测项 → 概念） | **需 `item_names`** | ❌ 必须等 items |

即：只有 measures 边真正依赖检测项抽取结果，概念/属性并不依赖。

### 拆分方案
1. **A 段（概念抽取，前移到 `meta` 之后、`items` 之前）**
   - 新 `ontology_concepts_prompt(report_no, meta, text, existing_digest)` + 对应 schema
     （去掉「检测项名称」行与 `item_concepts` 规则）
   - 新 `extract_report_concepts(...)` → `{ concepts, properties }`
   - 紧接着 `scope::register_report_ontology(...)`，使概念 id 落库
2. **B 段（measures 边，保持在 `items` 之后）**
   - 新 `measures_edges_prompt(report_no, item_names, concept_digest)` + schema
     （只出 `item_concepts`；`concept_digest` 用 A 段注册**之后**的概念清单，
     保证 `concept` 字段能对上已存在的概念名）
   - 新 `extract_item_measures(...)` → `item_concepts`
   - 之后 `scope::register_item_ontology(...)`
3. **目标顺序**
   `parse → toc/toc_check → meta → concepts-ontology(A) → items → measures(B) → finalize → embed`
4. **检查点**：现有 `checkpoint_onto` 单点复用要拆成两个（A 完成 / B 完成各自可续跑），
   否则恢复时会把 A 的结果当成 B 的已完成状态。
5. **成本**：每次报告导入 +1 次 LLM 调用，但两次提示词都更小；
   收益是概念在 items 之前就绪，供后续统一 schema（M3）与条款级判定（P4c P1）使用。

### 风险（已缓解）
报告导入是主路径且含断点续跑语义，改动需配合真实报告回归：
概念复用率、`item_ontology` 覆盖率、中断恢复不重复计费。
已用两段独立检查点（`concepts_done`/`measures_done`）保证中断恢复不重复计费；
待一次真实报告导入回归确认概念复用率与 `item_ontology` 覆盖率。

- M2 是 M3（统一提取 schema）+ M5（对齐）的前置（上游数据质量决定对齐/验证上限）