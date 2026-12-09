# TraceLink 测试

纯 Node 测试（无测试框架，每个文件自带断言 + 退出码）。运行：

```bash
npm test            # 运行 tests/ 下所有 test-*.mjs / e2e-*.mjs
node tests/run.mjs  # 等价
```

任一测试文件失败 → 整体退出码 1。

## 测试文件

清单**不在此手写**：本表此前记 13 行，其中 4 行指向已不存在的文件（`test-verify` /
`test-partial-matrix` / `test-live-disclosure` 随 P5-D 删除）、30 余个现存文件未记 ——
手写副本必然漂移（同 D1/G 一条病根）。权威清单是目录本身，每个文件顶部有说明用途的
注释头；总数由 `scripts/doc-facts.mjs` 生成进 `README.md` / `ARCHITECTURE.md`。

| 类别         | 判别方式                                                                 | 行为                                       |
| ------------ | ------------------------------------------------------------------------ | ------------------------------------------ |
| 纯 Node 单测 | `test-*.mjs`，只 import `src/` 里的纯模块                                | 直接跑                                     |
| 静态断言     | `test-gate` / `test-doc-facts` / `test-capability` / `test-reachability` | 扫源码与文档，不跑业务代码                 |
| DB 依赖      | 读 `TRACELINK_DB`，前置条件走 `helpers/real-data.mjs`                    | 缺**数据**时打印 `SKIP: <原因>` 并 `exit 0` |
| E2E          | `e2e-*.mjs`                                                              | 同上，需真实标准库/报告库                  |

## 约定

- **DB 依赖测试的前置条件契约**（工单 #21，2026-09-25）：判据点只有一处 —— `tests/helpers/real-data.mjs`。
  - `requireRealData(label, probe)`：`probe` 查的是**具体那行数据在不在**（某个标准、某份报告、某批标引边），不是"DB 文件在不在"。不成立 ⇒ 打印 `SKIP: 缺真实数据前置 —— <原因>` 并 `exit 0`。
  - `TRACELINK_REQUIRE_REAL_DATA=1`：同一情形改为 `FAIL` + `exit 1`。这条是 skip 的反滥用阀 —— 没有它，skip 就只是藏红的第二个抽屉；用在"这台机器本该有真实数据"的场合（本机日常开发即如此）。
  - `run.mjs` 把 skip **单列计数**打在汇总行里（`其中 N 个因环境前置条件跳过: …`），skip 不计入 pass。
  - Rust 侧 `src-tauri/tests/real-data-preflight.rs` 实现**同一套环境变量与同一套措辞**；两侧不得分叉由 `tests/test-real-data-gates.mjs` 钉住（它同时用自造的临时空库/有库做行为断言，因此本门禁自身零 IO 依赖）。
  - 结清的历史口子：原先守卫只看 DB 文件，文件在而表空时 `test-chapter-narrow.mjs` 抛 `TypeError`、`e2e-standard-gate.mjs` 报红、Rust 侧 panic ⇒ `./check.sh full` 在一台没有真实数据的机器上恒红。三个测试的**断言一条没动**，只是把"没数据"从行为断言里分出来。
- ~~**源码提取测试**~~：P5-D 删 JS 流水线时一并消失（`new Function` 提取函数体的手法已无使用者）。原红线 I5 的保护对象因此不存在，已在 `REFACTORING_PLAN.md` 作废。
- **新增测试**：文件名以 `test-` 或 `e2e-` 开头、`.mjs` 结尾即被运行器自动纳入；失败时 `process.exit(1)`。
- **不得测死代码**：`src/` 下每个模块必须有 ≥1 生产调用方（`main.jsx` 可达，或 `scripts/` 工具引用），由 `tests/test-reachability.mjs` 执法；模块退役时其专属测试同时删除。

## 评测体系（A1）

匹配质量的**可复现度量**，独立于 `npm test`（度量而非门禁）。分四层，职责互不重叠：

### 1. 确定性引擎回归（`tests/eval-matching.mjs`）

对 `tests/golden/*.json` 回归两个确定性引擎（概念中介 / 标准级适用性），纯 Node、无 LLM / DB。任一断言失败 → exit 1，可纳入 CI。（原第三章「章节门控 / 引用链」随 `chapterGate.js`/`referenceChain.js` 退役，见下。）

```bash
node tests/eval-matching.mjs
```

### 2. 生产侧 golden 门禁（`src-tauri/tests/golden_prefilter.rs` · WP-09c）

