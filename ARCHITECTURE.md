# TraceLink 架构与核心流程（细粒度）

> 状态：as-is 参考（2026-09-17 起草，重构方案 P1 交付物）· 最后校验：2026-09-24（WP-10：schema 版本 / 预检规则数 / 匹配阶段实现位置按代码更正）
> 与代码不符处以代码为准，并跑 `node scripts/doc-facts.mjs --write` 修正 §0。
> 粒度约定：每个流程拆到「阶段 → 方法（纯代码 / LLM）→ 输入 → 提取/计算字段 → 落库表 → checkpoint → 失败策略」。

## 0. 关键事实（由脚本从代码生成，勿手改）

<!-- BEGIN AUTO-FACTS —— 本块由 `node scripts/doc-facts.mjs --write` 从代码生成，请勿手改；改事实请改脚本 -->

| 事实 | 值 | 脚本读取的位置 |
|---|---|---|
| 数据库 schema 版本 | v66 | `trace-core/src/db/migrations.rs::CURRENT_VERSION` |
| 预检规则数 | 8（completeness / format / timeliness / consistency / rounding / timelogic / delta / cross_indicator） | `trace-core/src/preflight/rules.rs::P1_RULES` |
| Tauri 命令数 | 156 | `desktop-app/src/lib.rs::generate_handler!` |
| 前端 JS/JSX 文件数 | 145（(根) 2 · components 79 · data 3 · hooks 6 · lib 1 · llm 15 · ontology 6 · parse 3 · persistence 6 · utils 24） | `src/**` |
| Rust 模块文件数 | 102 | `trace-core/src/**/*.rs` |
| 前端测试文件数 | 34 | `tests/{test,e2e,eval}-*.mjs` |

> 本块之外若再出现同类数字，即为待修的手抄副本；跑 `./check.sh` 会校验本块是否仍与代码一致。
<!-- END AUTO-FACTS -->

## 文档索引（单一入口）

> 本文档是 as-is 架构（字段级）。其他文档按「**审视 → 执行 → 专项设计 → 阶段定义**」组织，从这里导航。
> **状态列的口径**（WP-10 统一，写进各文档自己的状态头）：
> `现行` = 描述当前代码，改代码前应读；`部分过期` = 结论仍有效但细节描述的是旧版本，引用前核对；
> `归档` = 只作历史/教训留存，**不作为现状依据**；`待办` = 描述尚未实现的目标。
> 各文档正文里凡是与代码冲突的具体数字（版本号/文件数/规则数）一律以 §0 生成块与代码为准。

| 文档                             | 角色                                                       | 里程碑 | 状态                                                                      |
| -------------------------------- | ---------------------------------------------------------- | ------ | ------------------------------------------------------------------------- |
| **本文档** `ARCHITECTURE.md`     | as-is 架构（字段级）+ 文档索引                             | —      | 现行（字段级细节仍可能滞后，冲突以代码为准）                              |
| `README.md`                      | 面向使用者：能力边界、安全说明、开发命令                   | —      | 现行                                                                      |
| `REMEDIATION_PLAN.md`            | **跨域优先级真源**：问题清单 + 44 工单 + 红线 + 实施记录   | R0-R6  | 现行（唯一"下一步做什么"的入口）                                          |
| `REFACTORING_PLAN.md`            | 阶段定义（P0-P6 改动/验收/红线 I1-I6）· **P0-P6 进度真源** | 全部   | 现行（I5 护栏已失效，见其文内标注）                                       |
| `DEVELOPMENT_PLAN.md`            | M0-M7 里程碑与工作量（执行视角史）                         | 全部   | 部分过期（"下一步"已并入 `REMEDIATION_PLAN.md`）                          |
| `DESIGN.md`                      | 视觉规范（UI 设计令牌 + 共享类）                           | —      | 现行                                                                      |
| `UI_DESIGN.md`                   | 信息架构与交互流程（五列工作台）                           | P2/P3  | 现行（§5 五列已实施，状态头 2026-09-24 校正）                             |
| `IMPORT_PIPELINE_DESIGN.md`      | 导入重排 + 待检项结构化设计                                | M2     | 现行（专项设计）                                                          |
| `SCOPE_ADAPTATION_DESIGN.md`     | 范围适配统一设计                                           | M3     | 现行（专项设计）                                                          |
| `ONTOLOGY_GOVERNANCE_DESIGN.md`  | 本体治理设计                                               | M4     | 部分过期（横向关系建议/批量挖掘仍未实现 → A6）                            |
| `PREFLIGHT_GATE_PLAN.md`         | 预检门禁设计（含未落地的规则扩编）                         | —      | 部分过期（**现行 8 规则**，文中 10 条为规划总数）                         |
| `ALIGNMENT_DESIGN.md`            | 对齐最佳实践的绿地设计                                     | M5     | **归档**（§12 五步已随 P6 全部落地，其"未实施"状态头自相矛盾）            |
| `OPTIMIZATION.md`                | 匹配算法调优待办                                           | —      | 部分过期（仍属待办，但受 R-I5 阻塞：WP-13 真实基线未建前禁止调参）        |
| `VERIFICATION_ALGORITHM_PLAN.md` | 验证三阶段算法方案                                         | —      | 部分过期（§二-§四 已落地，残余缺口见 `REMEDIATION_PLAN.md` A3/A4/A5）     |
| `BEST_PRACTICES_REVIEW.md`       | 跨模块最佳实践审视（首轮）                                 | —      | **归档**（描述 P5 后端化之前的世界；gap 已由 `REMEDIATION_PLAN.md` 重排） |
| `ALIGNMENT_AUDIT.md`             | 对齐事故审计（历史根因）                                   | —      | **归档**（教训已转化为 C1/C2 与事务覆盖门禁）                             |

> 本索引**不搬文件**：归档只体现在状态口径上。物理移入 `docs/history/` 要改 20 余处交叉引用，收益为零（读者判断"能不能当现状用"看的是状态头），故 WP-10 未做，留作可选整理项。

**按目的导航**：

- 了解现状（字段级）→ 本文档
- **下一步做什么 / 优先级 / 工单 / 红线** → `REMEDIATION_PLAN.md`（唯一入口；`DEVELOPMENT_PLAN.md` 只作里程碑史）
- 某模块的最佳实践 gap（首轮审视，P5 之前的世界）→ `BEST_PRACTICES_REVIEW.md`（**归档**，现行 gap 看 `REMEDIATION_PLAN.md` §2）
- P0-P6 进度与阶段定义 → `REFACTORING_PLAN.md`
- 某里程碑的详细设计 → 对应专项设计（M2-M5 见上表）

## 1. 整体分层（三位一体：workspace 三件套）

```
┌──────────────────────────────────────────────────────────────┐
│ web-ui/  前端（React，desktop + web 共用）                     │
│  UI 层  src/components/（三栏 + 抽屉 + 弹窗 + 导入向导）         │
│  状态层  src/data/（内存注册表：标准库 / 报告库 / 会话）          │
│  对齐编排  src/llm/（生命周期/进度/续跑/成本，无计算逻辑）        │
│  领域知识  src/ontology/（纯函数：概念树 + 属性匹配，零 LLM/DB）  │
│  传输层  src/persistence/transport.js（invoke↔fetch / listen↔SSE）│
├──────────────────────────────────────────────────────────────┤
│ 适配层（二选一，不复制计算）                                    │
│  desktop-app/  Tauri 壳：156 命令 + EventSink/WorkerContext 注入 │
│  api-server/   Axum：路由=命令名原样 + SSE 事件广播              │
├──────────────────────────────────────────────────────────────┤
│ trace-core/  引擎（零 Tauri 依赖，唯一计算真源）                │
│  db/       SQLite（schema 版本见 §0）                          │
│  paths/    专属项目文件夹（~/.TraceLink）路径唯一真源         │
│  import/   后台导入流水线（标准 / 报告，串行任务队列）           │
│  rules/    Zen 规则引擎（JDM 决策表）                          │
│  preflight 预检门禁（规则清单见 §0 + 跨指标域模板）             │
│  alignment 对齐引擎（匹配/验证/门控/矩阵 + 后台流水线 + 进度节流）│
│  events    EventSink trait + 事件名常量（传输无关层）            │
└──────────────────────────────────────────────────────────────┘
```

**前后端分工总原则**：

- **Rust 管**：数据存取、导入流水线（关窗不中断）、对齐流水线（匹配/验证/门控/矩阵，后台化 + 断点续跑 + 取消）、确定性规则求值（zen / preflight）、向量存取、LLM 调用、对齐进度节流
- **前端管**：对齐生命周期编排（状态标记 / 进度事件订阅 / 会话注册，经 `run_alignment` 命令）、UI 与实时披露（进度事件驱动）
- **交接契约**：Tauri command（`persistence/db.js` 是唯一前端入口）+ Tauri 事件（`import://progress` / `alignment://progress`；常量分别是 `import/jobs.rs::PROGRESS_EVENT`、`alignment/progress.rs::PROGRESS_EVENT`）
  > 曾有的 `backfill://progress` 通道与 `backfill_jobs` 表随启动期后台补全一起删除（v48，commit `75cdaff`）；本体标引改为**导入时完成 + 详情页按需重跑**（`rerun_standard_ontology` / `rerun_report_ontology`）。

### 落盘位置（专属项目文件夹）

- 位置优先级：`TRACELINK_HOME` 环境变量 > `~/.TraceLink`（与 TraceView 的 `~/.TraceView` 同风格）。唯一真源：Rust `trace-core/src/paths.rs`，JS `web-ui/scripts/lib/paths.mjs`（测试/脚本缺省库路径同源，`TRACELINK_DB` 可单独指定库）。
- 布局固定：根放 `tracelink.db`；一级子目录 `files/`（导入源文件副本）、`backups/`（备份 + `.sha256` sidecar）、`parse/`（MinerU / Popo 解析产物，见 `PARSE_PIPELINE_DESIGN.md` §5）、`exports/`。
- 兼容：首次启动若新位置无库而旧 `app_data_dir` 有库 ⇒ 一次性快照迁移（旧库 `integrity_check` 通过后 `VACUUM INTO` + 复制 `files/`，旧文件不删，留 `MIGRATION.md`）。备份不再散在项目根，改放 `backups/`（`list_backups` 与保留策略只认这里）。

### 解析链路 P0（自提 MinerU / Popo）

- **命令面**（`trace-core/src/import/parse/`）：`get_parse_settings` / `save_parse_settings` / `probe_parse_services` / `start_parse_job` / `list_parse_artifacts` / `get_parse_artifact`，前端封装在 `persistence/db.js`。
- **任务载体**：`import_jobs` 的 `kind='parse'` ⇒ 串行队列、`import://progress` 进度事件、取消与断点续跑沿用既有机制。阶段键 `submit_mineru → poll_mineru → fetch_artifact → submit_popo → poll_popo → adapt → done`（前端 `components/import/stageDefs.js::PARSE_STAGES`）。
- **产物自有**：`~/.TraceLink/parse/<doc_id>/` —— 稳定产物 `middle_json.json` / `markdown.md`，侧车 `mineru_job.json` / `popo_task.json` / `popo_result.json`；库里（`parse_artifacts`，v64）只存路径 + `sha256` + 服务版本/tier/模型 + 统计，大文件不进库。
- **复用语义**：`pdf_sha256 + mineru_tier + popo_model` 三元组一致才复用（改名、重投都不必再解析一次）；换 tier 或换模型视为不同证据，不复用。
- **取消语义**：Popo 无服务端取消 ⇒ UI 只说「已停止等待，服务端任务可能仍在运行」，不写成「已取消任务」（`JobCard` / `ImportJobDetailDialog` 按 `kind==='parse'` 分支）。
- **UI 入口**：设置页 `components/parse/ParseSettingsPanel.jsx`（端点 / tier / ocr_mode / Popo 模型 / 轮询与超时 / 出境开关 / 探活）；数据资料库头部「解析 PDF」`components/parse/ParseImportDialog.jsx`、「解析产物」`components/parse/ParseArtifactsDialog.jsx`（后者在 `artifacts_present=false` 时如实显示「产物已清理，无法复现解析」）。
- **尚未接线**：解析产物还没有接进标准/报告导入（WP-C 适配层未落地）⇒ 当前只产生产物与溯源，导入仍走 TraceView 产物通道。

