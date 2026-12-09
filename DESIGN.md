# TraceLink 全局设计规范

> 状态：现行（视觉令牌与共享类的唯一事实来源）· 最后校验：2026-09-26 · 校验方式：WP-10 按 `REMEDIATION_PLAN.md` §7 清单逐条核对代码
> 已知偏差：无 —— 令牌与 `src/styles.css` 同步维护。
> 配色方案：武大品牌色板（与 PatternStudio `docs/design/COLORS.md` 同源），见 §2.1。

> 本文件是应用视觉设计的唯一事实来源，与 `src/styles.css` 中的设计令牌和共享组件类一一对应。
>
> **新增组件规则**：
>
> 1. 先在 `styles.css` 中查找可复用的共享类（见 §3）；
> 2. 没有合适的，就在 `styles.css` 新增共享类，并同步登记到本文件；
> 3. 禁止在 JSX 中硬编码色值（一次性场景除外，且需注释说明）。

## 1. 设计原则

1. **信息密度优先** —— 桌面工具，正文 13px，紧凑行距，三栏布局填满视窗
2. **单一强调色** —— 珞珈蓝 `#002554` 是唯一交互强调色；绿/黄/红仅用于语义状态
3. **令牌优先** —— 颜色一律引用 `:root` 设计令牌，组件不硬编码
4. **结构一致** —— 面板统一「头部（图标 + 标题 + hint）+ 可滚动内容区 + 可选底部操作栏」

## 2. 设计令牌（`src/styles.css` `:root`）

### 2.1 颜色（武大品牌配色方案）

配色基于**武汉大学品牌色板**（与 PatternStudio `docs/design/COLORS.md` 同源）。应用为 Tauri 桌面端，**浅色 / 深色跟随系统外观**（`src/utils/theme.js` 监听 `prefers-color-scheme`，在 `<html>` 挂 / 摘 `.dark`）：默认采用方案浅色主题令牌，`.dark` 块给出同名令牌的暗色对应值（与 `:root` 一一对应）；顶栏 / 日志面板为深色区域，两种外观下共用同一套深色（`--hdr-*` 令牌）。PDF 打印版式（`#print-root`）在深色外观下仍整批映射回浅色 —— 导出物是纸质文档。组件里若直接用 Tailwind 的中性类（`text-slate-*` / `bg-white` / `border-slate-*`），深色外观靠 `src/styles.css` 末尾那组 `.dark …` 覆盖兜住；**新增样式优先用语义令牌**（`--bg` / `--panel` / `--surface2` / `--text` / `--muted` / `--border`），只有确属「浅色纸面上的中性灰」才写 slate 类，否则深色下会出现白底黑字未翻转的斑块。

**品牌色板**：

| 名称   | 色值      | 用途                                            |
| ------ | --------- | ----------------------------------------------- |
| 珞珈蓝 | `#002554` | 主色 `--accent`，品牌标识、主要操作             |
| 珞珈绿 | `#115740` | 次主色 / 成功 `--green`                         |
| 东湖蓝 | `#41b6e6` | 顶栏深色区主色 `--hdr-accent`、标准类型标签底色 |
| 秋桂黄 | `#ffa300` | 警告 `--yellow`、报告类型标签底色               |
| 春藤紫 | `#33058d` | 条件触发徽标 / 章节分组头行（浅紫底）           |
| 霜叶红 | `#e10800` | 错误 `--red`                                    |
| 晨雾灰 | `#c1c6c8` | 中性 `--gray`（可选未触发）                     |

**语义化令牌（浅色主题，`:root`）**：

