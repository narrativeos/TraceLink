// ============================================================================
// WP-07 门禁对齐断言（问题 D2）—— 结构测试
// ----------------------------------------------------------------------------
// 为什么用源码结构断言而不是行为测试：门禁的失效方式正是「两份清单悄悄分叉」
// （本地少跑三项 ⇒ 本地绿、CI 红），而分叉只在文本层面看得见。修法是把清单
// 收敛成一份（CI 调 ./check.sh），本测试则钉住「不许再长出第二份」。
// 与 WP-05 的 endpoint 契约同一思路：判据有副本，就要有共读的用例。
// ============================================================================
import { readFileSync, existsSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
const checkSh = readFileSync(join(root, "..", "check.sh"), "utf8");
const ci = readFileSync(join(root, "..", ".github", "workflows", "ci.yml"), "utf8");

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

// CI 里内联的门禁命令（这些必须只存在于 check.sh，否则两份清单会分叉）
const GATE_COMMANDS = [
  "pnpm lint",
  "pnpm format:check",
  "node tests/run.mjs",
  "tests/eval-matching.mjs",
  "cargo fmt",
  "cargo clippy",
  "cargo test",
  "cargo llvm-cov",
  "doc-facts.mjs",
];
const inlined = ci
  .split("\n")
  .map((l) => l.trim())
  .filter((l) => l.startsWith("run:") || l.startsWith("- name:"))
  .filter((l) => GATE_COMMANDS.some((c) => l.includes(c)));
t("CI 不再内联任何门禁命令（步骤只有一份真源）", inlined.length === 0, JSON.stringify(inlined));

// CI 必须通过 ./check.sh <scope> 驱动，且 scope 是 check.sh 声明过的模式
const scopes = [...ci.matchAll(/check\.sh\s+(rust|frontend|full|quick|coverage)/g)].map((m) => m[1]);
t("CI 的两个 job 都调用 check.sh", scopes.length >= 2, JSON.stringify(scopes));
const modes = checkSh.slice(checkSh.indexOf("case \"$MODE\" in"), checkSh.indexOf("esac"));
for (const s of scopes) t(`check.sh 支持 CI 用到的模式 ${s}`, modes.includes(`${s})`), modes);

// check.sh 必须覆盖 CI 原有的全部步骤（缺一项就是"本地绿 CI 红"的来源）
const REQUIRED_STEPS = [
  "cargo fmt --check",
  "cargo clippy --all-targets -- -D warnings",
  "cargo test",
  "npx eslint src/",
  "npx prettier --check src/",
  "node tests/run.mjs",
  "node tests/eval-matching.mjs",
  // 预筛召回门禁已移到 Rust 侧 src-tauri/tests/golden_prefilter.rs（随 cargo test 跑，量生产 prefilter()）；
  // 原 scripts/eval/run.mjs 已于 WP-1 退役删除（它量的是已删的前端克隆件），不再是 check.sh 步骤。
  // WP-10：文档事实（schema 版本 / 规则数 / 文件数）与代码不一致即红
  "node scripts/doc-facts.mjs --check",
];
for (const step of REQUIRED_STEPS) t(`check.sh 含步骤「${step}」`, checkSh.includes(step));

// 本地跑全量测试必须与 CI 同口径：cargo test 不能带 --lib（CI 跑的是全目标）
t("本地跑 cargo test 全目标而非 --lib", !checkSh.includes("cargo test --lib"));

// ESLint 判定必须看退出码，而不是 grep 输出文本（D2 的第二个洞）。
// 只看生效行：脚本的注释里会引用旧写法说明原因，那正是它该被记住的地方。
const executable = checkSh
  .split("\n")
  .filter((l) => !l.trim().startsWith("#"))
  .join("\n");
t("生效代码里不再用 grep 文本判 ESLint", !executable.includes("grep -qE"));
t("ESLint 走 run()（退出码判定）", /run "ESLint" npx eslint/.test(checkSh));

// 脚本语法必须成立（改坏一行就静默失效）
let syntaxOk = true;
let syntaxErr = "";
try {
  execFileSync("bash", ["-n", join(root, "..", "check.sh")], { stdio: "pipe" });
} catch (e) {
  syntaxOk = false;
  syntaxErr = String(e.stderr || e.message).slice(0, 200);
}
t("bash -n 语法检查通过", syntaxOk, syntaxErr);

// 未知模式必须报错退出，而不是静默什么也不跑（静默放行是最坏的失败方式）
let unknownCode = 0;
try {
  execFileSync("bash", [join(root, "..", "check.sh"), "nonsense"], { stdio: "pipe" });
} catch (e) {
  unknownCode = e.status ?? 1;
}
t("未知模式退出码为 2（不静默放行）", unknownCode === 2, String(unknownCode));

// 门禁脚本只能有一份：根目录 check.sh。第二份（哪怕是弱化版）就是分叉的起点。
t("不存在第二份门禁脚本 scripts/check.sh", !existsSync(join(root, "scripts/check.sh")));

// package.json 的 check 必须指向根目录 check.sh（而不是某份弱化脚本）
const pkg = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
t(
  'package.json "check" 指向 ./check.sh',
  /\bcheck\.sh/.test(pkg.scripts?.check ?? "") && !/scripts\/check\.sh/.test(pkg.scripts?.check ?? ""),
  pkg.scripts?.check
);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail > 0 ? 1 : 0);
