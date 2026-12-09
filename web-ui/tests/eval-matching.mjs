// ============================================================================
// 层级匹配引擎 · 离线评测（N6）
// ----------------------------------------------------------------------------
// 对 tests/golden/*.json golden 用例回归两个确定性引擎（无需 LLM / DB）：
//   1. 概念中介   conceptHitsForClause     → expected.concept_candidates
//   2. 标准适用性 checkStandardApplicability → expected.standard_applicability
// LLM 层（match/review 判定）不在此评测（非确定性），由 e2e 测试 + 人工评审覆盖。
// 用法：node tests/eval-matching.mjs  （任一断言失败 → exit 1，可纳入 CI）
//
// WP-08 退役说明：原第 1 项「章节门控」与第 3 项「引用链覆盖」在此删除 ——
// 它们测的是 `chapterGate.js` / `referenceChain.js`，两个生产零调用的 JS 复刻件
// （线上跑的是 Rust `alignment/gating.rs` / `alignment/reference_chain.rs`）。
// **WP-09c 已结清那半件事**：`excluded_chapters` / `excluded_dimensions` /
// `covered_clauses` / `assumed_matched` / `mappings` 的断言端不再空缺，而是接在
// **生产实现**上 —— `src-tauri/tests/golden_prefilter.rs`（直接跑 `prefilter()` 与
// 两个 Rust 引擎，含 mandatory 强制召回门禁）。
// **WP-1 说明**：原第 1 项「概念中介候选」(conceptHitsForClause) 亦已移除 —— 它测的是
// 前端克隆件 `conceptCandidates.js`（已删），等价逻辑的生产实现在 Rust
// `alignment/candidates/concepts.rs` + `golden_prefilter.rs`。本文件现只保留
// JS 侧生产函数 `checkStandardApplicability`（标准级适用性门控）的 golden 回归。
// ============================================================================
import { readdirSync, readFileSync } from "fs";
import { dirname, join } from "path";
import { fileURLToPath } from "url";
import { checkStandardApplicability } from "../src/utils/standardApplicability.js";

const __dirname = dirname(fileURLToPath(import.meta.url));
const goldenDir = join(__dirname, "golden");
const cases = readdirSync(goldenDir)
  .filter((f) => f.endsWith(".json"))
  .sort()
  .map((f) => JSON.parse(readFileSync(join(goldenDir, f), "utf8")));

if (!cases.length) {
  console.error("未找到 golden 用例（tests/golden/*.json）");
  process.exit(1);
}

let pass = 0, fail = 0;
function t(name, cond, detail) {
  if (cond) pass++;
  else {
    fail++;
    console.log("  ✗ FAIL:", name, detail !== undefined ? JSON.stringify(detail) : "");
  }
}
for (const c of cases) {
  console.log(`\n▶ ${c.id}：${c.description || ""}`);
  const { standard, report, expected } = c;

  // 标准级适用性（版本门控 / 设备覆盖 / 电压）—— JS 侧生产函数 checkStandardApplicability
  {
    if (expected.standard_applicability) {
      const app = checkStandardApplicability(standard, report);
      t("标准适用性：verdict", app.verdict === expected.standard_applicability.verdict, { got: app.verdict, want: expected.standard_applicability.verdict });
      if (expected.standard_applicability.dimension !== undefined) {
        t("标准适用性：dimension", app.dimension === expected.standard_applicability.dimension, { got: app.dimension, want: expected.standard_applicability.dimension });
      }
    }
  }
}

console.log(`\n${"=".repeat(50)}`);
console.log(`eval-matching: ${pass} passed, ${fail} failed（${cases.length} 个 golden 用例）`);
process.exit(fail ? 1 : 0);