| 令牌                                         | 值                                  | 用途                                  |
| -------------------------------------------- | ----------------------------------- | ------------------------------------- |
| `--bg`                                       | `#f7f4ec`                           | 页面背景（米白）                      |
| `--panel`                                    | `#ffffff`                           | 面板 / 卡片背景                       |
| `--surface2`                                 | `#f1ede1`                           | 次级表面：按钮、输入框、表头          |
| `--surface-hover`                            | `#f5f1e8`                           | hover / 浅内嵌表面（派生）            |
| `--border`                                   | `#e0dbcc`                           | 所有边框、分隔线                      |
| `--text`                                     | `#14213d`                           | 主文字                                |
| `--muted`                                    | `#6f7683`                           | 次要文字 / hint                       |
| `--accent` / `--accent-hover`                | `#002554` / `#003a7c`               | 主交互色（选中、链接、主文字）/ hover |
| `--accent-soft`                              | `rgba(0,37,84,0.08)`                | 主色浅底（选中行、图标块）            |
| `--green` / `--green-bg`                     | `#115740` / `#e2efe9`               | 合规 / 通过                           |
| `--yellow` / `--yellow-text` / `--yellow-bg` | `#ffa300` / `#b26a00` / `#fff3dc`   | 临界 / 待复核：填充边框 / 文字 / 浅底 |
| `--red` / `--red-bg`                         | `#e10800` / `#fde7e7`               | 缺失 / 超标 / 破坏性                  |
| `--gray`                                     | `#c1c6c8`                           | 中性（可选未触发）                    |
| `--tag-std-bg/fg`                            | `rgba(65,182,230,0.16)` / `#176482` | 标准类型（东湖蓝浅底 / 可读深蓝）     |
| `--tag-rep-bg/fg`                            | `#fff3dc` / `#b26a00`               | 报告类型（秋桂黄浅底）                |

**顶栏 / 日志面板深色令牌**（取自方案深色主题）：

| 令牌                                  | 值                    | 用途                           |
| ------------------------------------- | --------------------- | ------------------------------ |
| `--hdr-bg`                            | `#0f1219`             | 顶栏 / 日志面板背景            |
| `--hdr-surface`                       | `#1a1f2b`             | 顶栏次背景（分段控件、信息条） |
| `--hdr-border` / `--hdr-border-hover` | `#2e3648` / `#46536b` | 顶栏边框 / hover 边框          |
| `--hdr-text` / `--hdr-text2`          | `#e4e7ee` / `#8b92a5` | 顶栏主文字 / 次要文字          |
| `--hdr-accent` / `--hdr-on-accent`    | `#41b6e6` / `#0b1524` | 顶栏选中项（东湖蓝）/ 其上文字 |
| `--hdr-success`                       | `#45a583`             | 顶栏呼吸灯（进行中）           |

**派生边框 / 固定色**（固定场景使用）：

| 色值                                     | 用途                                                            |
| ---------------------------------------- | --------------------------------------------------------------- |
| `--border-accent` `rgba(0,37,84,0.25)`   | 卡片 hover 边框 / 选中边框（Tailwind 类 `border-border-brand`） |
| `--border-green` `rgba(17,87,64,0.35)`   | 绿色徽标边框（Tailwind 类 `border-border-green`）               |
| `--border-red` `rgba(225,8,0,0.25)`      | 红色告警 / 徽标边框                                             |
| `--border-yellow` `rgba(255,163,0,0.45)` | 黄色告警 / 徽标边框                                             |
| `#33058d`（底 `rgba(51,5,141,0.08)`）    | 春藤紫：条件触发徽标、章节 / 分组头行                           |
| `#d5e8de` / `#fbd9d9` / `#ffe9c2`        | 绿 / 红 / 黄浅底的 hover 加深（派生）                           |
| `#fff`                                   | 深色 / 主色底上的文字；PDF 纸面（打印版式、页面快照）           |

**Tailwind 主题色映射**（`@theme inline`，可直接作为工具类使用）：
`text-brand` / `bg-brand-soft`（主色 `#002554` / 浅底 `rgba(0,37,84,0.08)`）、`text-green` / `bg-green-bg`（状态绿）、`text-red` / `text-yellow`（状态红/黄）、`border-border-brand` / `border-border-green`。
注意：`accent` 已被 shadcn 占用（映射浅底），主色请用 `brand`。

### 2.2 字号

| 字号   | 用途                                          |
| ------ | --------------------------------------------- |
| 17px   | 品牌标题                                      |
| 13.5px | 面板标题（`.panel-h h2`、`.side-panel-h h3`） |
| 13px   | 正文                                          |
| 12.5px | 卡片标题                                      |
| 12px   | 按钮、分段控件                                |
| 11px   | 次要信息、hint                                |
| 10px   | 徽标（`.badge` / `.chip`）                    |

