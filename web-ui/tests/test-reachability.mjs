// ============================================================================
// WP-08 前端可达性门禁（红线 R-I2：死代码只由真实 import 关系判定）
// ----------------------------------------------------------------------------
// 要钉住的问题（D1）：`src/` 下存在只被 `tests/` 引用、生产链路零调用方的模块，
// 而 CI 用数百条前端断言保护它们 —— 绿灯里有一块在测不再生效的代码。
//
// 本文件同时是 ①「一次性盘点脚本」和 ⑤「CI 常驻断言」：同一判断写两份就会漂移
// （WP-10 的教训），所以盘点结论由门禁算出，不另立手工清单。
//
// 判据：从生产入口出发，只沿**代码里的** import / 再导出 / 动态 import 边遍历。
//   生产入口 = index.html 声明的 <script src> + scripts/ 下的工具脚本
//   （评测与导出脚本是真实调用方；`tests/` 的引用**不算**，那正是 D1 的病灶。）
// 注释与字符串里的提及不构成调用方（文档与文件名不是证据）。
//
// 两道防假绿：
//   · 探针自证 —— 已知存活边必须被扫描器看见（含动态 import、`@/` 别名、目录导入），
//     否则「全部可达」式的假绿无法被发现；
//   · 门禁自证 —— 人造一个孤立文件必须被判为死代码，证明这条断言真的会红。
//
// 用法：node tests/test-reachability.mjs          # 断言
//       node tests/test-reachability.mjs --write  # 刷新 src/utils、src/ontology 的 AUTO-CALLERS 头
// ============================================================================
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve, extname, relative } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..");
const srcRoot = join(repoRoot, "src");
const scriptsRoot = join(repoRoot, "scripts");
const JS_EXT = [".js", ".jsx", ".mjs"];
const MARK = "AUTO-CALLERS";
const WRITE = process.argv.includes("--write");

let pass = 0,
  fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) {
    pass++;
  } else {
    fail++;
    console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}
function ttrue(name, cond, detail = "") {
  if (cond) pass++;
  else {
    fail++;
    console.error(`FAIL ${name}${detail ? ": " + detail : ""}`);
  }
}
const rel = (p) => (p ? relative(repoRoot, p).split("\\").join("/") : String(p));

// ---------------------------------------------------------------------------
// 纯函数层：说明符抽取 / 注释剔除 / 解析 / 建图 / 闭包
// ---------------------------------------------------------------------------
const SPEC_PATTERNS = [
  // import x from "s" | export {a} from "s" | export * from "s"
  /(?:^|[\s;}])(?:import|export)\b[^"'`;]*?\bfrom\s*["']([^"']+)["']/g,
  /(?:^|[\s;}\n])import\s*["']([^"']+)["']/g, // import "s"（副作用导入）
  /\bimport\s*\(\s*["']([^"']+)["']\s*\)/g, // import("s")（动态导入，含 await import）
];

function specsOf(text) {
  const out = [];
  for (const re of SPEC_PATTERNS) {
    re.lastIndex = 0;
    let m;
    while ((m = re.exec(text))) out.push(m[1]);
  }
  return out;
}

/**
 * 删注释、留字符串。唯一目的：注释里的 `import("./x.js")`（JSDoc 类型引用很常见）
 * 不得被当成生产调用方。
 */
function stripComments(src) {
  let out = "";
  let i = 0;
  const n = src.length;
  while (i < n) {
    const c = src[i];
    const d = i + 1 < n ? src[i + 1] : "";
    if (c === "/" && d === "*") {
      const end = src.indexOf("*/", i + 2);
      i = end < 0 ? n : end + 2;
      out += " ";
      continue;
    }
    if (c === "/" && d === "/") {
      const end = src.indexOf("\n", i);
      i = end < 0 ? n : end;
      continue;
    }
    if (c === '"' || c === "'" || c === "`") {
      let j = i + 1;
      while (j < n) {
        if (src[j] === "\\") {
          j += 2;
          continue;
        }
        if (src[j] === c) break;
        if (c === "`" && src[j] === "$" && src[j + 1] === "{") {
          j = matchBrace(src, j + 1); // 模板串插值：整段跳过
          continue;
        }
        j++;
      }
      out += src.slice(i, Math.min(j + 1, n));
      i = j + 1;
      continue;
    }
    out += c;
    i++;
  }
  return out;
}

