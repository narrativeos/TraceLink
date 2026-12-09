// ============================================================================
// 本体图谱布局 + 邻域计算（纯函数，零 React / 零 DB，可单测）
// ----------------------------------------------------------------------------
// 供 OntologyGraphDialog（本体图谱可视化）使用：
//   - layoutConceptGraph：确定性分层布局（深度→列，DFS 序→行），子树行区间
//     连续、无物理模拟、可复现（同数据同位置）
//   - egoNetworkIds：聚焦模式可见集（自身 + 祖先 + 后代 + 一跳横向关系）
//   - neighborIds：悬停高亮集（自身 + 树父子 + 一跳横向关系）
// 数据形状（与本体管理弹窗同源）：
//   concepts:  [{id, name, parentId, kind, ...}]
//   relations: [{fromConceptId, toConceptId, relation, ...}]
// ============================================================================

// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/OntologyGraphDialog.jsx

export const COL_W = 150;
export const ROW_H = 34;
export const NODE_W = 110;
export const NODE_H = 26;

const MAX_HOP = 10000; // 环防护：概念树深度上限（远超真实数据）

function buildChildren(concepts) {
  const byId = new Set(concepts.map((c) => c.id));
  const children = new Map();
  for (const c of concepts) {
    if (c.parentId && byId.has(c.parentId)) {
      if (!children.has(c.parentId)) children.set(c.parentId, []);
      children.get(c.parentId).push(c.id);
    }
  }
  return { byId, children };
}

/**
 * 分层布局：返回 Map<id, {x, y, depth}>（节点左上角坐标）。
 * 列 = 树深度；行 = 从根出发的迭代 DFS 访问序（子树占连续行区间，视觉聚簇）。
 * 环上不可达的孤儿节点追加在末尾（不丢节点）。
 */
export function layoutConceptGraph(concepts) {
  const byId = new Map(concepts.map((c) => [c.id, c]));
  const { children } = buildChildren(concepts);
  const depthMemo = new Map();
  const depthOf = (id) => {
    if (depthMemo.has(id)) return depthMemo.get(id);
    let d = 0;
    let cur = byId.get(id);
    let guard = 0;
    while (cur && cur.parentId && byId.has(cur.parentId) && guard++ < MAX_HOP) {
      d += 1;
      cur = byId.get(cur.parentId);
    }
    depthMemo.set(id, d);
    return d;
  };
  const pos = new Map();
  let row = 0;
  const roots = concepts.filter((c) => !c.parentId || !byId.has(c.parentId));
  for (const r of roots) {
    const stack = [r.id];
    while (stack.length) {
      const id = stack.pop();
      if (pos.has(id)) continue;
      pos.set(id, { x: depthOf(id) * COL_W, y: row++ * ROW_H, depth: depthOf(id) });
      const kids = children.get(id) || [];
      for (let i = kids.length - 1; i >= 0; i--) stack.push(kids[i]);
    }
  }
  for (const c of concepts) {
    if (!pos.has(c.id)) {
      pos.set(c.id, { x: depthOf(c.id) * COL_W, y: row++ * ROW_H, depth: depthOf(c.id) });
    }
  }
  return pos;
}

/** 聚焦模式可见集：自身 + 全部祖先 + 全部后代 + 一跳横向关系端点 */
export function egoNetworkIds(concepts, relations, focusId) {
  const byId = new Map(concepts.map((c) => [c.id, c]));
  if (!byId.has(focusId)) return new Set();
  const { children } = buildChildren(concepts);
  const ids = new Set([focusId]);
  // 祖先链
  let cur = byId.get(focusId);
  let guard = 0;
  while (cur && cur.parentId && byId.has(cur.parentId) && guard++ < MAX_HOP) {
    ids.add(cur.parentId);
    cur = byId.get(cur.parentId);
  }
  // 后代（BFS）
  const queue = [focusId];
  while (queue.length) {
    const id = queue.shift();
    for (const ch of children.get(id) || []) {
      if (!ids.has(ch)) {
        ids.add(ch);
        queue.push(ch);
      }
    }
  }
  // 一跳横向关系
  for (const r of relations) {
    if (r.fromConceptId === focusId) ids.add(r.toConceptId);
    else if (r.toConceptId === focusId) ids.add(r.fromConceptId);
  }
  return ids;
}

/** 悬停高亮集：自身 + 树父/子 + 一跳横向关系端点 */
export function neighborIds(concepts, relations, id) {
  const byId = new Map(concepts.map((c) => [c.id, c]));
  const s = new Set([id]);
  const c = byId.get(id);
  if (c && c.parentId && byId.has(c.parentId)) s.add(c.parentId);
  for (const x of concepts) if (x.parentId === id) s.add(x.id);
  for (const r of relations) {
    if (r.fromConceptId === id) s.add(r.toConceptId);
    else if (r.toConceptId === id) s.add(r.fromConceptId);
  }
  return s;
}
