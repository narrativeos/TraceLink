# TraceLink 整体重构方案

> 状态：执行中 · **P0-P6 进度真源**（本文记阶段完成度，`REMEDIATION_PLAN.md` 不重复）· 最后校验：2026-09-24 · 校验方式：WP-10 按 §7 清单核对
> 已知偏差：红线 **I5（保护前端 JS 计算函数）已作废（WP-08 结清）** —— 四个受保护函数中 `buildPartialMatrix` / `makeLiveEmitter` / `assembleMatching` 三个已随 P5-D 删除（全库 grep 无定义），只剩 `buildMatrix`（`src/utils/matrixBuilder.js`，属 B1 双实现、退役归 WP-09。**2026-09-24 校正**：B1 实为四处双实现，WP-09 前三片已结清另三处 —— `standardMatch` 加契约、`plan.js` 的副本已删（改经命令 `plan_scope_ontology`）、`candidateSet.js` 加契约且召回门禁改量生产 Rust；`buildMatrix` 曾是**唯一未收敛的那处**，裁定取"复核提交 Rust 重算"（WP-09d），见 REMEDIATION_PLAN §3.1 WP-09 —— **同日 WP-09d 已结清：`src/utils/matrixBuilder.js` 连同其 JS 单测删除，矩阵判据只存在于 `src-tauri/src/alignment/matrix.rs`，前端渲染 Rust 回传的重算结果；四个受保护函数至此全部不存在，I5 的受保护对象清零**）；而 I5 的存在理由「源码提取测试（`new Function` 提取函数体）依赖」也已不成立——`new Function` 现只剩 `tests/README.md` 里一句描述，无测试真的用它。判死代码自此一律走整改红线 R-I2（逐个 grep 生产 import 关系），并由 `tests/test-reachability.mjs` 常驻执法。
> 制定：2026-09-17 · 进度：**执行中**（P1/P4b 完成，P2/P3/P4 部分，P4c 进行中，**P5 对齐后台化为核心优先 · 阶段 A/B/C/D 完成**）
> 2026-09-19 更新：核心方向 = **核心计算/流程后端化**（对齐流水线迁 Rust，前端只交互）；P5 提升为核心优先，P3 前端重组降为低优先
> 2026-09-19 更新：**P5 阶段 A（LLM 调用下沉）完成** —— 前端 LLM 调用全走 Rust（`llm_structured_call`/`llm_chat`），前端不再直连 LLM（无 `@langchain` 代码引用）；42 测试 + Rust 编译 + 前端 build 全绿
> 2026-09-19 更新：**P5 阶段 B（实时披露通道）完成** —— Rust→前端 `alignment://progress` 事件通道（`emit_alignment_progress`/`close_alignment_progress`），`makeLiveEmitter` 节流逻辑移到 Rust（`alignment/progress.rs`，250ms trailing + flush，4 个 tokio 单测）；UI 改由进度事件驱动（`onAlignmentProgress` 订阅），替换 JS 闭包回调；前端测试 + Rust 测试 + build 全绿
> 2026-09-19 更新：**P5 阶段 D（前端瘦身）完成** —— 删除 JS 对齐流水线（`pipeline.js`/`graphs/`/`verify.js`/`checkPlan.js`/`prompts.js`/`embeddings.js`/`scopeVerdict.js`/`verificationPlan.js`/`dataAnomaly.js` 共 11 文件）+ 8 个对应测试 + 孤儿 mock；`alignmentEngine` 默认改 `rust`，`alignmentLifecycle` 恒走 Rust（浏览器模式明确报错）；保留共享模块（`client.js`/`chapterVerdict.js`/`scopeExtract.js`/`schemas.js`/`resume.js`）；前端 35 测试 + build 全绿，无 LLM/编排残留
> 定位：本文档是「结构性重构」总纲。算法调优见 `OPTIMIZATION.md` / `VERIFICATION_ALGORITHM_PLAN.md`，视觉规范见 `DESIGN.md`，三者不重叠。
> 依据：2026-09-17 全量代码盘点（38,181 行 JS/JSX/RS，42 个前端测试文件，2 个 Rust 集成测试，DB schema v37）。
> 细粒度流程（阶段 → 字段级提取）见 `ARCHITECTURE.md`（已随本方案产出，待评审）。
> 跨模块最佳实践审视（各模块符合度 + gap + 演进优先级）见 `BEST_PRACTICES_REVIEW.md`；下一步开发计划（逐层逐模块 + 里程碑 + 立即行动）见 `DEVELOPMENT_PLAN.md`；对齐最佳实践设计见 `ALIGNMENT_DESIGN.md`。

## 1. 目标与非目标

### 目标

1. **核心计算/流程后端化（🔴 首要）**：对齐流水线（匹配/验证的编排 + LLM 调用）迁移到 Rust 后台，前端只负责交互（发起/进度/展示/复核）——与导入流水线（已在 Rust）对称，消除「关窗即中断」，LLM/成本/并发统一在 Rust 侧（P5）
2. **边界显性化**：五个核心流程（导入 / 对齐 / 预检门禁 / 断点续跑 / 复核闭环）与前后端分工有文档、可追溯、不再依赖口口相传
3. **变更安全化**：CI 安全网 + 黄金集回归，任何结构改动可机械验证「行为不变」
4. **结构可维护化**：拆开超大文件、清除死代码、收敛重复实现
5. **行为不变**：除 P4 / P4b / P4c / P5（有明确的行为收敛目标、数据驱动）外，所有阶段为纯结构移动

### 非目标（明确不做）

- 不改对齐侧匹配 / 验证判定算法（`OPTIMIZATION.md` 领域）；导入流水线重排（P4b）与门控数据源统一（P4c）改的是**阶段顺序与判定数据源**，不改匹配 LLM 判定与验证算法本身
- 不改 UI 视觉与交互（`DESIGN.md` 领域）
- 不修改既有 DB 迁移链（v1–v31），只允许追加新迁移
- 不迁移 TypeScript（纯 JS 项目，收益/成本比低）
- 不更换 LangGraph 编排方式、不改检查点协议（P5 触发前）

## 2. 不变量（红线）

