# TraceLink 三位一体拆分计划（API + Web + 桌面）

> 状态：草案 · 最后校验：2026-12-08 · 参考样板：LangFixer（workspace 14 crate / api-server / desktop-app / web-ui）
> 目标：把单 crate 的 `src-tauri` + React 前端拆为 **workspace（trace-core 引擎 + 桌面壳 + api-server）+ 独立 web-ui**，
> 桌面端行为**零变化**（156 个命令签名不变），web 端获得同一引擎。
> 全程以 `./check.sh` 为回归门禁：每一步绿了才进下一步。

## 0. 现状与动机

**现状**（实测 2026-12）：

- 单 crate `src-tauri`（101 个 Rust 模块文件）：引擎（alignment/preflight/rules/import/db）与 Tauri 壳
  （156 个命令注册、事件发射、app 生命周期）混在同一个包里。Tauri 依赖散布在 **35 个文件**。
- 前端 `src/`（144 个 JS/JSX 文件）：React + Vite，Tauri 专属性只在**两处**——
  `persistence/db.js` 的 `invoke` 封装（135 个调用点）与 8 个 `listen(...)` 事件订阅。
- 已具备的前提（拆分成本的护城河）：
  - WP-09 双实现收敛 →「结论全部由后端产出」成立，引擎逻辑天然可复用；
  - 事件契约集中（9 个事件名，全部有明确语义）；
  - `paths.rs` / `scripts/lib/paths.mjs` 路径唯一真源已建立；
  - check.sh 门禁完整（fmt/clippy/test/ESLint/Prettier/34 单测/23 golden/doc-facts）。

**动机**：api-server 让 TraceLink 可自部署（机构内网），web-ui 让浏览器成为第三端；
TraceStandard 消费通道（v66）已就位，标准基线可跨端共享——三位一体缺的就是这两个端。

## 1. 目标结构

```
TraceLink/
├── Cargo.toml                 # workspace（替代 src-tauri 单包）
├── trace-core/                # 引擎 crate（无 Tauri 依赖）
│   ├── Cargo.toml
│   └── src/
│       ├── alignment/         # 对齐引擎（匹配/验证/门控/矩阵/编排/流水线）
│       ├── preflight/         # 预检门禁
│       ├── rules/             # Zen 规则引擎
│       ├── import/            # 导入流水线（jobs/scope/traceview/…/trace_standard）
│       ├── db/                # 数据层（schema/migrations/standards/…）
│       ├── paths.rs           # 路径唯一真源
│       ├── prompt_guard.rs    # 不可信文档边界
│       └── net_class.rs       # 端点本地/远端判据
├── desktop-app/               # Tauri 2 壳（commands + 菜单 + 生命周期）
│   ├── Cargo.toml
│   ├── src/                   # 从 src-tauri/src 迁出：lib.rs 拆为 commands.rs + 生命周期
│   ├── tauri.conf.json        # 迁自 src-tauri/
│   ├── capabilities/  icons/  build.rs
│   └── tests/                 # 迁自 src-tauri/tests/（7 个集成测试）
├── api-server/                # Axum API 服务（新增）
│   ├── Cargo.toml
│   ├── Dockerfile
│   └── src/                   # 命令语义 → REST 端点 + SSE 事件通道
├── web-ui/                    # React 前端（src/ 整体迁入）
│   ├── package.json           # 迁自根 package.json
│   ├── vite.config.js         # 迁自根 + 代理配置（/api → api-server）
│   ├── src/                   # 现有 144 个文件原样迁入
│   └── tests/                 # 迁自根 tests/
├── scripts/                   # 门禁/评测/文档事实（doc-facts 等，根目录保留）
├── check.sh                   # 升级为 workspace 感知（见 §7）
└── tests/ fixtures/           # 跨端契约 fixture（desktop ↔ api 共用）
```

**crate 划分原则**（与 LangFixer 同族）：引擎按**依赖方向**切，不按文件数切。
`trace-core` 是唯一计算真源；`desktop-app` 与 `api-server` 都只做「命令/路由适配层」，
不复制任何计算逻辑——这正是 WP-09 收敛已经付过学费的地方，拆分时不得回退。

## 2. 拆分步骤（WP 编号沿用现有计划风格）

### WP-1 建 workspace 骨架（纯移动，零逻辑变更）

- 新建根 `Cargo.toml`（workspace members = trace-core / desktop-app / api-server）；
- `src-tauri/` → `desktop-app/`（git mv 保留历史），`src-tauri/src/` 的**非命令部分**
  （alignment/prefflight/rules/import/db/paths/prompt_guard/net_class 全部模块）→ `trace-core/src/`；
- `lib.rs` 的命令注册（generate_handler 156 个）与 setup/菜单/生命周期 → 留在 `desktop-app/src/`；
- `desktop-app` 依赖 `trace-core`（path 依赖），`use trace_core::…` 替换 `use crate::…`；
- **验收**：`./check.sh` 全绿；`pnpm tauri dev` 行为与拆分前一致（命令数 156 不变）。

### WP-2 去 Tauri 化 trace-core（35 个文件的依赖剥离）

