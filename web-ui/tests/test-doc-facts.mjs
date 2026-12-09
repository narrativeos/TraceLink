// ============================================================================
// WP-10 文档事实生成器断言
// ----------------------------------------------------------------------------
// 钉三件事，不钉具体数值（schema 版本与命令数会变，钉死数值只会让下一次迁移红一片）：
//  ① 解析器与代码结构互相印证 —— 正则写错要能红，而不是"看起来能跑"；
//  ② 同一事实在文档里只出现一次：生成块之外不得再手写 schema 版本号 —— 副本本身
//     就是下一处漂移（与 WP-05 端点判据、WP-07 门禁清单同一条教训）；
//  ③ 闸门**会变红**：改错块内数字、或整块删掉，校验必须报错。
// ============================================================================
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import {
  DOC_TARGETS,
  extractFacts,
  renderFacts,
  checkDoc,
  checkCapability,
  checkEgressClaims,
  getSpokenCapability,
  splitBlock,
  findRestatedVersions,
} from "../scripts/doc-facts.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");

let pass = 0,
  fail = 0;
function t(name, cond, extra = "") {
  if (cond) {
    pass++;
  } else {
    fail++;
    console.error(`FAIL ${name}${extra ? ` — ${extra}` : ""}`);
  }
}
const read = (p) => readFileSync(join(root, p), "utf8");
const hits = (s, re) => (s.match(re) || []).length;

const facts = extractFacts(root);

// --- ① 解析器 ↔ 代码结构互证 -----------------------------------------------
const migrations = read("../trace-core/src/db/migrations.rs");
const schema = read("../trace-core/src/db/schema.rs");
t(
  "schema 版本 == migrations.rs 声明值 == schema.rs 最大迁移步号",
  facts.schemaVersion === Number(/CURRENT_VERSION:\s*i32\s*=\s*(\d+)/.exec(migrations)[1]) &&
    Math.max(...[...schema.matchAll(/user_version = (\d+)/g)].map((m) => +m[1])) ===
      facts.schemaVersion,
  `got ${facts.schemaVersion}`
);

const rulesSrc = read("../trace-core/src/preflight/rules.rs");
const capacity = Number(/P1_RULES:\s*\[&str;\s*(\d+)\]/.exec(rulesSrc)[1]);
t(
  "预检规则：解析条数 == 数组声明容量，且每条名字确实在源码里",
  facts.preflightRules.length === capacity &&
    new Set(facts.preflightRules).size === capacity &&
    facts.preflightRules.every((r) => rulesSrc.includes(`"${r}"`)),
  JSON.stringify(facts.preflightRules)
);

const librs = read("../desktop-app/src/lib.rs");
const registered = /generate_handler!\s*\[([\s\S]*?)\]/
  .exec(librs)[1]
  .split("\n")
  .map((l) => l.replace(/\/\/.*/, "").trim())
  .filter((l) => /^[a-z_][a-z0-9_:]*,$/.test(l));
t(
  "Tauri 命令数 == generate_handler 列表条数（漏注释行/多算花括号都会红）",
  facts.tauriCommands === registered.length && registered.length > 0,
  `facts=${facts.tauriCommands} list=${registered.length}`
);

t(
  "前端文件数 == 逐目录求和（新增目录未纳入统计会红）",
  Object.values(facts.frontendFiles).reduce((a, b) => a + b, 0) === facts.frontendTotal,
  JSON.stringify(facts.frontendFiles)
);
t("Rust 模块数为正整数", Number.isInteger(facts.rustModules) && facts.rustModules > 0);
t("测试文件数为正整数", Number.isInteger(facts.testFiles) && facts.testFiles > 0);

// --- ② 文档里只有一份事实 ---------------------------------------------------
const body = renderFacts(facts);
t(
  "生成块含 schema 版本与预检规则清单",
  body.includes(`v${facts.schemaVersion}`) && body.includes("cross_indicator")
);

for (const { file } of DOC_TARGETS) {
  const doc = read("../" + file);
  const { before, block, after } = splitBlock(doc);
  t(`${file}：有生成块且只有一块`, block.length > 0 && hits(after, /BEGIN AUTO-FACTS/g) === 0);
  t(
    `${file}：生成块与代码一致`,
    checkDoc(doc, facts).length === 0,
    checkDoc(doc, facts).join(" | ")
  );
  // 判据不重写一遍：交给 findRestatedVersions（--check 与本测试共用）
  const dups = findRestatedVersions(`${before}\n${after}`);
  t(`${file}：块外不再手写"当前 schema 版本"`, dups.length === 0, dups.join(","));
}

// 「早于 schema v50 的会话…」是历史引用，永不再变，不该被当成副本（白名单的可控性）
t(
  "历史引用（早于 schema vNN）不误报",
  findRestatedVersions("早于 schema v50 的会话未记录参数").length === 0
);
t("当前版本副本必报", findRestatedVersions("当前库为 schema v49").length === 1);

// --- ④ 状态头规范（§7）：每份文档必须自述"能不能当现状用" --------------------
// 文档清单由目录本身决定（新增一份 .md 就自动纳入检查，不维护第二份名单）。
const allDocs = readdirSync(resolve(root, ".."))
  .filter((f) => f.endsWith(".md"))
  .sort();
