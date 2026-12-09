# 对齐算法质量评估与分类型数据处理方案

> 状态：部分过期（三阶段验证架构 §二-§四 已落地）· 最后校验：2026-09-24 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 已知偏差：残余缺口以 `REMEDIATION_PLAN.md` A3/A4/A5 为准；文中 `verificationGraph` 前端图已后端化为 `alignment/orchestration/verification.rs`。

> 背景：Session Resume 修复完成后，聚焦对齐**算法本身的质量**。本文基于对
> matchingGraph / verificationGraph / verify.js 与真实数据（罗口主变报告 × GB 50150 / Q/GDW 11447）
> 的审查，给出「条款类型 × 报告数据类型」的判定策略设计与分阶段实施计划。

---

## 一、现状盘点

### 1.1 算法链路

```
③ 匹配  prefilter(纯代码三路召回: keyword ∪ vector ∪ concept)
        → match(LLM, 按条款并行) → planReview → review(LLM 复核 low/medium)
        → finalize(mappings + unmatched)

④ 校验  planChecks(纯代码: 无实测值+有数值限值 → 直接 pending, 省 token)
        → limitCheck(LLM, 按映射并行, 输出 checks[])
        → verify.js(确定性复核: 仅单值 vs 单阈值时介入)
        → consistencyCheck(LLM 三维度自洽) → matrix(纯代码红绿灯)
        → summarize(LLM) → finalize
```

### 1.2 数据形态（实测自 DB）

**报告侧 `report_items.measured_values`**：扁平数组 `[{param, unit, value}]`，
表格的全部维度信息（分接 × 相 × 时间点 × 侧）编码在 `param` 自由字符串里：

| 项 | 形态 | 规模 |
|---|---|---|
| RI-001 直流电阻 | 高压侧 17 分接 × 3 相 + 低压侧 3 线对 | **54 值** |
| RI-002 电压比 | N 分接 × (额定变比 + AB/BC/CA 误差) | ~60 值 |
| RI-003 绝缘电阻 | 15s / 60s / 10min + 吸收比 + 极化指数（含派生量、含 `/` 缺失） | 5 值 |

**条款侧 `test_requirement.limits`**：`[{accept_criteria(自由文本), apply_to, max_pct, type: threshold|qualitative}]`。

**报告侧 `item_conclusion`**：36 项**全部为空** —— 报告未提供逐项结论，校验无报告侧结论可交叉印证。

---

## 二、质量缺口评估（按严重度排序）

### G1【核心】表格数据没有确定性计算层

`verify.js` 的 `pickMeasuredValue` 在多值时**直接放弃复核**（只处理「单值 vs 单阈值」）。
后果：54 值的直流电阻表、60 值的变比表，全部算术由 LLM 裸算，**无代码复核兜底**——
而这正是 verify.js 设立初衷要拦截的错误类别（LLM 算术错误：假红/漏红）。
当前代码层实际只覆盖「单值绝缘电阻类」检查，表格类检查的确定性覆盖率 ≈ 0。

### G2 限值模型缺少结构化语义

`accept_criteria` 是自由文本，无法表达判定所需的四类关键信息：

| 真实限值 | 需要的语义 | 现模型能否表达 |
|---|---|---|
| 「相互间差值不应大于三相平均值 2%」 | 分组(分接) + 派生(极差/均值) + 相对阈值 | ✗（max_pct=2 但无分组/派生口径） |
| 「吸收比不应小于 1.3」 | 派生比值 R60/R15 | ✗ |
| 「65%～110% 范围内应可靠分闸」 | 区间判定 | ✗ |
| 「变比误差 ≤0.5%」 | 全行逐行判定 | ✗（可被 LLM 理解，但代码无法复核） |

### G3 无参数级对齐

`limits.apply_to`（如「电抗器三相绕组直流电阻」）与表格维度（高压侧/低压侧 × 分接 × 相）
之间没有映射。LLM 判定时可能选错行参与计算（如把低压侧 3 个值混进三相均值）。
`apply_to` 目前只作为提示文本，不参与行筛选。

### G4 无数据完备性检查

标准要求「所有分接头」测量，报告只给了部分分接 → 现状不发现，静默按现有行判定。
应产出「分接覆盖不全」的 pending/提示。

### G5 报告结论交叉印证缺失