### 2.3 间距

基础网格 **4px**，常用值 4 / 8 / 10 / 12 / 14 / 16 / 20。

| 位置                       | 值          |
| -------------------------- | ----------- |
| 主界面面板头 `.panel-h`    | 10px 14px   |
| 侧滑面板头 `.side-panel-h` | 16px 20px   |
| 卡片内边距                 | 12–14px     |
| 列表间距                   | 8–10px      |
| 三栏间距 / 页面左右边距    | 12px / 20px |

### 2.4 圆角

| 值    | 用途                                          |
| ----- | --------------------------------------------- |
| 4px   | 徽标 `.badge`                                 |
| 6px   | 小操作按钮 `.act-btn`                         |
| 8px   | 按钮、图标块 `.icon-tile`                     |
| 10px  | 卡片（`.card` / `.item-card` / `.list-card`） |
| 12px  | 面板 `.panel`                                 |
| 999px | 胶囊（`.chip` / `.lchip` / `.fbtn`）          |

### 2.5 阴影

| 令牌                  | 值                               | 用途           |
| --------------------- | -------------------------------- | -------------- |
| `--shadow-card`       | `0 1px 2px rgba(15,23,42,.05)`   | 面板、卡片静息 |
| `--shadow-card-hover` | `0 1px 3px rgba(15,23,42,.08)`   | 卡片 hover     |
| `--shadow-side`       | `-8px 0 24px rgba(15,23,42,.12)` | 侧滑面板       |

### 2.6 动效

| 时长  | 用途             |
| ----- | ---------------- |
| 0.12s | 颜色 / 背景过渡  |
| 0.15s | 旋转（折叠箭头） |
| 0.2s  | 抽屉高度         |

## 3. 共享组件类（`src/styles.css`）

### 布局骨架

| 类                                                 | 说明                                                                                              |
| -------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| `.panel` / `.panel-h` / `.panel-b`                 | 主界面三栏面板 / 头部 / 内容区                                                                    |
| `.side-panel` / `-h` / `-b` / `-f` / `.side-close` | 侧滑面板（宽 440px）/ 头部 / 内容 / 底部操作栏 / 关闭按钮                                         |
| `.side-panel.wide`                                 | 宽版侧滑面板（数据资料库）：`min(max(640px, 34vw), calc(100vw - 32px))`，默认视口 34%、保底 640px |
| `.empty-state`（+ `.t1` `.t2`）                    | 空状态：28px 图标 + 主文案 + 次文案                                                               |

### 卡片与列表

| 类                           | 说明                                                                              |
| ---------------------------- | --------------------------------------------------------------------------------- |
| `.card`                      | 摘要指标卡                                                                        |
| `.item-card`                 | 报告项卡片（可选中，选中 = accent 边框 + 浅底）                                   |
| `.list-card`（+ `.actions`） | 侧滑面板列表卡：hover 边框 `var(--border-accent)` + 阴影，`.actions` 为底部操作行 |
| `.clause-row`                | 标准条款行（可选中）                                                              |

### 图标与徽标

| 类                                                                   | 说明                                                        |
| -------------------------------------------------------------------- | ----------------------------------------------------------- |
| `.icon-tile`（+ `.accent` `.blue` `.amber` `.green` `.red` `.gray`） | 32px 图标色块；**blue = 标准，amber = 报告**，accent = 通用 |
| `.badge`（+ `.mandatory` `.optional` `.conditional`）                | 方形徽标（必检/可选/条件）                                  |
| `.chip`（+ `.red` `.yellow` `.green` `.gray` `.blue`）               | 胶囊徽标（指标、状态）                                      |
| `.tag.std` / `.tag.rep`                                              | 标准/报告类型标签（证据链）                                 |
| `.dot`（+ `.green` `.yellow` `.red` `.gray`）                        | 状态点                                                      |

### 按钮