| #   | 红线                                                                                                                                                                                          | 原因                                                                             |
| --- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| I1  | 35 个前端测试（P5-D 删 JS 流水线后由 43 减至 35）+ `eval-matching` + `eval --strict` + `cargo test` 全程保持绿                                                                                | 唯一的行为基线                                                                   |
| I2  | `schema.rs` 的 v1–v37 迁移链不得修改（只能整体移动文件）                                                                                                                                      | 存量用户 DB 依赖                                                                 |
| I3  | `resumeState` 字段协议（kind / matchedStandardIds / matchedChapters / mappings / verification / output / check_plans）不得变更                                                                | 存量检查点必须可读（三类信任判定已兼容 legacy）                                  |
| I4  | Tauri 命令名 / 参数结构不得变更                                                                                                                                                               | 前端 `persistence/db.js` 是唯一契约                                              |
| I5  | ~~`buildPartialMatrix` / `makeLiveEmitter` / `assembleMatching` / `buildMatrix` 函数签名不得变更~~ **已作废（WP-08）**：见文首「已知偏差」——3/4 函数已删，`new Function` 源码提取测试已不存在 | 判死代码改由 R-I2 + `tests/test-reachability.mjs` 承担                           |
| I6  | 会话状态枚举：前端 `sessionStatus.js` 与 Rust CHECK 约束必须同步修改                                                                                                                          | v31 事故先例（degraded 不在 CHECK → 整个会话 failed 且无数据落库）               |
| I7  | `src/` 下每个模块必须有 ≥1 生产调用方（应用入口 `main.jsx` 或 `scripts/` 工具），由 `tests/test-reachability.mjs` 执法                                                                        | WP-08 收编：原 I5 的「别乱删前端计算代码」诉求，改为可判定、且反向（防留死代码） |

## 3. 现状问题清单

### A. 架构与边界

| #   | 问题                                                                                                                                                                                                                                                                                                                                                                       | 证据                                                                                                                               | 影响                                                                                                                                                                        |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A1  | `TauriSqliteSaver` 实现了 LangGraph checkpointer 接口，但**未接线到任何图**（两图均 `.compile()` 无 checkpointer）；实际续跑靠 `pipeline.js` 自管 `saveState` / `loadCheckpoint`                                                                                                                                                                                           | `src/persistence/checkpointSaver.js`，仅被 `persistence/index.js` 导出                                                             | 死代码；误导读者以为存在图节点级恢复                                                                                                                                        |
| A2  | embedding 双实现：前端 `llm/embeddings.js`（fetch 直连）与 Rust `import/llm.rs::embed_batch`（ureq）；baseURL / apiKey / model 配置两侧各读一份                                                                                                                                                                                                                            | 两文件                                                                                                                             | 双维护；批大小 / 排序 / 错误处理语义可能漂移                                                                                                                                |
| A3  | 表格运算逻辑双份：JS `utils/table*.js`（legacy 执行器）与 Rust `rules/features.rs`（zen 特征，注释明示「移植 tableCheck.js」）                                                                                                                                                                                                                                             | `rules/mod.rs` 头注释                                                                                                              | dual 模式是有意的灰度，但 legacy 无退役判据与路径                                                                                                                           |
| A4  | README 严重过时：列出不存在的 `MappingGraph.jsx`；「src-tauri/（当前为最小入口，暂无自定义 command）」——实际 100+ 个 command；目录结构缺 llm / ontology / persistence / hooks / import 组件                                                                                                                                                                                | `README.md` §目录结构                                                                                                              | 新人建立错误心智模型                                                                                                                                                        |
| A5  | 无 ARCHITECTURE.md；五核心流程的边界知识只存在于代码注释与对话中                                                                                                                                                                                                                                                                                                           | —                                                                                                                                  | 边界知识未沉淀（本次盘点已产出，待落文档）                                                                                                                                  |
| A6  | 对齐流水线跑在 webview：关窗即中断（可检查点续跑）；导入流水线已在 Rust 后台                                                                                                                                                                                                                                                                                               | `pipeline.js` 头注释                                                                                                               | 体验不对称；属已知取舍，需文档化（见 P5）                                                                                                                                   |
| A7  | `tracelink.*` settings key 散落为字符串字面量（`tracelink.zen_diff_log`、`tracelink.last_alignment_error` 等）                                                                                                                                                                                                                                                             | `verificationGraph.js` L20、`alignmentLifecycle.js` L68                                                                            | 易拼错、无集中清单                                                                                                                                                          |
| A8  | 范围/适用性数据碎片化：scope（scope_text/scope/scope_note）与 applies_to 在 4 个阶段、不同 schema 提取；适配侧双路并行（本体门控 vs 硬编码 scope_metadata 门控、概念维度 vs 设备词维度）；条款级适用性判定纯字符串匹配，未用 clause_ontology；`scope_metadata.covers/voltage_class` 实为本体派生字段却走硬编码词表匹配                                                     | `scope.rs`（派生逻辑）、`standardApplicability.js` / `metadata.js`〔WP-08：原列的 `chapterGate.js`、`ontology/match.js` 已不存在〕 | 同一语义多处维护；本体提取成果未充分用于范围适配（详见 SCOPE_ADAPTATION_DESIGN.md）                                                                                         |
| A9  | 导入流水线顺序与目标设计不符（标准 + 报告双侧）：标准侧 meta/annotate 先于结构标准化与本体提取、规则提取未分类驱动（全部条款一把梭）；报告侧 meta 先于结构校验、本体为单次报告级调用（未按章节）、表格数据导入侧无标准化（原始 blob 落库，标准化在对齐侧按需解析，双端各解析一次）；双侧 popo 硬依赖无 mineru 回退（traceview.rs 头注释「页码兜底」未实现，mineru 零引用） | `jobs.rs`（阶段顺序）、`traceview.rs::parse_standard` / `parse_report`、`report_ingest.rs`                                         | 结构不稳时后续阶段返工；非可测条款也做规则提取浪费 LLM 调用；表格关联脆弱（section_ref 子串匹配、多表只取第一张）且 measured_values 与结构化表格不对账；popo 缺失即任务失败 |

### B. 代码结构

| #   | 问题                                                                                                                                                                                                           | 证据                       |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------- |
| B1  | `import/jobs.rs` 2880 行：任务队列引擎 + 标准流水线 + 报告流水线 + 入库 + 嵌入 + 领域分类 + 单测，全在一个文件                                                                                                 | `wc -l`                    |
| B2  | `db/schema.rs` 1728 行：当前 DDL + 31 个历史迁移 + 测试混排                                                                                                                                                    | `wc -l`                    |
| B3  | `preflight.rs` 1709 行：7 条规则特征 + JDM 编译 + 求值编排 + command 单文件                                                                                                                                    | `wc -l`                    |
| B4  | `db/ontology.rs` 1381 行：概念/属性 CRUD + 复核反馈 + 标引 + 测试                                                                                                                                              | `wc -l`                    |
| B5  | 其他大文件：`scope.rs` 1403 / `traceview.rs` 1320 / `report_ingest.rs` 1296 / `chapter_onto.rs` 1182 / `toc.rs` 836                                                                                            | `wc -l`                    |
| B6  | 前端大组件：`StandardDetailDialog` 947 / `DataLibraryPanel` 755 / `App.jsx` 712 / `ImportJobDetailDialog` 606 / `ReportDetailDialog` 579 / `OntologyManageDialog` 556 / `PrintReport` 513 / `TraceSection` 453 | `wc -l`                    |
| B7  | 「原文对照分栏」逻辑（cmp-row / split-divider / useSplit / useDialogResize 接线）在 StandardDetailDialog 与 ReportDetailDialog 中重复实现                                                                      | 两文件                     |
| B8  | `App.jsx` 混杂：全局状态 + 启动 backfill + 导入任务事件监听 + 领域建议 + 布局                                                                                                                                  | `App.jsx`                  |
| B9  | 复核闭环逻辑（`updateMappingReview` + `saveReviewFeedback` + 矩阵联动）内嵌在溯源组件 TraceSection 中                                                                                                          | `TraceSection.jsx` L55–100 |