`item_conclusion` 全空时 LLM 无报告侧结论可对照；一旦报告有结论（「合格」/「不合格」），
应作为交叉印证信号（结论与数据矛盾 → warning），目前 prompt 里只透传不参与判定。

### G6【匹配层，次要】同名异对象歧义

RI-003~006 都是「XX 对 XX 及地」的绝缘电阻，测量对象不同。matchPrompt 候选列表
不含 `measured_values`（合理，避免 token 膨胀），仅靠名称/方法区分；现有 conflict 标记
（一项被多条款命中）只标记不消歧。

---

## 三、方案设计：三阶段架构

对齐分为三个阶段，**阶段②（检验方案设计）在当前系统中不存在**——「方案」隐含在
limitCheck 的一次 LLM 调用里，无独立产物、不可审计、不可断点续跑。本方案将其显式化：

```
阶段①  匹配（matchingGraph，沿用）
  输出: mappings[] + unmatched{}
      ↓
阶段②  检验方案设计（新增，产物 = CheckPlan，持久化 + 检查点 + UI 只读审计）
  对每个 mapping：
    a. 数据画像（纯代码）  L1 tableNorm → 维度/行/单位/完备性
    b. 限值解读（LLM+zod） L2 limits[] → CheckSpec[]（op/scope/derive/filter）
    c. 方案组装（纯代码）  执行器选型 + row_refs（判定用行，代码解析非 LLM 选行）
  输出: checkPlans[]
      ↓
阶段③  实施检查（重构，产物 = CheckResult + 结论）
    code 执行器: L3 tableCheck（确定性，single/all_rows/group/derived/range）
    llm  执行器: 定性/方法检查（prompt 携带数据画像+方案，不再裸传全表）
    融合（代码有把握→代码为准，分歧留痕 conflict）
      → consistencyCheck → matrix → summarize
  输出: checks[] + matrix + summary
```

### 3.1 数据契约（架构核心）

```js
// 阶段②产物：CheckPlan（每 mapping 一份，持久化到 session.check_plans）
{
  mapping_key: "STD-UDC#4.0.4",
  data_profile: {
    item_id: "RI-001", parse: "rule",
    dims: [{key:"side",values:["高压侧","低压侧"]}, {key:"tap",values:[1..17]}, {key:"phase",values:["A","B","C"]}],
    row_count: 54, units: ["Ω"],
    completeness: { tap: { expected: [1..17], missing: [] } }
  },
  checks: [
    {
      id: "CK-1", check_type: "限值比对",
      limit_text: "相互间差别不应超过其最小值的2%",        // 原文留痕
      spec: { op:"diff_pct", value:2, unit:"%", scope:"group",
              group_by:["tap"], derive:{kind:"phase_spread_pct", over:["phase"]},
              filter:{dim:"side", in:["高压侧"]} },          // 可缺省（缺省=代码不介入）
      executor: "code",                                     // code | llm | hybrid
      row_refs: ["高压侧 分接1 A-0"]                        // 代码按 filter 解析，非 LLM 选行
    },
    { id: "CK-2", check_type: "方法检查", executor: "llm", limit_text: "冷态测量…" }
  ],
  plan_confidence: "high"
}

// 阶段③产物：CheckResult（每 check 一份，兼容现有 checks[] 字段：result/note/limit/measured）
{
  check_id: "CK-1", mapping_key: "…",
  verdict: "pass", executor: "code",
  computed: { worst_tap: 1, spread_pct: 0.88, threshold_pct: 2 },
  worst: { row: "高压侧 分接1", value: "0.3554" },
  detail: "17 个分接逐一计算，最差分接1 极差 0.88% ≤ 2%",
  llm_note: null, conflict: false        // hybrid 时记录代码/LLM 分歧
}
```

**关键设计决策**：
1. CheckPlan 是一等产物（持久化）：审计（红绿灯可回溯「当时打算怎么算」）+ 断点
   （阶段②完成存检查点，resume 只重跑阶段③）+ 迭代（改方案只重跑执行）。
2. 阶段② LLM 重、阶段③ 代码重：阶段②每 mapping 一次 LLM（与现 limitCheck 同量级，
   不增成本）；阶段③ LLM 调用减少（只剩定性/方法检查）。
