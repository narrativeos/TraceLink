// ============================================================================
// WP-10 文档事实生成器
// ----------------------------------------------------------------------------
// 为什么要有它：§7 漂移清单里最频繁的三类错（schema 版本、预检规则数、模块/文件
// 清单）都是**手抄代码里的数字**。手抄必然滞后 —— 本 WP-05 把 schema 从 v49 改到
// v50，ARCHITECTURE.md 的三处 v46 就已经躺了几天。既然真源在代码里，就让脚本去读，
// 文档里只留生成块。
//
// 用法：
//   node scripts/doc-facts.mjs --write   # 重新生成各文档的 AUTO-FACTS 块
//   node scripts/doc-facts.mjs --check    # 校验（不一致则 exit 1，供 ./check.sh 用）
// 约定：块内文字机器所有，改事实请改本文件；块外是散文，脚本不碰。
// ============================================================================
import { readFileSync, writeFileSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const BEGIN = "<!-- BEGIN AUTO-FACTS";
const END = "<!-- END AUTO-FACTS -->";
const HEADER =
  "<!-- BEGIN AUTO-FACTS —— 本块由 `node scripts/doc-facts.mjs --write` 从代码生成，请勿手改；改事实请改脚本 -->";

/** 需要嵌入生成块的文档。README 面向使用者，ARCHITECTURE 面向改代码的人。
 * `insertBefore` 只在**首次** --write 时用（把块插进指定小节之前），之后原地替换。
 * `capability` 仅 README 有：安全说明第 4 条的能力档位声明必须与 UI 同一句（WP-06 遗留 ⑧）。 */
const DOC_TARGETS = [
  {
    file: "ARCHITECTURE.md",
    heading: "## 0. 关键事实（由脚本从代码生成，勿手改）",
    insertBefore: "## 文档索引（单一入口）",
  },
  {
    file: "README.md",
    heading: "## 关键数字（由脚本从代码生成，勿手改）",
    insertBefore: "## 技术栈",
    capability: {
      begin: "<!-- BEGIN AUTO-CAPABILITY",
      end: "<!-- END AUTO-CAPABILITY -->",
    },
  },
];

function walk(dir, filter) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p, filter));
    else if (filter(p)) out.push(p);
  }
  return out;
}

/** 从代码实测的事实。顺序即生成块里的行顺序。 */
function extractFacts(root) {
  const migrations = readFileSync(join(root, "../trace-core/src/db/migrations.rs"), "utf8");
  const rules = readFileSync(join(root, "../trace-core/src/preflight/rules.rs"), "utf8");
  const lib = readFileSync(join(root, "../desktop-app/src/lib.rs"), "utf8");

  const schemaVersion = Number(/CURRENT_VERSION:\s*i32\s*=\s*(\d+)/.exec(migrations)[1]);

  const ruleArray = /P1_RULES:\s*\[&str;\s*\d+\]\s*=\s*\[([\s\S]*?)\];/.exec(rules)[1];
  const preflightRules = [...ruleArray.matchAll(/"([^"]+)"/g)].map((m) => m[1]);

  const handler = /generate_handler!\s*\[([\s\S]*?)\]/.exec(lib)[1];
  // WP-44 外部时间戳锚点是否已注册 —— README 出境散文的判据（见 checkEgressClaims）
  const timestampAnchor = /db::timestamp::request_timestamp_anchor,/.test(handler);
  const tauriCommands = handler
    .split("\n")
    .map((l) => l.replace(/\/\/.*/, "").trim())
    .filter((l) => /^[a-z_][a-z0-9_:]*,$/.test(l)).length;

  const srcDir = join(root, "src");
  const isJs = (p) => /\.(js|jsx)$/.test(p);
  const frontendFiles = {};
  for (const name of readdirSync(srcDir).sort()) {
    const p = join(srcDir, name);
    if (statSync(p).isFile() && isJs(p)) frontendFiles["(根)"] = (frontendFiles["(根)"] ?? 0) + 1;
    else if (statSync(p).isDirectory()) {
      const n = walk(p, isJs).length;
      if (n) frontendFiles[name] = n;
    }
  }
  const frontendTotal = Object.values(frontendFiles).reduce((a, b) => a + b, 0);

  const rustModules = walk(join(root, "../trace-core/src"), (p) => p.endsWith(".rs")).length;
  const testFiles = readdirSync(join(root, "tests")).filter((f) =>
    /^(test|e2e|eval)-.*\.mjs$/.test(f)
  ).length;

  return {
    schemaVersion,
    preflightRules,
    tauriCommands,
    timestampAnchor,
    frontendFiles,
    frontendTotal,
    rustModules,
    testFiles,
  };
}