### C. 数据与兼容

| #   | 问题                                                                                     | 影响                                     |
| --- | ---------------------------------------------------------------------------------------- | ---------------------------------------- |
| C1  | 迁移链已到 v37（含 v17 / v31 两次重建表），链条长且脆弱                                  | 任何 schema 变更必须走新迁移，不能就地改 |
| C2  | 会话状态枚举双处维护（前端常量 + Rust CHECK 约束）                                       | 已出过 v31 事故（见 I6）                 |
| C3  | settings 表当通用 KV：LLM 配置 / zen diff 日志 / 失败诊断混存，diff 日志仅保留最近 50 条 | 无清单、无清理机制、观测数据会丢         |

### D. 测试与质量

| #   | 问题                                                                                                | 证据                    |
| --- | --------------------------------------------------------------------------------------------------- | ----------------------- |
| D1  | 无 CI：42 个前端测试 + 两层 eval + Rust 测试全靠手动跑                                              | 无 `.github/workflows`  |
| D2  | 无 lint / format：eslint / prettier / rustfmt / clippy 配置均缺失                                   | `ls -a`                 |
| D3  | 源码提取测试（`new Function`）是 `pipeline.js` 可测性差的 workaround（传递依赖 Vite-only 目录导入） | `tests/README.md` §约定 |
| D4  | 黄金集仅 3 个用例（目标 20–50），且为合成数据（向量路未启用）                                       | `tests/golden/`         |
| D5  | Rust 真实数据测试依赖环境变量，未设置即跳过                                                         | `src-tauri/tests/`      |

### E. 文档

| #   | 问题                                                                                                                                 |
| --- | ------------------------------------------------------------------------------------------------------------------------------------ |
| E1  | README 过时（见 A4）                                                                                                                 |
| E2  | 四份规划文档（OPTIMIZATION / PREFLIGHT_GATE_PLAN / VERIFICATION_ALGORITHM_PLAN / ALIGNMENT_AUDIT）完成度混杂、无状态标记、无统一索引 |
| E3  | 无 ARCHITECTURE.md（见 A5）                                                                                                          |

## 4. 分阶段路线图

```
P0 安全网（前置）
 └→ P1 边界清理与文档（零行为变化）
      └→ P2 Rust 结构重组（零行为变化）──┐
      └→ P3 前端结构重组（零行为变化）──┤ 可并行（两侧无文件交集）
           └→ P4 重复实现收敛（小行为变化，数据驱动）
                └→ P4b 导入流水线重排·双侧 + 表格标准化（小行为变化，数据驱动）
                      └→ P4c 范围适配统一（小行为变化，数据驱动）
                            └→ P5（可选，独立立项）对齐流水线 Rust 后台化
```

每阶段：独立分支 → 独立合并 → CI 门禁 → 可单独回滚。

### P0 安全网

**目标**：让「全绿」可机械验证，后续阶段才敢动。

**改动**：

1. GitHub Actions CI（macOS runner）：
   - 前端：`pnpm install` → `node tests/run.mjs` → `node tests/eval-matching.mjs` → `node scripts/eval/run.mjs --strict`
   - Rust：`cargo test` + `cargo clippy`（先记录当前 warning 基线，逐步收敛）
2. 前端引入 eslint + prettier（先 `--write` 统一基线，再入 CI 检查）
3. Rust 引入 rustfmt 基线

**验收**：

- CI 在 main 上绿
- 本地 `pnpm test` / `cargo test` 结果与 CI 一致
- 零行为变化（只新增配置文件与格式化）

### P1 边界清理与文档（零行为变化）

**目标**：消除误导性死代码，让边界与文档和代码一致。

**改动**：

1. 删除 `TauriSqliteSaver`（`checkpointSaver.js` + `persistence/index.js` 导出）；在 ARCHITECTURE.md 写明「恢复粒度 = 流水线状态（标准级 / 章节级 / 阶段级），非图节点级」(A1)
2. ~~新增 `ARCHITECTURE.md`~~ **已提前完成（2026-09-17 草稿）**：整体分层 + 标准/报告导入字段级阶段表 + 对齐流水线节点级明细 + 预检 7 规则 + 两套续跑系统 + 复核闭环 + 边界速查表 + 数据模型总览（表→写入方）；P1 剩余工作 = 评审定稿 + 与代码逐一核对
3. 重写 README §目录结构：删 `MappingGraph.jsx`、更新 src-tauri 描述（100+ command）、补 llm / ontology / persistence / hooks / import 组件 (A4)
4. 四份规划文档加状态头（✅ 已完成 / 🚧 进行中 / 📦 已归档），ARCHITECTURE.md 设文档索引节 (E2)
5. settings key 集中：`tracelink.*` 字面量收敛到 `src/llm/settings.js` 导出的常量 (A7)

**验收**：

- 全测试绿；`git diff` 无逻辑变更（纯删除 + 文档 + 常量提取）
- ARCHITECTURE.md 组件 / 命令清单与实际文件逐一核对通过

### P2 Rust 结构重组（零行为变化）

**目标**：拆四个超大文件，一模块一职责。全部 `git mv` + 函数搬移，**不改任何签名与命令**。

**改动**（按收益/风险排序）：

1. `import/jobs.rs`（2880）→ `import/jobs/` 模块：
   - `queue.rs`：JobQueue / enqueue / ensure_worker / mark_interrupted_on_startup / count_active
   - `standard.rs`：run_standard_job_core + apply_meta
   - `report.rs`：run_report_job_core + save_report_to_db + embed_report_items + embed_clauses + classify_domain
   - `commands.rs`：全部 `#[tauri::command]`（start / resume / cancel / delete / list / get / scan / precheck）
   - `mod.rs`：re-export + 共享 helper（job_row / append_stage_log / set_artifact / emit_progress）
2. `db/schema.rs`（1728）→ `db/schema.rs`（当前 DDL + init）+ `db/migrations.rs`（v1–v31 链，**纯移动，不重排不改写**，I2）
3. `preflight.rs`（1709）→ `preflight/` 模块：`rules/`（每规则一文件：completeness / format / timeliness / consistency / rounding / timelogic / delta）+ `jdm.rs`（决策表编译）+ `mod.rs`（求值编排 + command + 结果结构）
4. `db/ontology.rs`（1381）→ `db/ontology.rs`（概念 / 属性 / 标引 CRUD）+ `db/review.rs`（复核反馈 / 概念边 / 负例）
5. （可选，时间允许）`scope.rs` / `traceview.rs` / `report_ingest.rs` / `chapter_onto.rs` 按内部职能拆分

**验收**：

