// ============================================================================
// 命令契约门禁：前端 db.js 里声明的每个 invoke 命令，必须在 Rust 侧注册
// ----------------------------------------------------------------------------
// 为什么需要：db.js 的 call() 在浏览器模式静默返回 null，命令名写错/忘了注册时
// 前端不报错，只是功能静默失效（对齐前体检这类提示最容易悄悄不见）。
// 门禁有效性证据：加 check_ontology_integrity 的当口，本检查正好抓到它未注册
// （missing=["check_ontology_integrity"]），注册后 94 个绑定全通过。
// 用法：node tests/test-command-contract.mjs
// ============================================================================
import { readFileSync } from "fs";
import { fileURLToPath } from "url";
import { dirname, join } from "path";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const db = readFileSync(join(root, "src/persistence/db.js"), "utf8");
const lib = readFileSync(join(root, "..", "desktop-app", "src", "lib.rs"), "utf8");

const bindings = [...db.matchAll(/call\(\s*"([a-z0-9_]+)"/g)].map((m) => m[1]);
const handler = /generate_handler!\s*\[([\s\S]*?)\]/.exec(lib);
if (!handler) {
  console.error("FAIL: lib.rs 里找不到 generate_handler!（扫描器空转）");
  process.exit(1);
}
const registered = new Set(
  [...handler[1].matchAll(/^\s*([a-z_][a-z0-9_:]*),/gm)].map((m) => m[1].split("::").pop())
);

const missing = [...new Set(bindings)].filter((n) => !registered.has(n));
if (missing.length) {
  console.error(`FAIL: 前端调用了未注册的命令 ${missing.length} 个: ${missing.join(", ")}`);
  process.exit(1);
}

// 体检类命令必须在对齐流程里真的被调用：只注册不接线 = 能力声明跑在控制前面（R-I8）。
const align = readFileSync(join(root, "src/components/import/AlignStep.jsx"), "utf8");
const wired = bindings
  .filter((n) => n.startsWith("check_"))
  .map((n) => {
    const camel = n.replace(/_([a-z])/g, (_, c) => c.toUpperCase());
    return align.includes(`db.${camel}(`) ? null : `${n} → AlignStep 未调用 db.${camel}()`;
  })
  .filter(Boolean);
if (wired.length) {
  console.error(`FAIL: 体检命令已注册但未接线: ${wired.join("; ")}`);
  process.exit(1);
}


// ============================================================================
// 三端契约（TRINITY_PLAN §3，WP-3/WP-4 升级）：命令名在 desktop 与 api 两侧都存在
// ----------------------------------------------------------------------------
// fixture = tests/fixtures/command_contract.json（命令清单的单一真源）。
// 规则：fixture 里登记的每个命令，desktop 侧必须注册、api 侧必须有路由
//（WP-4 后全量补齐：fixture 的 api_required = 全部 commands）。
// ============================================================================
const contract = JSON.parse(readFileSync(join(root, "tests/fixtures/command_contract.json"), "utf8"));

// ① fixture 的命令清单 ⊆ desktop 注册表
const fixtureCmds = contract.commands || [];
const notRegistered = fixtureCmds.filter((n) => !registered.has(n));
if (notRegistered.length) {
  console.error(`FAIL: fixture 命令未全部在 desktop 注册: ${notRegistered.join(", ")}`);
  process.exit(1);
}

// ③ api 路由：fixture 里标 api_required 的命令必须有路由
const apiRoutes = contract.api_routes || [];
const apiRequired = (contract.api_required || []).filter((n) => !apiRoutes.includes(n));
if (apiRequired.length) {
  console.error(`FAIL: api_required 命令缺路由: ${apiRequired.join(", ")}`);
  process.exit(1);
}

// ④ api 路由 ⊆ desktop 注册（防 api 发明命令名）
const apiInvented = apiRoutes.filter((n) => !registered.has(n) && n !== "events");
if (apiInvented.length) {
  console.error(`FAIL: api 路由发明了命令名: ${apiInvented.join(", ")}`);
  process.exit(1);
}

console.log(
  `OK: 前端命令绑定 ${new Set(bindings).size} 个全部在 generate_handler! 中注册，体检类命令已在对齐流程接线`
);