/** 事实表行：[标签, 值, 来源]。checkDoc 与 renderFacts 共用，避免两处判据。 */
function factRows(f) {
  const dirs = Object.entries(f.frontendFiles)
    .map(([k, v]) => `${k} ${v}`)
    .join(" · ");
  return [
    [
      "数据库 schema 版本",
      `v${f.schemaVersion}`,
      "`trace-core/src/db/migrations.rs::CURRENT_VERSION`",
    ],
    [
      "预检规则数",
      `${f.preflightRules.length}（${f.preflightRules.join(" / ")}）`,
      "`trace-core/src/preflight/rules.rs::P1_RULES`",
    ],
    ["Tauri 命令数", `${f.tauriCommands}`, "`desktop-app/src/lib.rs::generate_handler!`"],
    ["前端 JS/JSX 文件数", `${f.frontendTotal}（${dirs}）`, "`src/**`"],
    ["Rust 模块文件数", `${f.rustModules}`, "`trace-core/src/**/*.rs`"],
    ["前端测试文件数", `${f.testFiles}`, "`tests/{test,e2e,eval}-*.mjs`"],
  ];
}

function renderFacts(f) {
  const rows = factRows(f)
    .map(([label, value, source]) => `| ${label} | ${value} | ${source} |`)
    .join("\n");
  return `${HEADER}\n\n| 事实 | 值 | 脚本读取的位置 |\n|---|---|---|\n${rows}\n\n> 本块之外若再出现同类数字，即为待修的手抄副本；跑 \`./check.sh\` 会校验本块是否仍与代码一致。\n${END}`;
}

/** 切出生成块与其前后文（无块时 block 为空串）。 */
function splitBlock(doc) {
  const start = doc.indexOf(BEGIN);
  if (start < 0) return { before: doc, block: "", after: "" };
  const stop = doc.indexOf(END, start);
  if (stop < 0) return { before: doc.slice(0, start), block: doc.slice(start), after: "" };
  const end = stop + END.length;
  return { before: doc.slice(0, start), block: doc.slice(start, end), after: doc.slice(end) };
}

/** 块外的「当前 schema 版本」手抄副本。
 * 判据只有一条真源（本函数）：--check 与 tests/test-doc-facts.mjs 共用它。
 * 历史引用放行 —— 「早于 schema v50 的会话未记录这些参数」里的 v50 是引入版本，
 * 永不再变，不是漂移源；会漂移的是"现在是 vNN"这种写法。 */
function findRestatedVersions(text) {
  const out = [];
  for (const m of text.matchAll(/schema\s+v(\d+)/g)) {
    const before = text.slice(Math.max(0, m.index - 10), m.index);
    if (/早于|引入|起自|自\s*$/.test(before)) continue;
    out.push(m[0]);
  }
  return out;
}

