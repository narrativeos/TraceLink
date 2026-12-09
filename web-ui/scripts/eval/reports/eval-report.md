# 匹配质量评测报告（预筛召回）

生成时间：2026-09-27T01:49:58.077Z
黄金用例：23 个（含映射标注 3 个），映射对 7 条

## 核心指标

| 指标 | 值 |
|------|----|
| 强召回率（总体） | 100.0%（7/7） |
| 强召回率（mandatory） | 100.0%（7/7） |
| 分路径召回 · concept_matched | 0.0%（本评测未启用，见 header 说明） |
| 分路径召回 · keyword | 57.1% |
| 分路径召回 · vector | 0.0%（本评测未启用向量路） |
| 分路径召回 · concept | 71.4% |
| fallback 率（无信号） | 0.0% |
| 漏召回率（miss） | 0.0% |

> **强召回** = 真候选被 concept_matched/keyword/vector/concept 任一路召回（非 fallback）。这是 P1–P6 直接作用的层。
> **fallback** = 四路皆空、回退全量候选（真候选在候选集但无定向信号，依赖 LLM 全量搜索）。
> **miss** = 真候选未进候选集（预筛漏召回，最严重，必检项漏配的主因）。
> 分路径召回可重叠（一条映射可被多路召回），合计可 > 100%。

## 与上次运行 diff（回归对比）

- 强召回率（总体）：＝ 0
- 强召回率（mandatory）：＝ 0
- concept_matched 路径召回：＝ 0
- concept 路径召回：＝ 0
- keyword 路径召回：＝ 0
- 规模增长：概念 0 · 关系边 0 · 引用边 0 · 向量 0

## 数据规模（架构决策观测）

| 指标 | 当前值 | 阈值 | 状态 |
|------|--------|------|------|
| 概念 ontology_concepts | 1,041 | 50,000 | ✅ |
| 概念关系边 concept_relations | 0 | 100,000 | ✅ |
| 复核沉淀边 review_concept_links | 0 | — | ✅ |
| 条款引用边 clause_relations | 20 | 100,000 | ✅ |
| 条款 clauses（可测） | 835（390） | — | ✅ |
| 检测项 report_items | 0 | — | ✅ |
| 向量 embeddings·concept | 866 | 10,000 | ✅ |
| 向量 embeddings·clause | 60 | 10,000 | ✅ |

> 阈值语义：概念/关系边/引用边走「全量加载 + 内存遍历」模型，越过需重新评估存储方案；
> 向量越过触发 sqlite-vec 决策（REMEDIATION_PLAN #29 / F1，暴力余弦 O(N)/查询）。
> DB：`/Users/futuremeng/Library/Application Support/com.narrativeos.tracelink/tracelink.db`

## 假阴性明细（miss：真候选未进候选集）

✅ 无 miss（所有真候选均被路径召回或 fallback 覆盖）

## 逐条明细

| 用例 | 条款 | 检测项 | 类型 | 结果 | 路径 |
|------|------|--------|------|------|------|
| case-keyword-only | 1.1 | j1 | mandatory | ✅ strong | keyword |
| case-keyword-only | 1.2 | j2 | mandatory | ✅ strong | keyword |
| case-semantic-alias | 3.1 | s1 | mandatory | ✅ strong | concept |
| case-semantic-alias | 3.2 | s2 | mandatory | ✅ strong | concept |
| case-transformer-gb50150 | 15.0.2 | i3 | mandatory | ✅ strong | concept |
| case-transformer-gb50150 | 15.0.4 | i1 | mandatory | ✅ strong | keyword,concept |
| case-transformer-gb50150 | 15.0.16 | i2 | mandatory | ✅ strong | keyword,concept |