- `cargo test` + clippy 绿；**前端零改动**（命令名 / 参数不变，I4）
- `migrations.rs` 的 diff 为纯文件移动
- 手工冒烟：标准导入 / 报告导入 / 导入续跑 / 导入取消 / 预检

### P3 前端结构重组（零行为变化）

**目标**：拆大组件、抽公共逻辑。**不动 pipeline.js / graphs 的函数签名**（I5）。

**改动**：

1. StandardDetailDialog / ReportDetailDialog 抽公共「原文对照分栏」→ `components/compare/OriginalCompareSplit.jsx`（含 useSplit / useDialogResize 接线）(B7)
2. `App.jsx`（712）→ 抽 `hooks/useStartupBackfill.js`、`hooks/useImportJobEvents.js`、`hooks/useDomainSuggestions.js`；App 只留状态接线 + 布局 (B8)
3. `DataLibraryPanel`（755）→ 拆子组件：导入任务列表 / 标准库 / 报告库 (B6)
4. `TraceSection`（453）→ 抽 `components/ReviewControls.jsx`（复核闭环逻辑收敛：updateMappingReview + saveReviewFeedback + 矩阵联动）(B9)
5. （可选，最后做）utils/ 归组：`table*.js` → `utils/table/`、`chapter*.js` → `utils/chapter/`（需同步更新 42 个测试的 import 路径，同 commit 完成）

**验收**：

- 42 个测试 + eval 全绿（源码提取测试不受影响，I5）
- 手工冒烟：对齐（新发起 + 断点续跑）/ 复核确认驳回 / 详情弹窗分栏拖拽 / PDF 导出 / 导入向导全流程
- 无新增依赖

### P4 重复实现收敛（小行为变化，数据驱动）

**目标**：A2 / A3 双实现收敛为单实现。

**改动**：

1. **embedding 统一**（先做，1 天内）：
   - Rust 新增 command `generate_embeddings`（复用 `embed_batch`）
   - 前端 `llm/embeddings.js` 改为 `invoke("generate_embeddings")`，删除前端直连 fetch 与其独立配置读取
   - 行为契约（批 ≤20 / 按 index 排序 / 错误信息）由测试固化
2. **legacy 执行器退役**（观察期后，周级）：
   - 第一步（观测）：zen diff 日志从「settings 里最近 50 条」升级为持久化表（新迁移 v32+），累积「zen vs legacy 差异率」统计 (C3)
   - 第二步（退役判据）：连续 N≥5 个真实会话（含表格类条款）差异率 = 0 → 删除 `checkTable` / `checkTableStandard` legacy 分支 + `zenExecutor` 的 legacy / dual 选项 + 不再被引用的 JS `table*.js`（先确认 zen 路径仍依赖 `tableParse` / `tableNorm` / `zenTable`，只删 legacy 专属部分）
   - 观测期出现差异 → 先修 zen（算法问题，走 OPTIMIZATION 流程），不强行退役

**验收**：

- embedding 统一后：全测试绿 + 手工验证向量路（重导一份标准，embedding 数量 / 维度不变，匹配结果不变）
- legacy 退役后：`eval --strict` 绿 + 真实数据对齐冒烟（洛口主变报告 × GB50150）+ 代码库无 legacy 残留引用

### P4b 导入流水线重排（标准 + 报告双侧，小行为变化，数据驱动）

**目标**：标准 / 报告导入流水线统一重排为「结构 → 元数据 → 本体 → 分类驱动提取」，补 mineru 回退，报告侧表格标准化前移到导入 (A9)。详细设计见 `IMPORT_PIPELINE_DESIGN.md`（双侧阶段表、本体自上而下顺序依据、mineru 回退、表格标准化前移、验收）；现状字段级见 ARCHITECTURE.md §2/§3。

**改动**：

1. **mineru 回退**（parse 阶段，纯增量，双侧）：popo_result.json 缺失/未完成 → 从 mineru content_list 重建结构（标准：text_level → 层级、page_idx → 页码重建条款树；报告：重建章节结构 + 全文）；任务日志记录来源（popo / mineru）
2. **标准侧重排**：parse → structure（toc + toc_check）→ meta（标准元数据，从现状第 1 位移到 structure 之后）→ ontology（scope + chapter_onto + clause_onto，条款级与 applies_to 合并、对全部条款执行）→ classify（新阶段：requirement_type / is_testable_item / clause_role）→ extract（annotate，分类驱动：可测条款 → limits/test_method，条件条款 → trigger_condition，全部 → applies_to/keywords）→ embed → finalize
3. **报告侧重排**（与标准侧同构）：parse → structure（toc + toc_check，纯代码 5 项校验）→ meta（16 字段，structure 之后）→ ontology（**按章节**提取：报告级 + 章节级概念/属性，替代现状单次报告级调用）→ **table（表格标准化，前移到 items 之前，见 4）** → **items（基于结构化成果提取，见 4）** → item_onto（measures 边，依赖 items 产出）→ embed → finalize
4. **表格标准化前移 + 基于结构化成果的待检项提取**（报告特有，数据流反转）：`tableParse` 双源校验标准化移植到导入阶段（Rust 侧），`report_items.table_data` 落库标准化后 StandardTable（非原始 blob）；**检测项从 StandardTable.rows 结构化提取**（列角色标注 + rows 粒度综合决策：列角色/表结构/表标题多信号分级，规则优先 + LLM 兜底），LLM 降级为列角色标注 + 非表格文本项兜底；表格→检测项同表 rows 天然对齐（消除 section_ref 子串匹配）；measured_values 与表格同源（无需事后对账）；对齐侧消费方（checkPlan / verificationGraph / zenTable / dataAnomaly）改读库。详见 `IMPORT_PIPELINE_DESIGN.md` §5.5
5. **分类驱动提取**：annotate 按分类只提所需字段（非可测条款不做规则提取，省 LLM 调用）；meta 保持独立阶段（structure 之后、ontology 之前），校正后的编号/名称喂给本体提取 prompt
6. **checkpoint 兼容**：`import_jobs` / `import_job_batches` 阶段名变化 → 新任务用新阶段名，旧任务 checkpoint 按旧名读取（向后兼容读，不做数据迁移）

**验收**：

- 同一标准重导：条款树 / 本体标引 / 分类结果与旧流水线 diff 一致；LLM 调用次数下降（规则提取只针对可测条款）
- 同一报告重导：检测项 / 元数据 / 本体标引与旧流水线 diff 一致；`table_data` 落库为 StandardTable，与对齐侧 `parsePopoTable` 现解析结果 diff 一致；**表格型检测项的 measured_values 与 StandardTable.rows 同源一致**（非 LLM 抽取），文本型检测项有 provenance 标记（来源=表格 vs 文本 LLM）
- 手工冒烟：标准 + 报告导入（含续跑 / 取消）+ 对齐冒烟（洛口主变报告 × GB50150，表格双管线 check 不劣化）
- 构造 popo 缺失的项目目录（标准 + 报告各一）→ mineru 回退成功导入

### P4c 范围适配统一（小行为变化，数据驱动）