| 类                                               | 说明                                                                                                        |
| ------------------------------------------------ | ----------------------------------------------------------------------------------------------------------- |
| `.btn-primary`                                   | 主按钮：`var(--accent)`（hover `var(--accent-hover)`），高 32px，圆角 8px（顶栏「导出 PDF」、侧滑面板底部） |
| `.act-btn`（+ `.primary` `.danger` `.disabled`） | 卡片内小操作按钮：12px，hover 浅底                                                                          |
| `.fbtn`（+ `.on`）                               | 筛选胶囊按钮                                                                                                |
| `.hdr-ghost`                                     | 顶栏幽灵按钮（深色底）                                                                                      |
| shadcn `<Button>`                                | 对话框 / 通用按钮（default / outline / ghost）                                                              |

### 控件

| 类                      | 说明                                               |
| ----------------------- | -------------------------------------------------- |
| `.seg`（+ `.seg-item`） | 顶栏深色分段控件（选中 = 蓝色填充）                |
| `.seg-light`            | 浅色分段控件（侧滑面板 / 对话框，选中 = 白底蓝字） |

### 对话框与表单

| 类                                                 | 说明                                                                                                                 |
| -------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `.alert`（+ `.red` `.green` `.amber`）             | 告警横幅：红 = 失败、绿 = 成功、黄 = 警告                                                                            |
| `.field-label`                                     | 表单字段标签（12px 次要色）                                                                                          |
| `.field-input`                                     | 表单输入框（13px，focus = 主色边框 + 浅蓝光晕）                                                                      |
| `.file-pick`（+ `.fp-btn` `.fp-name` `.disabled`） | 文件选择（导入对话框：隐藏原生 input，主色按钮 + 文件名，规格同 `.field-input`）                                     |
| `.list-box`（+ `.row` `.meta`）                    | 列表盒（导入对话框：文件预检 / 标准选择，max-h 160px 滚动）                                                          |
| `.stage-list`（+ `.row`）                          | 流水线阶段进度列表（浅灰底，max-h 224px 滚动）                                                                       |
| `.pick`（+ `.on`）                                 | 内联选择切换（覆盖 / 跳过，选中 = 主色加粗）                                                                         |
| `.split-divider`                                   | 分栏可拖拽分隔条（原文对照弹窗左右栏之间，5px，hover = 主色；拖拽时 `body.split-dragging` 全局 col-resize + 禁选中） |

### 弹框外壳（全局规范，由 `components/ui/dialog.jsx` 承载）

| 类                         | 说明                                                                                                                                                                          |
| -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `.dlg-overlay`             | 遮罩：`bg-black/20`，z-50（与侧滑面板一致）                                                                                                                                   |
| `.dlg`                     | 面板：白底 + 1px 边框 + 12px 圆角 + 阴影；默认宽 512px，`.w-md` = 448px，`.w-lg` = 672px，`.w-xl` = 768px，`.w-2xl` = 1080px（原文对照类宽版）；内边距 18/20px，区块间距 12px |
| `.dlg-h`                   | 头部：`.icon-tile`（标准 = blue / 报告 = amber / 通用 = accent）+ 标题 + 提示                                                                                                 |
| `.dlg-title` / `.dlg-desc` | 标题 14px 加粗 / 提示 11.5px 次要色                                                                                                                                           |
| `.dlg-close`               | 右上角关闭按钮：28px 圆角 8px，规格同 `.side-close`                                                                                                                           |
| `.dlg-f`                   | 底部操作条：浅底 + 顶部分隔线，通栏，操作右对齐                                                                                                                               |
| `.dlg-resize-handle`       | 窗口右下角 resize 手柄（原文对照弹窗，`hooks/useDialogResize`；斜线纹理，hover 加深；拖拽时 `body.dlg-resizing` 全局 nwse-resize + 禁选中）                                   |

### 打印版式（PDF 导出）

