// ============================================================================
// 条款号自然序 + 矩阵行排序
// ----------------------------------------------------------------------------
// 条款号格式（实测自标准库）：
//   前置部分：A-01（合成 ID，按序号）、附录（无字母，封面等）
//   正文：1 / 1.0.1 / 8.0.4（点分数字，自然序：8.0.4 < 8.0.15）
//         重复条款带 -N 去重后缀（1-2、10.0.6-2），排在同号条款之后
//   附录：附录A（附录头）、A.4.1（附录 A 子条款，按字母 → 数字）
// 排序规则：前置部分 → 正文 → 附录 → 其他（字符串序兜底）
// ============================================================================

// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/AlignmentWorkspace.jsx, src/components/PrintReportSections.jsx, src/components/StandardClausesTab.jsx, src/components/StandardDetailDialog.jsx, src/data/annotation.js, src/utils/checkpointRules.js

function parseClauseId(id) {
  const s = String(id || "").trim();
  let m;
  // 前置部分：A-01（合成 ID）；「附录」无字母（封面等，排最前）
  if ((m = s.match(/^A-(\d+)$/))) return { group: 0, base: [Number(m[1])], suffix: 0 };
  if (s === "附录") return { group: 0, base: [0], suffix: 0 };
  // 正文：纯数字点分，可带 -N 去重后缀
  if ((m = s.match(/^(\d+(?:\.\d+)*)(?:-(\d+))?$/)))
    return { group: 1, base: m[1].split(".").map(Number), suffix: m[2] ? Number(m[2]) : 0 };
  // 附录：附录A（头）/ A.4.1（子条款）
  if ((m = s.match(/^附录([A-Z])$/))) return { group: 2, letter: m[1], base: [], suffix: 0 };
  if ((m = s.match(/^([A-Z])\.(\d+(?:\.\d+)*)(?:-(\d+))?$/)))
    return {
      group: 2,
      letter: m[1],
      base: m[2].split(".").map(Number),
      suffix: m[3] ? Number(m[3]) : 0,
    };
  // 其他格式：字符串序兜底
  return { group: 3, str: s };
}

// 点分数组逐段数值比较（缺段按 0）
function cmpBase(a, b) {
  const n = Math.max(a.length, b.length);
  for (let i = 0; i < n; i++) {
    const x = a[i] || 0;
    const y = b[i] || 0;
    if (x !== y) return x - y;
  }
  return 0;
}

// 条款号自然序比较器（Array.sort 用）
export function compareClauseIds(a, b) {
  const pa = parseClauseId(a);
  const pb = parseClauseId(b);
  if (pa.group !== pb.group) return pa.group - pb.group;
  if (pa.group === 3) return pa.str.localeCompare(pb.str, "zh");
  if (pa.group === 2 && pa.letter !== pb.letter) return pa.letter < pb.letter ? -1 : 1;
  const d = cmpBase(pa.base, pb.base);
  if (d) return d;
  return (pa.suffix || 0) - (pb.suffix || 0);
}

// 从矩阵行 item 字段提取条款号（item 形如「项目名称 (条款号)」）
export function extractClauseId(item) {
  const m = String(item || "").match(/\(([^)]+)\)\s*$/);
  return m ? m[1] : "";
}

// 矩阵行排序：按标准顺序（standards 数组序）→ 条款号自然序
// 稳定排序：同键保持原相对顺序（Array.prototype.sort 在 ES2019+ 保证稳定）
export function sortMatrixRows(rows, standards) {
  const stdIndex = new Map();
  (standards || []).forEach((s, i) => stdIndex.set(s.standard_no, i));
  return [...rows].sort((a, b) => {
    const ia = stdIndex.has(a.standard) ? stdIndex.get(a.standard) : Infinity;
    const ib = stdIndex.has(b.standard) ? stdIndex.get(b.standard) : Infinity;
    if (ia !== ib) return ia - ib;
    return compareClauseIds(extractClauseId(a.item), extractClauseId(b.item));
  });
}

// ============================================================================
// 从 clause_id 反推 chapter_id
// ----------------------------------------------------------------------------
// 存储的 chapter_id 可能因 TOC 多位数章号解析损坏（实测：「10 互感器」→「1-2」，
// 且「1-2」同时碰撞到「1 总则」）。clause_id 本身可靠（10.0.1 / 1.0.1 多位数完整），
// 故以 clause_id 为唯一事实来源反推章号，彻底绕开损坏的存储值（无需重导入）。
//   "10.0.1"→"10"  "1.0.1"→"1"  "11"→"11"  "8.0.16-2"→"8"  "A-01"/"A.4.1"→null
// ============================================================================
export function deriveChapterId(clauseId) {
  const base = String(clauseId || "")
    .trim()
    .replace(/-\d+$/, ""); // 去重号后缀（与 Rust derive_chapter_id 一致）
  const m = base.match(/^(\d+)(?:\.\d+)*$/);
  return m ? m[1] : null;
}