---

## 2. 标准导入流水线（字段级）

**运行层**：Rust 后台 worker（`import/jobs.rs::run_standard_job_core`），串行队列，关窗/重启不中断。
**输入**：TraceView 项目目录（`~/.TraceView/<项目>/`：project.json + popo tree + mineru content_list）。
**输出**：`standards` / `clauses` / `standard_chapters` / `chapter_ontology` / `clause_ontology` / `standard_ontology` / `ontology_concepts` / `ontology_properties` / `embeddings` / `domain_suggestions`。

### 阶段总表

| #   | 阶段           | 方法               | 提取/计算内容                                      | checkpoint                                      | 失败策略                        |
| --- | -------------- | ------------------ | -------------------------------------------------- | ----------------------------------------------- | ------------------------------- |
| 0   | `parse`        | 纯代码             | 条款树 + 原始目录 + 元数据初值                     | —                                               | 失败即任务失败                  |
| 1   | `meta`         | LLM                | 标准元数据 6 字段（编号/名称/性质/时效/代替/范围） | `import_jobs.meta_result`                       | 回退规则式值，不阻塞            |
| 2   | `toc`          | LLM                | 目录标准化（层级/编号/标题）                       | `import_jobs.toc_result`                        | 回退规则式标准化                |
| 3   | `toc_check`    | 纯代码             | 条款层级重构（parent/chapter 重算）                | —                                               | —                               |
| 4   | `annotate`     | LLM（8 条/批）     | 条款标引 7 组字段（含规则/方法/限值提取）          | `import_job_batches`（批级）                    | 批内重试 ≤1（批大小减半）       |
| 5   | `scope`        | LLM + 纯代码       | 范围原文 + 标准级概念/属性                         | `import_jobs.scope_result`                      | 非致命，跳过不阻塞              |
| 6   | `chapter_onto` | LLM（每标准 1 次） | 章节适配范围 + 章节主题概念                        | 无（单次调用，续跑重跑）                        | 非致命                          |
| 7   | `clause_onto`  | LLM（8 条/批）     | 条款→概念/属性谓词边                               | `import_jobs.clause_onto_result`（批索引 JSON） | 非致命；状态+失败计数防无限重试 |
| 8   | `embed`        | LLM API            | 可测条款向量                                       | —                                               | 静默降级（向量路缺失）          |
| 9   | `finalize`     | 纯代码 + LLM       | 入库 + 完整性校验 + 领域分类建议                   | —                                               | 完整性问题记 warnings           |

### 目标流水线顺序（重设计方向，待评审）

**现状顺序**：parse → meta → toc → toc_check → annotate → scope → chapter_onto → clause_onto → embed → finalize

**目标顺序**：parse → structure → meta → ontology（scope → chapter_onto → clause_onto）→ classify → extract → embed/finalize（结构 → 元数据 → 本体 → 分类 → 分类驱动提取）。

> 详细设计（阶段表、本体自上而下顺序依据、mineru 回退、验收）见 `IMPORT_PIPELINE_DESIGN.md` §3。

### 各阶段明细

**① parse（纯代码，`traceview.rs`）**

- 输出 `ParsedStandard`：
  - `standard_no` / `standard_name`：**规则式初值**（根标题=编号、首个无编号根级标题=名称，可能误判 → ② 校正）
  - `project_name`：TraceView 项目名（常为「编号+名称」，供 ② 参考）
  - `clauses[]`：`clause_id / title / content / level / parent_id / chapter_id / chapter_title / section_id / section_title / source_page`
  - `toc[]`：popo 原始目录条目（`numbering / title / level / page / confidence / source`；level 可能损坏，实测出现 -1/153）
  - `raw`：原始对象 JSON 备份
- PDF 路径：project.json → `PdfPath` → `standards.pdf_path`（v29，项目文件夹移动后预览不失效）

**② meta（LLM，`meta.rs`）——标准元数据识别**

- 输入：项目名 + 根标题（候选编号）+ 顶层章节标题（≤15）+ 开头条款正文（前 10 条 × 500 字，总预算 6000 字符）
- 提取字段（→ `standards` 表）：

| 字段             | 含义               | 提取规则要点                                                                                      |
| ---------------- | ------------------ | ------------------------------------------------------------------------------------------------- |
| `standard_no`    | 标准编号           | 保留原文写法；多编号取主标准（不取引用标准）；**排除 UDC/CCS/ISBN 分类/书号编码**（封面误判案例） |
| `standard_name`  | 标准中文名称       | 不用「前言/引言/目次/范围」等章节标题充当；公告开头时跳过公告页                                   |
| `nature`         | 性质（级别）       | `强制性` / `推荐性`（GB/T、T/ 等）；无法判断 null                                                 |
| `version_status` | 时效状态           | `现行` / `废止`；无法判断 null                                                                    |
| `supersedes`     | 代替的旧版标准编号 | 文本写明「代替 XXXX」时提取                                                                       |
| `scope_note`     | 适用范围一句话概括 | 依据「范围」章节                                                                                  |

- 校验：编号/名称空值、UDC/ISBN 前缀判无效；外层引号（ASCII+弯引号）剥离
- checkpoint：`import_jobs.meta_result`（续跑直接复用）；LLM 失败 → 回退 ① 的规则式值

**③ toc（LLM，`toc.rs`）——目录标准化**

- 输入：popo 原始 toc 条目
- 提取：`entries[] { idx, no, title, level }`（层级按编号深度确定，去噪）
- 失败回退：规则式标准化（编号深度定层级，保留全部条目）

**④ toc_check（纯代码）——条款层级重构**

- toc 条目 ↔ 树条款匹配：node_id 直连 → 编号 → 标题+页码
- 匹配到的用 toc 层级；未匹配的按编号深度/树层级（过滤损坏值）
- toc 有编号但树中缺失 → 补 stub 条款（content 为空）
- 按文档序 + 层级重算 `parent_id / chapter_id / chapter_title`

**⑤ annotate（LLM，`annotate.rs`）——条款标引（核心提取阶段）**（目标顺序中拆为 classify + extract 两阶段，见上方「目标流水线顺序」）

- 批处理：8 条/批，正文截断 800 字/条；prompt 注入标准编号/名称/scope_note
- 每条款提取字段（→ `clauses` 表）：

| 字段                               | 含义                     | 取值/规则                                                                                                                               |
| ---------------------------------- | ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| `requirement_type`                 | 条款性质                 | `mandatory`（应/必须）/ `conditional`（当/若/视…而定）/ `optional`（可/宜）                                                             |
| `is_testable_item`                 | 是否可测条款             | 是否定义了具体试验/检测/检查项目                                                                                                        |
| `trigger_condition`                | 触发条件                 | 条件条款的触发条件**原文**，否则 null                                                                                                   |
| `test_requirement.item_name`       | 检测项目规范名称         | 可测条款才有                                                                                                                            |
| `test_requirement.item_aliases`    | 别名/简称                | 2~5 个（吸收「主变」vs「电力变压器」类差异）                                                                                            |
| `test_requirement.test_method_ref` | **方法提取**             | 试验方法或引用条款                                                                                                                      |
| `test_requirement.limits[]`        | **规则提取（判定限值）** | `{ apply_to 适用对象/条件, type: threshold\|qualitative, accept_criteria 判定口径(引原文), max_pct 数值百分比阈值 }`；无明确限值=空数组 |
| `test_requirement.keywords`        | 项目关键词               | 2~5 个                                                                                                                                  |
| `keywords`                         | 条款领域关键词           | 2~5 个                                                                                                                                  |
| `applies_to.适用对象`              | 适用性标注               | string/array；通用条款填「通用」（章级/条款级三层合并在对齐侧做）                                                                       |

- 校验重试：validate 失败 → 重试 ≤1 轮，批大小逐轮减半（8→4→2），让模型专注困难条款
- `clause_role`：纯代码 `detect_clause_role(title, content)` 判定（入库时计算）
- 批级 checkpoint：`import_job_batches`（已完成批续跑直接复用，不重复调 LLM）

**⑥ scope（LLM + 纯代码，`scope.rs`）——范围抽取 + 标准级本体标引**（范围适配统一机制见 §5）

- 范围原文定位（纯代码）：chapter 1 或标题含「范围/总则/适用范围」→ 截断 3000 字
- LLM 提取（→ `standard_ontology` + 本体库）：
  - `scope_text`：范围原文
  - `concepts[]`：`{ name, description(≤30字), parent, kind: equipment\|material\|system\|process\|generic, aliases }`
  - `properties[]`：`{ name, value, valueType: enum\|ordered_enum\|range\|text, unit }`
- 纯代码推导：`part / part_title`（部分号，从 standard_no 确定性提取，如 `Q/GDW 11651.1—2017` → 1）
- `plan_ontology`（纯函数）：概念对齐（复用/新建）+ 挂父 + 属性 → 标引条目；`register_standard_ontology`：upsert `ontology_concepts` / `ontology_properties` + 写 `standard_ontology`
- **非致命**：无范围文本 / LLM 失败 → 跳过，不阻塞主流程

**⑦ chapter_onto（LLM，`chapter_onto.rs`）——章节级本体标引（L3）**（范围适配统一机制见 §5）

- 每标准一次调用；每章提取：
  - `scope`：该章**自身显式声明**的适配范围（如「本章适用于油浸式变压器」）
  - `scope_declared`：严格性标志 → `scope_source=declared` 的章节在对齐时可作**章节级硬门控**（可审计）
  - `concepts[]`：章节主题概念（必须来自文档概念清单；确属新词 ≤8 字并给 parent）
- 落库：`standard_chapters` + `chapter_ontology`

**⑧ clause_onto（LLM，`clause_onto.rs`）——条款级本体标引（L4）**

