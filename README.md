# TraceLink
<!-- repo-class:start -->
> Repo class: B (public snapshot, read-only for outsiders). Measured 2026-11-29: public face is 94 commit(s) behind HEAD (last commit 2026-09-22) | internal face is 20 commit(s) behind HEAD (last commit 2026-10-07). Nothing published shows current behaviour until the next push; do not judge behaviour from any published HEAD.
> Policy: jiulu-knowledge / Strategy / repo-split-convention.md | Public: https://github.com/narrativeos/TraceLink | Internal: https://gitea.jiulu.ltd/jiulultd/TraceLink
<!-- repo-class:end -->

> 状态：现行（面向使用者与开发者的入口文档）· 最后校验：2026-09-24 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 本文「关键数字」小节由 `scripts/doc-facts.mjs` 从代码生成，`./check.sh` 会校验其是否仍与代码一致；其余散文若与代码冲突，以代码为准。

标准-报告双向对齐检验引擎（Tauri 桌面应用）。

对「1 份检测报告 × N 份标准文档」做合规性纸面审查：

- **方向一 · 标准→报告（查缺）**：标准条款是否都被报告覆盖（必检缺失 / 条件待确认 / 可选未触发）
- **方向二 · 报告→标准（查错）**：报告实测值是否满足标准限值、方法是否正确、报告内部逻辑是否自洽
- **溯源证据链**：任意对齐结果可双向回溯到标准原文与报告原文（含 TraceView 版面定位坐标）
- **红绿灯矩阵**：绿=已检且合规、黄=可选未检或临界、红=必检缺失/超标/方法错误

## 关键数字（由脚本从代码生成，勿手改）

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

## 技术栈