function matchBrace(src, openIdx) {
  let depth = 0;
  for (let i = openIdx; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}" && --depth === 0) return i + 1;
  }
  return src.length;
}

/** 说明符 → 仓库内文件（以 files 为准，不查磁盘）；第三方包与未命中返回 null */
function resolveSpec(spec, fromFile, files) {
  if (!spec.startsWith(".") && !spec.startsWith("@/")) return null;
  const base = spec.startsWith("@/") ? join(srcRoot, spec.slice(2)) : resolve(dirname(fromFile), spec);
  const ext = extname(base);
  const candidates = ext ? [base] : JS_EXT.map((e) => base + e);
  for (const e of JS_EXT) candidates.push(join(base, "index" + e));
  return candidates.find((p) => files.has(p)) || null;
}

/** 建图：只认代码里的边；另记「只在注释里出现」的引用，供单独裁决 */
function buildGraph(files) {
  const edges = new Map();
  const inbound = new Map();
  const commentOnly = new Map();
  for (const [path, src] of files) {
    edges.set(path, []);
    for (const spec of specsOf(stripComments(src))) {
      const target = resolveSpec(spec, path, files);
      if (!target || target === path) continue;
      edges.get(path).push(target);
      if (!inbound.has(target)) inbound.set(target, []);
      inbound.get(target).push(path);
    }
  }
  for (const [path, src] of files) {
    for (const spec of specsOf(src)) {
      const target = resolveSpec(spec, path, files);
      if (!target || target === path || inbound.has(target)) continue;
      if (!commentOnly.has(target)) commentOnly.set(target, []);
      commentOnly.get(target).push(path);
    }
  }
  return { edges, inbound, commentOnly };
}

function closure(graph, roots) {
  const seen = new Set();
  const queue = [...roots];
  while (queue.length) {
    const cur = queue.pop();
    if (seen.has(cur)) continue;
    seen.add(cur);
    for (const to of graph.edges.get(cur) || []) if (!seen.has(to)) queue.push(to);
  }
  return seen;
}

// ---------------------------------------------------------------------------
// 真实仓库：生产代码 = src/ ∪ scripts/（tests/ 故意排除在外）
// ---------------------------------------------------------------------------
function walk(dir, out = []) {
  if (!statSync(dir, { throwIfNoEntry: false })?.isDirectory()) return out;
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (JS_EXT.includes(extname(p))) out.push(p);
  }
  return out;
}

const prodFiles = new Map([...walk(srcRoot), ...walk(scriptsRoot)].map((p) => [p, readFileSync(p, "utf8")]));
const srcFiles = [...prodFiles.keys()]
  .filter((p) => p.startsWith(srcRoot + "/"))
  .sort();

