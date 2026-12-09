# 解析链路直连设计（自提 MinerU / Popo 任务）

> 状态：提案（专项设计 · 2026-10-18，TraceLink 侧代码未开工；**上游服务链路已实测打通**）· 最后校验：2026-10-18（真机冒烟，见 §2.4）· 校验方式：逐文件核对 `narrative-operator-MinerU/docs/next/api/*`、`narrative-operator-MinerU-Popo/api/{main,models,config}.py` + `OUTPUT_CHANGELOG.md`、`DocVortex/schemas/middle-2.0.json`，并以 TraceView（C#）已迁移实现为参照
> 诚实声明：契约先经文档与源码核对，**已于 2026-10-18 用真实服务端到端打通**（MinerU 4.0.1 @8401 + Popo 1.1.0 @8412，11 页 PDF：MinerU 107s → `middle_json.json` → Popo 135s → 67 节点树 / 8 个 `grid` 表格 / 13 条 toc）。**尚未验证**：扫描件 OCR 路径、大文件（>50 页）、服务重启后的重投、以及 TraceLink 侧全部实现。
> 范围：把「读 TraceView 现成产物」改为「TraceLink 自己向 MinerU / Popo 提交解析任务、取回并自持产物」；解析适配层按新格式重写；产物存储与溯源；出境门禁扩展到解析通道
> 取代：`IMPORT_PIPELINE_DESIGN.md` §6「mineru 回退」——该节从未接线（`traceview.rs:1289 mineru_page_map` 零调用，属死代码）
> 配套：现状字段级 `ARCHITECTURE.md` §2/§3 · 导入重排 `IMPORT_PIPELINE_DESIGN.md` · 出境门禁 WP-04 · 密钥 WP-32 · 溯源 WP-26 · 复现归因 WP-05

## 1. 背景与问题

- **现状唯一入口是读现成产物**：`~/.TraceView/<项目>/` = `project.json`（`PdfPath`）+ `popo/popo_result.json` + `mineru/<名>/hybrid_auto/*_content_list.json`。TraceLink 不掌握解析过程 → 上游格式代际变化时整链失效，且无法重试、续跑、定位失败原因。
- **上游已代际变化**（本次评估实测）：MinerU 3.x → **4.0**（`middle_json.json` 扁平产物、schema `docvortex.middle` 2.0）；Popo 输出由扁平 block list → `{blocks, toc}`、树由裸根 → `{tree, toc}`，并新增 `grid / block_ids / location.bbox / page_types` 等字段。
- **依赖解析产物的面**：`traceview.rs`(1303) 为唯一解析入口；下游 `jobs.rs`(1143) / `standard_pipeline.rs`(1310) / `report_pipeline.rs`(1735) / `toc.rs`(839) / `meta.rs`(270) / `report_ingest.rs`(1545) / `table_standardize.rs`(714) / `db/{standards,reports}.rs`（PDF 原文对照）；命令面 12 个（`scan_traceview_projects`、`precheck_traceview_*`、`start_*_import_job`、`resume/cancel/delete/list/get/confirm_import_stage`）；前端 `persistence/db.js` 3 个封装 + `ReportImportDialog / StandardImportDialog / LibraryTaskSections / JobCard / import/stageDefs.js`。

## 2. 新契约（已核实）

### 2.1 MinerU 4.0（V1 API；本机默认 `http://localhost:8401`，取自 TraceView `CalySettings.cs:34`）