/** 返回问题列表（空 == 一致）。 */
function checkDoc(doc, f) {
  const problems = [];
  const { before, block, after } = splitBlock(doc);
  if (!block) return [`${BEGIN.slice(0, 20)}… 生成块缺失（跑 --write）`];
  for (const [label, value] of factRows(f)) {
    const re = new RegExp(
      `^\\|\\s*${label.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\|\\s*([^|]*?)\\s*\\|`,
      "m"
    );
    const got = re.exec(block);
    if (!got) problems.push(`行缺失：${label}`);
    else if (got[1] !== value) problems.push(`${label}：文档写「${got[1]}」，代码实为「${value}」`);
  }
  for (const dup of findRestatedVersions(`${before}\n${after}`)) {
    problems.push(
      `生成块之外手抄了版本「${dup}」—— 改为引用 §0/关键数字，或写成「早于 ${dup}」这类历史引用`
    );
  }
  return problems;
}

/** 首次 --write 时把块插进 `insertBefore` 小节之前；此后原地替换。 */
function writeDoc(doc, f, target) {
  const { before, block, after } = splitBlock(doc);
  if (block) return before + renderFacts(f) + after;
  const at = doc.indexOf(target.insertBefore);
  if (at < 0) throw new Error(`${target.file} 里找不到插入锚点「${target.insertBefore}」`);
  return `${doc.slice(0, at)}${target.heading}\n\n${renderFacts(f)}\n\n${doc.slice(at)}`;
}

function writeCapability(doc, spoken) {
  const t = DOC_TARGETS[1].capability;
  const start = doc.indexOf(t.begin);
  if (start >= 0) {
    const stop = doc.indexOf(t.end, start);
    return doc.slice(0, start) + renderCapability(spoken) + doc.slice(stop + t.end.length);
  }
  // 首次：把手写的「4. 结论能力档位」那一行整行换成生成块
  const lines = doc.split("\n");
  const at = lines.findIndex((l) => /^>\s*\*\*4\.\s*结论能力档位/.test(l));
  if (at < 0) throw new Error("README 里既无生成块也无「4. 结论能力档位」行，无法定位");
  return [...lines.slice(0, at), renderCapability(spoken), ...lines.slice(at + 1)].join("\n");
}

/** README 安全说明第 4 条：整句取自 capability.js，与 UI / 导出物同一处文案。
 * 手抄副本的问题不是"字不同"，而是控制升档后 UI 变了、README 没变（R-I8 脱节）。 */
function renderCapability(spoken) {
  const t = DOC_TARGETS[1].capability;
  return [
    `${t.begin} —— 本条由 \`node scripts/doc-facts.mjs --write\` 从 src/persistence/capability.js 生成，请勿手改 -->`,
    `> **4. 结论能力档位（读结果前先看这条）**：${spoken}`,
    "> 档位由 `capability.js` 的控制完成度登记表（`CONTROL_IMPLEMENTED`）算出，同一句文案渲染进工作区摘要带、导出物首页与本节；R6 的 WP-37/38/39/40/44 逐项落地后自动升档 —— **没有人工措辞入口**。",
    t.end,
  ].join("\n");
}

function checkCapability(doc, spoken) {
  const t = DOC_TARGETS[1].capability;
  const start = doc.indexOf(t.begin);
  if (start < 0) return ["能力档位生成块缺失（跑 --write）"];
  const stop = doc.indexOf(t.end, start);
  if (stop < 0) return ["能力档位生成块未闭合"];
  const block = doc.slice(start, stop);
  const problems = [];
  if (!block.includes(spoken)) {
    problems.push(
      "README 的能力档位声明与 `capability.js` 现算结果不一致（UI 文案已变或此处被手改）"
    );
  }
  return problems;
}

/** README 出境散文 ↔ 代码状态（WP-44）。为什么要有这条：
 *  「除 LLM 接口外，应用不发起任何外部网络请求」这类手写安全散文曾恰好漂移过一次 ——
 *  WP-44（外部时间戳锚点）已把 request_timestamp_anchor 注册进 lib.rs，README 却还写着
 *  「尚未实现」。它是安全边界声明（README 自称「最需留意的一条」）却在生成块之外，
 *  本判据把它钉到代码：锚点命令的注册状态与 README 措辞必须方向一致（R-I8 双向）。 */
