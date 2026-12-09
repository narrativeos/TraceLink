// ============================================================================
// 测试运行器：运行 tests/ 下所有 test-*.mjs / e2e-*.mjs / eval-*.mjs，聚合结果
// ----------------------------------------------------------------------------
// 每个测试文件自带断言与退出码（失败 → exit 1）。本运行器逐个执行，
// 任一文件失败则整体退出码 1。DB 依赖的测试在 DB 缺失时自行跳过（exit 0）。
// eval-*.mjs：golden 数据集离线评测（层级匹配引擎回归，无需 LLM/DB）。
// 用法：npm test  或  node tests/run.mjs
// ============================================================================
import { execFileSync } from "child_process";
import { readdirSync } from "fs";
import { fileURLToPath } from "url";
import { dirname, join } from "path";

const __dirname = dirname(fileURLToPath(import.meta.url));
const projectRoot = dirname(__dirname);

// 需 Vite 解析目录导入（如 ../persistence → ../persistence/index.js）才能运行的测试。
// 纯 Node ESM 不支持目录导入，故这类测试用 vite-node 运行（复用 tests/mock/vite.config.mjs，
// 该配置解析目录导入并把 @tauri-apps/api/core 别名到 mock；测试自身不触发 Tauri/DB 时安全）。
// 注：test-buildmatrix.mjs 随 WP-09d 退役 —— 复核矩阵改由 Rust 重算，前端克隆件已删除，
// 其 15 条断言中未被覆盖的 5 组已逐条迁入 src-tauri/src/alignment/matrix.rs 的单测。
// P5 阶段 D：原需 vite-node 的 matching/applicability 测试随 JS 流水线删除，现无 vite-only 测试。
const VITE_ONLY = new Set();
const VITE_CONFIG = join(__dirname, "mock", "vite.config.mjs");

const all = readdirSync(__dirname)
  .filter((f) => /^(test|e2e|eval)-.*\.mjs$/.test(f))
  .sort();
const files = all.filter((f) => !VITE_ONLY.has(f));
const viteFiles = all.filter((f) => VITE_ONLY.has(f));

if (!files.length && !viteFiles.length) {
  console.error("未找到测试文件（tests/test-*.mjs / e2e-*.mjs）");
  process.exit(1);
}

const failed = [];
// skip 计数：环境前置条件不成立时测试自己打印 `SKIP: <原因>`（判据见 helpers/real-data.mjs）。
// 单列出来而不是当成 pass —— 一个看不见的 skip 与一个看不见的 fail 是同一种病（WP-07）。
const skipped = [];

// 纯 Node 测试
for (const f of files) {
  process.stdout.write(`\n▶ ${f}\n`);
  try {
    const out = execFileSync("node", [join(__dirname, f)], { encoding: "utf8" });
    process.stdout.write(out);
    if (/^SKIP: /m.test(out)) skipped.push(f);
  } catch (e) {
    if (e.stdout) process.stdout.write(e.stdout);
    if (e.stderr) process.stderr.write(e.stderr);
    failed.push(f);
  }
}

// vite-node 测试（源码含目录导入，纯 Node 无法解析）
for (const f of viteFiles) {
  process.stdout.write(`\n▶ ${f} (vite-node)\n`);
  try {
    const out = execFileSync("npx", ["vite-node", "--config", VITE_CONFIG, join(__dirname, f)], {
      encoding: "utf8",
      cwd: projectRoot,
    });
    process.stdout.write(out);
    if (/^SKIP: /m.test(out)) skipped.push(f);
  } catch (e) {
    if (e.stdout) process.stdout.write(e.stdout);
    if (e.stderr) process.stderr.write(e.stderr);
    failed.push(f);
  }
}

const total = files.length + viteFiles.length;
console.log(`\n${"=".repeat(50)}`);
if (failed.length) {
  console.log(`✗ ${failed.length}/${total} 个测试文件失败: ${failed.join(", ")}`);
  process.exit(1);
}
const skipNote = skipped.length
  ? `，其中 ${skipped.length} 个因环境前置条件跳过: ${skipped.join(", ")}（TRACELINK_REQUIRE_REAL_DATA=1 可判红）`
  : "";
console.log(`✓ 全部 ${total} 个测试文件通过${skipNote}`);