- `GET /v1/health` → `features.sources` / `features.output_formats` 是当前部署**能力真源**（不得凭文档假设）。
- 上传：`POST /v1/uploads`（`{filename, bytes, mime_type, purpose:"parse", sha256sum}`；返回 `status:"completed"` 即秒传）→ 按 `upload_url` / `upload_method` 传字节 → `POST /v1/uploads/{id}/complete`。
- 任务：`POST /v1/parse/jobs`（202）`{files:[{source:{type:"file_id"|"url"|"local", path}}], tier, output_formats:[markdown|middle_json|structured_content|zip|layout_pdf|layout_quality]}` → `GET /v1/parse/jobs/{job_id}`（终态 `completed|partial|failed|canceled`）→ 产物一律 `GET /v1/files/{file_id}/content`（可能 302）。
- 限制：200 MiB/文件、100 文件/任务；官方建议指数退避轮询（最大 30s 间隔）。
- **实测（4.0.1 @8401）**：`/v1/health` 的 `sources` 含 `local`（说明服务端已开 `--allow-local-source`）、`output_formats` 六项全开；`/v1/tiers` = `flash/basic/standard/advanced`；`/v1/models` = `MinerU-Flash / Hybrid-Basic / MinerU-HTML / MinerU2.5-Pro-2605-1.2B`；本机无需鉴权（`access_level:"anonymous"`）。
- **可取消**：`DELETE /v1/parse/jobs/{job_id}`（job 响应的 `links.cancel` 即指向它）——此前误记为「无 cancel 端点」，已更正。
- **客户端陷阱**：`files[].output_files` 是**固定形状 map**，未请求的格式以 `null` 占位（如 `{"markdown":{...},"middle_json":{...},"zip":null,...}`）——遍历取 `file_id` 必须先跳 null（冒烟第一版就踩了这个）。
- 可用元数据：`files[].parse.{duration_ms, parser_version}`、`files[].page_range`（如 `"1-11"`）、`queued_ahead`、`progress.{completed,failed,total}` → 直接进 `parse_artifacts` 与任务进度显示。
- **关键约束**：upload/file/job 索引是**服务进程内状态**，服务重启后 `job_id` 全部失效——官方明确它不是可恢复的持久任务服务。
- `local` source 需服务端启动带 `--allow-local-source`；运行时以 `features.sources` 含 `"local"` 为准（`parse-jobs.md:127,435`）。
- 产物代际：3.x `{doc_id}_middle.json` + `*_content_list.json` → 4.0 扁平 `middle_json.json` / `markdown.md` / `images/`；`metadata.producer.version` 记录产出版本；旧 `pdf_info` / `_backend` / `_version_name` 不在契约内。

### 2.2 Popo（FastAPI + SQLite 队列；代码默认 `http://localhost:8440`，**本机实测运行在 `:8412`** —— 端口必须可配，不能写死，`API_VERSION=1.1.0`）

- `GET /health` → `{status, version, db_connected, queue_length, workers_active, supported_models}`。**`workers_active` 语义 = 当前 `status='processing'` 的任务数**（`api/services/queue.py:86`），显示 0 只代表空闲、不代表 worker 掉线（worker 是独立进程 `python -m api.services.worker`）。
- **`POST /tasks/folder`（202，零上传）**：表单 `folder` / `model` / `doc_id` / `output_format`；目录需含顶层 `middle_json.json`（4.0 扁平）或 `<doc_id>/middle_json.json`（3.x）——正好可直接指向 TraceLink 自持产物目录（`api/main.py:248-281`）。
- 另有 `POST /tasks`（ZIP 上传）、`POST /process`（同步）、`POST /process/json`。
- `GET /tasks/{id}` → `pending|processing|completed|failed` + `progress`；`GET /tasks/{id}/result?format=json|markdown|both` → `{doc_id, status, tree, toc}`。
- `SUPPORTED_MODELS` 见 `api/config.py:35`（含 `mineru`）；CORS 默认放行 `tauri://localhost`（本服务无鉴权，属本地处理 API）。
- 输出格式变化（`OUTPUT_CHANGELOG.md`）：inference 由扁平 list → `{blocks[], toc{ranges, entries, page_types}}`；树由裸根 → `{tree, toc}`；新旧判定式 `isinstance(data, dict) and "blocks" in data`。
- `TreeNode` 新字段（`api/models.py:27-59`）：`block_ids[]`（MinerU block UUID）/ `block_index[]` / `location[{bbox, page, row_range}]` / **`grid{columns[{index,name,group,unit}], rows[{row_index,kind,cells,page}]}`（合并单元格已展开）** / `headers/rows/pairs` / `ordered_lists` / `toc[]`（表内目录）/ `node_id` / `img_path`。
- `toc.entries` 新字段：`content_page` / `block_id` / `linked_body_title` / `linked_body_page` / `linked_score`；`page_types`：`cover|copyright|preface|toc|body|appendix|reference`。

### 2.3 参照实现（语义对齐，不移植代码）