3. 执行器三态：code（spec 完整+表格可解析）/ llm（定性或数据不可解析）/ hybrid。
4. 数据画像在阶段②做一次；执行是 (plan, data) 的纯函数，row_refs 显式引用行（杜绝选错行）。
5. UI 定位：**只读展示**（审计用），系统自动执行，不可编辑。

技术组件 L1/L2/L3 在阶段中的位置：L1 表格归一化 → 阶段②a；L2 限值结构化 → 阶段②b
（**在阶段②按 mapping 抽取**，非标引期——有报告数据画像上下文，且免存量标准 backfill）；
L3 确定性校验 → 阶段③ code 执行器。

### L1 表格归一化层 `src/utils/tableNorm.js`

**输入**：`[{param, unit, value}]`；**输出**：

```js
{
  dims: [
    { key: "side",  label: "侧",   values: ["高压侧", "低压侧"] },
    { key: "tap",   label: "分接", values: [1..17] },
    { key: "phase", label: "相",   values: ["A", "B", "C", "a-b", "b-c", "c-a"] }
  ],
  rows: [
    { dims: { side: "高压侧", tap: 1, phase: "A" }, value: 0.3523, unit: "Ω", raw: "高压侧 分接1 A-0" },
    ...
  ],
  parse: "rule" | "llm" | "flat"   // flat = 无法结构化，退化为现状
}
```

**解析策略（规则优先，LLM 兜底）**：
1. 维度词表正则（电力试验通用，覆盖率高）：
   - 分接：`分接\s*(\d+)` / `tap(\d+)`
   - 相：`[ABC](-\d+)?`（高压相）、`[abc](-[abc])?`（低压线对）
   - 时间点：`(\d+)s` / `(\d+)min` / `R(\d+)s`
   - 侧：`高压侧|低压侧|中压侧`
   - 电压等级：`(\d+)kV`
2. 规则解析失败（param 格式陌生）→ 批量 LLM 结构化（一次调用整表，结果按
   `report_no#item_id` 缓存，避免重复调用）。
3. 仍失败 → `parse: "flat"`，L3 不介入（保持现状，不劣化）。

**单位归一化表**（L3 比对前置）：
`Ω/kΩ/MΩ/GΩ`、`μL/L`、`mm²`、`kV/MV`、`℃`、`%`（无量纲）。
归一化失败（单位无法识别/不一致）→ 该 check 不介入代码判定（沿用现状的保守原则）。

### L2 限值结构化层（阶段②b，checkPlan.js 内执行）

阶段②对每个 mapping 的 `threshold` 限值做一次 LLM 抽取（**有报告数据画像作上下文**，
比标引期盲抽更准；且 spec 存于 CheckPlan，免存量标准 backfill），
输出经 zod 校验后写入 `CheckPlan.checks[i].spec`（**可缺省，缺省 = 代码层不介入**）：

```js
{
  accept_criteria: "相互间差别不应超过其最小值的2%",   // 原文保留
  type: "threshold",
  // ↓ 新增结构化字段（可缺省，缺省 = 代码层不介入）
  spec: {
    op: "<=" | ">=" | "range" | "diff_pct" | "ratio",
    value: 2, unit: "%",            // op=<=>= 时
    min: 65, max: 110, unit: "%",   // op=range 时
    scope: "single" | "all_rows" | "group" | "derived",
    group_by: ["tap"],              // scope=group：按分接分组，组内计算
    derive: {                       // scope=derived：先算派生量再比
      kind: "phase_spread_pct"      // 组内极差/均值×100（直流电阻口径）
        | "ratio"                   // 比值
        | "max" | "min" | "avg",
      num: "R60s", den: "R15s",     // ratio 的分子/分母（按 param 语义匹配）
      over: ["phase"]               // 在哪个维度上取极差
    },
    filter: { dim: "side", in: ["高压侧"] }  // 参数对齐：只取目标行
  }
}
```

**抽取纪律**：
- 一条 `accept_criteria` 抽不出可靠 spec → 不写 spec（宁缺毋错），LLM 判定兜底。
- `max_pct` 与 `spec.value` 冲突时以 spec 为准（max_pct 是旧粗粒度字段，保留兼容）。
- spec 不写回条款（`test_requirement` 不动）——同一限值在不同报告上下文下
  filter/row_refs 可能不同，spec 的生命周期属于 CheckPlan。