function checkEgressClaims(doc, facts) {
  const problems = [];
  if (facts.timestampAnchor) {
    const stale = /时间戳服务[^。\n]*尚未实现/.exec(doc);
    if (stale)
      problems.push(
        `代码已注册外部时间戳锚点（request_timestamp_anchor），README 仍写「${stale[0]}」（出境声明滞后）`
      );
    if (!doc.includes("时间戳锚点"))
      problems.push(
        "代码存在外部时间戳锚点（一条外部通道），README 安全说明未提及它（外发通道不得漏报）"
      );
  } else if (doc.includes("时间戳锚点")) {
    problems.push(
      "README 提到外部时间戳锚点，但 request_timestamp_anchor 未在 generate_handler 注册（声明跑在控制前面，R-I8）"
    );
  }
  return problems;
}

/** 一个文档目标的全部问题（关键数字 + 可选的能力档位声明 + README 出境散文）。判据只在这一处。 */
function checkTarget(doc, facts, target, spoken) {
  const problems = checkDoc(doc, facts);
  if (target.capability) problems.push(...checkCapability(doc, spoken));
  if (target.file === "README.md") problems.push(...checkEgressClaims(doc, facts));
  return problems;
}

/** 单一入口取「UI 现算的能力档位声明」，测试与 CLI 都走这里（不各写一份 import）。 */
async function getSpokenCapability() {
  const { capabilityText } = await import("../src/persistence/capability.js");
  return capabilityText(undefined);
}

/** 全部文档的全部问题（关键数字 + 能力档位）。 */
async function checkAll(root) {
  const facts = extractFacts(root);
  const spoken = await getSpokenCapability();
  const out = [];
  for (const target of DOC_TARGETS) {
    const doc = readFileSync(join(root, "..", target.file), "utf8");
    const problems = checkTarget(doc, facts, target, spoken);
    if (problems.length) out.push({ file: target.file, problems });
  }
  return out;
}

async function main() {
  const root = fileURLToPath(new URL("..", import.meta.url));
  const mode = process.argv[2];
  if (mode !== "--write" && mode !== "--check") {
    console.error("用法：node scripts/doc-facts.mjs --write | --check");
    process.exit(2);
  }
  const facts = extractFacts(root);
  const spoken = await getSpokenCapability();
  let bad = 0;
  for (const target of DOC_TARGETS) {
    const path = join(root, "..", target.file);
    const doc = readFileSync(path, "utf8");
    if (mode === "--write") {
      let out = writeDoc(doc, facts, target);
      if (target.capability) out = writeCapability(out, spoken);
      writeFileSync(path, out);
      console.log(`✓ ${target.file} 生成块已更新`);
      continue;
    }
    const problems = checkTarget(doc, facts, target, spoken);
    if (problems.length) {
      bad++;
      console.error(`✗ ${target.file} 文档事实已与代码不一致：`);
      for (const p of problems) console.error(`    ${p}`);
      console.error(`    修复：node scripts/doc-facts.mjs --write`);
    } else {
      console.log(`✓ ${target.file} 文档事实与代码一致`);
    }
  }
  if (bad) process.exit(1);
}

// 只在直接执行时跑 CLI。注意不能用 endsWith("doc-facts.mjs") 判 —— 测试文件名
// tests/test-doc-facts.mjs 同样以它结尾，一 import 就会把 CLI 跑起来并 exit(2)。
if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) main();

export {
  BEGIN,
  END,
  DOC_TARGETS,
  extractFacts,
  factRows,
  renderFacts,
  renderCapability,
  splitBlock,
  findRestatedVersions,
  checkDoc,
  checkCapability,
  checkEgressClaims,
  checkTarget,
  checkAll,
  getSpokenCapability,
  writeDoc,
  writeCapability,
};