`TraceView/Caly.Core/Services/{MinerUService, MinerUJsonService, PopoService, PopoJsonService, MinerUPopoAlignmentReport}.cs` 已完成 4.0 迁移：3.x/4.0 双格式嗅探（`MinerUJsonService.cs:42,715`）、扁平 ZIP 处理（`MinerUService.cs:898`）、**MinerU `block_id` ↔ Popo `node_id` 对齐**（commit `678a3de`）。

### 2.4 实测记录（2026-10-18，真机冒烟，留证）

输入：`GBT+10228-2023`（11 页，1 MB PDF，走 `local` source，`tier=standard`，`ocr_mode=auto`）

| 步骤 | 结果 |
|---|---|
| MinerU `POST /v1/parse/jobs` | `202`，`job_id=job_c6dd68a291d213cc7a010066`，`status=queued → running → completed`，**耗时 107s**（`parse.duration_ms=107399`，`parser_version=4.0.1`，`page_range="1-11"`） |
| attach 已有 job（重启后重投路径的前半） | `GET /v1/parse/jobs/{id}` → `200 completed`，产物 `file_id` 仍可用（服务未重启时） |
| 下载产物 | `middle_json.json` 60313 B、`markdown.md` 26913 B，**与响应声明的 `bytes` 完全一致** |
| `middle_json.json` 结构 | 顶层 `[metadata, extensions, pages, is_full_document, schema, schema_version]`；`schema=docvortex.middle` `version=2.0` `producer={mineru,4.0.1}`；11 页 / 125 block；block 类型 `{header:12, doc_title:4, text:72, footer:1, paragraph_title:17, index:1, page_number:10, table:8}` |
| Popo `POST /tasks/folder` | `202`，`task_id=65d012401c414fcd`，`pending → processing → completed`，**耗时 135s**；`progress` 带百分比与阶段名（`[53%] title: chunk 2/2 (96 tok)`、`[100%] Processing completed (11 pages)`） |
| Popo 结果树 | **67 节点**；类型 `{root:1, header:12, footer:1, page_number:10, text:19, table:8, table_caption:8, table_data:8}`；**8 个节点带 `grid`**（WP-E 是实拿不是设想）、66 个带 `location`、66 个带 `block_ids` |
| Popo toc | `ranges=1`、`entries=13`、`page_types=3` |

**耗时基线**：11 页文档全链 ≈ **4 分钟**（MinerU 107s + Popo 135s）。→ 轮询上限、超时默认值、UX 文案（「解析中，大文档可能数分钟」）都按此定；50 页文档需按 10 倍量级预留。

**`toc.entries` 实际字段比 `OUTPUT_CHANGELOG.md` 记录的多**（实测）：`title, origin, level, page, content_page, block_index, numbering, numbering_type, page_reliable, level_source, confidence, reliable, source, linked_body_title, linked_body_page`。可用 `page_reliable / confidence / reliable / level_source` 直接替代我们现有的「层级损坏容忍（-1/153）」与页码 offset 猜测。

**数据质量陷阱（实测）**：`toc.entries[].origin` 可能是**整行目次原文**（实测一条里塞了「目次前言 …… III 1 范围 …… 1 2 规范性引用文件 …… 1 ……」整段）。进任何 LLM prompt 前必须按 `prompt_guard` 截断，否则一次调用被垃圾 `origin` 撑爆预算。

**尚未验证**：扫描件（`ocr_mode=ocr`）、>50 页文档、服务重启后 `job_id` 失效的重投、Popo 失败态（`status=failed`）的错误形态。

## 3. 决策与目标链路

**决策 D-1（2026-10-18，用户定）**：先按**本机版**实现（路径直读：MinerU `local` source + Popo `tasks/folder`，零上传），设置里**预留远端开关与出境门禁**，远端形态后续再验证。

```
PDF（用户在 TraceLink 内选择）
  ① submit_mineru  POST /v1/parse/jobs { source:{type:"local", path:<pdf>} }   ← 前置：features.sources 含 "local"
  ② poll_mineru    GET /v1/parse/jobs/{id}（指数退避，间隔 ≤30s，有取消检查点）
  ③ fetch_artifact GET /v1/files/{file_id}/content → middle_json.json / markdown.md / images/
                   落 TraceLink 自有产物目录 + SHA-256 + producer.version
  ④ submit_popo    POST /tasks/folder（指向 ③ 的产物目录）
  ⑤ poll_popo      GET /tasks/{id}
  ⑥ adapt          产物 → ParsedStandard / ParsedReport / tables / page-map（纯代码，确定性，无 LLM）
  → 既有导入流水线（meta / toc / toc_check / items / 入库 / embed）不变
```

