// ============================================================================
// 本体图谱布局/邻域纯函数单测（src/ontology/graphLayout.js）
// 覆盖：分层布局（深度→列 / DFS 子树连续 / 环孤儿不丢）、ego 网络、悬停邻域
// ============================================================================
import {
  layoutConceptGraph,
  egoNetworkIds,
  neighborIds,
  COL_W,
  ROW_H,
} from "../src/ontology/graphLayout.js";

let pass = 0,
  fail = 0;
function t(name, cond) {
  if (cond) pass++;
  else {
    fail++;
    console.log("  ✗ FAIL:", name);
  }
}

// 树：电力 ← 变压器 ← 油浸式；电力 ← 断路器；绕组（无父）
const concepts = [
  { id: "c-power", name: "电力", parentId: null, kind: "system" },
  { id: "c-tf", name: "变压器", parentId: "c-power", kind: "equipment" },
  { id: "c-oil", name: "油浸式变压器", parentId: "c-tf", kind: "equipment" },
  { id: "c-breaker", name: "断路器", parentId: "c-power", kind: "equipment" },
  { id: "c-winding", name: "绕组", parentId: null, kind: "part" },
];
const relations = [
  { fromConceptId: "c-winding", toConceptId: "c-tf", relation: "part_of" },
  { fromConceptId: "c-oil", toConceptId: "c-breaker", relation: "related_to" },
];

console.log("== layoutConceptGraph ==");
const pos = layoutConceptGraph(concepts);
t(
  "全部节点有位置",
  concepts.every((c) => pos.has(c.id))
);
t("根在 0 列", pos.get("c-power").x === 0 && pos.get("c-winding").x === 0);
t("深度→列", pos.get("c-tf").x === COL_W && pos.get("c-oil").x === 2 * COL_W);
t("行不重叠", new Set([...pos.values()].map((p) => p.y)).size === concepts.length);
// DFS 子树连续：c-power 子树（power/tf/oil/breaker）占 4 个连续行
const rows = [...concepts].map((c) => pos.get(c.id).y).sort((a, b) => a - b);
const powerRow = pos.get("c-power").y;
const subtreeRows = [
  pos.get("c-power").y,
  pos.get("c-tf").y,
  pos.get("c-oil").y,
  pos.get("c-breaker").y,
].sort((a, b) => a - b);
t("子树行区间连续", (subtreeRows[3] - subtreeRows[0]) / ROW_H === 3);
t("根先于子", powerRow < pos.get("c-tf").y && pos.get("c-tf").y < pos.get("c-oil").y);
t(
  "行距 = ROW_H",
  rows.every((y, i) => y === i * ROW_H)
);

console.log("== 环 / 悬挂父 ==");
const cyclic = [
  { id: "a", name: "A", parentId: "b" },
  { id: "b", name: "B", parentId: "a" },
  { id: "c", name: "C", parentId: "ghost" }, // 父不存在 → 视为根
];
const posC = layoutConceptGraph(cyclic);
t("环不死循环且节点不丢", posC.size === 3);
t("悬挂父视为根（0 列）", posC.get("c").x === 0);

console.log("== egoNetworkIds ==");
const ego = egoNetworkIds(concepts, relations, "c-oil");
t("含自身+祖先", ego.has("c-oil") && ego.has("c-tf") && ego.has("c-power"));
t("含一跳横向关系端点", ego.has("c-breaker"));
t("不含无关根", !ego.has("c-winding"));
const egoTf = egoNetworkIds(concepts, relations, "c-tf");
t("父概念 ego 含全部后代", egoTf.has("c-oil") && egoTf.has("c-power"));
t("未知焦点 → 空集", egoNetworkIds(concepts, relations, "nope").size === 0);

console.log("== neighborIds ==");
const nb = neighborIds(concepts, relations, "c-tf");
t("含父/子/横向端点", nb.has("c-power") && nb.has("c-oil") && nb.has("c-winding"));
t("不含兄弟（仅一跳邻域）", !nb.has("c-breaker"));
const nbOil = neighborIds(concepts, relations, "c-oil");
t("横向关系双向可达", nbOil.has("c-breaker"));

console.log(`\nontology-graph: ${pass} passed, ${fail} failed`);
if (fail > 0) process.exit(1);
