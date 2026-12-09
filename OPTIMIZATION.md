# 对齐引擎优化计划

> 状态：待办（2026-09-05 起的匹配算法调优登记）· 最后校验：2026-09-24 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 已知偏差：写于 dual/legacy 前端实现时期，部分路径已后端化；且受红线 R-I5 约束 —— **WP-13 真实基线未建立前禁止合入任何调参**。

> 背景：2026-09-05 对匹配算法（流水线阶段③ `matchingGraph`）做代码评审，识别出一系列质量风险。
> 不依赖评测体系的项已修复（见第 0 节），本文档记录剩余优化项，按优先级排序。
> 核心原则：**先让质量可度量（P0），再做数据驱动的调优（P1）**；没有评测的调参是盲调。

## 0. 已完成（2026-09-05）

| 项 | 改动 | 文件 |
|---|---|---|
| 向量召回缺口 | top-5 截断 → `VECTOR_TOP_K=10` 召回窗口 + `VECTOR_MIN_SCORE=0.5` 阈值常量（topK 只是窗口，分数阈值才是过滤） | `src/llm/graphs/matchingGraph.js` |
| 关键词匹配 | 归一化（小写 / 全角 ASCII 转半角 / 去空白）+ 双向包含（正向：关键词 ⊆ 项全文；反向：项名称 ⊆ 关键词且 ≥4 字），移除 `slice(0,16)` hack | 同上 |
| 复核范围 | low 全量 + medium 非 exact（semantic/partial 假阳性风险高）；状态字段 `lowConf` → `reviewQueue` | 同上 + `src/llm/prompts.js` + `src/components/import/ImportStages.jsx` |
| 跨条款冲突 | `match_evidence.conflict` 标记（随 match_evidence JSON 列自动持久化）+ 证据链抽屉黄色 chip「多条款命中同一项」 | 同上 + `src/components/TraceSection.jsx` |
| 候选来源日志 | `prefilter` 的 pair 增加 `candidate_source: { keyword, vector, fallback }`（评测假阴性归因用，见 0.1） | `src/llm/graphs/matchingGraph.js` |

## 0b. 已完成（2026-09-17）：Zen 规则引擎（检验判定层）

检验判定规则（阶段②/③）从私有 CheckSpec + 手写 JS 解释器升级为 **Zen Engine（gorules/zen）+ JDM 决策表**：

| 项 | 改动 | 文件 |
|---|---|---|
| Rust 规则内核 | 单位归一 / 特征预计算（filter/group/derive/完备性）/ CheckSpec→JDM 编译 / zen 求值编排（spawn_blocking）；16 例单测 | `src-tauri/src/rules/{unit,features,compile,evaluate,mod}.rs` |
| DB v33 | `clause_check_templates.jdm` 列；模板生成时编译 JDM；读取时惰性回填存量模板 | `src-tauri/src/db/schema.rs` + `standards.rs` |
| JS 集成 | `toFlatTable` 表格归一；execute 节点 zen 求值 + dual 差异日志 + 降级 LLM；模板/LLM 路径携带 jdm | `src/utils/zenTable.js` + `src/llm/graphs/verificationGraph.js` + `checkPlan.js` |
| 灰度开关 | `settings.zenExecutor`: dual（默认）/ zen / legacy（回滚）；差异日志 `tracelink.zen_diff_log` | `src/llm/settings.js` |
| UI | 标准详情模板 Tab 渲染 JDM 决策表；证据链/打印报告执行器三态标签（规则引擎/代码/LLM）+ computed 计算过程；设置对话框 zenExecutor 选择 + dual 差异日志查看器 | `src/components/StandardDetailDialog.jsx` + `TraceSection.jsx` + `PrintReport.jsx` + `SettingsDialog.jsx` |

详见 `VERIFICATION_ALGORITHM_PLAN.md` 第八节。

## P0 评测体系（一切调优的前提）

目标：匹配质量可度量，每次引擎改动可回归。

### 0.1 候选来源日志 ✅（已完成 2026-09-05）

- `prefilter` 的 `pairs` 输出已增加 `candidate_source: { keyword: n, vector: n, fallback: bool }`
- 归因三分法：
  - `fallback=true` 且漏配 → 纯 LLM 判错（全量候选都在）
  - `fallback=false` 且真候选不在 `candidates` 里 → 预筛召回失败（keyword/vector 计数指示哪路失效）
  - 真候选在 `candidates` 里但漏配 → LLM 判错（候选集本身可查，pair 里带完整 `candidates`）
- 评测脚本（0.3）通过 prefilter 节点事件（`onEvent` 的 `update.pairs`）获取，无需持久化
- 文件：`src/llm/graphs/matchingGraph.js`

### 0.2 黄金数据集