降级路径（默认关闭，按能力探测自动选择）：
- `features.sources` 不含 `local` → 回退 `POST /v1/uploads` 上传流（ureq 2 无 multipart 助手，需手写 multipart 或走 raw bytes + `filename`/`Content-Length`）。
- Popo 不可用 → 仅用 MinerU `middle_json` 走规则式条款/章节重建（**这才是真正接线的 mineru 兜底**，取代旧 `IMPORT_PIPELINE_DESIGN.md` §6）。

## 4. 差距矩阵（旧 → 新，以及可删的启发式）

| 现在依赖 | 新契约提供 | 处理 |
|---|---|---|
| `location[].page`（仅页级溯源） | `location[{bbox, page, row_range}]` | 页码直取；bbox 入库与否见开放 O3（解锁条款级版面定位） |
| `toc.entries`（`level` 实测出现 -1/153）+ LLM 目录标准化 + 匹配启发式（`node_id` 直连 → 编号 → 标题+页码） | `toc.entries{page, content_page, block_id, linked_body_*, linked_score}` + `page_types` / `ranges` | **可删**：页类型猜测、印刷页码 offset 反推、部分标题匹配；匹配改 `block_id ↔ node_id` 直连（启发式保留为降级） |
| `table` 节点 `children.table_data{headers, rows}` | 节点自带 `grid`（合并单元格展开、列带 `unit`/`group`）+ `headers/rows/pairs` | 顺势做导入侧一次标准化为 StandardTable，退役 `tableParse.js::parsePopoTable` 与 `alignment/table_parse.rs` 双端重复解析 |
| `*_content_list.json` 页码兜底（死代码，从未接线） | `middle_json 2.0 pages[].blocks[]`（`bbox` / `page_idx` / 页几何 / `block_id`） | 真正接线：block 级页码与坐标兜底 + 条款级定位 |
| 无 markdown | `output_format=markdown|both` | 报告全文回退、摘要输入、人工核对导出 |

## 5. 数据模型与产物存储

- 产物目录：`~/.TraceLink/parse/<doc_sha8>_<doc_id>/{middle_json.json, popo_result.json, markdown.md, images/, mineru_job.json, popo_task.json}`（Popo `tasks/folder` 直接吃这个目录；根路径由 `paths::parse_dir` 给，`TRACELINK_HOME` 可覆盖 —— 专属项目文件夹见 `README.md`「数据落盘位置」）。
- **实测副作用（必须设计进去）**：Popo `tasks/folder` 会**就地往该目录写中间产物** —— `<folder>/{tree,normalized,inferred,txt}/<doc_id>.*`，其中 `inferred/pages/page_*.jpg` 是逐页渲染图（11 页实测 ≈ 1 MB，`tree/` 860 KB）。因此：① 目录要分「MinerU 输入区 / Popo 工作区」或给 Popo 指副本；② `sha256` 校验范围只覆盖 `middle_json.json` + `markdown.md`，不把 Popo 中间产物计入；③ 清理策略按层分级（中间产物可清，`middle_json` + 结果树保留）。
- **实测：`doc_id` 取自目录名**（目录 `art` → `doc_id=art`，中间产物名 `art.json`）→ 产物目录命名即 `doc_id` 命名，必须稳定、可解析、无路径分隔符与奇怪字符。
- 新表 `parse_artifacts`（v64）：`doc_id, sha256, pdf_path, mineru_base, mineru_job_id, mineru_tier, mineru_ocr_mode, mineru_parse_mode, mineru_duration_ms, mineru_page_range, parser_version, producer_version, middle_json_path, markdown_path, popo_base, popo_model, popo_task_id, popo_progress, tree_path, artifact_dir, endpoint_class, created_at, updated_at`；`standards` / `reports` 加 `artifact_id`（`source_file` 语义保持不变以兼容存量）。
- 溯源：`import_provenance` 增记 `producer.version` + `tier` + `parse_mode` + 产物 `sha256` —— 复现归因（WP-05）此前只覆盖 LLM 侧参数，**解析侧的产出条件同样必须钉住**。
- 去重复用：同 `sha256` + 同 `tier` + 同 `popo_model` → 复用本地产物跳过重解析（服务端秒传与本地命中两层）。