对同一批 `tests/golden/*.json` 跑**线上真正分发的 Rust**：`alignment/candidates::prefilter()`、`gating.rs`、`reference_chain.rs`。七个断言里 ① 是**强制召回门禁** —— golden 认定「这条检测项应能被判给这个条款」⇒ 生产候选集里必须有它，漏召回直接红（不是塌成一个大数里看不出来的召回率）。其余六条把 `assumed_matched` / `concept_candidates` / `excluded_chapters` / `excluded_dimensions` / `covered_clauses` / `mappings` 逐字段接到对应生产函数上；`golden_expected_keys_have_no_orphans` 反向钉住「golden 里出现的 expected 键必须有人在断言」，新增孤儿字段或断言被删都会红。零 IO、确定性，`cargo test` 即跑。

```bash
cargo test --test golden_prefilter
```

### 3. 预筛召回的分路径归因（`scripts/eval/run.mjs`）

对黄金集度量 JS 克隆件的**预筛候选召回**并产出 markdown 报告：真候选被 `concept_matched` / keyword / vector / concept 哪几路召回。**WP-09c 后它的职责已改写**：召回的门禁职责在 §2（量生产 Rust），克隆件与生产的等值职责在 §4（契约 fixture），本脚本留下的是**归因诊断**（哪一路在起作用、miss/fallback 计数、与上次运行的 delta）。`--strict` 的退出码语义未变，但它不再是唯一那道闸。

```bash
npm run eval          # 跑评测 + 生成 markdown 报告 + 与上次 diff
npm run eval:strict   # 有 mandatory 漏召回(miss)时 exit 1
node scripts/eval/run.mjs --json   # 额外输出 JSON 指标
```

- **报告**：`scripts/eval/reports/eval-report.md`（+ `last-run.json` 供下次回归 diff）
- **指标**：强召回率（总体 + mandatory 单独）、分路径召回（四路，可重叠）、假阴性归因（miss / fallback）
- **强召回** = 真候选被 ≥1 条路径召回（非 fallback）；**miss** = 真候选未进候选集（最严重）；**fallback** = 四路皆空回退全量
- **不启用向量路与 concept_matched 的推导**（golden 为合成数据、无真实嵌入；`concept_matched` 在生产侧由 `test_item.rs` 归一推导、前端不复刻），故这两列恒为 0 —— 属实现面边界，不是漏测

### 4. 跨语言契约 fixture（`tests/fixtures/*.json` · WP-09）

同一算法在 JS 与 Rust 各有一份时，**唯一事实源是一份提交进仓库的 fixture**：Node 侧 `test-*-contract.mjs` 与 Rust 侧 `#[test]` 各自读取它、各自跑自己的实现、各自比对。三份在跑：`standard_match.json`、`plan_ontology.json`、`prefilter_candidates.json`（另有 `endpoint_class.json` 与 P5-C3b 的字节比对为同类先例）。三条约定：

- **比对器必须是纯函数**，且被**反向探针**检验（故意改坏一份副本 → 必须报出差异）。一个从不报错的比对器等于没有比对器。
- **两侧都要有"另一半必须在"的存在性门禁**（Node 侧断言 Rust 源里读了这份 fixture，Rust 侧 `include_str!` 断言 Node 测试仍在跑克隆件）—— 删掉任何一侧都必须是响的，不能静默变成单侧自证。
- **相等判据是规范化 JSON**：对象键排序后序列化（`serde_json` 开了 `preserve_order`，键序随插入路径变），**数组顺序严格保留**（候选序与归因顺序就是被判据的输出）。R-I4 的"逐字节"因此按语义等价解释，放宽的只有键序一维。

### 黄金数据集（`tests/golden/*.json`）

每个用例含 `standard` / `report` / `snapshot` / `expected`。`expected.mappings`（`{clause_id: item_id}`）+ 条款 `requirement_type`（mandatory/conditional/optional）供召回/精确率度量。用例数由 `scripts/doc-facts.mjs` 计入文档生成块（不在此手写数字）。目标 20–50 份，逐步补充 partial / 冲突 / 必检缺失场景（见 `OPTIMIZATION.md` P0.1）。

> **WP-08 退役 → WP-09c 结清**：`expected.excluded_chapters` / `excluded_dimensions` /
> `covered_clauses` 三个字段曾一度**只剩写入端在产、无人断言**（消费它们的 JS 复刻件
> `chapterGate.js` / `referenceChain.js` 生产零调用，已删）。今日断言端已接回生产实现：
> `src-tauri/tests/golden_prefilter.rs` 的 ④⑤⑥ 分别跑 `alignment/gating.rs` 与
> `alignment/reference_chain.rs`，字段一个没删、且 `golden_expected_keys_have_no_orphans`
> 反向保证它们不会再变孤儿。这段历史保留在此，是因为它记录了本仓库的一条判据：
> **字段失去消费端时，先接回真实现的断言，而不是删字段。**