- 来源：现有真实数据（罗口报告 × GB50150 / QGDW11651 / QGDW11447；`src/data/` 历史版本 + SQLite `sessions` / `mappings` 表中的既有对齐结果）
- 规模：首批 20~50 份 报告×标准 对，必须覆盖以下场景：
  - exact 名称一致 / semantic 语义等价（表述不同）/ partial 部分覆盖（"数据另附"）
  - 不适用条款（适用性过滤路径）/ 超范围自创项目（报告侧未匹配）
  - 多条款命中同一报告项（冲突场景）
  - 同义不同名（依赖别名/关键词召回的边界场景）
- 标注格式：`{ standard_id, clause_id, item_id, match_type }` + 条款级适用性标签
- 存放：`tests/golden/*.json`（每用例含 `standard` / `report` / `snapshot` / `expected`）
- **进度（A1）**：已建 3 个精简 golden 用例，覆盖 exact 同名（keyword 路）/ 同义不同名（concept 路）/ 章节门控 + 引用链；`expected.mappings`（`{clause_id: item_id}`）+ 条款 `requirement_type` 已就位，供召回/精确率度量。**复核沉淀导出工具（A2 方向2）**可把人工确认映射一键导出为 golden 用例（`npm run export:golden`），持续扩充数据集形成飞轮。待补：partial / 冲突 / 必检缺失 / 真实数据回放。

### 0.3 评测脚本 `scripts/eval/run.mjs`

- **进度（A1，2026-09-10）**：已实现**预筛召回层**（确定性、纯 Node、可复现、可纳入 CI）：
  - 抽取纯函数 `buildClauseCandidates`（`src/utils/candidateSet.js`）——候选生成核心（keyword ∪ vector ∪ concept + 排序 + 来源归因），从 `matchingGraph.js` 的 prefilter 抽出，行为逐字一致（34 测试文件无回归）
  - 对黄金集 `expected.mappings` 度量：强召回率（总体 + **mandatory 单独**）、分路径召回（keyword/vector/concept）、假阴性归因（**miss** 真候选未进候选集 / **fallback** 无信号回退全量）
  - 输出：`scripts/eval/reports/eval-report.md` + `last-run.json`（与上次运行 diff，回归对比）
  - 命令：`npm run eval`（度量）/ `npm run eval:strict`（mandatory miss → exit 1，CI 门禁）/ `--json`
  - 已验证能捕获回归（故意制造 miss → 召回率下降 + strict exit 1）
- **待办（LLM 端到端层）**：对黄金集跑 `matchingGraph`（真实 LLM；固定模型与温度保证可复现），补**映射精确率**（假阳性占比）+ match_type / confidence 分布 vs 人工标注（校准度）。需 Ollama + 真实嵌入，非确定性，作为可选层（`tests/mock/run-matching-phase.mjs` 已具备真实 LLM 回放能力，可在此基础上加指标统计）。
- 验收：一条命令跑完、结果可复现、可附在 PR 里 ✅（预筛召回层已达成）

## P1 数据驱动调优（每项依赖 P0）

1. **向量阈值调优**：`VECTOR_MIN_SCORE`（0.4/0.5/0.6）× `VECTOR_TOP_K`（10/15/20）网格搜索，按召回-精确曲线选点；稳定后移入 settings 表（`tracelink.llm.settings`）让用户可配
2. **embedding 查询文本增强**：目前只用 `title + keywords` 生成查询向量 → 增加 `test_method_ref` / 条款正文节选，A/B 对比
3. **条款正文截断**：match 600 字 / review 800 字 → 按评测中长条款的假阴性率调整（调大是 token 成本换召回，方向必须用数据定）
4. **复核策略**：
   - medium exact 抽样复核（当前完全不复核）
   - 复核后仍 low 的项用**独立模型**（不同模型家族）交叉复核——当前复核是同模型家族二次调用，错误相关，不是独立校验
5. **跨条款仲裁**：对 `conflict=true` 的映射组增加 LLM 全局仲裁节点（同一报告项命中的全部条款一次呈现，让模型裁决归属）；最低限度先提供「冲突清单」专门视图

## P1 人工复核闭环（独立于 P0，可并行）

对应 README「AI 初审 + 人工终审闭环」。

### A2 核心闭环 ✅（已完成 2026-09-10）

1. **Tauri command** `update_mapping_review(alignment_id, standard_id, clause_id, item_id, status, reviewer, note)` ✅
   - `mappings` 表已有 `review_status` / `reviewer` / `reviewed_at` 列；v25 迁移补 `review_note`（驳回原因）
   - `get_session_full` 回读 `review.note`；`save_mappings` 写入复核字段（`src-tauri/src/db/sessions.rs`）
   - 单测 `test_update_mapping_review_roundtrip`（确认/驳回往返 + 不存在映射返回 0 行）