## 6. 阶段、断点与取消

- `import_jobs` 新列：`mineru_job_id`、`popo_task_id`、`artifact_dir`；`stage_log` 新阶段名 `submit_mineru / poll_mineru / fetch_artifact / submit_popo / poll_popo / adapt`。
- 取消：沿用 `import_jobs.status='cancelled'` 的轮询式取消。**MinerU 可取消**：`DELETE /v1/parse/jobs/{job_id}`（job 响应 `links.cancel` 已证实）。**Popo 无 cancel 端点**（openapi 仅 `health` / `tasks` 提交 / `tasks/{id}` 状态 / `tasks/{id}/result` 结果 / `process` / `process/json`）→ 只能停止本地等待并如实记 `orphaned_task`，不谎称已取消。
- 续跑：**先 attach 后重投**。服务重启后 task id 必然失效（官方契约），attach 失败即重投；已落盘产物 `sha256` 命中即跳过 ①-③，Popo 结果已落盘即跳过 ④-⑤。
- `mark_interrupted_on_startup` 需识别新阶段名（重启后走 attach→重投，不重复解析、不重复消耗服务端配额）。

## 7. 兼容与迁移（不做历史数据迁移）

- 存量 `source_file = "traceview/<项目>"` 保持可读：`scan_traceview_projects` / `precheck_traceview_*` / `resolve_pdf_path_from_source` 保留 —— **PDF 原文对照不能断**。
- 新记录写自身 `pdf_path` + `artifact_id`，不再依赖 `~/.TraceView` 存在。
- 阶段名变更向后兼容读（沿用 `IMPORT_PIPELINE_DESIGN.md` §7 惯例：新任务用新阶段名，旧 checkpoint 按旧名读）。
- `table_data` 旧 blob（v16 形态）只读兼容：`MeasuredTable` / `tableParse.js` / `alignment/table_parse.rs` 现有路径不删；新链路优先写 StandardTable。


## 8. 出境与密钥（必须与 WP-04 同级）

- 解析通道 = **PDF 全文外送**（含版面与图片），比 LLM 出境更重：base URL 非 `127.0.0.1` / `localhost` 即触发显式二次确认（列明外发内容类别与目标主机）、状态栏常驻目标主机、确认记录随主机集合变化失效。
- `endpoint_class` 归因从 LLM 通道扩展到解析通道（本机 / 远端），随 `parse_artifacts` 落库。
- `MinerUApiKey` 走 WP-32 钥匙串（复用已落地的 `tracelink.secrets.*` 存储路径与 key 回退/提示逻辑）。
- `README.md` 「安全说明」需新增解析通道一条（现只覆盖 LLM/向量化与 TSA 锚点）。

## 9. 测试与验收

- **fixtures**：`narrative-operator-MinerU-Popo/output_cases/`、`outputs/`（新格式）；`~/.TraceView` 下 8+ 真实项目（3.x 旧格式，用于兼容读回归）。
- **单测**：格式嗅探（3.x/4.0、Popo 新旧）、`grid` → StandardTable、`page_types` 过滤、`block_id ↔ node_id` 页码/坐标兜底、错误分类（服务不可达 / `failed` / `partial` / 302 下载 / 任务 id 失效重投）。
- **契约冒烟**：2026-10-18 已用一次性脚本（`/tmp/parse_smoke.py`）跑通全链，**必须固化进仓库**（`tests/smoke-parse.mjs` 或 Rust `#[ignore]` 测试），沿用 `TRACELINK_MINERU_URL` / `TRACELINK_POPO_URL` 环境变量惯例，服务不可用时跳过而非失败。
- **确定性**：同一产物（`sha256` 相同）→ `adapt` 输出的条款树 / 表格 / 章节 hash 一致。
- **不劣化**：同一文档走新链路与走旧 TraceView 产物链路 diff（条款数、层级、表格结构化结果、检测项）不劣化，差异逐条列出并解释。
- **留证**：P0 交付需打印 `producer.version` / `tier` / `parse_mode` / 产物 `sha256`（与 `full_run_determinism_three_runs` 同一留证惯例）。

