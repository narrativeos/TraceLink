# 预检门禁（Pre-flight Gate）设计

> 状态：部分过期（预检门禁设计 · 现行 8 条规则，文中 10 条为规划总数）· 最后校验：2026-09-24 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 已知偏差：现行规则清单以 `ARCHITECTURE.md` §0 生成块为准（源：`preflight/rules.rs::P1_RULES`）。

> 对齐前的规则前置层：报告进入「条款↔报告项对齐」之前，先过 10 类预检规则。
> 处置三态：**拦截**（block，阻断对齐）/ **预警**（warn，记录不阻断）/ **标记不合格**（mark，落 item 级结论）。
> 架构原则与对齐判定层一致：**代码提特征 → JDM 决策表定处置**，zen 引擎统一裁决。

## 一、流水线位置

```
报告导入 → 【预检门禁 preflight】 → 条款↔报告项匹配 → 检验方案 → 判定(zen/legacy/llm) → 一致性 → 矩阵
                │
                ├─ 任一 block → 报告标记「预检未通过」，对齐不执行（UI 红色门禁条）
                ├─ warn → 记录 preflight_results，UI 黄色预警条
                └─ mark → 落 item 级「不合格」标记，对齐继续
```

## 二、10 类规则 × 执行器 × 数据源 × 落地阶段

| # | 规则类型 | 处置 | 特征提取（代码） | 决策（JDM/代码） | 数据源 | 阶段 |
|---|---------|------|----------------|----------------|--------|------|
| 1 | 完整性校验 | 拦截 | 必填字段缺失清单（样品名/标准号/检测值/签字） | JDM：缺失字段组合→pass/warn/block | reports + report_items + PDF 签字词 | **P1** |
| 2 | 格式校验 | 预警 | 单位/数值格式问题清单（尾随空格、非数值） | JDM：问题类型→pass/warn | report_items.measured_values | **P1** |
| 3 | 标准时效性校验 | 拦截 | 声明标准 vs standards 库：missing/superseded/transitional | JDM：最差状态→pass/warn/block | reports.declared_standards + standards.version_status/supersedes | **P1** |
| 4 | 限值比对校验 | 标记不合格 | （已实现）CheckSpec→JDM | JDM 决策表 | clause_check_templates | 已有（对齐层） |
| 5 | 数值修约校验 | 拦截 | GB/T 8170 修约重算 vs 报告值 | JDM：偏差→pass/block | measured_values + 修约位数（按报告精度） | P2 |
| 6 | 逻辑一致性校验 | 拦截 | 结论关键词（未检出/合格）vs 实测值/检出限 | JDM：矛盾组合→pass/block | report_items.item_conclusion + measured_values | P2 |
| 7 | 跨指标逻辑校验 | 拦截 | 域内指标对特征（如 总胆红素 vs 直接胆红素） | JDM 域模板（新域需配模板） | report_items 跨行 | P3（需域模板） |
| 8 | 资质范围校验 | 拦截 | 检测项目 vs CMA/CNAS 范围 | JDM：超范围→block | **新表 cma_scope**（需录入） | P3（需数据） |
| 9 | 时间逻辑校验 | 拦截 | 各日期解析+序关系（检测日≥接收日） | JDM：逆序→block | reports.test_date + **新字段 received_date** | P2 |
| 10 | 差值检查 Delta | 预警 | 同产品历史报告同指标值差 | JDM：波动幅度→pass/warn | 历史 reports（同 product_name） | P2 |

## 三、P1 实现（已完成 ✅）

### 3.1 特征提取（`src-tauri/src/preflight.rs`）

```rust
// 规则1 完整性：worst_missing = 最严重缺失字段（sample > standard > values > signature）
//   单值输出便于 JDM 精确匹配（逗号串无法用 == 匹配子串）
//   sample   = reports.product_name 空
//   standard = reports.declared_standards 空
//   values   = 所有 report_items 无有效数值
//   signature= 前端从 PDF 末页文本识别（签字/签章/审查/批准词），
//              经 run_preflight_cmd 的 signature_ok 参数传入；
//              None（未提供）→ 跳过签字特征，保守不判 block
// 规则2 格式：issue = 最差问题类型（non_numeric > unit_space > 无）
// 规则3 时效：worst ∈ {ok, transitional, superseded, missing}
//   声明标准在库且 version_status=现行 → ok
//   在库但 supersedes 非空（被替代）→ superseded
//   不在库 → missing（拦截：无法确认现行有效）
```