t("仓库根至少有 16 份文档（清单读取失败会红）", allDocs.length >= 16, String(allDocs.length));
for (const file of allDocs) {
  const head = read("../" + file).split("\n", 8).join("\n");
  const m = /^>\s*状态：\s*([^\s（(·,，;；]+)/m.exec(head);
  t(
    `${file}：前 8 行内有状态头且取值合法`,
    !!m,
    head.split("\n").slice(0, 3).join(" ⏎ ").slice(0, 90)
  );
  t(`${file}：状态头带最后校验日期`, /最后校验：\d{4}-\d{2}-\d{2}/.test(head));
}

// --- ⑤ 能力档位声明：只有一处措辞（WP-06 的手抄副本在此收口） --------------
// README 安全说明第 4 条不再手写，改为从 src/persistence/capability.js 现算生成。
// 钉的是「文档 == 代码现算结果」，不是某句具体措辞 —— 控制升档后措辞自动变，测试不该跟着改。
const spoken = await getSpokenCapability();
t(
  "capability.js 现算出非空声明",
  spoken.length > 0 && spoken.includes("能力档位："),
  spoken.slice(0, 40)
);
for (const target of DOC_TARGETS) {
  if (!target.capability) continue;
  const doc = read("../" + target.file);
  t(`${target.file}：有 AUTO-CAPABILITY 块`, doc.includes(target.capability.begin));
  t(
    `${target.file}：块内措辞 == capability.js 现算结果`,
    checkCapability(doc, spoken).length === 0,
    checkCapability(doc, spoken).join(" | ")
  );
  t(
    `${target.file}：措辞与代码现算结果不符即红（手改生成块不会被放过）`,
    checkCapability(doc, "一句被手改过的措辞").length > 0
  );
}
// 档位文案不得在生成块之外再手写一份（第 4 条标题行只能出现在块内）
const stripped = read("../README.md")
  .replace(/<!-- BEGIN AUTO-FACTS[\s\S]*?END AUTO-FACTS -->/g, "")
  .replace(/<!-- BEGIN AUTO-CAPABILITY[\s\S]*?END AUTO-CAPABILITY -->/g, "");
t("README 生成块之外不再手写「4. 结论能力档位」", !/4\.\s*结论能力档位/.test(stripped));

// --- ⑥ 出境散文 ↔ 代码状态（WP-44 漂移的真实案例在此钉住） --------------------
// 曾发生：request_timestamp_anchor 已注册进 lib.rs，README 仍写「向外部时间戳服务发摘要
// …尚未实现」。安全边界散文在生成块之外，此判据把它的方向钉到代码（R-I8 双向）。
t(
  "lib.rs 已注册 request_timestamp_anchor（事实提取不空转）",
  facts.timestampAnchor === true,
  String(facts.timestampAnchor)
);
t(
  "README 出境散文与代码状态一致",
  checkEgressClaims(read("../README.md"), facts).length === 0,
  checkEgressClaims(read("../README.md"), facts).join(" | ")
);
const staleDoc = read("../README.md").replace(
  /除 LLM 接口外[^。\n]*。/,
  "除 LLM 接口外，应用不发起任何外部网络请求（向外部时间戳服务发摘要属 R6 阶段，尚未实现）。"
);
t("探针确实改到了出境句（正则未失配 ⇒ 探针不假绿）", staleDoc !== read("../README.md"));
t(
  "README 回退成「时间戳服务…尚未实现」→ 校验报错（复刻漂移当口）",
  checkEgressClaims(staleDoc, facts).length > 0
);
t(
  "锚点未注册 + README 提到锚点 → 校验报错（声明跑在控制前面）",
  checkEgressClaims(read("../README.md"), { ...facts, timestampAnchor: false }).length > 0
);

// --- ③ 闸门必须会变红 -------------------------------------------------------
// 表格会被 Prettier 对齐（单元格内有填充空格），所以探针的正则必须容忍空白；
// 更要紧的是：正则一旦失配，replace() 原样返回，checkDoc 就"没报错"⇒ 探针**假绿**。
// 因此每条探针都配一条"确实替换了"的反身断言。
const doc0 = read("../" + DOC_TARGETS[0].file);
const rewriteRow = (label, newValue) =>
  doc0.replace(new RegExp(`(\\|\\s*${label}\\s*\\|\\s*)([^|]*?)(\\s*\\|)`), `$1${newValue}$3`);

const vDoc = rewriteRow("数据库 schema 版本", "v9");
const cDoc = rewriteRow("Tauri 命令数", "1");
t("探针确实改到了 schema 版本行（正则未失配）", vDoc !== doc0);
t("探针确实改到了命令数行（正则未失配）", cDoc !== doc0);
t("改错块内 schema 版本 → 校验报错", checkDoc(vDoc, facts).length > 0);
t(
  "删掉整块 → 校验报错",
  checkDoc(doc0.replace(/<!-- BEGIN AUTO-FACTS[\s\S]*?END AUTO-FACTS -->/, "（块被删）"), facts)
    .length > 0
);
t("改错命令数 → 校验报错", checkDoc(cDoc, facts).length > 0);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail > 0 ? 1 : 0);