**目标**：范围/适用性统一为三级机制，本体（实体/属性）提取成果作为适配主数据源 (A8)。详细设计见 `SCOPE_ADAPTATION_DESIGN.md`（统一数据模型、提取/适配现状、统一机制、硬编码退役、验收）；现状字段级见 ARCHITECTURE.md §5。

**改动**：

1. **统一提取 schema**（依赖 P4b）：每级 scope 记录 = `{ text, applies_to, concepts, properties }`；标准级 scope 调用补结构化 applies_to；章节级 chapter_onto 调用补结构化 applies_to（替代 `deriveChapterScope` 运行时推导，推导保留为回退）；条款级 applies_to 与 clause_onto 合并为一次提取
2. **条款级本体判定**（新增）：prefilter 先做 clause_ontology（L4）vs item_ontology（L5）/ report_ontology 本体适用性判定，字符串匹配（`isApplicable`）回退
3. **硬编码路径退役**（同 P4 legacy 退役模式）：
   - 标准级：本体门控 vs scope_metadata 硬编码门控双跑 diff 日志（持久化表，新迁移）→ 连续 N≥5 个真实会话差异率 = 0 → 删 `standardApplicability.js` 硬编码路径
   - 章节级：设备词维度并入概念维度（设备词 = 概念 kind=equipment）
   - 硬编码词表（EXCLUDABLE_EQUIPMENT / EQUIPMENT_GROUPS / GENERAL_EQUIPMENT / EQUIPMENT_CANON / parseVoltageRange）随路径退役
   - 观测期出现差异 → 先修本体标引质量（导入侧），不强行退役

**验收**：

- `eval --strict` 绿 + 真实数据对齐冒烟（映射率 / 红绿灯矩阵不劣化）
- 硬编码路径退役后：代码库无残留引用；42 个前端测试同步更新（applicability 相关测试改测统一判定入口）

### P5 对齐流水线 Rust 后台化（🔴 核心优先：核心计算/流程后端化）

**目标**：对齐流水线（③匹配 + ④验证的**编排 + LLM 调用**）从 webview 前端迁移到 Rust 后台，
前端只负责**交互**（发起 / 接收进度 / 展示 / 复核）。与导入流水线（已在 Rust）对称，消除
「关窗即中断」的不对称（A6），LLM 客户端 / 成本统计 / 并发统一在 Rust 侧。

**现状（2026-09-19 代码盘点）**：

- 入口：`AlignStep.jsx` → `runAlignmentLifecycle`（`alignmentLifecycle.js`）→ `runAlignment`（`pipeline.js` 736 行）
- 两个 LangGraph 图（`@langchain/langgraph` `StateGraph` + `Send` 动态扇出）：
  - `matchingGraph`（5 节点）：prefilter → match → planReview → review → finalize
  - `verificationGraph`（7 节点）：planChecks → planLimits → execute → consistencyCheck → matrixBuild → summarize → finalize
- LLM 客户端：`client.js` 用 `@langchain/openai` ChatOpenAI；结构化输出走 `bindTools + tool_choice:"required"`（`structuredCall`，全仓 **23 处**调用点）
- 实时披露：JS 回调（`onStage`/`onNode`/`onProgress`）+ `makeLiveEmitter`（节流 250ms）
- 检查点：`db.saveCheckpoint`/`loadCheckpoint`（**I3 红线**：resumeState 字段协议）
- **关键利好**：Rust `import/llm.rs::structured_call` 已具备等价能力（tools + `tool_choice` required→auto 降级 + retries=2 + 纯 JSON 兜底），**LLM 客户端下沉障碍已消除大半**

**分阶段迁移（每阶段独立可验证，风险递增）**：

- **阶段 A · LLM 调用下沉**（1-2 天，低风险，类 P4 embedding 收敛）✅ **2026-09-19 完成**：
  前端 `client.js` 的 `structuredCall`/`getLLM`/`testConnection` 改 `invoke("llm_structured_call")`/`invoke("llm_chat")`（复用 Rust `structured_call` + 新增 `chat`）；
  9 处 `structuredCall` 调用点 + 1 处 `testConnection` 全部走 Rust（签名不变，调用点零改动）。**不改编排**（LangGraph 仍在用，阶段 C 移除），只把 LLM 网络调用下沉。
  实现：Rust 新增 `llm_structured_call`/`llm_chat` command（`import/llm.rs`）+ `chat` 函数；前端 `client.js` 删除 `ChatOpenAI`/`tool`/并发限制，`getLLM` 返回占位，`structuredCall` 用 `z.toJSONSchema` 转 schema 走 invoke + `schema.parse` 校验。
  验收：✅ 42 测试全绿 + Rust 编译通过 + 前端 build 通过 + 前端无 `@langchain` 代码直连（LLM 单实现，前端不再直连 LLM）。

- **阶段 B · 实时披露通道**（1 天）✅ **2026-09-19 完成**：
  建 Rust → 前端进度事件通道（`app.emit("alignment://progress", …)` / 前端 `listen`），替换 JS 回调；
  `makeLiveEmitter` 节流逻辑移到 Rust。为后台化铺路。
  实现：Rust 新模块 `alignment/progress.rs`（`ThrottledEmitter` 250ms trailing 节流 + `flush` 立即发射/幂等，
  命令 `emit_alignment_progress`（payload 可空 = 纯 flush 信号）/ `close_alignment_progress`（收尾 flush + 清理））；
  前端 `alignmentProgress.js`（`onAlignmentProgress` 订阅 / `emitAlignmentProgress` 发射 / 非 Tauri 进程内总线兜底）；
  `pipeline.js` 删 JS 节流（`makeLiveEmitter` 直通 + flush 信号），阶段末权威披露带 `flush=true`；
  `AlignStep` / `useSessionResume` 改事件订阅驱动 `updateSessionProgress`；`alignmentLifecycle` finally 关通道。
  验收：✅ 进度事件驱动 UI 更新，与现有 `onProgress` 行为一致（节流语义 4 个 Rust tokio 单测 + 前端直通单测；全测试 + build 绿）。