const html = readFileSync(join(repoRoot, "index.html"), "utf8");
const appEntries = [...html.matchAll(/<script[^>]*\ssrc="([^"]+)"[^>]*>/g)]
  .map((m) => resolveSpec(m[1].replace(/^\//, "./"), join(repoRoot, "index.html"), prodFiles))
  .filter(Boolean);
const toolEntries = walk(scriptsRoot);
const graph = buildGraph(prodFiles);
const reachable = closure(graph, [...appEntries, ...toolEntries]);
const appReachable = closure(graph, appEntries);
const callersOf = (p) => (graph.inbound.get(p) || []).map(rel).sort();

// ---------------------------------------------------------------------------
// ① 探针自证（A）：解析器与注释剔除
// ---------------------------------------------------------------------------
t(
  "相对说明符 + 显式扩展名",
  rel(resolveSpec("./metadata.js", join(srcRoot, "utils/standardMatch.js"), prodFiles)),
  "src/utils/metadata.js"
);
t(
  "省略扩展名可推断",
  rel(resolveSpec("../utils/time", join(srcRoot, "components/Header.jsx"), prodFiles)),
  "src/utils/time.js"
);
t(
  "别名 @/ 解析到 src/",
  rel(resolveSpec("@/utils/tableNorm.js", join(srcRoot, "App.jsx"), prodFiles)),
  "src/utils/tableNorm.js"
);
t(
  "目录导入命中 index",
  rel(resolveSpec("./persistence", join(srcRoot, "App.jsx"), prodFiles)),
  "src/persistence/index.js"
);
t("第三方包不解析", resolveSpec("react", join(srcRoot, "App.jsx"), prodFiles), null);
t("包内子路径不解析", resolveSpec("@tauri-apps/api/core", join(srcRoot, "persistence/db.js"), prodFiles), null);
t("非 js/jsx 资源不解析", resolveSpec("./styles.css", join(srcRoot, "main.jsx"), prodFiles), null);
t(
  "注释里的动态 import 不算调用方",
  specsOf(
    stripComments(
      'const a = 1;\n/** @type {import("./tableNorm.js").X} */\n// import("./x.js")\nimport y from "./y.js";'
    )
  ),
  ["./y.js"]
);
t(
  "字符串里的 // 不被误当行注释（同行后续 import 仍被看见）",
  specsOf(stripComments('const u = "https://example.com"; import v from "./keep.js";')),
  ["./keep.js"]
);
t("模板串插值不破坏后续代码", specsOf(stripComments("const s = `a${b}c`; import q from './tpl.js';")), ["./tpl.js"]);

// ---------------------------------------------------------------------------
// ② 探针自证（B）：门禁真的会红 —— 人造夹具里的孤立文件必须被判死
// ---------------------------------------------------------------------------
{
  const f = (n, s) => [join(srcRoot, n), s];
  const fixture = new Map([
    f("main.jsx", 'import "./live.js";'),
    f("live.js", 'import { x } from "./x/dead.js";'),
    f("x/dead.js", 'import { y } from "@/utils/tableNorm.js";'),
    f("orphan.js", 'import { x } from "./live.js";'),
  ]);
  const g = buildGraph(fixture);
  const reach = closure(g, [join(srcRoot, "main.jsx")]);
  const orphanList = [...fixture.keys()]
    .filter((p) => !reach.has(p))
    .map((p) => p.replace(srcRoot + "/", "src/"));
  t("夹具：入口闭包之外只剩人造孤立项", orphanList, ["src/orphan.js"]);
  t("夹具：@/ 别名与子目录均解析", reach.has(join(srcRoot, "x/dead.js")), true);
}

// ---------------------------------------------------------------------------
// ③ 图的健康度：扫描器漏边会让存活模块看起来像死的，先排除这种可能
// ---------------------------------------------------------------------------
ttrue(
  "应用入口恰为一条且解析到 main.jsx",
  appEntries.length === 1 && appEntries[0] === join(srcRoot, "main.jsx"),
  appEntries.map(rel).join(",")
);
ttrue("工具入口非空", toolEntries.length >= 3, `scripts=${toolEntries.length}`);

const KNOWN_EDGES = [
  ["src/main.jsx", "src/App.jsx"],
  ["src/App.jsx", "src/persistence/index.js"], // 目录导入
  ["src/utils/standardMatch.js", "src/utils/standardApplicability.js"],
  ["src/components/ReviewControls.jsx", "src/data/index.js"], // 复核走内存态 + 命令往返（WP-09d 后前端不再克隆矩阵）
  ["src/utils/pdfRender.js", "src/utils/mapPolyfill.js"], // 动态 import
  ["src/llm/useImportJobs.js", "src/utils/chapterCompare.js"], // 动态 import + 无扩展名
  ["src/hooks/useReportDetailData.js", "src/utils/pdfRender.js"], // 动态 import
  ["scripts/eval/export-golden.mjs", "src/utils/goldenBuilder.js"], // 跨目录 scripts → src
];
const edgeKeys = new Set(
  [...graph.edges].flatMap(([from, tos]) => tos.map((to) => `${rel(from)} ← ${rel(to)}`))
);
const missingEdges = KNOWN_EDGES.filter(([from, to]) => !edgeKeys.has(`${from} ← ${to}`));
t("扫描器认得全部已知存活边（漏一条即扫描器坏了，不是模块死了）", missingEdges, []);
ttrue("边总数足够（图不是空转）", edgeKeys.size > 200, `edges=${edgeKeys.size}`);
ttrue("应用可达模块数足够", appReachable.size > 90, `appReachable=${appReachable.size}`);

// 反向自证：可达性必须由入边支撑 —— 否则「全部可达」可以来自把所有说明符
// 误映射到同一文件的解析器故障
const unsupported = [...reachable]
  .filter((p) => !appEntries.includes(p) && !toolEntries.includes(p) && !(graph.inbound.get(p) || []).length)
  .map(rel);
t("可达集中没有无入边的模块", unsupported, []);

// ---------------------------------------------------------------------------
// ④ 门禁本体
// ---------------------------------------------------------------------------
const orphans = srcFiles.filter((p) => !reachable.has(p)).map(rel);
const toolOnly = srcFiles.filter((p) => reachable.has(p) && !appReachable.has(p)).map(rel);
t("src/ 下无「生产零调用」模块（D1 复发即红）", orphans, []);

// 只被注释/字符串提到 = 没有真实调用方，只是有文字痕迹（R-I2）。
const commentOnly = [...graph.commentOnly.keys()].map(rel).sort();
t("无「仅注释/字符串提及」模块", commentOnly, []);

// tests/ 引用不是生产调用方：若某模块只活在测试里，正是 D1 描述的状态。
const testRefs = new Map();
for (const name of readdirSync(join(repoRoot, "tests")).filter((f) => /^(test|e2e|eval)-.*\.mjs$/.test(f))) {
  const path = join(repoRoot, "tests", name);
  for (const spec of specsOf(readFileSync(path, "utf8"))) {
    const target = resolveSpec(spec, path, prodFiles);
    if (!target || !target.startsWith(srcRoot + "/")) continue;
    if (!testRefs.has(target)) testRefs.set(target, []);
    testRefs.get(target).push("tests/" + name);
  }
}
const testOnly = [...testRefs.keys()]
  .filter((p) => !reachable.has(p))
  .map(rel)
  .sort();
t("无「只被 tests/ 引用」的模块", testOnly, []);
ttrue("tests/ 确实在引用若干 src/ 模块（此断言非空转）", testRefs.size > 20, `testRefs=${testRefs.size}`);

// ---------------------------------------------------------------------------
// ⑤ WP-08 第③步的落地：src/utils 与 src/ontology 每个文件带一行「生产调用方」头，
//    内容由本门禁算出 —— 同一判断不留第二份手抄本（与 doc-facts 同一条路）。
// ---------------------------------------------------------------------------
const headerTargets = srcFiles.filter((p) => {
  const d = rel(p);
  return d.startsWith("src/utils/") || d.startsWith("src/ontology/");
});
const headerLine = (p) => `// ${MARK}（由 tests/test-reachability.mjs --write 生成，勿手改）: ${callersOf(p).join(", ")}`;

function withHeader(src, line) {
  const lines = src.split("\n");
  const at = lines.findIndex((l) => l.startsWith(`// ${MARK}`));
  if (at >= 0) {
    lines[at] = line;
    return lines.join("\n");
  }
  let i = 0;
  while (i < lines.length && (/^\s*(\/\/|\/?\*)/.test(lines[i]) || !lines[i].trim())) i++;
  return [...lines.slice(0, i), line, "", ...lines.slice(i)].join("\n");
}

const drifted = [];
for (const p of headerTargets) {
  const want = headerLine(p);
  const have = prodFiles.get(p).split("\n").find((l) => l.startsWith(`// ${MARK}`));
  if (have === want) continue;
  drifted.push(rel(p));
  if (WRITE) {
    const next = withHeader(prodFiles.get(p), want);
    writeFileSync(p, next);
    prodFiles.set(p, next);
  }
}
if (WRITE) {
  console.log(drifted.length ? `已刷新 ${drifted.length} 个文件的 ${MARK} 头` : `${MARK} 头无需刷新`);
  process.exit(0);
}
t("每个 src/utils 与 src/ontology 文件的调用方头与代码一致", drifted, []);
ttrue("调用方头覆盖到足够多的文件（此断言非空转）", headerTargets.length >= 20, `headers=${headerTargets.length}`);
ttrue(
  "有文件的调用方含 scripts/（工具型模块的头不是摆设）",
  headerTargets.some((p) => callersOf(p).some((c) => c.startsWith("scripts/")))
);

console.log(
  `\nsrc/ 模块 ${srcFiles.length}：应用可达 ${appReachable.size - appEntries.length} / 仅工具可达 ${toolOnly.length} / 死代码 ${orphans.length}`
);
console.log(`仅工具可达（评测/导出脚本用，应用不加载）：${toolOnly.join(", ") || "（无）"}`);
console.log(`${pass} passed, ${fail} failed`);
process.exit(fail > 0 ? 1 : 0);
