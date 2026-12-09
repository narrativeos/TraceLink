// ============================================================================
// 本体标引注册（DB 写入）：规划交给 Rust plan_scope_ontology，本层只做序列化与落库
// ----------------------------------------------------------------------------
// 「这份 scope 该建哪些概念、挂什么父、属性怎么挂、关系两端怎么解析」全仓只有一份实现：
// src-tauri/src/import/scope.rs::plan_ontology（语义契约 tests/fixtures/plan_ontology.json）。
// 此前本文件自带一份 JS 规划器，与 Rust 那份在 11 处行为上分叉：同一份报告经 UI 保存
// 与经导入管线落库会得到两种形状（重复概念、条目多一条无属性约束行、属性名未 trim…）。
// 写入侧保留 upsert_ontology_concepts / save_report_ontology / save_concept_relations
// 这三条命令，因为它们带 M4 P1 的版本号与溯源；统一到 Rust 一次写库会把导入管线里
// 绕过版本管理的手写 INSERT 变成 UI 路径（已交接 WP-11）。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/persistence/sessionRepo.js

import { db, isTauri } from "../persistence/db.js";

// IPC 边界：Rust 规划器对新概念给 aliases 数组、对复用概念原样回写库里的 JSON 字符串，
// 而 OntologyConcept.aliases 是 Option<String>；此处把两种形状统一成字符串。
export function toDbConcepts(list) {
  return (list || []).map((c) => ({
    ...c,
    aliases: Array.isArray(c.aliases) ? JSON.stringify(c.aliases) : c.aliases || "[]",
  }));
}

// 只规划 + upsert 概念/属性，返回规划结果供调用方写各自的标引表
async function planAndUpsert(scope) {
  const plan = await db.planScopeOntology(scope);
  if (!plan) return null;
  if (plan.toUpsert.length) await db.upsertOntologyConcepts(toDbConcepts(plan.toUpsert));
  if (plan.properties.length) await db.upsertOntologyProperties(plan.properties);
  return plan;
}

// DB 操作：注册报告本体标引（写入 report_ontology + 横向关系）
export async function registerReportOntology(reportId, scope) {
  if (!isTauri) return null;
  const plan = await planAndUpsert(scope);
  if (!plan) return null;
  if (plan.entries.length) await db.saveReportOntology(reportId, plan.entries);
  // M4 P1 对称性度量：标记领域侧 sourceSide=report（报告侧贡献的关系）
  if (plan.relations?.length)
    await db.saveConceptRelations(plan.relations.map((r) => ({ ...r, sourceSide: "report" })));
  return plan.entries;
}

// 注：标准侧标引已完全后端化（P2 + WP-08）——rerun_standard_ontology 复用导入管线执行；
// 本文件只保留报告保存这一条前端路径。
// scope/标准级本体补全由 maintenance worker 复用导入管线（src-tauri/src/import/maintenance.rs）。