### 3.2 JDM 决策表（内嵌常量，随代码版本走）

- 真实 zen 格式：`nodes`（inputNode → decisionTableNode → outputNode）+ `edges`，
  规则用 `field == "value"` 表达式（hitPolicy=first）
- `preflight_completeness`：worst_missing → pass / warn（仅 signature）/ block
- `preflight_format`：issue → pass / warn
- `preflight_timeliness`：worst → pass / warn（transitional）/ block

### 3.3 持久化（v34 迁移）

```sql
CREATE TABLE preflight_results (
  id TEXT PRIMARY KEY, report_id TEXT NOT NULL REFERENCES reports(report_id) ON DELETE CASCADE,
  rule TEXT NOT NULL, severity TEXT NOT NULL, status TEXT NOT NULL,
  detail TEXT, created_at TEXT NOT NULL
);
```

### 3.4 命令与 UI

- `run_preflight_cmd(report_id, executor, signature_ok)` → 跑 P1 三规则 → 落库 → 返回结果（同步命令，JDM 微秒级）
- `list_preflight_results(report_id)` → 读上次结果
- **PreflightGate** 组件（报告详情头部）：红（拦截，附「阻断对齐」）/ 黄（预警）/ 绿（通过时静默不占版面）；「重检」按钮
- 签字识别：`pdfRender.extractPdfText`（pdfjs 末页文本）→ signature_ok
- 执行器：复用 `settings.zenExecutor`（dual/zen→zen 求值，legacy→硬编码回退）

### 3.5 测试（全绿 ✅）

- Rust 单测 10 例：三规则特征提取 + JDM 裁决 + legacy 回退一致性 + 整报告预检
- 真实数据：`tests/real-data-preflight.rs` 用本地 tracelink.db 真实报告跑 P1（完整性/格式不拦截真实完整报告）
- 全量：`cargo test` 143+3+1 通过；`node tests/run.mjs` 41 文件通过；`npx vite build` 成功

### 3.6 附带修复（真实数据测试暴露）

- `tableNorm.parseParam` 位置式分接号缺口：真实报告格式「高压侧 1 A-0」分接号在侧与相之间，
  原 TAP_RE 只认「分接N」显式前缀 → 51 行塌成 1 组。补 TAP_POS_RE 兜底（仅显式未命中时生效）
- 双引擎真实数据对齐：限值 2%→pass、0.5%→fail、1.5%→pass、1.3%→borderline（最差组=分接12，极差 1.2236%）

## 四、关键设计约束

### 4.1 审计可解释：每条规则标注依据来源

每条预检规则必须携带 `source`（标准号+章节号+条款号），结果落库并展示，满足审计追溯：

| 规则 | source |
|------|--------|
| completeness | GB/T 27025-2019 §7.2（检测报告内容要求） |
| format | GB 3100~3102（单位制） |
| timeliness | 标准引用有效性（通用要求） |
| P2+ 限值/修约/逻辑 | 对应标准条款号（如 GB 50150-2016 §8.0.4） |

`PreflightResult.source` 字段随结果落库（preflight_results.source），UI 门禁条展示。

### 4.2 标准版本管理：新旧并存 + 过渡期自动识别

`standards` 表增加 `transition_end_date`（过渡期截止日，NULL=无过渡期）：

```
判定逻辑（timeliness_features）：
  标准在库 且 version_status=现行 且 supersedes 空          → ok
  标准在库 且 supersedes 非空 且 transition_end_date > today → transitional（warn，过渡期内）
  标准在库 且 supersedes 非空 且 (transition_end_date ≤ today 或 NULL) → superseded（block）
  标准在库 且 version_status=过渡期/即将替代                 → transitional（warn）
  标准不在库                                                 → missing（block）
```

新旧版本并存：同一标准号不同版本各占一行（standard_no 含年份区分），
报告声明的旧版本在过渡期内 → warn，过渡期结束 → block。

### 4.3 规则启停控制：按客户/产品线灵活配置

`settings` 表增加 `preflight_rules`（JSON），按规则名启停：

```json
{ "completeness": true, "format": true, "timeliness": true }
```

- 默认全部启用；设为 false 的规则在 `run_preflight` 中跳过（不落库、不展示）
- 后续 P2/P3 规则加入时，按域（domain_id）或客户维度细化启停
- UI：SettingsDialog 增加「预检规则」分组，checkbox 控制