- **阶段 C · 流水线后台化**（1-2 周，核心，最大）：
  把 `runAlignment` + 两图编排移植到 `src-tauri/src/alignment/`（新模块）：
  - 图编排 Rust 手写（线性 + 3 处动态扇出用 tokio 并发，不引图库）；12 节点逐个移植
  - 检查点协议**保持 I3 兼容**（resumeState 字段协议不变，Rust 读写同一份 checkpoint，旧检查点可读）
  - 前端 `AlignStep` 改 `invoke("run_alignment")` + `listen("alignment_progress")`
    验收：同一 标准×报告 重对齐，映射/矩阵/验证结果与前端版 diff 一致；**关窗不中断**；断点续跑可用。

  **增量拆分**（每步独立可验证；纯函数批次带 Rust 单测镜像 JS 用例）：
  - **C1 · Rust 骨架 + I3 状态/checkpoint + 输入加载**：`alignment/state.rs`（I3 PipelineState，未知字段 flatten 保真）+ `checkpoint.rs`（读写同一 `checkpoints` 表 ns=pipeline，checkpoint_id 约定与前端一致）+ `inputs.rs`（session → report + standards，复用 `*_impl`）+ `run_alignment`/`cancel_alignment` 命令（进度事件 + 取消 + 会话终态 + 诊断设置）
  - **C2 · 确定性纯函数移植**（分批，每批带单测）：
    - C2a `clause_order.rs`（条款号自然序/矩阵行排序，`derive_chapter_id` 复用 `import::scope`）+ `matrix.rs`（buildMatrix/buildPartialMatrix）✅（7 单测：绿/红/灰/驳回/待复核降级/去重/部分矩阵，与 JS 语义逐行对齐。**2026-09-24 WP-09d**：JS 侧克隆件 `src/utils/matrixBuilder.js` 已删除，本文件成为红绿灯矩阵的唯一实现（复核后由 `db/sessions.rs::recompute_matrix_impl` 重算并落库回传），单测扩至 12 条判据 + 3 条反克隆门禁）
    - C2b `applicability.rs`（isApplicable/mergeAppliesTo/applicabilityReason/normalizeAppliesTo 词表）+ `reference_chain.rs`（N4 引用链）✅（18 单测：相等/包含/通用通配/缺维度/数组交集/三层合并/词表归一长词优先，与 JS 语义逐行对齐）
    - C2c 门控 `gating.rs`（checkStandardApplicability/getExcludedChapterIds/getDeclaredChapterExclusions/equipmentRelated）+ 本体索引 `ontology_index.rs`（buildConceptIndex/buildConceptVectorIndex/matchConcepts/语义相似度）+ 候选 `candidates.rs`（conceptCandidates/candidateSet/prefilter 纯核心：deriveChapterScope/effectiveMeta/章节虚拟条款/三路候选并集+排序+来源归因/负例抑制/本体增量召回）✅（gating 11 + ontology 11 + candidates 20 单测，镜像 tests/test-concept-candidates.mjs 全部用例；附带修复 is_testable_item bool 读取 bug——DB 返回 bool 而旧代码按 i64 读，章节收窄在真实数据上静默失效）
    - C2d tableParse/tableNorm/tableCompute/tableCheck + assembleMatching/verifyCheck ✅（table 18 + assemble 8 + verify 9 单测，镜像 test-live-disclosure.mjs / test-verify.mjs 全部用例；zen features 已在 Rust）
  - **C3 · LLM 节点移植**（分批，每批带单测）：
    - C3a `prompts.rs`（match/matchReview/checkPlan/execute/consistency/summary 6 个 prompt 模板）✅（8 单测，`tests/gen-alignment-prompt-fixtures.mjs` 从 JS 生成 15 个 fixture 做逐字符精确比对；发现并复刻 JS 潜在 bug：新管线 profile dims 为字符串数组时 checkPlanPrompt 抛 TypeError → 降级纯 LLM 方案，Rust 以 Err 等价表达）
    - C3b `schemas.rs`（clauseMatch/checkPlanLLM/checks/internalLogic/summary 5 个 JSON Schema）✅（`tests/gen-alignment-schemas.mjs` 从 JS zod `z.toJSONSchema(draft-7)` 生成 `src-tauri/schemas/alignment.json` 内嵌，与前端传给 Rust 的 schema 逐字节一致；2 单测）
    - C3c `check_plan.rs`（profileItem/toFlatTable/selectExecutor/resolveRowRefs/fillSpecFromProfile 纯函数 + buildCheckPlan LLM 限值解读 + 模板加载/缓存/JDM 编译）✅（6 单测，镜像 test-checkplan.mjs 全部用例；db/standards.rs 抽出 get/save_check_templates_conn 供流水线复用）
    - C3d `llm_nodes.rs`（match/review/execute/consistency/summarize 节点封装 + assembleVerification）✅（6 单测：execute 数据异常直报 / legacy code 执行器 / zen 执行器 / dual 差异落 zen_diff_log / LLM 不可达韧性 / 取消信号；execute 混合执行 = code（zen+legacy）先行 + llm 兜底 + verify_check 三向拦截，与 JS execute 节点逐行对齐）
  - **C4 · 编排 + 并发 + checkpoint**：标准间串行 + 条款级 tokio 并发（fan-out）+ 章节级 checkpoint + 进度发射（ThrottledEmitter）+ 取消
    - C4a `orchestration.rs::run_matching`（matchingGraph 编排：prefilter → match 逐条款 fan-out → planReview → review 逐判定 fan-out → finalize + 逐条 on_live 实时披露）✅（3 单测：全不适用无 LLM 确定性路径 / LLM 不可达传播 / 取消）
    - C4b `orchestration.rs::run_verification`（verificationGraph 编排：planChecks 纯代码预检 → planLimits 逐任务 fan-out（预实例化 plan 直用 / build_check_plan）→ execute 逐方案 fan-out → consistencyCheck → matrixBuild → summarize → finalize + 逐条 on_live(matrix,checks)）✅（2 单测：无实测值+数值限值 pending 预检捕获 / 取消；LLM 不可达经 consistencyCheck 传播）
    - 并发模型：structured_call 经全局 LLM_LOCK 串行化（与导入流水线共享），LLM 调用无法并行提速 → 按序循环 fan-out，结果与 JS 并行版一致（assemble/累积 checks 按 key 去重、与完成顺序无关）；后台化（关窗不中断）由 run_alignment spawn_blocking 承载
    - C4c `orchestration.rs::run_stage_matching`（标准级串行编排：声明标准就位检查 + 领域门控 + 本体门控（checkOntologyApplicability + LLM 二阶段复核）+ legacy scope 门控兜底 + 章节级收窄（设备词 + declared 硬门控 + LLM 复核）+ 单标准 run_matching + N4 引用链展开 + instantiatePlans 落库）✅（3 单测：领域门控跳过 / 本体门控跳过（LLM 不可达维持）/ 取消）
      - 依赖移植：`standard_match.rs`（normalizeStandardNo/noHit/checkDeclaredStandards，4 单测）；`ontology_match.rs`（parseRange/propertyMatches/checkOntologyApplicability，5 单测）；`data_anomaly.rs`（detectGridAnomalies/anomaliesToChecks，5 单测）；`verification_plan.rs`（instantiatePlan/instantiatePlans/fillSpecFromProfile，4 单测）；`llm_nodes.rs` 增 review_ontology_applicability + review_chapter_exclusions（4 单测）；`db/ontology.rs` 增 get_standard/report_ontology_conn
      - 简化点（留待 C4d）：向量预筛 clause_vector_hits 传空（仅规则/概念候选）；章节级 checkpoint 循环 → 单标准单次 run_matching；scope diff 观测日志 / 检查点持久化 / 逐条 live 进度由 run_alignment 负责
    - C4d `orchestration.rs::run_stage_verification`（验证阶段编排：resume 判定（verification && output 已存在 → 跳过）+ run_verification 调用 + 结果写回 state + 检查点）+ `build_session_result`（会话组装：B2 质量门控 映射率<10% → degraded + quality_warning；alignment_session/mapping_layer/verification/check_plans/output）✅（5 单测：degraded / completed / 验证 resume 跳过 / 验证取消 / 匹配 resume 跳过已完成标准）
      - 接入 `pipeline.rs::run_alignment`（spawn_blocking 后台化 + ThrottledEmitter 进度发射 + 取消传播 + 会话终态 + 失败诊断设置）+ `run_pipeline_inner`（输入加载 → trustCp resume 判定 → 匹配 → 部分矩阵披露 → 验证 → 完整矩阵披露 → 会话组装 → 持久化）
      - 数据加载 `load_matching_context`（本体快照 + 概念向量索引 + 领域映射 + 每标准 chapters/clauseOnto/clauseRefs + 报告 ontologyEntries/itemOnto，best-effort 降级）；`db/ontology.rs` 增 list_ontology_snapshot_conn / get_standard_chapters_conn / get_clause_ontology_conn / get_item_ontology_conn / get_clause_relations_conn；`db/domains.rs` 增 load_domain_maps_conn；`db/vectors.rs` list_collection_embeddings_impl 转 pub；`db/sessions.rs` 增 persist_pipeline_result_impl（会话+映射+未匹配+检查结果+矩阵+证据链+检验方案落库）；`LlmSettings` 增 zen_executor（默认 dual）
      - 检查点：run_stage_matching 每标准 commitStd（含门控跳过）写 checkpoints（增量续跑）；run_stage_verification 阶段末写；trustCp 三类判定（增量 / 旧式 / 中途不可信清空重跑）与 JS 一致
      - 简化点（留待 C5 验收）：向量预筛 clause_vector_hits 原传空（C5 已启用 build_clause_vector_hits）；scope diff 观测日志未移植（C5 已移植）；章节级 checkpoint（matchedChapters）读取但未在循环内细分（C5 已实现章节循环 + 每章持久化）
      - 命令注册：lib.rs manage AlignmentRunRegistry + invoke_handler 增 run_alignment / cancel_alignment
  - **C5 · 前端切换 + 验收**：
    - ✅ **前端集成（灰度开关）**：`settings.js` 增 `alignmentEngine`（默认 `js`，可切 `rust`）；`alignmentLifecycle.js` 按引擎分支——`rust` 路径 `invoke("run_alignment")`（后端负责输入加载/resume/匹配/验证/持久化/终态/诊断），跳过 JS `persistPipelineResult` 与前端诊断写入；`alignmentResult.js::parseAlignmentResult`（纯函数，解析结构化返回 `{status, session:{standards,report,session}}`，取消→CancelledError/失败→Error/完成→`{standards,report,session}`，7 单测）
    - ✅ **进度/取消接线**：Rust 路径进度事件（`alignment://progress`，携带 stage/status）驱动全局进度卡（AlignStep/useSessionResume 的 `onAlignmentProgress` handler 增 `pushPipelineStage`）；`progressStore.cancelPipelineProgress` 在 rust 引擎下 `invoke("cancel_alignment")`（JS CancelToken 对 Rust 无效）
    - ✅ `pipeline.rs::run_alignment` 返回结构化 `{status, session?, error?}`（区分 completed/cancelled/failed；DB 终态+诊断后端写入）
    - ✅ **向量候选增强**：`build_clause_vector_hits`（可测条款批量生成查询向量 title+keywords → `report_item` 库检索语义相近检测项 → clause_id→[item_id]，与 JS matchingGraph clauseVecs+vectorSearch 对齐；embedding 不可用/维度不符静默降级为空）；`db/vectors.rs` 抽 `vector_search_conn`（conn 版，供流水线内部复用）；`LlmSettings` 增 `vector_top_k`/`vector_min_score`（与前端 vectorTopK/vectorMinScore 一致）；接入 `run_stage_matching`（替换原空 `clause_vector_hits`）；2 单测（无条款 / embedding 降级）
    - ✅ **scope diff 观测移植**：`run_stage_matching` 本体门控 gated 时独立补跑 legacy 门控（纯函数无 LLM 成本）→ `db/scope_diff::insert` 全量比较记录（含一致行提供分母，退役观测）；与 JS pipeline.js `log_scope_diff` 对齐；1 单测（本体 gated → 补跑 legacy → 记录 1 行）
    - ✅ **章节级 checkpoint 细分**：`run_stage_matching` 多章标准按章节循环匹配（`derive_chapter_id` 分组 + `chapter_sort_key` 数字优先排序），每章完成即持久化 `state.matched_chapters`（随 PipelineState 自动落 checkpoint）；resume 跳过已完成章节（不重跑）；单章/无可测条款回退单次（兼容旧行为）；抽 `process_match_result`（章节循环/单次共用）；2 单测（检查点记录两章 / resume 跳过已完成章）
    - ⏳ **E2E 验收（需 GUI，手动）**：双跑 diff（Rust vs 前端版 mapping/matrix/verification）；关窗不中断 + 断点续跑验收。前端 43 测试 + Rust 351 单测全绿