### L3 确定性表格校验层 `src/utils/tableCheck.js`

纯代码，输入 `(limitSpec, table)`，输出：

```js
{
  verdict: "pass" | "fail" | "borderline" | "pending",
  computed: { avg: 0.35367, maxSpread: 0.0031, threshold: 0.00707 },  // 计算过程
  worst: { row: "高压侧 分接1", value: "0.3554" },                     // 最差行（UI 展示）
  detail: "分接1 三相极差 0.88% ≤ 2%（17 个分接中最差）",
  confidence: true
}
```

**按 scope 的判定算法**：

| scope | 算法 | 示例 |
|---|---|---|
| `single` | 现有 verify.js 逻辑（filter 选行后单值比对） | 绝缘电阻 ≥ 1000MΩ |
| `all_rows` | 逐行比对 → 取**最接近限值**的行为 worst → 定灯 | 变比误差 ≤0.5%（60 行） |
| `group` | 按 `group_by` 分组 → 组内算派生量 → 取最差组 | 直流电阻：每分接内三相极差/均值 ≤2% |
| `derived` | 从行算派生量（比值/极差/均值）→ 单值比对 | 吸收比 R60/R15 ≥1.3 |
| `range` | 值落入 [min, max] 区间 | 脱扣电压 65%~110% |

**派生量特例**：
- `phase_spread_pct`：组内 `(max-min)/avg×100`（GB 50150 直流电阻口径）。
  实测样例（RI-001 分接1）：A=0.3523 B=0.3533 C=0.3554 → 均值 0.35367，
  极差 0.0031，2% 阈值 0.00707 → **pass（余量 56%）**，17 个分接逐一计算取最差。
- `ratio`：报告**已给出派生值**时（RI-003 直接有「吸收比 1.48」）→ 优先用报告值，
  同时用原始值复算验证其算术（16.80/11.34=1.481≈1.48 ✓；不一致 → warning）。
- 温度折算（铜绕组 `R2=R1×(235+t2)/(235+t1)`）：仅当报告同时给出测量温度与
  出厂值温度时启用；缺温度数据 → pending + note（不猜）。

**与 limitCheck 节点的融合规则**（替换现 verify.js 的三向拦截，语义不变、覆盖面扩大）：

```
代码 confidence=true 且 LLM 一致      → 采用，note 附计算过程
代码 confidence=true 且 LLM 不一致    → 代码为准（fail 保留 / pass 保留），
                                        note 标注「代码复核：…」+ 原 LLM 判定留痕
代码 confidence=false                 → LLM 为准（现状行为，含 numeric_warning 机制）
```

**数据完备性检查**（G4）：`spec.expect`（如 `tap: "all"`，标引期从条款正文
「所有分接头」抽出）vs 表格实际维度值 → 缺失 → verdict=pending +
note「标准要求的 N 个分接仅测 M 个」。

### 条款类型 × 报告数据类型 判定矩阵（总表）

| 条款限值类型 | 报告数据形态 | 判定策略 | 代码覆盖 |
|---|---|---|---|
| 单值阈值 | 单值 | 直接比对 | ✅ 现有 |
| 单值阈值 | 多行表 | filter 选目标行 → 比对 | ✅ P0 新增 |
| 全行阈值（误差≤X%） | 多行表 | 逐行 → worst 定灯 | ✅ P0 新增 |
| 分组相对（三相差≤均值2%） | 相×分接表 | 分组派生 → 最差组 | ✅ P0 新增 |
| 派生比值（吸收比≥1.3） | 时间点表/报告直给比值 | 复算+比对 | ✅ P0 新增 |
| 区间（65%~110%） | 单值/多值 | 区间判定 | ✅ P1 |
| 定性（方法/外观/接线组别） | 文本 | LLM 判定 + 方法检查 | —（LLM） |
| 曲线/波形（绕组变形 FRA） | 无数值 | LLM 定性 + 报告结论交叉印证 | —（LLM，P2 增强） |


---

## 四、匹配层改进（次要，P2）

1. **同名异对象消歧**：matchPrompt 候选行追加「测量对象」摘要（由 L1 归一化结果
   生成，如 `对象: 高压侧对低压及地 | 5 值`），不传全表（控 token）。