| 类                                                       | 说明                                                                                                      |
| -------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| `#print-root`                                            | 屏幕外打印容器：宽 794px（A4@96dpi）、`absolute left:-9999px`，仅会话激活时渲染；PDF 导出对该容器逐页截图 |
| `.pr-head` / `.pr-meta`                                  | 报告头（标题 + 副题 + 元信息表）                                                                          |
| `.pr-banner`（+ `.pending`）                             | 整体结论横幅（pending = 流水线未完成）                                                                    |
| `.pr-stats` / `.pr-stat`（+ `.red` `.yellow` `.green`）  | 关键指标行（5 卡）                                                                                        |
| `.pr-logic` / `.pr-lchip`（+ `.ok` `.warn` `.bad`）      | 报告内部逻辑自洽                                                                                          |
| `.pr-sec`                                                | 章节标题（左侧强调条，页首标记）                                                                          |
| `.pr-sec-body`                                           | 章节正文（左右 34px 边距）                                                                                |
| `.pr-std-head`                                           | 标准分组头（标准号 + 性质 + 来源 + 条款数）                                                               |
| `.pr-table`                                              | 打印表格（行带 `data-pb-avoid` 不跨页切断；红/黄行浅底）                                                  |
| `.pr-status`                                             | 状态 = 色点 + 文字标签                                                                                    |
| `.pr-check`（+ `.pass` `.warn` `.fail`）                 | 报告→标准校验结果行                                                                                       |
| `.pr-unmatched` / `.pr-un-row`                           | 未匹配项块                                                                                                |
| `.pr-chip` / `.pr-muted` / `.pr-foot`                    | 胶囊 / 次要文字 / 文档尾                                                                                  |
| `.w-idx` `.w-clause` `.w-req` `.w-st` `.w-loc` `.w-item` | 打印表格列宽                                                                                              |

## 4. 使用规则

1. **新组件先复用**：写新样式前先查本文件共享类
2. **JSX 不硬编码**：颜色用令牌或共享类；Tailwind 任意值仅用于一次性布局
3. **状态色只表语义**：绿 = 通过、黄 = 临界、红 = 失败/破坏性、灰 = 中性，不用于装饰
4. **图标尺寸**：12 行内操作 / 13–14 按钮 / 15–16 标题图标块 / 28 空状态
5. **侧滑面板规格**：宽 440px（数据资料库用 `.wide` 宽版：默认 34vw、保底 640px），遮罩 `bg-black/20`（z-40），面板 z-50
6. **对话框**：统一 shadcn `Dialog`（全局规范 `.dlg*`）：头部 = `.icon-tile`（标准 = blue / 报告 = amber / 通用 = accent）+ 标题 + 提示；底部操作条浅底、操作右对齐；禁止自绘遮罩 / 面板
7. **类型色**：标准 = 浅蓝（`.icon-tile.blue` / `.tag.std`），报告 = 浅黄（`.icon-tile.amber` / `.tag.rep`），全应用一致

## 5. 组件清单