- 桌面壳：[Tauri v2](https://tauri.app)
- 前端：Vite + React
- UI：[Tailwind CSS v4](https://tailwindcss.com) + [shadcn/ui](https://ui.shadcn.com)（组件在 `src/components/ui/`，主题令牌映射见 `src/styles.css` 头部；新增组件：`pnpm dlx shadcn@3.8.5 add <组件名>`）
- 数据：SQLite 本地数据库（Rust 侧），标准 / 报告 / 对齐会话全部经 TraceView 流水线导入，无内置数据

> **安全说明**
>
> **1. 数据外发（最需留意的一条）**：默认对接本机 Ollama（`http://127.0.0.1:11434/v1`），报告与标准正文不出境。**一旦把 LLM 或向量化接口配成非本机地址 —— 公网 API、局域网服务器、内网域名都算 —— 检测报告全文就会作为请求体离开这台机器**：报告编号与产品名称/型号、制造厂与送检/签发日期、章节正文、检测项与实测值、标准条款原文。检测机构对客户数据负保密义务（ISO/IEC 17025 §7.1、CMA 相关要求），出境前请确认你所在机构已授权该地址处理这些数据。
>
> 应用的告知与控制：保存或测试 LLM 设置时弹**显式二次确认**（列明外发的字段类别与目标主机）；启动时对已配好的远端地址提示一次（覆盖确认机制之前配好的存量设置）；状态栏在有远端通道时**常驻显示目标主机**；确认记录存于本机 `settings` 表的 `egressAck` 字段，主机集合变化后需重新确认。除 LLM 接口外，外部请求只有两处：**外部时间戳锚点**（WP-44）与**解析通道**（见下一条）。前者向**你在设置页配置的 TSA 地址**发送结论哈希链链头（`row_hash`）的 SHA-256 摘要 —— 只发摘要、从不发送报告与标准正文，不构成文档出境；未配置 TSA 时不发任何锚点请求，完整性如实显示「未锚定」。
>
> **解析通道（MinerU / Popo）另有一条出境路径**：自提解析会把 **PDF 全文**（含版面与图片）提交给解析服务，比 LLM 文本出境更重。两个服务地址默认是本机（`http://127.0.0.1:8401` / `http://127.0.0.1:8412`，实测端口），**指向非本机主机时默认拒绝提交**，必须在设置页显式打开「允许远端解析服务」；每条解析产物的 `endpoint_class`（本机 / 远端）随溯源写入 `parse_artifacts` 表，事后可查「这份结果当时有没有把 PDF 送出去」。
>
> **2. 密钥存储（次一级）**：LLM 的 API key **不再落明文 SQLite**，改存**系统钥匙串**（macOS Keychain / Windows 凭据管理器 / Linux Secret Service，WP-32）；解析通道的 MinerU apiKey 走同一条路径（密钥逻辑键 `parse.mineruApiKey`），设置页只显示「已配置 / 未配置」与存储位置，不回显明文。非敏感的 LLM 配置（baseURL / 模型等）仍存本地 SQLite `settings` 表。若系统钥匙串不可用（如无桌面会话的 Linux），API key 会**降级明文**存于 `settings` 表并**在设置页显式提示**「明文存储」——此时请注意该库文件权限，勿同步/备份到不受信位置。钥匙串防的是「库文件被同步/拷贝/备份外泄时密钥跟着走」，**不防本机使用者**（见第 4 条信任上限）。
>
> **3. 本地数据**：标准库、报告库、对齐会话与导出的 PDF 全部只读写本机文件系统。结论的每次改动另记一条追加式审计（`audit_log`，v51）：数据库层禁改禁删，逐行哈希串链，删改历史行会让链校验报出断点 —— 但这条链只由本机作证，能整库重建并重算哈希的人不受本表约束（抵住这条上限要靠 WP-44 的外部时间戳锚点，尚未实现）。

<!-- BEGIN AUTO-CAPABILITY —— 本条由 `node scripts/doc-facts.mjs --write` 从 src/persistence/capability.js 生成，请勿手改 -->
> **4. 结论能力档位（读结果前先看这条）**：能力档位：草稿（未批准）。本工具产出的结论尚不具备记录控制要求（无角色分级、无职责分离门禁），不得直接进入实验室质量管理体系，须由授权人员复核后方可使用。结论能否复现取决于产出它的模型与端点（判定链路以贪心解码 temp=0 运行，引擎不另行保证跨模型复现）；产出参数未记录（早于 v50 的会话），无法确认能否复现。本应用的完整性校验与身份记录均在本机完成，可检出误改与局部改动，但不能防住该计算机的使用者；操作身份为用户自声明，本机暂无独立校验手段。
> 档位由 `capability.js` 的控制完成度登记表（`CONTROL_IMPLEMENTED`）算出，同一句文案渲染进工作区摘要带、导出物首页与本节；R6 的 WP-37/38/39/40/44 逐项落地后自动升档 —— **没有人工措辞入口**。
<!-- END AUTO-CAPABILITY -->

## 开发

```bash
pnpm install
pnpm tauri dev     # 开发模式（热更新）
pnpm tauri build   # 打包桌面应用
```

**质量门禁（提交前必跑）**：`./check.sh` 是门禁步骤的**唯一真源**，GitHub Actions 的两个 job 也调用它（`./check.sh frontend` / `./check.sh rust`），因此本地绿即 CI 绿，两侧不会再分叉。

| 命令                                      | 跑什么                                                                                                                                      |
| ----------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `./check.sh` / `./check.sh full`          | rustfmt + clippy（`-D warnings`）+ `cargo test`（全目标）+ ESLint + Prettier + 前端单测 + 匹配黄金集 + 预筛召回 strict + 文档事实与代码一致 |
| `./check.sh quick`                        | rustfmt + clippy + 前端检查，跳过测试（快速反馈）                                                                                           |
| `./check.sh rust` / `./check.sh frontend` | 单侧，与 CI 的两个 job 一一对应                                                                                                             |
| `./check.sh coverage`                     | `cargo llvm-cov` 报告（**只报不卡阈值**；未装 `cargo-llvm-cov` 时自动跳过，安装：`cargo install cargo-llvm-cov`）                           |

`pnpm check` 等价于 `./check.sh full`。

**「文档事实与代码一致」这一步红了怎么修**：schema 版本、预检规则、Tauri 命令数、源文件增删都会让它红 —— 跑 `node scripts/doc-facts.mjs --write` 刷新文档里的生成块即可。**不要手改** `AUTO-FACTS` / `AUTO-CAPABILITY` 块内的内容；能力档位那句话要改，改的是 `src/persistence/capability.js`（同一句还渲染进工作区摘要带与导出物首页，改文档只会造成三处不一致）。

### VS Code 调试

首次打开项目会提示安装推荐扩展（含 **CodeLLDB**，Rust 调试必需）。调试入口（运行与调试面板）：

| 配置                         | 说明                                                                                          |
| ---------------------------- | --------------------------------------------------------------------------------------------- |
| 调试 Rust（Tauri 主进程）    | lldb 断点调试 Rust 侧；自动前置启动 Vite（若 1420 端口被占用需先停掉已有的 `pnpm tauri dev`） |
| Attach 到运行中的 Tauri 进程 | 终端已跑着 `pnpm tauri dev` 时，直接附加调试（选 `target/debug/tracelink`）                   |
| 调试前端（Chrome + Vite）    | Chrome 打开 dev server 调试 JS（无 Tauri API，PDF/导出自动走浏览器回退）                      |
| 全量调试（Rust + 前端）      | 复合配置，同时调试两侧                                                                        |

> 调试 **Tauri webview 内**的 JS（含 Tauri API 的真实环境）：macOS 上用 Safari → 菜单「开发」→ 选择 TraceLink 窗口（debug 构建默认开启 devtools）；或在应用内右键 → 检查元素。

## 数据落盘位置（专属项目文件夹）

所有落盘文件集中在一个专属目录（与 TraceView 的 `~/.TraceView` 同风格），不再散在 Tauri `app_data_dir` 根下：

```
~/.TraceLink/                 # 位置优先级：TRACELINK_HOME 环境变量 > ~/.TraceLink
├── tracelink.db              # SQLite 主库（WAL）
├── files/                    # 导入源文件副本（rpt/<id>/、std/<id>/）
├── backups/                  # 自动备份（tracelink_backup_*.db + .sha256 sidecar，留最近 7 份）
├── parse/                    # MinerU / Popo 解析产物（见 PARSE_PIPELINE_DESIGN.md §5）
└── exports/                  # 导出物
```

- **路径唯一真源**：Rust 侧 `trace-core/src/paths.rs`、JS 侧 `web-ui/scripts/lib/paths.mjs`（测试与评测脚本的缺省库路径同源；`TRACELINK_DB` 仍可单独指定库）。
- **旧位置兼容**：首次启动时，若新位置没有库而旧 `app_data_dir`（macOS：`~/Library/Application Support/com.narrativeos.tracelink`）有库，则一次性快照迁移 —— `PRAGMA integrity_check` 通过后 `VACUUM INTO` 拷库 + 复制 `files/`，**旧文件保留不删**，新目录留 `MIGRATION.md` 说明来源。旧目录里的历史备份（`tracelink.db.backup-*` / `pre-*`）不搬：命名与 `backups/` 的过滤规则不兼容，搬过来反而在备份列表里看不见。
- **不开 GUI 也能手动迁移**（幂等）：在仓库根跑
  `TRACELINK_HOME_MIGRATE=1 cargo test migrate_real_home -- --ignored --nocapture`

## 目录结构（三位一体：workspace 三件套）

```
Cargo.toml                      # cargo workspace 根（members: trace-core / desktop-app / api-server）
check.sh                        # 9 类门禁唯一真源（CI 两 job 也调它）

trace-core/                     # 引擎（零 Tauri 依赖，唯一计算真源）
├── Cargo.toml
└── src/
    ├── lib.rs                  # 模块声明 + EventSink trait + events 常量
    ├── events.rs               # 事件抽象：EventSink trait + 事件名常量（desktop=Tauri 事件 / api=SSE）
    ├── alignment/              # 对齐引擎（匹配 / 验证 / 门控 / 矩阵 / 编排 / 后台流水线）
    ├── preflight/              # 预检门禁（规则 + 特征）
    ├── db/                     # 数据层（standards / reports / sessions / ontology / migrations / …）
    ├── import/                 # 导入流水线（jobs / scope / llm / worker 上下文注入）
    ├── rules/                  # 规则引擎（zen JDM 决策表：compile / evaluate / features）
    ├── paths.rs                # 专属项目文件夹（~/.TraceLink）：路径唯一真源
    ├── prompt_guard.rs         # 不可信文档边界（所有 LLM prompt 的统一封装）
    └── net_class.rs            # 端点本地/远端判据（与前端 web-ui/src/llm/egress.js 共用契约 fixture）

desktop-app/                    # Tauri 壳（156 命令 + 事件/状态注入）
├── Cargo.toml                  # 依赖全部 { workspace = true }
├── tauri.conf.json
├── src/
│   ├── lib.rs                  # generate_handler!（命令注册，路径与拆分前同形）
│   ├── sink.rs                 # AppSink：Tauri 事件 → EventSink 实现
│   ├── worker.rs               # WorkerContext 组装（AppHandle → 注入）
│   └── commands/               # 156 个 #[tauri::command] 壳（镜像 core 模块层级）
└── tests/                      # 7 个集成测试（golden / real-data / rerank）

api-server/                     # Axum（web 端后端，端口 4802）
├── Cargo.toml
└── src/
    ├── main.rs                 # 入口（TRACELINK_DATA_DIR 可注入数据根）
    ├── state.rs                # AppState：DbState/JobQueue 复用 + SseSink（EventSink 的 SSE 实现）
    └── routes/mod.rs           # 路由 = 命令名原样（POST /api/<cmd>）+ SSE（GET /api/events/<channel>）

web-ui/                         # 前端（React，145 文件）
├── package.json / vite.config.js
├── src/
│   ├── App.jsx / main.jsx
│   ├── llm/                    # 前端编排：端点确认 / 对齐生命周期 / 进度 / 断点续跑
│   ├── ontology/               # 本体逻辑（plan / coverage / ingest / verdict）
│   ├── utils/                  # 工具（门控 / 匹配 / 矩阵 / 导出 / PDF 渲染）
│   ├── components/             # UI 组件（import/ + ui/）
│   ├── data/                   # 数据索引 + 领域标注
│   ├── persistence/            # 持久化（transport / capability / db / sessionRepo）
│   │   └── transport.js        # WP-3 传输抽象：call()（invoke ↔ fetch）+ onEvent()（listen ↔ EventSource）
│   └── hooks/ / lib/
├── tests/                      # 34 个测试文件 + fixtures（golden / eval / 契约）
└── scripts/                    # doc-facts / eval（门禁/评测/文档事实）
```

> 各目录的**文件数不在此手写**（曾长期与真实数量不符）—— 见上方「关键数字」生成块。

> 说明：**三位一体**（TRINITY_PLAN）——桌面端（`desktop-app`）、web 端（`api-server` + `web-ui`）、共享引擎（`trace-core`）。引擎按**依赖方向**切，不按文件数切；`desktop-app` 与 `api-server` 都只做「命令/路由适配层」，不复制任何计算逻辑。对齐/验证的**主计算逻辑在 `trace-core/alignment/`**（后台流水线 + 断点续跑 + 进度事件）；前端 `web-ui/src/llm/` 负责编排与状态。传输层抽象在 `web-ui/src/persistence/transport.js`：桌面端走 Tauri invoke/listen，浏览器端走 fetch/EventSource，**事件频道名与命令名零改动**。
>
> **例外：四处双实现，已全部收敛（WP-09 a/b/c/d，2026-09-24）** ——
> ✅ `utils/standardMatch.js`（↔ `alignment/standard_match.rs`，影响预勾选）：跨语言契约 `tests/fixtures/standard_match.json`，两侧各读同一份、比对器自带反向探针；顺带收掉了 `preflight/features.rs` 的第三份归一化副本，并加结构门禁禁止副本以别的名义回来。
> ✅ `ontology/plan.js`（↔ `import/scope.rs::plan_ontology`）：**副本已删除** —— 前端改为经命令 `plan_scope_ontology` 调用 Rust 那一份，全仓只剩一处实现。
> ✅ `utils/candidateSet.js`（↔ `alignment/candidates/build.rs`，预筛候选）：契约 `tests/fixtures/prefilter_candidates.json` 双向钉住；**召回门禁已改量生产 Rust**（`desktop-app/tests/golden_prefilter.rs`，mandatory 漏召回即红），前端克隆件只被离线评测脚本用。
> ✅ `utils/matrixBuilder.js`（↔ `alignment/matrix.rs`，**曾让人工复核后在前端本地重建用户看到的矩阵**）：**克隆件已删除** —— 复核动作提交给 Rust，由 `recompute_matrix_impl` 按同一套判据重算、同事务落库并写审计，把结果回传给前端渲染（`update_mapping_review` 现返回 `{ updated, matrix }`）。前端只保留乐观 UI + 失败回滚，不再自己产出任何结论。`tests/test-buildmatrix.mjs` 随之退役（其 15 条断言里 Rust 未覆盖的 5 组已逐条迁入 `matrix.rs` 单测），并由 `matrix.rs` 末尾三条反克隆门禁钉住（克隆件不得存在 / 前端源码不得出现同名实现 / `ReviewControls.jsx` 必须渲染后端返回值）。
> 由此"结论全部由后端产出"这句话**成立**：四处重复实现已全部收敛，且每处都有能因单侧改动变红的判据。

## 文档

架构与设计的单一入口：`ARCHITECTURE.md`（as-is 架构 + 文档索引，从这里导航到所有设计文档）。

## 后续规划

**下一步做什么的唯一入口是 `REMEDIATION_PLAN.md`**（44 个工单 + 优先级 + 红线 + 实施记录）。本节只留一句指向，不再各处抄一份"待办"（此前它同时列着已完成的「真实 PDF 页面渲染」和已改归工单的算法优化项）。

- 真实 PDF 页面渲染**已实现**（`utils/pdfRender.js` + pdfjs-dist，`PdfPage.jsx` 在加载失败或无 PDF 时回退模拟版面快照）
- 算法质量与评测体系：`OPTIMIZATION.md` / `VERIFICATION_ALGORITHM_PLAN.md`（受 R-I5 约束，真实基线 WP-13 未建前禁止调参）
