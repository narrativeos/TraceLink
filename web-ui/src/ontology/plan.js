// ============================================================================
// 本体 id 派生（纯函数）：概念/属性 id 从 name 确定性派生（跨标准一致，天然去重）
// ----------------------------------------------------------------------------
// 本体标引规划本身只有 Rust 一份实现（src-tauri/src/import/scope.rs::plan_ontology）；
// 前端只在「本体管理」弹窗手工建概念/属性时派生 id，因此这里必须与 Rust 的 derive_id
// 逐字符一致 —— 口径由 tests/fixtures/plan_ontology.json 的 ids 段钉住（两侧同读）。
// 派生规则：非 [A-Za-z0-9一-龥] 的每个字符各变成一个 '-'（连续分隔符**不折叠**），
// 再剥掉首尾**所有** '-'，最后小写。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/hooks/useOntologyManage.js

function deriveId(prefix, name) {
  const s = String(name || "").replace(/[^A-Za-z0-9\u4e00-\u9fa5]/g, "-");
  return prefix + s.replace(/^-+/, "").replace(/-+$/, "").toLowerCase();
}

export function conceptId(name) {
  return deriveId("c-", name);
}

// 属性 id：从 name 确定性派生
export function propertyId(name) {
  return deriveId("p-", name);
}