- 只抽 `is_testable_item=1` 的条款；8 条/批，正文截断 400 字
- prompt 注入「文档门控概念 digest」（本文档概念必含 + 已有本体全量/检索）
- 每条款提取：`links[] { concept, parent, ... }` 谓词边（条款 → 概念/属性）
- 新概念解析复用 `plan_ontology`（建节点/插中间/防环）
- 状态机（防无限重试）：`standards.clause_onto_status`（NULL=未尝试/失败可重试，`done`=有数据，`empty`=已尝试无内容，`failed`=有可测条款但 0 条边，v30）+ `clause_onto_fail_count`（v28，≥3 停止自动补跑；详情「重新标引」以 `force` 越过该上限）
- **状态只有一个写入口**（WP-11 C2）：`finalize_clause_onto_status(conn, standard_id)` 按库内实况（可测条款数 + `clause_ontology` 边数）推出状态，导入完成块 / 补跑空条款 / LLM 失败臂 / 成功臂四个落点统一走它；旁路直接写 `set_clause_onto_status(` 由结构门禁 `clause_onto_status_is_written_only_by_finalize` 判红。理由：重新导入时 `save_standard_core` 的 `DELETE FROM clauses` 会 FK 级联清空 `clause_ontology`，**旧 `done` 不会自己变** —— 状态必须由数据推出，不能由调用方自述
- **先算后删**（WP-11 C3）：`run_standard_ontology_stage`（详情「重新标引本体」）不再在调用 LLM 前清空旧本体，`report_ingest` 的旧标引清理也已挪到写入步骤；覆盖删除由四个 `register_*` 在各自事务内完成。对齐前另有非阻断体检 `check_ontology_integrity`（数实况边数而非读状态列，防御历史脏库）
- 触发方式（WP-10 校正）：**导入时标引 + 详情「重新标引本体」按需重跑**（`rerun_standard_ontology`，worker 线程）。原「启动兜底 `backfill_clause_onto`（失败计数 <3 才补）」已随 v48 删除 `backfill_jobs` 一并移除 —— 启动期不再扫描。

**⑨ embed（LLM API，`embed_clauses`）**

- 可测条款（title + keywords 拼接）→ 向量 → `embeddings`（collection=`clause`）
- 失败静默降级（对齐侧向量候选路缺失，keyword/concept 路不受影响）

**⑩ finalize（纯代码 + LLM）**

- 入库：`INSERT standards`（含 `scope_metadata`、`pdf_path`）+ `INSERT clauses`（全部标引字段 + `clause_role`）+ `register_chapters`
- 完整性校验：章节结构缺失（`standard_chapters` 空）/ 章节本体缺失（`chapter_ontology` 空）→ 记 warnings（对齐侧质量门控依据）
- 领域分类建议（LLM，`classify_domain`）：输入=编号/名称/适用范围/章节标题（≤15）/典型关键词（≤20）+ 已有领域列表 → 输出 `{ domain, confidence, reasoning }` → `domain_suggestions`（status=pending，**待人工确认**后才绑定 `standard_domains`）

---

## 3. 报告导入流水线（字段级）

**运行层**：Rust 后台 worker（`run_report_job_core`），与标准导入共用串行队列。
**输入**：TraceView 报告项目目录。
**输出**：`reports` / `report_items` / `report_ontology` / `item_ontology` / `embeddings`。

### 阶段总表（现状）

| #   | 阶段                | 方法              | 提取/计算内容                                             | checkpoint                                          | 失败策略                     |
| --- | ------------------- | ----------------- | --------------------------------------------------------- | --------------------------------------------------- | ---------------------------- |
| 0   | `parse`             | 纯代码            | 全文（带页码标记）+ 章节结构 + 表格节点                   | —                                                   | 失败即任务失败               |
| 1   | `meta`              | LLM（单次）       | 报告元数据 16 字段（含三个日期）                          | `import_job_batches`（batch 0）                     | 回退空元数据，不阻塞         |
| 2   | `toc` / `toc_check` | 纯代码            | 章节结构校验（标题/章号/页码/正文/唯一性 5 项）           | 无（确定性，续跑重推导）                            | 无目录 → 全文单章回退        |
| 3   | `items`             | LLM（按章节逐批） | 检测项 6 字段（含实测值/方法/单项结论）                   | `import_job_batches`（batch 1..N，v2 格式）         | 批失败→任务失败（可续跑）    |
| 4   | `finalize`（内存）  | 纯代码            | 去重合并 + RI 编号 + 表格注入 + 领域解析                  | —                                                   | 0 检测项→任务失败            |
| 5   | `ontology`          | LLM（单次）       | 报告级概念/属性 + 检测项 measures 边                      | `import_jobs.scope_result`（与标准侧 scope 共用列） | 非致命；状态+失败计数（v32） |
| 6   | `save`              | 纯代码            | 入库（reports + report_items）+ 本体注册（FK 须在入库后） | —                                                   | 任务失败                     |
| 7   | `embed`             | LLM API           | 检测项向量                                                | —                                                   | 静默降级                     |
| 8   | `done`              | 纯代码            | 完整性校验 + 状态落库                                     | —                                                   | warnings                     |

### 目标流水线顺序（与标准导入对齐，重设计方向，待评审）

**现状顺序**：parse → meta → toc/toc_check → items → finalize(内存) → ontology → save → embed → done

**目标顺序**：parse → structure → meta → ontology（report_onto → chapter_onto，按章节）→ items → item_onto + table（表格标准化）→ embed → finalize（与 §2 标准侧同构）。

> 详细设计（阶段表、本体顺序依据、表格标准化前移、验收）见 `IMPORT_PIPELINE_DESIGN.md` §4-§5。

### 各阶段明细（现状，字段级）

**① parse（纯代码，`traceview.rs::parse_report`）**

- **popo 硬依赖**：`popo/popo_result.json` 须 `status=completed` 且 `result.status=success`，否则任务失败（mineru 未接线，同标准侧 A9）
- 输出 `ParsedReport`：
  - `report_id`：`RPT-` 前缀 + 编号净化（中文保留；纯符号编号回退 djb2 哈希）
  - `report_no` / `report_name`：产物无独立编号字段，回退项目名（导入后可在报告库修改）
  - `content`：带 `[P{n}]` 页码标记的全文（标题+正文，文档顺序）
  - `sections[]`：章节结构 `{ title, page, text }`（`join("\n") == content`，供**结构感知分片**）
  - `tables[]`：表格节点 `{ section_ref, content(HTML), table_data{ title, headers[], rows[] } }`（`section_ref`=最近祖先标题 level 1-3）
  - `page_count` / `raw`

**② meta（LLM 单次，`report_ingest.rs`）——报告元数据识别**

- **输入**：`report_no` + 全文前 `META_TEXT_LEN=4000` 字符；**checkpoint**：`import_job_batches` batch 0（续跑复用）
- **失败策略**：LLM 失败/非对象 → 回退空元数据 `{}`，**不阻塞**（与标准 meta 一致）
- 提取 16 字段（schema `required: [declared_standards, subject]`，→ `reports` 表）：

| 字段               | 含义                         | 字段                   | 含义                                                                |
| ------------------ | ---------------------------- | ---------------------- | ------------------------------------------------------------------- |
| `product_name`     | 样品名称                     | `test_date`            | 试验日期                                                            |
| `product_model`    | 型号                         | `received_date`        | 接收/送检日期（v36，时间逻辑校验用）                                |
| `voltage_class`    | 电压等级                     | `report_date`          | 报告出具/签发日期（v36）                                            |
| `capacity`         | 容量                         | `test_env`             | 试验环境（如「温度 18℃」）                                          |
| `connection_group` | 接线组别                     | `declared_standards[]` | **声明执行的标准编号列表**（required，预检时效性/声明就位检查依据） |
| `tap_type`         | 调压方式                     | `front_conclusion`     | 报告总体结论（内部逻辑自洽检查对照用）                              |
| `installation`     | 安装场合（如「变电站主变」） | `domain`               | 报告所属领域（电力/出版…）                                          |
| `manufacturer`     | 制造商                       | `subject.适用对象`     | 报告主题对象（required，标准适用性匹配用）                          |

**③ toc / toc_check（纯代码，无 LLM）**

- 章节结构来自 parse 的 popo tree（**报告侧无 LLM 目录标准化**，与标准侧不同）
- `check_toc` 5 项校验（确定性，续跑重推导，无 checkpoint）：
  1. 标题完整性：缺失 → 补「第 N 节」
  2. 章号连续性：仅告警（lo~hi 间缺号）
  3. 页码：缺失 → 沿用前章节；乱序 → 告警
  4. 正文非空：仅告警（空章节将提取不到检测项）
  5. 标题唯一性：仅告警
- 无章节结构 → 全文作为单章节回退（表格感知切分）

**④ items（LLM 按章节逐批，`report_ingest.rs`）——检测项提取（核心提取阶段）**

- **分片**：`plan_section_batches`——batch 0 预留给 meta；每章节未超 `CHUNK_SIZE=5000` 字符占 1 批，超限章节内部**表格感知切分**（`chunk_text`，边界落表格内则扩到闭合）；计划由章节结构确定性推导（续跑 batch_idx↔章节对应不变）
- **prompt**：`report_no` + 当前章节标题 + 文本片段
- **判定规则**（prompt 内，「如何确定一个检测项」的核心）：**只提取真实检测/试验/验证项目（含实测数据或检查结论的条目）**；**排除**总则、签名页、总体结论页。章节感知：`section_ref` 优先取当前章节标题的数字前缀
- **checkpoint**：`import_job_batches` batch 1..N，**v2 格式** `{"v":2, "items":[...]}`（v1 裸数组视为未命中重新提取）
- **失败策略**：批 LLM 失败 → 任务失败（`?` 传播，可续跑重试）
- 每检测项提取字段（schema `required: [name, measured_values]`，→ `report_items` 表）：

| 字段                | 含义                                                                                         |
| ------------------- | -------------------------------------------------------------------------------------------- |
| `name`              | 检测项目名称（required，保留原文）                                                           |
| `section_ref`       | 所属章节号（如「3」，优先取当前章节标题数字前缀）                                            |
| `page_no`           | 页码（可识别时，溯源定位用）                                                                 |
| `test_method`       | **方法提取**：试验方法（如「直流电桥法」）                                                   |
| `item_conclusion`   | 单项结论（如「合格」）                                                                       |
| `measured_values[]` | **实测值提取**：`{ param 参数名, value 值(保留原文，含范围/三相值), unit 单位 }`（required） |

**⑤ finalize（内存，纯代码）**

- **去重合并** `dedup_items`：按归一化名称（去空白）去重；跨分片重复项**合并 measured_values**（按 `param|value` 去重）、补全缺失字段（section_ref/page_no/test_method/item_conclusion）
- **RI 编号**：`RI-001`…（按去重后顺序）
- **表格注入**：按 `section_ref` 模糊匹配（`ts.contains(item_section) || item_section.contains(ts)`）把表格 `table_data` 原样挂到 `item.table_data`（**现状脆弱，见「表格数据的提取与标准化」**）
- **领域解析**：LLM 抽的 `domain` 字符串 → 匹配已有领域（精确/包含，归一化去空白），**不自动创建**；命中写 `domain_id`
- **致命校验**：去重后 0 检测项 → 任务失败（「未提取出任何检测项」）

**⑥ ontology（LLM 单次）——报告级本体标引（L5）**

- **输入**：`report_no` + 元数据（`format_meta_lines` 中文标签行，避免 LLM 抄英文字段名）+ 检测项名称 + 全文前 4000 字符 + `existing_digest`（`smart_digest` 自生长：小本体全量 / 大本体向量检索 top-k，query=报告编号+检测项名）
- **checkpoint**：`import_jobs.scope_result`（与标准侧 scope 共用列）
- 提取（与标准侧 scope schema 同构 + measures 边）：
  - `concepts[]`：`{ name, description, parent, kind, aliases }`（报告涉及的设备/系统/材料）
  - `properties[]`：`{ name, value, valueType, unit }`（被试设备属性实测值，如 电压等级=110kV）
  - `item_concepts[]`：`{ item, concept, property }`（**measures 边**：检测项 → 所测概念/属性，概念中介候选路数据源）