## 10. 工作量与优先级

| WP | 内容 | 规模 | 优先级 |
|---|---|---|---|
| A | 解析服务客户端层（`mineru_client.rs` / `popo_client.rs`：能力探测、退避轮询、超时/取消、错误分类；上传流降级路径） | 4-5 天 | P0 |
| B | 产物自有存储 + 溯源（`parse_artifacts` 表 v64、sha256、producer.version/tier、去重复用） | 2-3 天 | P0 |
| C | 适配层重写（`traceview.rs` → `parse/adapter.rs`：新 TreeNode/toc/grid/middle_json 2.0 → 现有对象；新旧格式嗅探） | 5-7 天 | P1 |
| D | 任务编排 + 断点/取消（新阶段名、attach→重投、`mark_interrupted_on_startup` 兼容） | 2-3 天 | P1 |
| E | 表格新模型（`grid` → StandardTable 一次标准化，退役双端重复解析；旧 blob 只读兼容） | 3-4 天 | P2（可与既有表格 P0 合并） |
| F | 设置 + 出境 + 密钥（两个 base URL（**实测本机 `:8401` / `:8412`，端口必须可配**）、tier/ocr_mode/model/超时、`/health` 探活、出境门禁扩展、README 安全说明） | 2 天 | P2 |
| G | 导入 UX（选 PDF + 可复用已有产物；两段子进度；服务不可用的可操作提示；保留 TraceView 产物通道） | 2-3 天 | P2 |
| H | 兼容与迁移（存量 `traceview/…` 读路径、阶段名向后兼容、不做数据迁移） | 1-2 天 | P1 |
| I | 测试与验收（fixtures、适配器单测、契约冒烟、确定性、不劣化 diff） | 3-4 天 | 全程 |

**小计**：核心链路（A+B+C+D+F+H+I）**17-24 天**；含 WP-E **20-28 天**。
**分期**：P0 = A+B（一周内跑通「一个 PDF → middle_json → popo tree → 产物落盘带 hash」）→ P1 = C+D+H（导入走新链路，与旧链路 diff 验收）→ P2 = E+F+G。

**落地状态（本次交付后）**：A / B / D / F / G / I 已落地 —— 后端 `import/parse/{mineru_client,popo_client,artifacts,pipeline,settings}.rs` + `parse_artifacts`（v64）+ 契约冒烟（`src-tauri/tests/parse_smoke.rs`、`pipeline.rs::smoke_tests`）；前端设置页 `components/parse/ParseSettingsPanel.jsx`（端点/tier/ocr_mode/模型/超时/出境开关/探活）、数据资料库「解析 PDF」与「解析产物」两个入口、`components/import/stageDefs.js::PARSE_STAGES` 六段进度、Popo 取消按「已停止等待」措辞。§8 要求的 README 解析通道安全说明已补。**尚未落地**：C（适配层：解析产物接进标准/报告导入）、E（`grid` → StandardTable）、H 的新链路侧兼容、以及 O2 的手动清理入口 —— 现阶段解析产物只落盘与落溯源，导入仍走 TraceView 产物通道。

## 11. 范围外 / 开放问题

- **O1** `tier` 与 `ocr_mode` 默认值（`standard` vs `flash`；扫描件 OCR 模式）；失败时是否允许降档重试 —— 若允许，**必须记录实际生效 tier**（`health`/job 响应里有 `parse_mode`），否则复现归因失真。
- **O2** 产物保留策略：对齐侧溯源要求产物在，清理会断复现归因 → 建议默认保留 + 手动清理入口，并在 UI 如实提示「产物已清理，无法复现解析」。
- **O3** 是否把 `location.bbox` 入库以解锁条款级版面定位（当前仅页级）。
- **O4** WP-E 是否并入本次（建议并入：`grid` 已把合并单元格展开，白拿）。
- **O5** TraceView 的角色边界：TraceLink 自持解析后，TraceView 仍是查看/标注工具；是否仍需写 `~/.TraceView` 项目结构（影响兼容层保留时长）。
- **范围外**：fork 的 `translate` 扩展、`layout_pdf` / `layout_quality` 产物消费、批量文件夹导入（单文档先行）。