2. **conflict 升级**：一项被多条款命中且测量对象不同时，review 队列强制复核
   （现在只打 conflict 标记）。

## 五、实施阶段

| 阶段 | 内容 | 交付物 | 依赖 |
|---|---|---|---|
| **P0** 纯代码地基 | `tableNorm.js`（规则解析+单位归一）；`tableCheck.js`（single/all_rows/group/derived/range + filter）；golden 用例（RI-001/002/003 真实数据 + 边界：超限/临界/缺失/单位不一致/flat 退化） | 阶段②a/③ code 执行器的地基；`npm test` 全绿 | 无（spec 用手工标注夹具） |
| **P1** 阶段②落地 | `checkPlanSchema`（zod）+ `checkPlan.js`（画像→spec 抽取→方案组装）；`planChecks` 升级为产出完整 CheckPlan；session 持久化 `check_plans` + 阶段②检查点 | 检验方案成为一等产物（可审计/可断点） | P0 |
| **P2** 阶段③重构 | `limitCheck` 拆 code 执行器（tableCheck，无 LLM）+ llm 执行器（仅定性/方法，prompt 携带画像）+ 融合规则；pipeline 阶段④拆 ④a/④b；matrix/summarize 适配 CheckResult | 表格类数值判定确定性执行；LLM 调用减少 | P1 |
| **P3** 审计 UI + 度量 | 矩阵行展开处只读展示 CheckPlan（限值原文/spec/参与行/完备性缺口）；埋点：代码执行率、假红/漏红/假黄拦截计数；golden 集扩充（多设备类型） | 可持续回归 + 审计闭环 | P0-P2 |

**P0 不依赖 LLM 抽取**：先用「手工标注 spec 的测试夹具」验证 tableCheck 正确性，
把风险最高的纯代码部分先落地、先验证。

## 六、质量度量（P3 落地，P0 起埋点）

1. **代码层介入率**：限值比对 check 中 `confidence=true` 的占比 —— 表格类目标 ≥60%。
2. **拦截计数**：假红（fail→代码降级）/ 漏红（pass+numeric_warning）/ 假黄（borderline→pass）
   三类分别计数，随 check 持久化，UI 校验明细可见。
3. **golden 回归**：`tests/golden/` 现有匹配用例之外，新增
   `tests/golden/verification-tables.json`（表格判定真值），纳入 `node --test`。
4. **算术一致性**：报告直给派生值 vs 代码复算的不一致率（>0 即报告质量问题，进 warning）。

## 七、风险与保守原则

- **宁缺毋错**：spec 抽取失败 / 表格解析失败 / 单位归一失败 → 一律退化为现状
  （LLM 判定 + 单值复核），任何一层降级都不劣化现有行为。
- **代码不越权**：沿用 verify.js 的介入原则——代码只在「有把握」时定论，
  不确定时降级 pending 而非硬判。
- **token 控制**：matchPrompt 不传全表；LLM 结构化兜底按项缓存；
  limitCheck 的 LLM 输入不变（代码层在 LLM 输出之后介入，不增加 LLM 负担）。

## 八、Zen 规则引擎升级（v33，2026-09-17）

判定规则从「私有 CheckSpec + 手写 JS 解释器」升级为 **Zen Engine（gorules/zen，Rust 核心）
+ JDM（JSON Decision Model）决策表**：规则可读、可审计、可移植，求值确定性微秒级。

### 8.1 架构

CheckSpec（LLM 抽取 / 导入解析）
→ compile_check_spec（Rust rules/compile.rs）
→ JDM 决策表（clause_check_templates.jdm 列持久化）
→ evaluate_check_rules（Rust rules/evaluate.rs，spawn_blocking 内 zen 求值）
→ verdict ∈ pass / fail / borderline / pending

- **特征预计算**（rules/features.rs，移植 tableCheck.js）：filter 选行 / group 分组 /
  derive 派生量（max/min/avg/phase_spread_pct/ratio）/ expect 完备性 → 候选判定值。
- **JDM 只做「特征值 vs 限值」决策**（hitPolicy=first）：
  unit_ok==false→pending、val==null→pending、missing>0→pending、超限→fail、
  距限值≤10%→borderline、兜底→pass。
- **单位归一**（rules/unit.rs，移植 tableNorm.js UNIT_TABLE）：single/all_rows 候选值
  与限值同归基准单位；group/derived 用原始值（与 JS 口径一致）。