- **失败策略**：非致命；状态机 `reports.report_onto_status`（NULL/processing/done/empty/failed，由 `report_ingest.rs::set_report_onto_status` 写）。**WP-10 校正**：`report_onto_fail_count`（v32）与"失败 <3 才进启动兜底"的重试闸门已随启动补全一起失效 —— 现在只有导入时与详情手动重跑两条路，该列**只写不读**（`report_pipeline.rs:671` 成功时清零），属 WP-08 的死列候选。

**⑦ save（纯代码，`save_report_to_db`）**

- `INSERT OR REPLACE reports`（20 列，含 `domain_id` / `pdf_path`）+ `DELETE report_items` + `INSERT report_items`（9 列，含 `table_data`）——**幂等覆盖**
- **本体注册在入库后**（FK 约束：`report_ontology` / `item_ontology` 引用 `report_id` / `item_id`）：`register_report_ontology` + `register_item_ontology`（L5 measures 边）
- 原始备份：`files/rpt/<report_id>/traceview_source.json`

**⑧ embed（LLM API）**

- 检测项 `name + test_method` → `embed_batch`（20 条/次）→ `embeddings`（collection=`report_item`，`ref_id = "report_no#item_id"`）；失败静默降级

**⑨ done（纯代码）**

- 完整性校验：`report_ontology` 空 → warning + `report_onto_fail_count++`；`item_ontology` 空 → warning；有标引 → `done` + 计数清零
- `import_jobs=completed` + `result_report_id`

### 表格数据的提取与标准化（报告特有）

**现状**：parse 提取 popo `table` 节点（`{ title, headers[], rows[] }` + `section_ref`）→ finalize 按 `section_ref` 模糊匹配注入 `item.table_data`（原始 JSON blob 落库）；标准化在对齐/校验侧按需解析（`tableParse`/`tableNorm`/`tableType`），导入与校验各解析一次。

> 现状问题（关联脆弱 / 双端重复解析 / 未与 measured_values 对账）、已有前端工具链、目标设计（标准化前移到导入阶段 + 稳健关联 + measured_values 回填/校验）见 `IMPORT_PIPELINE_DESIGN.md` §5。

---

## 4. 对齐流水线（字段级）

**运行层**：前端 webview（LangGraph）。入口统一：`runAlignmentLifecycle`（发起对齐 AlignStep / 会话恢复 useSessionResume 共用）。
**输入**：已标引的标准（含 L3/L4 本体、scope_metadata）+ 已标引的报告（含 L5 本体、itemOnto）。
**输出**：session（`mappings` / `unmatched` / `verification` / `check_plans` / `output`）→ 落库 + 内存注册。

### 匹配阶段（`alignment/orchestration/mod.rs::run_stage_matching` → `matching.rs::run_matching`）

按标准循环（`for std in &standards`），每标准内部为**顺序阶段**（WP-10 校正：P5 后端化后不再是 LangGraph 图，前端 `pipeline.js` / `matchingGraph` 已删；原「Send 按条款并行」现为逐条款串行，整体并发度由 `run_alignment` 的 `spawn_blocking` + LLM 串行锁决定）：`prefilter → match → planReview → review → finalize`；prefilter 无候选 / planReview 无复核队列 → 直接 finalize。

| 步骤                | 方法                       | 内容                                                                                                                                                                                                                             |
| ------------------- | -------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 标准级门控          | 纯代码 + LLM               | ① 领域门控（领域不交集）② **本体门控**（standard_ontology vs report_ontology，LLM 复核）③ 回退 scope_metadata 门控（设备词表 + 电压区间，LLM 复核）；**声明标准集合豁免**（报告声明是最强信号，不跳过）；废止标准硬门控。详见 §5 |
| 章节级硬门控        | 纯代码 + LLM 复核          | 设备词收窄（章标题词表）∪ 声明范围硬门控（`chapter_ontology` 概念维度 + 设备词维度，scope_source=declared）+ LLM 批量复核（失败维持规则判定）；被排除章节条款 → `unmatched`（reason=章节不适用）。详见 §5                        |
| prefilter           | **纯代码**                 | 适用性三层合并 + 章节虚拟条款 + **三路候选**（keyword/vector/concept）+ 负例抑制 + 候选集构建/排序/截断（见下）。无候选回退全量（保召回）                                                                                        |
| match               | LLM（Send 按条款并行）     | 每条款对候选集逐条判定 → `judgments[]`（见下）                                                                                                                                                                                   |
| planReview → review | LLM（Send 按复核队列并行） | low 全量 + medium 非 exact → 复核队列二次判定（复核结果覆盖初判）                                                                                                                                                                |
| finalize            | 纯代码                     | `assembleMatching`：组装 `mappings` + `unmatched`（见下）                                                                                                                                                                        |
| 引用链展开          | 纯代码                     | 已匹配条款沿引用边（L6 clause_relations）展开 → 被引用条款标记「引用覆盖」                                                                                                                                                       |

**prefilter 四路候选**（生产实现 `alignment/candidates/build.rs::build_clause_candidates`；前端克隆件 `candidateSet.js::buildClauseCandidates` 与之由 `tests/fixtures/prefilter_candidates.json` 双向契约钉住，见 §12）：

- **适用性**：`effectiveMeta` = 章级（`deriveChapterScope` 条款标注推导）← 条款级三层合并（`mergeAppliesTo`，「通用」不覆盖上级）+ 章级范围 **union 进条款 applies_to**（只增不减，防子部件条款对整机报告假阴性）+ `normalizeAppliesTo` 词表归一；`isApplicable` 不通过 → `skipped`。**章级范围带来源**（`ChapterScope`：`Annotated` 由条款标注众数推导 / `TitleInferred` 由章标题正则猜）：报告 `subject` 给不出「适用对象」（缺键 / 空 / 「通用」）时只撤掉 `TitleInferred` 那一层（`relax_without_subject_signal`，WP-09c）—— 因为**同一输入下章节硬门控是放行的**（golden `case-chapter-no-subject-pass`：不因缺设备误删章节），两个门控方向相反会让"报告少写一个设备字段"变成一整章静默漏检。条款自己的 `applies_to` 与 `Annotated` 章级范围**照旧拦截**（钉在 `candidates::tests` 两条单测里）
- **章节虚拟条款**（v19）：`test_mode='chapter'` 的章节整体作为可检单元（`clause_id='CH:<章号>'`，keywords=章内条款标题词 top10）
- **keyword**：`clauseKeywords`（标题 + keywords + `test_requirement.item_name/aliases/keywords`）→ 正向包含（关键词 ⊆ 项全文）+ 反向包含（项名称 ⊆ 关键词，名称 ≥4 字防短词误中）+ **2-gram 模糊匹配**（关键词 ≥4 字，包含率 ≥0.6，中文同义不同词）
- **vector**：批量生成适用可测条款查询向量（一次 embedding）→ `report_item` 库检索 topK=10 → 余弦 minScore=0.5 过滤（settings 可配）；embedding 不可用静默降级
- **concept**（v15，本体图谱）：L4 `clauseOnto` vs L5 `itemOnto`，概念相关 → 候选。**候选判定**（`conceptHitsForClause`）：祖先匹配**单向**（条款概念须是项概念的祖先或相等，项至少和条款一样具体，防父概念过宽）+ 横向关系（`part_of`/`measures`/`related_to`，对称，含复核沉淀边，让「主变—主变压器」召回）。**评分**（`conceptScoreForPair`，取最优关系）：equal→1.0 / 条款是项祖先差 1 层→0.8、差 2+ 层→0.5 / 横向关系→0.6×边置信度（低置信边降权）/ 项是条款祖先（项更宽泛）→0.3 / **语义 fallback（P6）**：无显式本体边时用概念 embedding 余弦（弱信号，封顶 0.4）。概念索引 = 全局关系 ∪ 复核沉淀边（Rust 按 scope 过滤）；无标引静默降级
- **合并（P6）**：`concept_matched ∪ keyword ∪ vector ∪ concept` → 按 **`fused_confidence` 降序**稳定排序（`concept_matched` ⇒ 1.0；否则 `base = max(concept_score, keyword?0.4, vector?0.3)`，≥2 路命中再 `+0.1`，封顶 1.0）→ **截断 `MAX_CANDIDATES_PER_CALL=12`**（防 LLM 输出超 maxTokens 被截断；该常量已收进契约 fixture，两侧各自断言）→ 来源归因 `item_source`（`clause_id#item_id → {concept_matched, keyword, vector, concept, fused_confidence}` **五键，对被截断的命中同样记录**，UI 溯源 + 评测归因）与 `candidate_source`（六键计数）
- **concept_matched（P6 第一信号）**：检测项自身经 `test_item.rs` 归一后直接命中标注概念，强于图谱推导的 concept 路。**前端不复刻该输入推导**（克隆件由 fixture 显式喂入），故 `scripts/eval/run.mjs` 报告里此列恒 0，属实现面边界而非漏测
- **负例抑制**（A2）：`listReviewNegatives` → 被驳回项从候选集移除（抑制假阳性）

**concept 路数据来源与冷启动限制**：

- **横向关系边来源**：`part_of`/`measures`/`related_to` 边来自 ① 标准侧 scope 阶段 LLM 从范围文本提取（`concept_relations`，prompt「仅当范围文本明确体现关系时抽取」→ **稀疏**）② A2 复核沉淀（`review_concept_links`，随使用积累，**冷启动为空**）。**报告侧不提取横向关系**（只提取 concepts 层级 + item_concepts measures 边）
- **概念 embedding**（语义 fallback 用）：标准侧 scope 阶段 `ensure_concept_embeddings` + 前端 `embedConcepts` 生成（collection=`concept`，文本=名+别名）
- **冷启动限制**：新标准/新报告时横向关系稀疏（标准侧范围文本未必明确体现 + 复核沉淀为空），concept 路主要靠**祖先/equal 关系**（依赖概念对齐质量）+ 语义 fallback（封顶 0.4）
- **优化方向（未立项）**：① 报告侧 ontology 也提取横向关系（对称标准侧，最直接）② 放宽 scope 阶段抽取 prompt（有幻觉风险）③ 领域知识预置常见 part_of 关系作种子。另注意 `measures` 边双重含义（item→concept vs concept→concept）

**match / review（LLM 判定 + 复核）**：

- **match**（Send 按条款并行）：`structuredCall(clauseMatchSchema, matchPrompt(standard, clause, candidates, domain, conceptCtx, chapterCtx))` → 每条款对候选逐条判定 `judgments[] { item_id, matched, match_type: exact|semantic|partial, similarity_score, confidence: high|medium|low, name_similarity, keyword_overlap }`
- **planReview**（纯代码）：复核范围 = `low` 全量 + `medium` 非 exact（semantic/partial 假阳性风险高；exact 名称高度一致风险低）
- **review**（Send 按复核队列并行）：`structuredCall(matchJudgmentSchema, matchReviewPrompt(...))` → 复核结果覆盖初判

**finalize（`assembleMatching`，纯代码）**：

