// ============================================================================
// 本体纯函数（UI/契约辅助）
// ----------------------------------------------------------------------------
// 概念打分/候选/属性匹配等「召回逻辑」已统一收敛到 Rust（单一事实来源）：
//   - 概念索引/树/匹配：src-tauri/src/alignment/ontology_index.rs
//   - 概念中介候选/评分：src-tauri/src/alignment/candidates/concepts.rs
//   - 属性匹配：src-tauri/src/alignment/ontology_match.rs
// 前端不再克隆这些逻辑（WP-1「Rust 单一实现」）。本文件只保留两个 UI/契约辅助：
//   - getDescendants：OntologyManageDialog 展示概念后代（删除/合并前的影响提示）
//   - normalizeConceptKey：跨语言契约测试（tests/test-plan-ontology-contract.mjs）
//     用它校验前端归一口径与 Rust normalize_concept_key 逐字符一致
// ============================================================================

// 归一化 key：去空白/标点，用于概念名/别名比较（"主 变" → "主变"）
// 与 Rust alignment/ontology_index.rs::normalize_concept_key 逐字符一致（契约测试守护）
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/hooks/useOntologyManage.js

export function normalizeConceptKey(name) {
  return String(name || "")
    .replace(/[\s\u00A0·\-_—~～()（）]/g, "")
    .toLowerCase();
}

// 所有后代 id（含自身）；index 需含 children: Map<parentId, [childId]>
export function getDescendants(index, conceptId) {
  const out = new Set([conceptId]);
  const stack = [conceptId];
  while (stack.length) {
    const id = stack.pop();
    for (const child of index.children.get(id) || []) {
      if (!out.has(child)) {
        out.add(child);
        stack.push(child);
      }
    }
  }
  return out;
}