引擎里对 Tauri 的依赖只有三类，逐一抽象：

1. **命令签名**（`#[tauri::command]` + `tauri::State<DbState>`）：
   - 已有 `*_impl` 的（**实测 50 个**，如 `save_standard_core` / `get_standard_impl` /
     `sync_trace_standard_impl` / `recompute_matrix_impl` / `add_mapping_impl`…）**直接复用**——
     WP-09 与 v66 已经把写入口收成单函数，这是拆分最省力处；
   - 没有 `*_impl` 的（剩余约 100 个命令壳）→ 提取 `*_impl(conn, …)` 纯函数，
     命令壳只留 `tauri::State` 解包。**门禁**：每个 `*_impl` 配 1 条单测（内存库），
     命令壳变薄到 5 行以内。
2. **事件发射**（`app.emit` / `Emitter`，9 个事件通道）：
   - 定义 `EventSink` trait（`fn emit(&self, event: &str, payload: Value)`）进 trace-core；
   - 桌面实现 = `tauri::AppHandle` 包装；api-server 实现 = SSE 广播（§4）；
   - 事件名常量（`PROGRESS_EVENT` 等 9 个）移入 trace-core，两侧共用同一份。
3. **后台任务**（`JobQueue` / `thread::Builder` / `spawn_blocking`，import/jobs.rs 等 8 个文件）：
   - 任务队列与 worker 线程**留在 trace-core**（它们不依赖 Tauri——`JobQueue` 本就是自持结构）；
   - 只有「谁触发任务」的入口（命令）留在壳层。

**验收**：`cargo build -p trace-core` 不带 tauri 依赖（Cargo.toml 无 tauri）；
`cargo test -p trace-core` 全绿；`./check.sh` 全绿。

### WP-3 前端 transport 抽象（web 端的地基）

- `persistence/db.js` 的 `call()` 抽为 **transport 接口**：
  - `tauriTransport`（现状）：`invoke(cmd, args)`；
  - `httpTransport`（新增）：`fetch('/api/<cmd>', …)` 映射到 api-server 端点；
  - 选择逻辑：`isTauri` 判定已有（`"__TAURI_INTERNALS__" in window`），直接复用；
- 事件订阅（8 个 `listen`）同样抽 transport：Tauri 事件 ↔ SSE 频道（§4）；
- 浏览器降级路径已有（`call` 在非 Tauri 返回 null），httpTransport 接入后**不再静默降级**——
  未配置 api-server 时给出明确提示。

**验收**：`pnpm dev`（浏览器）连本地 api-server 可读写标准库；`./check.sh frontend` 绿。

### WP-4 api-server（Axum，新增）

- 依赖 `trace-core`；路由按现有命令域分组（standards / reports / sessions / alignment /
  import / rules / preflight / trace-standard / settings / ontology），命名与命令一一对应
  （`POST /api/standards/list` ↔ `list_standards`），**不发明新语义**；
- 认证：沿用 LangFixer 的邀请制账号 + 中间件模式（api-server/src/middleware/auth.rs 样板）；
- 静态资源：`web-ui/dist` 由 api-server 直接服务（LangFixer 的 `langfixer.jiulu.ltd/app` 同姿势）；
- 部署：Dockerfile + `.env.example`（LLM 端点 / 解析端点 / 认证密钥），端口段沿用 4800+ 约定。

**验收**：`curl` 对已启动服务跑通「列表标准 → 导入一份标准 → 对齐」全链；api-server 单测绿。

### WP-5 回归与文档

- `doc-facts.mjs` 改为读 workspace 布局（命令数从 `desktop-app/src/lib.rs` 读）；
- `check.sh` 升级：rust 步骤改为 `cargo test --workspace`（见 §7）；
- README / ARCHITECTURE.md 更新目录结构与「三位一体」叙述；
- CI 两个 job 保持调 `check.sh`（本地绿即 CI 绿的红线不变）。

## 3. 命令映射表（desktop ↔ api 的契约）

156 个命令全部要有 api 对应端点（实测：doc-facts 同款解析 = 156）。分类：

| 类别 | 数量级 | 映射方式 | 备注 |
|---|---|---|---|
| CRUD 类（standards/reports/sessions…） | ~60 | `POST /api/<域>/<动作>` 一对一 | 请求体 = 现有命令参数对象 |
| 任务类（import/alignment/parse） | ~30 | 同 CRUD + 进度走 SSE | 见 §4 |
| LLM 类（llm_chat / llm_structured_call…） | ~15 | `POST /api/llm/<动作>` | 端点配置在服务器侧 |
| 规则/预检/本体 | ~40 | 一对一 | 无状态计算，最安全 |
| 设置/备份/评测 | ~11 | 一对一 | settings 含密钥（keyring 降级）——服务器侧密钥管理见 §5 |

**契约钉法**（WP-09 同款）：`tests/fixtures/` 放一份跨端契约（命令名 + 参数 + 返回结构），
desktop 侧与 api 侧各读同一份比对——单侧改动必红。现有 `tests/test-command-contract.mjs` 升级为该契约的载体。

## 4. 事件通道：Tauri 事件 ↔ SSE