- **有效判定**：复核结果覆盖初判（`eff` map，`clause_id#item_id` 键）
- **跨条款冲突**：同一报告项被 ≥2 条条款命中 → `match_evidence.conflict=true`（供人工关注）
- **mappings[]**：`{ standard_ref{standard_id, clause_id}, report_ref{item_id}, match_type, similarity_score, confidence, match_evidence{name_similarity, keyword_overlap, candidate_source, conflict}, review{status: low→pending / 其他→confirmed, reviewer, reviewed_at} }`
- **unmatched**：`{ standard_clauses_without_match（预筛跳过 + 有候选但全判不匹配；reason 按 requirement_type：mandatory→必检项缺失 / conditional→条件项待确认 / optional→可选项未进行）, report_items_without_match（未匹配到条款，超范围/自创排查）, chapter_gates }`

**检查点**：每标准完成（`matchedStandardIds` 增量）+ 每章完成（`matchedChapters`，v18）→ `saveState` 落 `checkpoints` 表。
**匹配完成后**：v21 检验方案实例化 `instantiatePlans`（mappings → CheckPlan 落 `verification_plans`；失败降级为运行时生成）。

### 执行阶段（`alignment/orchestration/mod.rs::run_stage_verification` → `verification.rs::run_verification`，三阶段架构的「阶段②+③」）

| 节点             | 方法                                  | 内容                                                                                                                                                                                                  |
| ---------------- | ------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| planChecks       | 纯代码                                | 数据画像（`profileItem`）+ **无实测值预检**（无实测值 + 条款有数值限值 → 直接 pending，省 LLM）+ v21 预实例化 plan 直接复用（跳过 LLM）                                                               |
| planLimits       | LLM（Send 按映射并行）                | **检验方案设计**：`CheckPlan { checks[] { check_type, executor: code\|llm, spec, limit_text, jdm } }`（阶段②产物，落 `verification_plans` 供审计）                                                    |
| execute          | code / zen / LLM（Send 按 plan 并行） | 见下方执行器分层                                                                                                                                                                                      |
| consistencyCheck | LLM                                   | 报告内部逻辑自洽：`conclusion_vs_data`（结论vs数据）/ `declared_vs_actual`（声明vs实测）/ `front_vs_back`（前后一致）                                                                                 |
| matrixBuild      | **纯代码**                            | `alignment/matrix.rs::build_matrix` → 红绿灯矩阵（绿=合规 / 黄=临界·待复核 / 红=缺失·超标 / 灰=未触发）。**唯一实现**（WP-09d：前端克隆件已删，复核后由 Rust 重算并回传）                             |
| summarize        | LLM                                   | `overall_conclusion` / `confidence` / `evidence_chains[]`（溯源证据链）                                                                                                                               |
| finalize         | 纯代码                                | 组装 `verification { standard_to_report { mandatory/conditional/optional 缺失与超标 }, report_to_standard { checks, internal_logic } }` + `output { traffic_light_matrix, summary, evidence_chains }` |

**execute 执行器分层**（确定性优先，LLM 兜底）：

1. **zen 执行器**（Rust `evaluate_check_rules`）：CheckSpec → JDM 决策表 → 微秒级确定性求值；表格运算在 `features` 预计算（选行/分组/派生/完备性），ZEN 表达式只做「特征值 vs 限值」决策
2. **legacy code 执行器**（JS `checkTable` / `checkTableStandard`）：dual 模式下与 zen 双跑，差异记 diff 日志（灰度验证，退役判据见 REFACTORING_PLAN P4）
3. **LLM 执行器**：定性/方法类检验项 + zen 不介入项（定位歧义/单位不可比 → 降级）；每映射一次调用
4. **verifyCheck 兜底**（纯代码）：LLM 结果的单值确定性复核（三向拦截：LLM 判 fail 但数值合规 → 纠正）

> 规则内核（CheckSpec → JDM 编译、决策表结构、features 预计算、求值编排）详见 §7。

**实时披露**（P5-B 事件通道）：流水线逐条披露 → `emit_alignment_progress`（Rust 侧 250ms trailing 节流）→ `alignment://progress` 事件 → UI 订阅（`onAlignmentProgress`）逐条亮灯（匹配完成=灰灯「待限值比对」，执行完成=红/黄/绿）；阶段末权威披露带 `flush=true` 立即发射。非 Tauri（测试/浏览器）走进程内事件总线兜底（无节流）。
**质量门控**：映射率 < 10% → session `status=degraded` + `quality_warning`（本体未标引/章节缺失提示）。

> 对齐最佳实践设计（统一检测项规范模型 + 本体锚定 + 多信号融合置信度 + 完整溯源 + LLM 兜底）见 `ALIGNMENT_DESIGN.md`（P6）。

---

## 5. 范围适配（三级统一机制）

**定位**：「本标准/章/条款是否适用于该报告」是**一个跨三级的机制**，不是三个独立功能。数据基础 = 本体（实体/属性）提取成果 + 结构化适用对象（applies_to）；判定模式统一为 **规则判定 → LLM 复核 → 门控（声明标准豁免）**。

### 5.1 统一数据模型（三级 × 四要素）

| 级别   | 范围原文                                          | 结构化适用对象                                                                       | 实体（概念）                 | 属性                           |
| ------ | ------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------- | ------------------------------ |
| 标准级 | `scope_metadata.scope_text`                       | `scope_metadata.covers` / `voltage_class`（独立字段，未统一为 applies_to）           | `standard_ontology` concepts | `standard_ontology` properties |
| 章节级 | `chapter_ontology.scope`（scope_source=declared） | **缺失**（靠运行时 `deriveChapterScope` 推导：条款标注众数 ≥3 条且 ≥60% + 标题兜底） | `chapter_ontology` concepts  | 缺失                           |
| 条款级 | —（trigger_condition 是另一概念）                 | `clauses.applies_to`（适用对象）                                                     | `clause_ontology` links      | `clause_ontology` links        |

> 关键事实：`scope_metadata.covers` / `voltage_class` 是**从本体 concepts/properties 派生**的（scope.rs：covers = 概念名列表，voltage_class = 名称含「电压」的属性值），但适配侧却拿派生字段做硬编码词表匹配——本体是源头，判定却没走本体。

### 5.2 提取侧现状（导入流水线，碎片化）

| 级别   | 阶段           | 提取内容                                                            |
| ------ | -------------- | ------------------------------------------------------------------- |
| 标准级 | ② meta         | `scope_note`（一句话概括，**仅 UI 展示，不参与判定**）              |
| 标准级 | ⑥ scope        | scope_text + concepts[] + properties[]（一次 LLM 调用）+ 部分号推导 |
| 章节级 | ⑦ chapter_onto | 章节 scope 原文 + scope_declared + concepts[]（一次 LLM 调用）      |
| 条款级 | ⑤ annotate     | applies_to.适用对象（7 组字段之一）                                 |
| 条款级 | ⑧ clause_onto  | 条款 → 概念/属性谓词边                                              |

**碎片化**：scope（scope_text / scope / scope_note）与 applies_to 在不同阶段、不同 schema 提取，互不关联；章节级有两个来源（chapter_ontology.scope 落库 vs deriveChapterScope 运行时推导），适配侧两处都在用。

### 5.3 适配侧现状（对齐流水线，三层门控）

从粗到细三层（每层 not_applicable → 记 unmatched；声明标准豁免）：

| 级别   | 判定（规则）                                                                                                                                                                                                                                                                     | LLM 复核                                                     | 数据源                                                           |
| ------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ | ---------------------------------------------------------------- |
| 标准级 | ① 领域门控（纯代码）② **本体门控** `checkOntologyApplicability`（standard_ontology vs report_ontology：概念树 equal/祖先/后代 + propertyMatches）③ 回退 **scope_metadata 门控** `checkStandardApplicability`（covers 设备词表双向包含 + parseVoltageRange 电压区间，**硬编码**） | `reviewOntologyApplicability` / `scopeVerdict`（仅设备维度） | 本体优先，硬编码回退                                             |
| 章节级 | 两路并集：a. 设备词收窄 `getExcludedChapterIds`（章标题设备词白名单 + 相关设备组，**硬编码**）b. 声明范围硬门控 `getDeclaredChapterExclusions`（概念维度：chapter_ontology vs report_ontology + P6 语义 soft-pass 0.75；设备词维度：章 scope/标题词表）                          | `reviewChapterExclusions`（批量，每标准一次）                | 概念（本体）+ 设备词（硬编码）并行                               |
| 条款级 | `effectiveMeta` = mergeAppliesTo({}, deriveChapterScope, clause.applies_to) + 章级 union（只增不减）→ `isApplicable`（**纯字符串匹配**：相等/双向包含/「通用」通配）                                                                                                             | —（不适用 → 直接 skipped，不进入匹配）                       | **未用本体**（clause_ontology 只用于候选生成，不用于适用性判定） |

### 5.4 差距与目标设计（P4c）

现状四大差距：① 提取碎片化（scope 与 applies_to 未整合、章节级 applies_to 缺失靠运行时推导）② 双路并行（本体门控 vs 硬编码 scope_metadata、概念维度 vs 设备词维度）③ 条款级本体缺位（适用性判定纯字符串匹配，clause_ontology 未用于判定）④ 硬编码词表 = 穷人版本体（EXCLUDABLE_EQUIPMENT / EQUIPMENT_GROUPS / GENERAL_EQUIPMENT / EQUIPMENT_CANON / parseVoltageRange 的语义应由概念树 + 属性承载）。

> 目标设计（统一提取 schema + 统一适配判定 + 硬编码路径退役）、差距详析、验收见 `SCOPE_ADAPTATION_DESIGN.md`。

---

## 6. 预检门禁（规则级）

**定位**：报告进入条款对齐**之前**的规则前置层。**独立旁路，不是对齐流水线节点**——UI 触发（报告详情头部 + 发起对齐前），block 只拦截「发起对齐」动作，不拦截导入。
**运行层**：规则求值在 Rust（`preflight.rs`，zen 引擎 JDM 决策表统一裁决，规则内核详见 §7）；触发/展示在前端（`PreflightGate.jsx`）。
**架构**：与对齐判定层同构——**代码提特征 → JDM 决策表定处置**。
**输入**：`report_id` + `executor`（zen/legacy，取 settings）+ `signatureOk`（前端从 PDF 文本识别签字词，null=跳过签字特征）。
**输出**：`preflight_results` 表（缓存，可重检）；UI 全通过时静默。

| 规则                     | 处置      | 校验内容                                                        |
| ------------------------ | --------- | --------------------------------------------------------------- |
| `completeness` 完整性    | **block** | 样品名 / 标准号 / 检测值 / 签字缺失                             |
| `format` 格式            | warn      | 单位尾随空格、非数值                                            |
| `timeliness` 标准时效性  | **block** | 声明标准被替代 / 不在库（含 `transition_end_date` 过渡期，v35） |
| `consistency` 逻辑一致性 | warn/mark | 报告内部逻辑矛盾                                                |
| `rounding` 数值修约      | warn/mark | 修约规则（同量级过滤）                                          |
| `timelogic` 时间逻辑     | warn/mark | `received_date` ≤ `test_date` ≤ `report_date`（v36 三日期）     |
| `delta` 差值检查         | warn/mark | 数值差值合理性                                                  |
| 跨指标逻辑               | 域模板    | `domain_logic_rules`（v37 种子，按领域配置跨指标约束）          |

处置三态：`block`（拦截对齐）/ `warn`（记录不阻断）/ `mark`（标记不合格）；单条结果 `status`：pass / warn / block / pending；`source` 列记录审计依据（标准号+章节号+条款号，v35）。

