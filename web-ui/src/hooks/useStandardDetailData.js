// ============================================================================
// useStandardDetailData：标准详情对话框的数据加载与派生计算
// ----------------------------------------------------------------------------
// 从 StandardDetailDialog 抽离（P1 重构）：组件只负责渲染，数据逻辑集中于此。
// 错误隔离：每个 DB 命令独立兜底（失败只降级自身分片并 console.warn），
// 避免「一个命令失败 → 整体 catch → 全部本体数据被清空」。
// ============================================================================
import { useState, useEffect, useMemo } from "react";
import { db, isTauri } from "../persistence";
import { standardCoverage } from "../ontology/coverage";

const SLICE_NAMES = [
  "标准本体标引",
  "本体概念列表",
  "本体属性列表",
  "章节",
  "条款本体标引",
  "条款引用边",
  "检验模板",
];

export default function useStandardDetailData({ open, standard, otherStandards, refreshKey = 0 }) {
  const standardId = standard?.standard_id;
  const clauses = useMemo(() => standard?.clauses || [], [standard?.clauses]);

  // ---- 数据分片（本体标引 / 章节 / 检验模板 / 导入溯源 / 章节对比）----
  const [ontology, setOntology] = useState([]); // [{conceptId, propertyId, propertyValue}]
  const [ontologyNames, setOntologyNames] = useState({ concepts: {}, properties: {} });
  const [ontologyLoading, setOntologyLoading] = useState(false);
  const [checkTemplates, setCheckTemplates] = useState([]); // [{clauseId, checkType, limitText, specTemplate, source}]
  const [chapters, setChapters] = useState([]); // [{chapterId, title, scope, scopeSource, concepts}]
  const [clauseOnto, setClauseOnto] = useState([]); // [{clauseId, conceptName, propertyName, propertyValue, relation}]
  const [clauseRefs, setClauseRefs] = useState([]); // [{fromClauseId, toClauseId}]
  const [otherChapters, setOtherChapters] = useState({}); // { standardId: chapters[] }（章节对比用）
  const [importJobs, setImportJobs] = useState([]); // [{job_id, source_name, status, stage, stage_detail, total, done, error, created_at}]
  const [importJobsLoading, setImportJobsLoading] = useState(false);

  // ---- 打开时重置 + 加载本体标引 / 章节 / 检验模板 ----
  useEffect(() => {
    if (!open || !standardId) return;
    let cancelled = false;
    setOntology([]);
    setOntologyNames({ concepts: {}, properties: {} });
    setChapters([]);
    setClauseOnto([]);
    setClauseRefs([]);
    setCheckTemplates([]);
    if (isTauri) {
      setOntologyLoading(true);
      (async () => {
        try {
          const [entries, concepts, properties, chs, cOnto, cRefs, templates] = await Promise.all(
            [
              db.getStandardOntology(standardId),
              db.listOntologyConcepts(),
              db.listOntologyProperties(),
              db.getStandardChapters(standardId),
              db.getClauseOntology(standardId),
              db.getClauseRelations(standardId),
              db.getCheckTemplates(standardId, ""),
            ].map((p, i) =>
              p.catch((e) => {
                console.warn(
                  "[StandardDetail] 数据分片加载失败，该分片降级为空:",
                  SLICE_NAMES[i],
                  e
                );
                return [];
              })
            )
          );
          if (cancelled) return;
          const cm = {};
          (concepts || []).forEach((c) => {
            cm[c.id] = c;
          });
          const pm = {};
          (properties || []).forEach((p) => {
            pm[p.id] = p;
          });
          setOntology(entries || []);
          setOntologyNames({ concepts: cm, properties: pm });
          setChapters(chs || []);
          setClauseOnto(cOnto || []);
          setClauseRefs(cRefs || []);
          setCheckTemplates(templates || []);
        } catch (e) {
          // 理论上不可达（每分片已独立兜底）；保留为最后防线
          console.warn("[StandardDetail] 本体数据加载意外失败:", e);
        } finally {
          if (!cancelled) setOntologyLoading(false);
        }
      })();
    }
    return () => {
      cancelled = true;
    };
  }, [open, standardId, refreshKey]);

  // ---- 导入溯源（阶段 B3b）：加载该标准的导入任务（按 result_standard_id 过滤）----
  useEffect(() => {
    if (!open || !standardId || !isTauri) return;
    setImportJobsLoading(true);
    db.listImportJobs()
      .then((list) =>
        setImportJobs((list || []).filter((j) => j.result_standard_id === standardId))
      )
      .catch((e) => console.warn("[StandardDetail] 加载导入任务失败:", e))
      .finally(() => setImportJobsLoading(false));
  }, [open, standardId]);

  // ---- 章节对比：加载其他标准的章节（v18，最多 5 份）----
  useEffect(() => {
    if (!open || !isTauri || !(otherStandards || []).length) return;
    let cancelled = false;
    (async () => {
      const entries = await Promise.all(
        (otherStandards || []).slice(0, 5).map(async (s) => {
          try {
            const chs = await db.getStandardChapters(s.standard_id);
            return [s.standard_id, chs || []];
          } catch (e) {
            console.warn("[StandardDetail] 对比标准章节加载失败:", s.standard_no, e);
            return [s.standard_id, []];
          }
        })
      );
      if (!cancelled) setOtherChapters(Object.fromEntries(entries));
    })();
    return () => {
      cancelled = true;
    };
  }, [open, otherStandards]);

  // ---- 派生：条款级标引 / 引用边 按条款分组 ----
  const clauseOntoByClause = useMemo(() => {
    const m = {};
    for (const l of clauseOnto) (m[l.clauseId] ||= []).push(l);
    return m;
  }, [clauseOnto]);
  const refsByClause = useMemo(() => {
    const m = {};
    for (const r of clauseRefs) (m[r.fromClauseId] ||= []).push(r);
    return m;
  }, [clauseRefs]);

  // ---- 派生：本体标引按概念分组（标准级在前，条款级新概念在后）----
  const ontologyGroups = useMemo(() => {
    const m = new Map(); // conceptId -> { entries, clauseLinks }
    for (const e of ontology) {
      if (!m.has(e.conceptId)) m.set(e.conceptId, { entries: [], clauseLinks: [] });
      m.get(e.conceptId).entries.push(e);
    }
    for (const l of clauseOnto) {
      const cid = l.conceptId;
      if (!cid) continue;
      if (!m.has(cid)) m.set(cid, { entries: [], clauseLinks: [] });
      m.get(cid).clauseLinks.push(l);
    }
    return [...m.entries()].map(([cid, g]) => ({
      concept: ontologyNames.concepts[cid] || { id: cid, name: cid },
      entries: g.entries,
      clauseLinks: g.clauseLinks,
    }));
  }, [ontology, clauseOnto, ontologyNames]);

  // ---- 派生：本体覆盖度（P4）：标引率 + 未标引可测条款 + 未覆盖概念 ----
  const coverage = useMemo(
    () => standardCoverage({ clauses, clauseOnto, ontology }),
    [clauses, clauseOnto, ontology]
  );

  return {
    ontology,
    ontologyNames,
    ontologyLoading,
    checkTemplates,
    chapters,
    clauseOnto,
    clauseRefs,
    otherChapters,
    importJobs,
    importJobsLoading,
    clauseOntoByClause,
    refsByClause,
    ontologyGroups,
    coverage,
  };
}
