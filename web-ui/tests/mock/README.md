# B 层：完整匹配阶段 headless 实测

对**真实 GB50150 + 洛口主变报告 + 真实 Ollama LLM** 跑 pipeline Phase 3（章节门控 → 过滤 → runMatching → 引用链），
验证层级匹配引擎在真实数据 + 真实 LLM 下的端到端效果。

## 前置
1. 真实 DB 已迁移到 v15（层级表存在）：
   `TRACELINK_DB="$HOME/.TraceLink/tracelink.db" cargo test --manifest-path src-tauri/Cargo.toml migrate_real_db -- --nocapture`
2. 已填充层级数据：`sqlite3 "$DB" < tests/fixtures/hier-data-gb50150.sql`
3. Ollama 在线（`http://127.0.0.1:11434`，模型 qwen3.5:9b）

## 运行
```bash
# 聚焦第 8 章有概念标引的 6 条条款（最快，~4 分钟，LLM 串行）
ONLY_CH8=1 CONCEPT_ONLY=1 npx vite-node --config tests/mock/vite.config.mjs tests/mock/run-matching-phase.mjs

# 第 8 章全部 17 条基础条款（~22 分钟，LLM 串行；自动排除空内容的 "-2" TOC 损坏重复项）
ONLY_CH8=1 npx vite-node --config tests/mock/vite.config.mjs tests/mock/run-matching-phase.mjs

# 全量（573 条款，很慢，不推荐）
npx vite-node --config tests/mock/vite.config.mjs tests/mock/run-matching-phase.mjs
```

## 原理
- `vite-node` 解析 `../persistence` 目录导入（→ index.js）
- `vite.config.mjs` 把 `@tauri-apps/api/core` 别名到 `tauri-invoke-mock.js`（读真实 DB）
- `setup-window.js` 设 `window.__TAURI_INTERNALS__` 使 `isTauri=true`
- LLM / embedding 走真实 Ollama（client.js / embeddings.js 直接 HTTP，不经 db）
- 向量检索 mock 返回空（报告4 无向量，避免报告2 陈旧向量噪声）→ 匹配走关键词+概念两路

## 全第 8 章 17 条结果（ONLY_CH8=1，~22 分钟）
- 章节门控：排除 6 章（10/11/12/13/17/4），过滤 187 条排除章条款，放行第 8 章 17 条基础条款
- LLM 映射 17 条（全 high）：
  - 8.0.4→RI-001（直流电阻）、8.0.5/0.6→RI-002（变比/接线组别）、8.0.7→RI-012（铁心绝缘）
  - **8.0.10→RI-003~006（绝缘电阻，4 项全中）**、8.0.11→RI-007/008（介损/电容）
  - 8.0.13→RI-009/010（交流耐压）、8.0.14→RI-011（长时感应耐压）
  - 8.0.1→RI-001/009/010/011（概述条款，列全部试验项，映射偏宽但可接受）
- 未匹配 5 条（**均为真缺失**，报告确实没做）：8.0.2（概述）、8.0.3（绝缘油）、
  8.0.15（冲击合闸）、8.0.16（相位）、8.0.17（噪声）

## 关键发现与修复
### 1. 8.0.10 假阴性是 LLM 非确定性（非稳定失败）
- CONCEPT_ONLY 跑（6 条）时 8.0.10 判"必检项缺失"；全第 8 章跑（17 条）时 8.0.10→RI-003~006 全中。
- 根因：qwen3.5:9b 对"高压对低压及地"这类极简检测项名判断不稳定。概念标引（c-绝缘电阻测量）
  让 LLM **能**匹配，但不 100% 稳定。进一步改善需更强模型或检测项名富化（补"绝缘电阻"语义）。

### 2. 子部件条款适用性 bug（已修复，重要）
- **现象**：8.0.8（非纯瓷套管）、8.0.9（有载调压切换装置）在 prefilter 被 `isApplicable` 跳过
  （原因"不适用：通用"），根本没进入匹配——尽管报告有套管项 RI-013~020、调压项 RI-021~036。
- **根因**：子部件条款的 `applies_to` 是子部件（`["非纯瓷套管"]`/`["有载调压切换装置"]`），
  在 `mergeAppliesTo` 里**覆盖**章级整机范围（`["变压器"]`）。报告 subject 是整机
  （`["油浸式变压器","主变压器"]`→归一"变压器"），与子部件字面不匹配 → 跳过。
  （对比 8.0.4 `["电力变压器"]`→归一"变压器"，能匹配，故未被跳过。）
- **修复**（`matchingGraph.js` prefilter 的 `effectiveMeta`）：把章级范围 **union** 进条款
  `applies_to`（只增不减，保召回；假阳性由匹配 LLM 过滤）。修复后 8.0.8（concept=2）、
  8.0.9（concept=1）带着概念候选进入匹配。21 个测试文件全过，无回归。

### 3. 8.0.13→RI-011 误配已消除
- 全第 8 章跑时 RI-011（长时感应耐压）正确归 8.0.14，不再误配 8.0.13（交流耐压）。