2. **UI** ✅
   - **待复核队列**（`src/components/ReviewPanel.jsx`）：矩阵区顶部列出 `review.status === "pending"` 的映射，点击行打开溯源抽屉
   - **复核工作台**（`src/components/TraceSection.jsx` 的 `ReviewControls`）：带完整证据上下文的 确认 / 驳回（驳回需填原因，Enter 提交）
   - 状态机：`pending`（待复核）→ `confirmed`（已确认）/ `rejected`（已驳回），可反复切换
   - 前端 `db.updateMappingReview` 封装 + `data/index.js` 的 `updateMappingReview`（就地改 + 触发重渲染）/ `listPendingReviews`
3. **矩阵联动** ✅（**2026-09-24 WP-09d 改口径**：下列 3.1/3.5/3.6 三条已换实现 —— 矩阵算法只存在于 `src-tauri/src/alignment/matrix.rs`，`src/utils/matrixBuilder.js` 与其 JS 单测已删除；复核后由 `update_mapping_review` 在 Rust 侧重算、同事务落库并回传，前端只渲染回传结果。判据语义（驳回回未匹配、pending 降级、旧数据兼容）逐条迁为 Rust 单测）
   - `buildMatrix` 抽为纯模块 `src/utils/matrixBuilder.js`（无 LLM 依赖，纯 Node 可测，纳入 CI）
   - `rejected` → 该条款回到未匹配（mandatory 红灯 / conditional 黄 / optional 灰），理由「人工驳回：<note>」
   - `pending` → 不计入已确认结论：合规降级为黄「待复核」；非合规保留原状态但标注「（待复核）」（超标仍显红）
   - 无 `review` 字段（旧数据）保持原状态，向后兼容
   - 复核后 `rebuildMatrixAfterReview` 即时重建矩阵
   - 单测 `test-buildmatrix.mjs` 新增 8 条复核分支断言（pending/confirmed/rejected）
4. **反馈沉淀**
   - ✅ 驳回原因 / 复核备注落库（`mappings.review_note`）
   - ✅ **方向1 概念关系沉淀（2026-09-10，MVP）**：复核确认 → 带溯源的概念关系边（`review_concept_links`，走粗 `scope=standard_id` + 置信度，**不合并概念**、不碰 `aliases`）+ 独立溯源表（`review_provenance`，谁/何时/为何/上下文/产物）；确认按标引现状分情况：A 已有共同概念 / B 建边 / C 补标引（走细 `clause_id`/`item_id`）；驳回只记溯源（负样本）。concept 路横向关系召回（`conceptHitsForClause` 纳入 `hasLateralRelation`，让"主变—主变压器"能召回）；`save_review_feedback` / `list_review_concept_links` command + 单测（Rust roundtrip + JS 消费侧）
   - ✅ **方向1 v2 增强（2026-09-10）**：置信度影响评分（`conceptScoreForPair` 横向分 × confidence，低置信度边降权，`lateralRelationScore`）；scope 升级 global（多标准重复确认 → 跨标准通用边，`concept_link_global`）；驳回负例抑制假阳性（`list_review_negatives` + matchingGraph 候选集排除）
   - ✅ **方向2 黄金数据集导出（2026-09-10）**：`scripts/eval/export-golden.mjs`（sqlite3 CLI 读 DB：复核确认映射 `review_provenance` + 标准/报告/概念 + 关系 `concept_relations ∪ review_concept_links` → golden 用例）+ `buildGoldenCase` 纯函数（`src/utils/goldenBuilder.js`）；`npm run export:golden <standard_id> <report_id>`；单测（组装逻辑）+ 端到端（造临时 DB 验证「导出→评测消费」闭环，强召回率 100%）

## P2 工程与可观测性

1. **匹配阶段 checkpoint 细化**：当前 `saveState` 在阶段级（`src/llm/pipeline.js`），中断后整个匹配阶段重跑；可细化到条款级（`completed` 标记已存在，需持久化并在恢复时跳过已完成条款）
2. **成本可观测**：每阶段 LLM 调用次数 / token 消耗 / 耗时落库（支撑成本分析与回归对比）
3. **阈值配置化**：向量阈值、复核策略 → settings 表（扩展现有 `tracelink.llm.settings`）

## 依赖与建议顺序

```
P0.1 候选来源日志 ──────────────┐
                                ├→ P0.3 评测脚本 ─→ P1 调优（1~5 逐项）
P0.2 黄金数据集 ←── 复核结果沉淀 ┤
                                │
P1 人工复核闭环（独立，可并行）──┘
P2 任意时间
```

建议顺序：**P0.1 → P0.2 → P0.3**（与人工复核闭环并行）→ P1 调优 → P2