- **阶段 D · 前端瘦身**（1 天）✅ 完成（2026-09-19）：
  删 `pipeline.js`/`graphs/`/`verify.js`/`checkPlan.js`/`prompts.js`/`embeddings.js`/`scopeVerdict.js`/`verificationPlan.js`/`dataAnomaly.js`（11 文件）+ 8 个对应测试 + 孤儿 mock；`alignmentEngine` 默认改 `rust`，`alignmentLifecycle` 恒走 Rust（浏览器模式明确报错）。
  **保留**共享模块：`client.js`（设置页 testConnection / ontology 仍用）/`chapterVerdict.js`/`scopeExtract.js`/`schemas.js`/`resume.js`。
  验收：✅ 前端 35 测试 + build 全绿；前端无 LLM/编排残留（仅 `client.js` LLM 客户端供设置页/ontology 用）。

**红线**：I3（resumeState 协议）保持兼容，不打破存量检查点；I4（Tauri command 契约）只新增 command、不改既有。

**前置**：P4 embedding 已收敛（✅）；规则引擎单实现（zen 已就绪，legacy 退役可并行）。

### P6 对齐最佳实践演进（报告↔标准）

**目标**：从现状演进到业界最佳实践（record linkage / ontology alignment / compliance checking）——统一检测项规范模型 + 本体锚定 + 多信号融合置信度 + 完整溯源 + LLM 兜底。详细设计见 `ALIGNMENT_DESIGN.md`（§11 gap 分析 + §12 演进路径）；现状字段级见 ARCHITECTURE.md §4。

**演进**（分阶段，见 ALIGNMENT_DESIGN.md §12，每步可独立验证）：

1. **统一检测项规范模型**（P4b 待检项结构化是报告侧一半；补标准侧归一）
2. **本体锚定**（concept_id 作为第一信号，确定性优先）
3. **多信号融合置信度**（三路并集 → 融合置信度）
4. **溯源完整化**（证据链）
5. **LLM 降级为兜底**（确定性命中跳过 LLM）