**特征提取（代码提特征，`worst` 模式）**：每条规则提一个「最严重问题」单值特征（便于 JDM `==` 精确匹配）+ detail 串，喂给该规则的 JDM 决策表：

| 规则              | 特征函数                   | worst 特征（优先级）                                                                                  |
| ----------------- | -------------------------- | ----------------------------------------------------------------------------------------------------- |
| `completeness`    | `completeness_features`    | 缺失字段 `sample > standard > values > signature`（`signature_ok` 前端识别，None=跳过保守不判 block） |
| `format`          | `format_features`          | 问题类型 `non_numeric > unit_space > 无`                                                              |
| `timeliness`      | `timeliness_features`      | 声明标准最差状态（被替代 / 不在库 / 过渡期；无声明标准→ok 交给完整性）                                |
| `consistency`     | `consistency_features`     | 检查结论与实测值矛盾（「合格」但实测>0 / 「无」但有实测值）                                           |
| `rounding`        | `rounding_features`        | 同 item 同单位纯数值修约位数不一致（`round_gb8170` GB/T 8170 修约，同量级过滤）                       |
| `timelogic`       | `time_logic_features`      | `received_date ≤ test_date ≤ report_date` 违反                                                        |
| `delta`           | `delta_features`           | 与历史报告值波动超阈值（`ok/delta`）                                                                  |
| `cross_indicator` | `cross_indicator_features` | 跨指标逻辑矛盾（`domain_logic_rules` 域模板）                                                         |

**JDM 决策表**：8 张内嵌常量（`PREFLIGHT_*_JDM`，随代码版本走，**不走模板库**——预检规则固定，不像标准侧规则需 LLM 提取）。worst 特征 → verdict（pass/warn/block/mark）+ detail。

**编排（`run_preflight`）**：遍历 `P1_RULES`（8 条，`disabled_rules` 来自 settings `preflightRules` 可关）→ 提特征 → zen 求值（`run_rule_zen`，JDM）/ 失败回退 `run_rule_legacy`（纯代码同口径）→ 组装 `PreflightResult { rule, severity, status, detail, source }`。落库**先清后写幂等**（`DELETE` + `INSERT`，id=`pf_{report_id}_{rule}`）。同步命令（JDM 微秒级，zen 内部自建 current-thread runtime）。

---

## 7. 规则引擎（Zen/JDM）：规则提取与持久化

**定位**：检验判定（§4 执行阶段）与预检门禁（§6）共用同一规则内核——**Zen Engine（gorules/zen）+ JDM（JSON Decision Model）决策表**。设计原则：ZEN 表达式只做「特征值 vs 限值」决策，表格运算在 `features` 预计算；保守原则：无法解析 / 定位歧义 / 单位不可比 → pending 或不介入，绝不硬判。内核在 `trace-core/src/rules/{unit,features,compile,evaluate}.rs`。

### 7.1 规则提取（导入侧：标准条款 → CheckSpec → JDM）

**① LLM 标引（annotate，§2 ⑤）**：逐条款（8 条/批，validate，失败重试 ≤1，finalize 兜底默认值）提取：

- `test_requirement`（`is_testable_item=true` 时必填）：`{ item_name, item_aliases[], test_method_ref, limits[], keywords[] }`
  - `limits[]` 每项：`{ apply_to（适用对象/条件）, type: threshold|qualitative, accept_criteria（判定口径，引用原文）, max_pct（数值百分比阈值，非百分比 null） }`
- `trigger_condition`（conditional 条款触发条件原文，否则 null）
- `applies_to`（适用对象，维度名固定「适用对象」，通用填 `{"适用对象":"通用"}`）
- `requirement_type`（mandatory/conditional/optional）/ `is_testable_item` / `keywords`

**② 落库 `clauses`**（§2 ⑩ finalize）：`test_requirement`（JSON 串）/ `trigger_condition` / `applies_to`（JSON）/ `keywords`（JSON）/ `requirement_type` / `is_testable_item` / `annotation_status`（ok/failed）。**这是规则的源头**——后续 CheckSpec / JDM 全部派生自 `test_requirement.limits`。

**③ 模板生成（finalize 阶段，`jobs.rs` → `standards.rs::generate_check_templates_inner`，纯代码）**：对每个 `is_testable_item=1` 的条款，把 `test_requirement.limits` 逐条转 CheckSpec：

- `max_pct` 有值 → `{ op:"<=", value:max_pct, unit:"%" }`
- `type=threshold` 且 `accept_criteria` 含 `≥/≤/>/<` → 解析数值 → `{ op, value }`
- `accept_criteria` 含 `~`（区间）→ `{ op:"range", min, max }`
- 解析不出 op → `executor_hint=llm`（降级 LLM）；解析出 → `auto`
- `test_method_ref` 有值 → 追加一条 `check_type=方法检查`（`executor_hint=llm`，无 spec）
- 每条 CheckSpec 现场 `compile_jdm` 编译 JDM（失败不阻塞，运行时走旧路径 / 惰性回填）
- 写入 `clause_check_templates`（DELETE 后 INSERT，`source='import'`）

### 7.2 规则编译（CheckSpec → JDM 决策表，`compile.rs`）

**CheckSpec 字段**：`{ op: <=|>=|range|null, value, unit, min, max, scope: single|all_rows|group|derived, group_by, derive, filter, expect }`。

**JDM 决策表**（`nodes`: inputNode → decisionTableNode → outputNode；`hitPolicy=first` 首条命中生效）：

| 序  | 输入条件                                         | 输出 verdict | 语义                 |
| --- | ------------------------------------------------ | ------------ | -------------------- |
| 1   | `unit_ok == false`                               | pending      | 单位不可比，保守不判 |
| 2   | `val == null`                                    | pending      | 无有效数据           |
| 3   | `missing > 0`                                    | pending      | 完备性缺口           |
| 4   | 超限条件（`val > limit` / `< limit` / 区间外）   | fail         | 超限                 |
| 5   | 临界条件（距限值 ≤10%，`BORDERLINE_MARGIN=0.1`） | borderline   | 与前端同口径         |
| 6   | 兜底                                             | pass         | 合规                 |

- **输入特征**（`features.rs` 预计算，非 ZEN 表达式）：`val`（判定值，候选值逐个求值）/ `unit_ok`（单位可比）/ `missing`（完备性缺口数）
- **单位归一**：`single`/`all_rows` scope 限值与候选值同归基准单位（`unit.rs`，移植 tableNorm.js UNIT_TABLE）；`group`/`derived` 用原始值（派生量不换算，与 JS 一致）
- **合法性校验**：编译时解析 `DecisionContent`（结构错误在此暴露）；规则表达式在首次求值时编译，求值失败由 evaluate 侧降级

### 7.3 规则持久化（表 → 写入方 → 时机）

| 表                                          | 内容                            | 写入方 / 时机                                                                            | 关键字段                                                                                                                                            |
| ------------------------------------------- | ------------------------------- | ---------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `clauses`                                   | 规则源头（LLM 标引）            | 标准导入 ⑤ annotate → ⑩ finalize                                                         | test_requirement(JSON) / trigger_condition / applies_to / keywords / requirement_type / is_testable_item / annotation_status                        |
| `clause_check_templates`（v20，+`jdm` v33） | **规则模板**（CheckSpec + JDM） | 标准导入 finalize（`generate_check_templates_inner`，source=import）；读取时惰性回填 jdm | standard_id / clause_id / check_index / check_type（限值比对/方法检查）/ limit_text / spec_template(JSON) / executor_hint（auto/llm）/ source / jdm |
| `verification_plans`（v21）                 | **会话级检验方案实例**          | 对齐 planLimits（阶段②产物，供审计）                                                     | plan_id / session_id / standard_id / clause_id / item_id / mapping_key / plan_type / checks(JSON) / status / result / evidence / plan_source        |
| `check_results`                             | **判定结果**                    | 对齐 execute（阶段③）                                                                    | alignment_id / mapping_key / check_type / result / borderline / measured / limit / note / standard_ref / report_ref                                 |
| `preflight_results`（v34，+`source` v35）   | **预检门禁结果**                | 预检门禁（`preflight.rs`，JDM 内嵌常量，非提取）                                         | id / report_id / rule / severity / status / detail / source（标准号+章节号+条款号）                                                                 |
| `domain_logic_rules`（v37）                 | **域跨指标逻辑规则模板**        | 种子 + 人工配置                                                                          | id / domain_id / rule_name / check_type（ratio_consistency/inequality/balance）/ check_config(JSON) / severity / source / enabled                   |

> **提取 vs 内嵌**：标准侧规则**从条款提取**（annotate → limits → CheckSpec → JDM，落 `clause_check_templates`）；预检门禁 JDM 是**内嵌常量**（随代码版本走，`preflight.rs`），只持久化**结果**（`preflight_results`）不持久化规则本身。

### 7.4 求值编排（`evaluate.rs`，候选值 × JDM → verdict）

**输入** `EvaluateArgs { jdm, spec, table }`（jdm 缺失时按 spec 现场编译）；**输出** `EvalOutcome { confidence, verdict, worst, detail, computed, completeness }`（与前端 checkTable 返回结构对齐，JS 零适配）。

流程（`evaluate_sync`）：

1. `compute_features(spec, table)` → `FeatureSet`
2. `confidence=false`（定位歧义 / 单位不可比 / 缺结构参数）→ **不介入**，JS 侧降级 LLM 执行器
3. `candidates` 为空 → `pending`（无数据不判）
4. 每个候选 → JDM 上下文 `{ val, unit_ok:true, missing }` → zen 求值 → verdict
5. **最差原则选行**（与 JS 同口径）：`fail` 优先；多个 fail 取**超最多**（margin 大）；非 fail 取**最贴近限值**（margin 小）
6. 组装 `detail`（`{prefix}{row}={value} vs {limit_desc}` + 完备性缺口）/ `computed`（+`worst_value`）/ `completeness`

- `margin_of`：判定值 vs 限值余量（range 取近边，其他取 `value`），供最差行选择
- **Tauri 命令** `evaluate_check_rules`：zen 的 `Decision` 含 `Rc`（!Send），必须在 `spawn_blocking` 线程内用 current-thread runtime 同步求值，不能在 async 上下文直接 await
- 执行器分层：zen（本模块）/ legacy code（JS `checkTable`，dual 双跑 diff）/ LLM（定性 / 降级）；灰度开关 `settings.zenExecutor`（dual/zen/legacy）

### 7.5 特征预计算（`features.rs`，选行 / 分组 / 派生 / 完备性）

**统一扁平行**（JS 侧把新旧两条表格管线都归一到该格式后传入）：`FlatRow { row, label, dims{}, value, unit }`。设计：ZEN 表达式只做「特征值 vs 限值」决策，表格运算全在本模块预计算。

**输出** `FeatureSet { confidence, candidates[], missing[], prefix, computed, limit_desc }`；候选 `Cand { value, row, value_str, unit }`（single=1 个 / all_rows=每行 1 个 / group=每组 1 个 / derived=1 个）。

**① 完备性**（`spec.expect = { dim, values[] }`，基于全表）：标准要求覆盖的维度值中，表格里缺失的 → `missing[]`（喂 JDM 的 `missing` 输入，>0 → pending）。

**② 按 `scope` 分支**（`valid` = value 为有限数的行）：