- **保守原则不变**：定位歧义/单位不可比 → confidence=false（JS 侧降级 LLM 执行器）；
  无数据/完备性缺口 → pending，绝不硬判。

### 8.2 执行器切换（settings.zenExecutor）

| 模式 | 行为 |
|---|---|
| dual（默认，灰度期） | zen 与 legacy JS 并行求值，**zen 结果为准**，差异写入 tracelink.zen_diff_log（最近 50 条） |
| zen | 仅 zen（JDM），求值失败回退 legacy |
| legacy | 仅 legacy JS（checkTable/checkTableStandard），完全回滚开关 |

- 模板路径：get_check_templates 返回 jdm（存量模板**惰性回填**：有 spec 无 jdm 时现场编译并持久化）。
- LLM 路径：spec 抽取成功后 compile_check_spec_cmd 编译 jdm，随 check 与模板缓存持久化。
- 表格输入：JS 侧 toFlatTable（utils/zenTable.js）把新旧两条管线归一为扁平行
  {row, label, dims, value, unit} 传给 Rust。

### 8.2b UI 对齐细节反馈

- **证据链卡片**（TraceSection.jsx）：执行器 chip 三态——`规则引擎`（zen，蓝）/ `代码`（code）/
  `LLM`；新增「计算：…」行展示 computed 计算过程（派生量/分组/参与行数），note 展示
  zen 求值详情（如「3 行逐一比对，50Hz=62.5 vs <= 63.5kV」）。
- **打印报告**（PrintReport.jsx）：check 行补执行器标签 `[规则引擎]/[代码]/[LLM]`，审计一致。
- **设置对话框**（SettingsDialog.jsx）：新增「规则引擎」区——zenExecutor 三态选择
  （dual/zen/legacy，此前无 UI 入口）+ dual 模式判定差异日志查看器（读
  tracelink.zen_diff_log，展示 zen vs legacy 判定与各自 detail，可清空）。
- **标准详情**（StandardDetailDialog.jsx）：模板 Tab 渲染 JDM 决策表（规则行 → 判定）。

### 8.3 验证

- Rust 单测（src-tauri/src/rules/，24 例）：单位表全量覆盖、JDM 编译合法性、
  single/all_rows/group/derived 判定、borderline 10% 余量、完备性降级、单位换算、
  定位歧义不介入、无数据 pending。
- **对齐 parity 测试**（8 例）：与 tests/test-table-check-standard.mjs 的 JS golden 用例
  同数据（变压器相电压表 50/100/150Hz）、同 spec、同期望判定，验证 zen 路径与
  legacy JS 路径口径一致（含单位换算、完备性缺口、派生量）。
- JS 测试 40 文件全绿（legacy 路径未动，行为不劣化）。
- 灰度验证：dual 模式跑真实标准-报告对，zen_diff_log 无差异（或差异可解释）后，
  将 zenExecutor 切为 zen。

### 8.4 已知口径差异（dual 期关注）

- range 的 borderline：zen 对齐**新管线** checkThreshold（距边 10%）；legacy 旧管线
  checkTable 的 range 无 borderline（只有 pass/fail）——旧管线 range 项 dual 期可能出差异，属预期。
- ZEN 一元表达式用 and/or 关键字（||/&& 在 unary 模式不生效），compile.rs 已按此生成。
- verify.js 单值复核仍保留：它作用于 **LLM 执行器**的结果（无 spec 的定性/方法项），
  与 zen 路径（code 执行器）互不重叠。

### 8.5 对齐测试发现并修复的 bug（2026-09-17）

parity 测试暴露 **single/all_rows 单位换算错位**：原实现候选值按 **spec 单位**归一
（`to_base(行值, spec.unit)`），当 spec 单位 ≠ 行单位时行值未被换算
（如 spec=V、行=62.5kV → 候选仍 62.5，与限值 62000V 比较恒 pass，**漏红**）。
已修正为 JS `runSingle`/`runAllRows` 权威口径：**候选值按行单位归基准、限值按 spec
单位归基准**，两边同归基准单位比较。同时修正被旧 bug 掩盖的
`single_unit_conversion` 测试期望（11.34GΩ ≥ 1000MΩ 应 pass 而非 fail）。