9 个事件通道（`alignment://progress` / `import://progress` / `standard://ontology-progress` /
`report://ontology-progress` / `ontology://changed` / `ontology://graph-changed` /
`ontology://optimize-result` / `log://backend` / `menu://command`）：

- 前 8 个（数据面）→ api-server 的 **SSE**：`GET /api/events/<channel>`，每频道一条流；
  后端实现 = trace-core `EventSink` 的 SSE 广播实现（每频道一个 `mpsc` 广播扇出）；
- `menu://command`（桌面专有）→ 不进 api-server；
- 前端：`listen` 抽象层在浏览器侧改为 `EventSource`，事件名不变（`alignment://progress`
  作为频道名直接用），**前端订阅代码零改动**；
- 断线语义：SSE 重连后不补发历史（与 Tauri 事件一致——订阅者只关心当下状态）；
  导入任务进度在重连后由前端主动拉一次任务表（`list_import_jobs`），与现有「任务详情按需刷新」一致。

## 5. 差异点与风险

| 差异 | 桌面端 | api-server 端 | 处理 |
|---|---|---|---|
| 数据落盘 | `~/.TraceLink`（单用户） | 服务器数据目录（多用户/容器卷） | 路径层加 `TRACELINK_HOME` 覆盖（已有）；容器卷挂载 |
| 密钥 | OS 钥匙串（keyring） | 服务器配置/环境变量 | keyring 不可用时已有明文降级 + 显式提示（README 第 2 条）；服务器侧密钥进配置 |
| 解析通道（MinerU/Popo） | 本机/远端 + 出境开关 | 同逻辑（net_class 已在 core） | 服务器部署时解析端点默认指向服务内网 |
| LLM 出境确认（egressAck） | 设置页二次确认 + 状态栏常驻 | 服务器配置即确认（部署者即授权人） | api-server 启动时记录一次 egress 确认（部署文档写明） |
| 窗口/菜单/PDF 导出 | Tauri 窗口 + html2canvas | 无 | 导出在 web 端走浏览器回退（已有 `pdfRender.js` 分支） |
| 断点续跑/取消 | Tauri 事件 + 命令 | 同（JobQueue 在 core） | 无差异——这是 trace-core 化的最大红利 |

**主要风险**：

1. **WP-2 的 35 文件剥离**是工作量主体；缓解：`*_impl` 已有一半，剩余按「命令壳 ≤5 行」门禁逐个过。
2. **事件契约漂移**：9 个通道若两侧实现不同步会静默分叉；缓解：事件名常量单一真源（WP-2 移入 core）+
   契约 fixture 覆盖通道名。
3. **doc-facts / check.sh 的布局依赖**：拆分后脚本路径全变；缓解：WP-1 立即改脚本（脚本改起来最便宜，
   越晚改越容易和代码漂移）。

## 6. 执行顺序与里程碑

| 里程碑 | 内容 | 验收 |
|---|---|---|
| M1 | WP-1 + WP-2 前半（workspace 骨架 + trace-core 编译通过） | `cargo build --workspace` 绿 |
| M2 | WP-2 后半（去 Tauri 化完成）+ WP-5 的 check.sh 升级 | `./check.sh` 绿且 core 无 tauri 依赖 |
| M3 | WP-3 + WP-4（web 端首次可用） | 浏览器连 api-server 全链跑通 |
| M4 | 三位一体收尾：契约 fixture / 文档 / CI | README 更新、CI 绿、`pnpm tauri dev` 无回归 |

**并行建议**：M1/M2 与 TraceStandard 的「仓库规范评审 + 提交」可并行（互不阻塞）；
M3 之后 web-ui 的稳定形态反过来给 TraceStandard 消费通道提供第二个验证端。

## 7. check.sh 升级（workspace 感知）

```bash
rust_steps() {
    cd "$ROOT"                        # 不再是 src-tauri
    run "cargo fmt --check" cargo fmt --check
    run "cargo clippy --workspace --all-targets (-D warnings)" \
        cargo clippy --workspace --all-targets -- -D warnings
    run "cargo test --workspace（全目标）" cargo test --workspace
}
frontend_steps() {
    cd "$ROOT/web-ui"                 # 前端目录迁移
    run "ESLint" npx eslint src/ --max-warnings 0
    …（其余步骤不变，路径换 web-ui）
}
```

`doc-facts.mjs` 的命令数读取点改为 `desktop-app/src/lib.rs`（命令注册处），
schema 版本读取点不变（`trace-core/src/db/migrations.rs`）。

## 8. 不做的事（边界）

- **不换前端框架**：React 保留（LangFixer 的 web-ui 是 Vue，那是它的选择；TraceLink 的 144 个
  文件在 React 里，迁移成本远小于重写）；
- **api-server 不做认证多租户**：v1 沿用 LangFixer 的邀请制单账号模型，多租户留扩展位；
- **TraceAlign 不进 workspace**（已评估：与 alignment 引擎耦合太深，留作未来 crate 升格的规划位）；
- **TraceStandard 不进 workspace**：它是内容仓库（git 分发），不是代码依赖；
  TraceLink 只经 `sync_trace_standard` 命令消费它。