| scope      | 逻辑                                                                                                 | 候选数 | 不介入条件                              |
| ---------- | ---------------------------------------------------------------------------------------------------- | ------ | --------------------------------------- |
| `single`   | `apply_filter` 后**恰好 1 行**；`unit_compatible` 检查；候选值按行单位归基准                         | 1      | filter 后 ≠1 行（定位歧义）/ 单位不可比 |
| `all_rows` | `apply_filter` 后**每行 1 候选**（单位须全部可比）；prefix=`"{n} 行逐一比对，"`                      | n      | 单位混用不可归一                        |
| `group`    | 按 `spec.group_by[]` 维度分组，每组 `derive_group` 算 1 值                                           | 组数   | `group_by`/`derive.kind` 缺失           |
| `derived`  | `ratio`：`derive{num,den}` 定位两行 → num÷den（分母 0 → 无数据）；其他：全表 valid 值 `derive_group` | 1      | `derive.kind` 缺失 / 派生行定位失败     |

- **行定位** `find_row`（移植 tableNorm.js）：label 精确 + time 优先，其次 label 包含
- **过滤** `apply_filter`：支持 `dim in [values]` / `dim = value` / `label_includes` / `label`
- **派生量** `derive_group`：`max` / `min` / `avg` / `phase_spread_pct`（(max−min)/avg×100，三相不平衡度）
- **单位换算口径**：`single`/`all_rows` 候选值按**行单位**归基准（与 JDM 阈值同口径）；`group`/`derived` 用**原始值**（派生量不换算，与 JS 一致）

### 7.6 单位归一（`unit.rs`，移植 tableNorm.js UNIT_TABLE）

- **单位表** `normalize_unit(unit) → (基准, 乘数)`：`%` / `℃` / 电阻系（`μΩ`1e-6 ~ `GΩ`1e9，基准 Ω）/ 电压系（`mV`~`MV`，基准 V）/ 电流系（`mA`~`kA`，基准 A）/ 面积（`cm²`→mm²×100）/ 微水（`ppm`→μL/L）/ 时间（`min`→s×60）；无法识别 → None（该 check 不介入）。兼容 μ 的两种 Unicode 变体（U+03BC / U+00B5）
- **`to_base(value, unit) → (基准, value×乘数)`**：值+单位 → 基准单位数值
- **`unit_compatible(row_units, spec_unit) → bool`**：全部行单位归一到**同一基准**；`spec_unit` 有值时基准须一致，为空时只要求行内基准一致（行内混用不可归一 → false）

---

## 8. 断点续跑（两套独立系统）

### 系统 A：导入任务检查点（Rust 侧）

| 项     | 内容                                                                                                                                                                                                 |
| ------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 存储   | `import_jobs` 阶段级列（`meta_result` / `toc_result` / `scope_result` / `clause_onto_result`）+ `import_job_batches`（annotate/items 批级）；`artifacts` 列仅供前端任务详情展示，**不是 checkpoint** |
| 粒度   | 阶段级（meta/toc/scope；chapter_onto 无 checkpoint，续跑重跑）+ 批级（annotate/items → `import_job_batches`；clause_onto → `clause_onto_result` 批索引 JSON，均 8 条/批）                            |
| 恢复   | `resume_import_job` 重新入队 → 各阶段先读 checkpoint，有则跳过该阶段/批（不重复调 LLM）                                                                                                              |
| 中断   | 启动时 `mark_interrupted_on_startup`（queued/running → interrupted）；取消在批边界查 `is_cancelled()`                                                                                                |
| 作用域 | 只服务导入流水线，与对齐会话无关                                                                                                                                                                     |

### 系统 B：对齐流水线检查点（前端状态，Rust 只当存储）

| 项       | 内容                                                                                                                                                     |
| -------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 存储     | `checkpoints` 表（`thread_id = alignment_id`，`checkpoint_ns = "pipeline"`）                                                                             |
| 内容     | `makeContext` 整个中间状态 JSON：`kind / mappings / unmatched / matchedStandardIds / matchedChapters / verification / output / check_plans`              |
| 写入点   | 每标准完成（增量）/ 每章完成（v18）/ 每阶段末 → `saveState()`                                                                                            |
| 恢复入口 | `useSessionResume` → `loadSessionInputs`（DB 取报告+标准）+ `prepareResumeState`（checkpoint 存在且 kind=alignment → resumeState；否则清理残留从头重跑） |

**检查点信任判定**（`pipeline.js`，续跑正确性核心）：

- **a. 增量**（`matchedStandardIds` 是数组）→ 跳过已完成标准，续跑剩余
- **b. 旧式**（无 matchedStandardIds + mappings 非空）→ 视为全部标准已完成
- **c. 中途**（mappings 空 + 无 matchedStandardIds）→ **不可信**（门控跳过/章节循环中途崩溃）→ 清空匹配进度**及下游产物**（verification/output/check_plans）→ 从头重跑匹配

**关键事实**：

- 恢复粒度 = **流水线状态**（标准级/章节级/阶段级），**非图节点级**——图一次性跑完（`.compile()` 无 checkpointer）。曾有的 `TauriSqliteSaver`（图节点级 checkpointer）未接线、属死代码，已于重构 P1 删除
- 取消是**协作式**：`cancelToken.throwIfCancelled()` 只在批次/章节/阶段边界生效，不打断进行中的 LLM 调用

---

## 9. 人工复核闭环（A2）

**运行层**：前端 UI 触发 + Rust 落库（复核状态与重算矩阵在 `db/sessions.rs`，反馈沉淀在 `db/ontology.rs`）。

```
1. AI 初审产物：匹配阶段的 review 步骤（`alignment/orchestration/matching.rs`）→ mappings 带 review.status="pending"
2. 待复核队列：ReviewPanel（无待复核不渲染）→ 点击行打开溯源抽屉
3. 抽屉内复核（TraceSection 复核控件，确认/驳回+原因）：
   ├─ db.updateMappingReview（复核状态/复核人/备注 → mappings 表）
   │   **WP-09d 起该命令返回 `{ updated, matrix }`**：Rust 在同一事务内用 `alignment/matrix.rs`
   │   重算红绿灯矩阵 → `save_matrix_impl` 落库并写 `matrix_save` 审计 → 前端直接渲染回传结果
   │   （`rebuildMatrixAfterReview` 已删除；前端不再本地重建结论）
   └─ 确认时 db.saveReviewFeedback（Rust）：
        ├─ 沉淀带溯源概念关系边 review_concept_links（scope=standard_id 或 global，不合并概念）
        ├─ 补检测项标引（item_onto）/ 条款标引（clause_onto）
        └─ actionTaken：concept_link / item_onto / clause_onto / already_linked / none
   驳回时 → 负例 review_negatives（clause_id → item_id）
4. 反哺匹配（只影响「下一次」对齐，不回改当前会话）：
   prefilter 中：
   ├─ listReviewConceptLinks(standard_id) → 并入 conceptIndex 关系（Rust 按 scope 过滤）
   └─ listReviewNegatives(standard_id) → 候选集排除（抑制假阳性）
```

**边界规则**：沉淀失败不阻断复核主流程；复核改当前会话的只有「该映射的矩阵灯」。

---

## 10. 边界速查表

| 流程       | 运行层                                    | 起点                                                           | 终点                                   | 关键交接                                                                       |
| ---------- | ----------------------------------------- | -------------------------------------------------------------- | -------------------------------------- | ------------------------------------------------------------------------------ |
| 标准导入   | Rust 后台 worker                          | `start_standard_import_job`                                    | `import_jobs=completed` + 标准库 10 表 | 输入=TraceView 产物；进度走 `import://progress` 事件                           |
| 报告导入   | Rust 后台 worker                          | `start_report_import_job`                                      | `import_jobs=completed` + 报告库 5 表  | 同上                                                                           |
| 预检门禁   | Rust 求值 + 前端触发                      | `PreflightGate` 挂载 / 发起对齐前                              | `preflight_results` 落库               | 独立旁路；block 只拦「发起对齐」                                               |
| 对齐流水线 | Rust 后台流水线（前端生命周期编排）       | `runAlignmentLifecycle` → `run_alignment`                      | session 落库 + 内存注册                | 输入=已标引数据；进度走 `alignment://progress` 事件；取消走 `cancel_alignment` |
| 断点续跑   | A=Rust / B=Rust 引擎内部（checkpoint 表） | A=`resume_import_job` / B=`useSessionResume` → `run_alignment` | 跳过已完成部分续跑                     | 两套系统互不相通                                                               |
| 复核闭环   | 前端 UI + Rust 落库                       | 溯源抽屉确认/驳回                                              | 概念边/负例/标引沉淀                   | 只反哺下次对齐的 prefilter                                                     |

> **并发模型约束**：全局单 SQLite 连接（`Mutex<Connection>` 保护，WAL 模式），所有 Tauri command 串行化访问 DB；LLM 调用（同步 HTTP，可达分钟级）必须移出 DB 锁外执行（历史事故：嵌入调用持全局 DB 锁导致 UI 命令阻塞，见 commit e4730ba）。新增「长事务 / 外部调用」代码时遵守此约束。

## 11. 数据模型总览（表 → 写入方 → 读取方）