| 组件                                                                                                      | 文件                                                          | 使用的规范类                                                                                                                                                                                                                                                                                                               |
| --------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 顶栏                                                                                                      | `components/Header.jsx`                                       | `.seg` `.hdr-ghost` `.btn-primary`                                                                                                                                                                                                                                                                                         |
| 摘要带                                                                                                    | `components/SummaryBand.jsx`                                  | `.banner` `.card` `.lchip`                                                                                                                                                                                                                                                                                                 |
| 标准侧                                                                                                    | ~~`components/StandardPanel.jsx`~~ 〔WP-08 退役：生产零调用〕 | `.std-collapse` `.clause-row` `.badge`                                                                                                                                                                                                                                                                                     |
| 红绿灯矩阵                                                                                                | `components/MatrixSection.jsx`                                | `table.matrix` `.light`                                                                                                                                                                                                                                                                                                    |
| 报告侧                                                                                                    | ~~`components/ReportPanel.jsx`~~ 〔WP-08 退役：生产零调用〕   | `.item-card` `.chip`                                                                                                                                                                                                                                                                                                       |
| 证据链抽屉                                                                                                | `components/TraceDrawer.jsx`                                  | `.trace-grid` `.ev-card` `.excerpt`                                                                                                                                                                                                                                                                                        |
| 打印版式（PDF 导出）                                                                                      | `components/PrintReport.jsx`                                  | `.pr-*`（见 §3「打印版式」）                                                                                                                                                                                                                                                                                               |
| 数据资料库                                                                                                | `components/DataLibraryPanel.jsx`                             | `.side-panel.wide` `.list-card` `.seg-light` `.icon-tile` `.chip` `.act-btn` `.btn-primary`                                                                                                                                                                                                                                |
| 标准详情（原文对照：左 PDF / 右条款，可拖拽分栏 + 窗口 resize）                                           | `components/StandardDetailDialog.jsx`                         | `.dlg.w-2xl` `.cmp-row`（`.sel` 选中 / `.on-page` 当前页）`.split-divider` `.dlg-resize-handle` `.chip` `.field-input` `.act-btn`；分栏 `hooks/useSplit`、窗口 `hooks/useDialogResize`                                                                                                                                     |
| 报告详情（原文对照：左 PDF / 右检测项，可拖拽分栏 + 窗口 resize）                                         | `components/ReportDetailDialog.jsx`                           | `.dlg.w-2xl` `.cmp-row`（`.sel` 选中 / `.on-page` 当前页）`.split-divider` `.dlg-resize-handle` `.chip`（头部「声明标准 N/M 在库」chip 可点击 → 嵌套 `.dlg.w-md` 穿透弹框，内容 = `DeclaredStandardsCheck`）`.field-input` `.act-btn` `.mtable`（展开详情实测值表格）；分栏 `hooks/useSplit`、窗口 `hooks/useDialogResize` |
| 会话历史                                                                                                  | `components/SessionHistoryPanel.jsx`                          | `.side-panel` `.list-card` `.icon-tile` `.act-btn`                                                                                                                                                                                                                                                                         |
| 弹框外壳                                                                                                  | `components/ui/dialog.jsx`                                    | `.dlg` `.dlg-h` `.dlg-f` `.dlg-close`（全局规范）                                                                                                                                                                                                                                                                          |
| 标准导入                                                                                                  | `components/StandardImportDialog.jsx`                         | `.alert` `.field-label` `.file-pick` `.list-box` `.pick` `.chip`                                                                                                                                                                                                                                                           |
| 报告导入                                                                                                  | `components/ReportImportDialog.jsx`                           | `.alert` `.field-label` `.file-pick` `.chip`                                                                                                                                                                                                                                                                               |
| 对齐步骤                                                                                                  | `components/import/AlignStep.jsx`                             | `.alert` `.field-label` `.list-box`；Phase 1 声明标准就位检查 = `DeclaredStandardsCheck`                                                                                                                                                                                                                                   |
| 声明标准就位检查（统一展示：对齐 Phase 1 / 报告详情 chip 穿透弹框同源；✓ 在库 / ⚠ 缺失 + 「去导入标准」） | `components/DeclaredStandardsCheck.jsx`                       | `.field-label` `.chip` `.act-btn`                                                                                                                                                                                                                                                                                          |
| 流水线阶段                                                                                                | `components/import/ImportStages.jsx`                          | `.stage-list`                                                                                                                                                                                                                                                                                                              |
| LLM 设置                                                                                                  | `components/SettingsDialog.jsx`                               | `.field-label` `.field-input`                                                                                                                                                                                                                                                                                              |
| 发起对齐                                                                                                  | `components/import/AlignDialog.jsx`                           | `.field-label` `.list-box`（经 AlignStep）                                                                                                                                                                                                                                                                                 |
| 领域建议（领域是相对抽象的分类概念，行业只是其中一种；与本体正交）                                        | `components/DomainSuggestionDialog.jsx`                       | `.list-card` `.field-input` `.dlg`                                                                                                                                                                                                                                                                                         |
| 领域标注（标准↔领域绑定）                                                                                 | `components/DomainAssignDialog.jsx`                           | `.field-label` `.field-input` `.dlg`                                                                                                                                                                                                                                                                                       |
| 领域管理（全局领域库）                                                                                    | `components/DomainManageDialog.jsx`                           | `.chip` `.field-label` `.field-input` `.act-btn` `.dlg`                                                                                                                                                                                                                                                                    |