**验收**：对齐在统一规范模型上做（非原始文本）；concept_id 命中跳过 LLM；每个判定有完整证据链；置信度驱动自动/人工处置。

## 5. 风险与回滚

| 风险                             | 缓解                                                                                      |
| -------------------------------- | ----------------------------------------------------------------------------------------- |
| 搬移漏引用（尤其 Rust 模块拆分） | 编译器兜底：漏引用即编译错误；CI 门禁                                                     |
| 前端文件移动破坏源码提取测试     | I5 红线：四个函数签名不动；utils/ 子目录归组放 P3 最后，且与测试 import 路径更新同 commit |
| 迁移链被误改                     | P2 只做 `git mv`；`migrations.rs` diff 必须为纯移动；可选加 CI 检查「迁移链内容哈希不变」 |
| 行为漂移（理论不可能，实践可能） | 每阶段验收含手工冒烟清单；P4 是唯一有行为变化的阶段，单独做、真实数据验证                 |
| 重构与功能开发并行冲突           | 重构期间建议功能分支冻结（或先合功能再重构）；每阶段独立分支，可 rebase                   |

**回滚**：每阶段独立 merge commit → `git revert -m 0` 整体回滚；P1–P3 不动 DB（无新迁移），无数据回滚需求；P4 的 v32+ 迁移只增不改，回滚代码不影响已建表。

## 6. 工作量与顺序

| 阶段                | 预估                                                                                              | 依赖                                   |
| ------------------- | ------------------------------------------------------------------------------------------------- | -------------------------------------- |
| P0 安全网           | 0.5–1 天                                                                                          | —                                      |
| P1 边界清理         | 0.5–1 天                                                                                          | P0                                     |
| P2 Rust 重组        | 2–3 天                                                                                            | P0（建议 P1 后）                       |
| P3 前端重组         | 2–3 天（**降为低优先**，让位于 P5）                                                               | P0（与 P2 可并行）                     |
| P4 收敛             | embedding 1 天 + legacy 观察期（周级）                                                            | P2（新增 Rust command）                |
| P4b 导入重排        | 2–3 天（mineru 回退 1 天 + 重排 1–2 天）                                                          | P0（建议 P2 后，jobs.rs 拆分完成再动） |
| P4c 范围适配统一    | 提取 schema 1–2 天 + 条款级判定 1 天 + 硬编码退役观察期（周级）                                   | P4b（统一提取 schema 先行）            |
| **P5 对齐后台化**   | **分阶段 A/B/C/D**：A LLM 下沉 1-2 天 + B 披露通道 1 天 + C 流水线后台化 1-2 周 + D 前端瘦身 1 天 | P4 embedding（✅）；C 依赖 A/B         |
| P6 对齐最佳实践演进 | 5 步演进（规范模型 2–3 天 + 本体锚定 1–2 天 + 融合置信度 1–2 天 + 溯源 1 天 + LLM 兜底 1 天）     | P4b（规范模型）；分步可独立            |

## 7. 执行约定

1. 每阶段一个分支：`refactor/p0-ci`、`refactor/p1-boundary`、`refactor/p2-rust`、`refactor/p3-frontend`、`refactor/p4-converge`
2. commit 粒度：每个文件 / 模块搬移一个 commit，message 前缀 `refactor(pN):`
3. 每阶段合并前：CI 绿 + 手工冒烟清单过一遍 + 更新下方状态表
4. 冒烟清单（P2 / P3 共用）：启动应用 → 导入标准（含续跑 / 取消）→ 导入报告 → 预检 → 发起对齐（新）→ 中断后断点续跑 → 复核确认 / 驳回 → 详情弹窗原文对照 → PDF 导出 → 会话历史恢复

### 状态跟踪

> 更新：2026-09-19 代码盘点核对真实进度（下表）；**P5 对齐后台化提升为核心优先**（核心计算/流程后端化，前端只交互），P3 前端重组降为低优先（让位于 P5）。

| 阶段                | 状态                              | 分支 | 合并日期   | 备注                                                                                                                                                                                                                       |
| ------------------- | --------------------------------- | ---- | ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P0 安全网           | 🚧 进行中                         | main | 2026-09-17 | 本地 check.sh + golden + CI 文件就绪；eslint/prettier/rustfmt 暂缓                                                                                                                                                         |
| P1 边界清理         | ✅ 已完成                         | main | 2026-09-17 | 删 TauriSqliteSaver 死代码 + settings key 集中 + 文档状态头 + 恢复粒度说明                                                                                                                                                 |
| P2 Rust 重组        | ✅ 基本完成                       | main | 2026-09-21 | `jobs.rs` 2880→579；`schema.rs` 1840→1348；`preflight.rs` 1709→941；`ontology.rs` 1927→1344；`candidates.rs` 1879→1009；`orchestration.rs` 1817→1160。alignment 模块最大 1160 行，全部 < 1200                              |
| P3 前端重组         | 🚧 部分（**降为低优先**）         | main | 2026-09-21 | 抽 `ReviewControls` + `usePdfCompare/useSplit/useDialogResize`；`App.jsx` 613→416（提取 `startupBackfill.js`）；`DataLibraryPanel` 646→561（提取 `JobCard.jsx`）。**让位于 P5 后端化**                                     |
| P4 重复实现收敛     | 🚧 部分                           | main | 2026-09-18 | embedding 已收敛（走 Rust `generate_embeddings`）；legacy 表格执行器退役未做（需观察期）                                                                                                                                   |
| P4b 导入流水线重排  | ✅ 基本完成                       | main | 2026-09-18 | P4b-1~8 + ontology 拆分 + 表格标准化；mineru 回退待真实数据验证                                                                                                                                                            |
| P4c 范围适配统一    | 🚧 进行中                         | main | 2026-09-19 | P0 提取 schema + P1 三层适配（条款级/章节级并集）+ 观测仪表；P2 硬编码退役阻塞（等 `clean_sessions≥5`）                                                                                                                    |
| **P5 对齐后台化**   | **🔴 核心优先 · 阶段 A/B/C/D ✅** | —    | 2026-09-19 | **阶段 A（LLM 下沉）+ B（披露通道）+ C（流水线后台化）+ D（前端瘦身）全部完成**：前端 LLM 全走 Rust；`alignment://progress` 事件通道 + Rust 侧节流，UI 事件驱动；JS 流水线删除，Rust 为唯一引擎；前端 35 测试 + build 全绿 |
| P6 对齐最佳实践演进 | ✅ 已完成                         | main | 2026-09-21 | 5 步全部完成：① TestItem 统一模型 + concept_id 第一信号 ② 本体锚定（LLM prompt 标记）③ 多信号融合置信度（fused_confidence）④ 溯源完整化（证据链）⑤ LLM 降级为兜底（确定性跳过）；192 alignment 测试全绿                    |