| 表                                                                                                                                    | 写入阶段                         | 关键字段                                                                                                                                                     | 读取方                                                                                                           |
| ------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------- |
| `standards`                                                                                                                           | 标准导入 ②⑩                      | standard_no / name / nature / version_status / supersedes / scope_note / scope_metadata / pdf_path(v29) / transition_end_date(v35) / clause_onto_status(v30) | 对齐（loadSessionInputs）/ 预检（timeliness）/ 导入引擎（resume 上下文）                                         |
| `clauses`                                                                                                                             | 标准导入 ④⑤⑩                     | requirement_type / is_testable_item / trigger_condition / test_requirement(限值+方法) / keywords / applies_to / clause_role                                  | 对齐（matching prefilter + verification）/ 导入引擎                                                              |
| `standard_chapters` / `chapter_ontology`                                                                                              | 标准导入 ⑦                       | scope / scope_declared / concepts                                                                                                                            | 对齐（章节门控）/ 范围适配 / 导入引擎                                                                            |
| `clause_ontology` / `standard_ontology`                                                                                               | 标准导入 ⑥⑧                      | 概念/属性谓词边                                                                                                                                              | 对齐（本体门控 + concept 候选）/ 范围适配                                                                        |
| `ontology_concepts` / `ontology_properties`                                                                                           | 标准导入 ⑥⑧ + 复核沉淀           | 全局概念树（parentId 层级）+ 属性 + version/updated_at(v39)                                                                                                  | 对齐（concept 候选 buildConceptIndex）/ 范围适配 / 复核                                                          |
| `concept_relations`                                                                                                                   | 标准导入 ⑤ + 复核沉淀 + 人工管理 | 横向关系边（part_of/measures/related_to）+ confidence/source(v38) + source_side(v40) + version(v39)                                                          | 对齐（concept 候选横向扩展）/ 本体管理 UI                                                                        |
| `ontology_provenance`                                                                                                                 | 本体管理（v39）                  | 概念/关系变更溯源（action/actor/snapshot）                                                                                                                   | 本体管理 UI（变更历史）                                                                                          |
| `reports`                                                                                                                             | 报告导入 ②⑦                      | 16 元数据字段（含 received/report_date v36）/ declared_standards / subject / pdf_path                                                                        | 对齐（loadSessionInputs）/ 预检（completeness/format/timeliness/consistency/rounding/timelogic/delta）/ 导入引擎 |
| `report_items`                                                                                                                        | 报告导入 ④⑦                      | name / test_method / item_conclusion / measured_values                                                                                                       | 对齐（matching + verification）/ 预检 / 范围适配                                                                 |
| `report_ontology` / `item_ontology`                                                                                                   | 报告导入 ⑥⑦                      | 概念/属性 + measures 边（⑥ 提取 / ⑦ 注册）                                                                                                                   | 对齐（concept 候选）/ 范围适配                                                                                   |
| `embeddings`                                                                                                                          | 标准 ⑨ / 报告 ⑧                  | collection（clause / report_item / concept）+ 向量                                                                                                           | 对齐（vector 候选 vectorSearch）/ 范围适配（概念向量）                                                           |
| `domain_suggestions` / `standard_domains` / `domains`                                                                                 | 标准导入 ⑩ + 人工确认            | 领域建议 → 绑定                                                                                                                                              | 对齐（领域门控）/ 导入引擎                                                                                       |
| `sessions` / `mappings` / `unmatched` / `check_results` / `matrix_rows` / `evidence_chains` / `internal_logic` / `verification_plans` | 对齐流水线                       | 会话全量产物                                                                                                                                                 | UI（报告详情/矩阵/溯源）/ 会话恢复；`verification_plans` 另被对齐 execute 复用                                   |
| `checkpoints`                                                                                                                         | 对齐 saveState（仅系统 B）       | 对齐流水线中间状态（导入侧 checkpoint 在 `import_jobs`/`import_job_batches`）                                                                                | 会话恢复（useSessionResume）                                                                                     |
| `preflight_results`                                                                                                                   | 预检门禁                         | rule / severity / status / source(v35)                                                                                                                       | UI（PreflightGate）/ 发起对齐前拦截判定                                                                          |
| `review_concept_links` / `review_negatives`                                                                                           | 复核闭环                         | 带溯源概念边 / 负例                                                                                                                                          | 对齐（prefilter 反哺：concept 边并入 + 负例排除）                                                                |
| `clause_check_templates`                                                                                                              | 检验模板生成                     | CheckSpec + jdm(v33)                                                                                                                                         | 对齐（execute zen 求值）                                                                                         |
| `domain_logic_rules`                                                                                                                  | 预检（v37 种子）                 | 域跨指标逻辑规则模板                                                                                                                                         | 预检（cross_indicator 特征）                                                                                     |
| `scope_diff_log`                                                                                                                      | 对齐（v42/43）                   | 本体门控 vs 硬编码 scope 门控双跑 diff（is_diff 全量比较）                                                                                                   | scope 门控退役观测（RetirementObservability）                                                                    |
| ~~`backfill_jobs`~~                                                                                                                   | 维护 worker（v45）               | **v48 已删除**（启动期后台补全整体移除，见 `schema.rs:692-704` · commit `75cdaff`）                                                                          | —                                                                                                                |
| `import_jobs` / `import_job_batches`                                                                                                  | 导入任务引擎                     | 阶段进度 + 批级 checkpoint                                                                                                                                   | 导入引擎（resume 读 checkpoint）/ UI（任务详情）                                                                 |
| `settings`                                                                                                                            | 各处                             | LLM 配置 / 失败诊断（通用 KV；zen diff 日志表 v46 已删）                                                                                                     | 各处（LLM 配置 / 向量阈值 / 预检规则启停）                                                                       |
| `audit_log`                                                                                                                           | 结论写入路径（WP-38，v51）       | ts / actor（自声明）/ action / entity / entity_id / detail（**只放计数与状态**）/ prev_hash / row_hash                                                       | `db/audit.rs::verify_chain`（WP-39 的 `verify_integrity` 命令接走面向用户的一侧）                                |

> **当前 schema 版本见 §0 生成块**（不在此手写数字 —— 手写副本正是本文件此前 v46/v49 两处漂移的成因）。
> 近版本演进：v38 概念关系置信度+来源（confidence/source）→ v39 本体版本管理（version/updated_at + `ontology_provenance`）→ v40 概念关系领域侧（source_side）→ v42/43 `scope_diff_log`（门控退役观测，全量比较）→ v45 `backfill_jobs`（补全任务表）→ v46 删除 `zen_diff_log`（规则引擎只保留 zen）→ v48 删除 `backfill_jobs`（启动补全移除）→ v49 （标准目录 catalog）→ v50 会话归因五列（`llm_model` / `llm_temperature` / `llm_seed` / `prompt_version` / `llm_endpoint_class`，WP-05）→ v51 `audit_log` 追加式审计表 + 禁改禁删触发器（WP-38）。
> 迁移链只增不改（重构红线 I2 / 整改红线 R-I3），逐步定义见 `db/schema.rs`，版本常量见 `db/migrations.rs::CURRENT_VERSION`。

### 11.1 追加式审计（`db/audit.rs` · WP-38）

结论表被改动的每一次都要留下「谁、何时、动了什么」，否则事后无从区分误操作与有意改动。三条设计约束：

| 约束                   | 落地方式                                                                                                                                           | 红线的哪一端                                             |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- |
| 追加式由**数据库**强制 | `audit_log` 上 `BEFORE UPDATE / DELETE → RAISE(ABORT)` 触发器，不依赖"应用代码不去调用 UPDATE"的自觉                                               | 一次误操作或一个绕过封装的 command 不能静默改写历史      |
| 与业务写入**同事务**   | 埋点一律在调用方已有的 `unchecked_transaction` 内写（`audit::record_for_session`），崩溃后不留「有改动无审计」的空隙                               | 审计行随业务改动一起提交或回滚（`audit.rs` 有专项测试）  |
| 逐行哈希**串链**       | 每行记 `prev_hash`（上一行 `row_hash`）与本行 `row_hash`；哈希输入是固定字段序的 canonical JSON，不是 SQLite 行字节 —— schema 变动不使历史哈希失效 | 删掉触发器再改库文件的人，仍会被 `verify_chain` 报出断点 |

动作词表（`action`，`entity_id` 为 `alignment_id`，除 `reports` / `standards` 两类）：
`session_save` / `session_status` / `session_delete` / `session_restore`（撤销软删除，见 `sessions.deleted_at`）/ `session_purge`（超过保留期的物理清理）/ `mappings_save` / `mapping_review` / `unmatched_save` / `check_results_save` / `matrix_save` / `evidence_save` / `pipeline_result` / `pipeline_start` / `pipeline_final` / `report_delete` / `standard_delete`。

**会话软删除的生命周期**（`sessions.deleted_at`）：删除只打标、不删行，因此**过滤是读路径的责任** —— 会话列表、`get_session_full`、待复核统计一律带 `deleted_at IS NULL`，对齐流水线拒绝续跑已删会话。撤销（`session_restore`）只在确实处于删除态时清标记并写审计：行不存在报错（多半已随报告彻底删除），未删除是幂等空操作、不写审计。超过保留期（`sessions::SOFT_DELETE_RETENTION_DAYS` = 30 天）的打标行由启动期 `purge_deleted_sessions_impl` 物理清理，连同 `checkpoints` / `scope_diff_log` / `review_provenance` 一并删除（`mappings` 等子表走 `ON DELETE CASCADE`），并记 `session_purge`。

`detail` 只放**计数与状态**，绝不放报告或标准正文：审计表不是第二份数据仓库，正文入库会随导出与备份扩大外发面（见 WP-04 的数据外发口径）。

**覆盖面由门禁核对，不由清单保证**：`db/audit.rs` 的结构测试扫描 `trace-core/src/**/*.rs` + `desktop-app/src/**/*.rs`（切掉 `#[cfg(test)]` 之后），凡函数体写上述结论表者必须调用审计写入器，否则门禁红；同文件另一条测试先自证扫描器确实认得全部已知写入点（WP-10 的教训：探针失配会造出假绿）。

尚未落地的三项，UI 与文档均不得超前表述（红线 R-I8）：逐行身份密钥签名（WP-32 + WP-37，签名输入即 `row_hash`，届时历史无需重写）、身份的非自声明校验（红线 R-I9）、外部时间戳锚点（WP-44 —— 抵住"整库重建并重算哈希"的只有它，不是本表）。

## 12. 前端模块可达性（`tests/test-reachability.mjs` · WP-08）

§0 的「前端 JS/JSX 文件数」只说有多少文件，不说**哪些还活着**。D1 的病灶正是：`src/` 里存在生产链路零调用、只被 `tests/` 引用的模块，CI 因此把数百条断言花在不会上线的代码上 —— 绿灯不代表线上代码正确。本节记这条判断的唯一真源。

**判据（红线 R-I2：只认 import 关系，不认名字与印象）**：

| 维度     | 规则                                                                                                                                |
| -------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| 生产入口 | `index.html` 的 `<script src>`（应用）+ `scripts/**/*.mjs`（评测与导出工具）                                                        |
| 边       | 只算**代码里**的 `import` / `export … from` / 副作用导入 / 动态 `import()`；解析支持相对路径、`@/` 别名、省略扩展名、目录 `index.*` |
| 不算边   | 注释与字符串里的提及（JSDoc 里的 `import("./x.js")` 很常见）；`tests/` 的引用                                                       |
| 判死     | 从 `src/` 出发不可达者；另有「仅注释/字符串提及」「只被 `tests/` 引用」两档单独报，防止文字痕迹冒充调用方                           |

**两道防假绿**（同 §11.1 那条教训：探针失配会造出假绿）：① 已知存活边清单必须全部被扫描器看见（含动态 import、别名、目录导入、`scripts → src` 跨目录）；② 人造夹具里的孤立文件必须被判死 —— 证明这条断言真的会红。反向还有一条：可达集中不得存在无入边的模块，排除"解析器把所有说明符都映到同一文件"造成的全绿。

**调用方头（WP-08 第③步）**：`src/utils/` 与 `src/ontology/` 每个文件顶部一行 `// AUTO-CALLERS（…）: 调用方列表`，内容由本门禁算出，改调用关系后跑 `node tests/test-reachability.mjs --write` 刷新 —— 与 §0 生成块同一条路：易漂移事实不放手抄本。

**「仅工具可达」是合法状态，但必须显眼**：`src/utils/candidateSet.js`、`src/utils/goldenBuilder.js` 只被 `scripts/eval/*` 用、应用不加载。它们不死（工具是真调用方）。**WP-08 留下的那条 caveat（"召回评测测的是 JS 复刻件，不是线上跑的 Rust"）已在 WP-09c 撤销**，现在两侧的关系是被判据钉住的而非靠约定：① 克隆件与 `alignment/candidates/build.rs` 逐式对齐，由 `tests/fixtures/prefilter_candidates.json` **双向契约**（Node 与 Rust 各读同一份，比对器为纯函数、自带反向探针，另有两条"另一半必须在"的存在性门禁）；② **召回门禁已改量生产实现** —— `desktop-app/tests/golden_prefilter.rs` 直接跑 `prefilter()`，golden 认定的 mandatory 映射漏召回即红（落地当天即抓到一处真实的门控方向冲突，见 REMEDIATION_PLAN §3.1 WP-09 ⑦⑧）。`scripts/eval/run.mjs` 因此退为**分路径归因诊断**，不再兼任唯一召回闸。
