#!/usr/bin/env node
// ============================================================================
// 复核队列生成器（A2 飞轮的入口补件）
// ----------------------------------------------------------------------------
// 现状：mappings.review_status 在 match_confirmed 时被自动置 confirmed，
// 但 review_provenance（export-golden 的真值来源）只在**应用内**点确认/驳回
// 时才写（save_review_feedback）——库里 confirm 为 0，golden 导出空转。
// 本脚本把「这一轮值得复核什么」列成一张待决清单：
//   A 待复核映射：置信非 high 或复核态非 confirmed 的映射；--sample-high N
//     可再均匀抽 N 条自动 confirmed 的高置信映射供抽检；
//   B 未匹配可测条款：该轮标准里可测但没有映射的条款（每条要么确认
//     no_match=真缺/不适用，要么 item:<id>=其实有对应项）。
// 用户只在 JSON 的 decision 字段填 confirm / reject / no_match / item:<id>
// （改配建议走 app 的对齐区），然后跑 apply（Rust，走生产沉淀路径）：
//   REVIEW_QUEUE_FILE=tests/review-queue/<id>.json \
//     cargo test --manifest-path src-tauri/Cargo.toml --test apply_review_queue -- --ignored --nocapture
//
// 用法：node scripts/eval/review-queue.mjs [alignment_id] [--max-unmatched 50] [--sample-high 0]
// DB 路径：TRACELINK_DB，默认 ~/.TraceLink/tracelink.db（与 export-golden 一致）
// ============================================================================
import { execSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const DB = process.env.TRACELINK_DB || join(homedir(), ".TraceLink", "tracelink.db");
const args = process.argv.slice(2);
const flags = {};
const positional = [];
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (!a.startsWith("--")) {
    positional.push(a);
    continue;
  }
  const body = a.replace(/^--/, "");
  const eq = body.indexOf("=");
  if (eq >= 0) {
    flags[body.slice(0, eq)] = body.slice(eq + 1);
  } else if (i + 1 < args.length && !args[i + 1].startsWith("--")) {
    flags[body] = args[++i];
  } else {
    flags[body] = "1";
  }
}
const MAX_UNMATCHED = Number(flags["max-unmatched"] || 50);
const SAMPLE_HIGH = Number(flags["sample-high"] || 0);

function q(sql) {
  // 换行压成空格：JSON.stringify 会把真换行变成字面 \n，sh 双引号内不会反转义，sqlite3 会报解析错
  const oneLine = sql.replace(/\s+/g, " ").trim();
  const raw = execSync(`sqlite3 -json ${JSON.stringify(DB)} ${JSON.stringify(oneLine)}`, {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  return raw.trim() ? JSON.parse(raw) : [];
}
const esc = (s) => String(s).replaceAll("'", "''");

if (!q("SELECT 1 FROM sqlite_master WHERE type='table' AND name='sessions'").length) {
  console.error(`DB 不存在或无 sessions 表: ${DB}`);
  process.exit(1);
}

// 1. 会话定位（默认最新一次）
let sess;
if (positional[0]) {
  sess = q(
    `SELECT alignment_id, report_id, operator FROM sessions WHERE alignment_id='${esc(positional[0])}'`
  )[0];
} else {
  sess = q(
    "SELECT alignment_id, report_id, operator FROM sessions ORDER BY created_at DESC LIMIT 1"
  )[0];
}
if (!sess) {
  console.error("库里没有对齐会话");
  process.exit(1);
}
const { alignment_id: aid, report_id: reportId } = sess;

// 2. 本轮标准集合
let stdIds = q(`SELECT standard_id FROM session_standards WHERE alignment_id='${esc(aid)}'`).map(
  (r) => r.standard_id
);
if (!stdIds.length) {
  stdIds = [
    ...new Set(
      q(`SELECT DISTINCT standard_id FROM mappings WHERE alignment_id='${esc(aid)}'`).map(
        (r) => r.standard_id
      )
    ),
  ];
}
if (!stdIds.length) {
  console.error(`会话 ${aid} 没有映射，也没有 session_standards 记录`);
  process.exit(1);
}
const itemName = Object.fromEntries(
  q(`SELECT item_id, name FROM report_items WHERE report_id='${esc(reportId)}'`).map((r) => [
    r.item_id,
    r.name,
  ])
);
const itemIds = Object.keys(itemName).sort();

// 3. A 队列：待复核映射
const maps = q(
  `SELECT standard_id, clause_id, item_id, confidence, review_status, match_type, match_evidence
   FROM mappings WHERE alignment_id='${esc(aid)}' ORDER BY standard_id, clause_id, item_id`
);
const isAutoConfirmed = (m) => m.confidence === "high" && m.review_status === "confirmed";
let aEntries = maps
  .filter((m) => !isAutoConfirmed(m))
  .map((m) => ({ kind: "mapping", decision: "", ...m }));
// 抽检自动 confirmed 的高置信映射（均匀抽样，decision 留空由人过目）
if (SAMPLE_HIGH > 0) {
  const confirmed = maps.filter(isAutoConfirmed);
  const step = Math.max(1, Math.floor(confirmed.length / SAMPLE_HIGH));
  for (
    let i = 0;
    i < confirmed.length && aEntries.filter((e) => e.sampled).length < SAMPLE_HIGH;
    i += step
  ) {
    aEntries.push({ kind: "mapping", decision: "", sampled: true, ...confirmed[i] });
  }
}

// 4. B 队列：未匹配可测条款（必检优先）
const mappedClauses = new Set(maps.map((m) => `${m.standard_id}#${m.clause_id}`));
let bEntries = [];
for (const sid of stdIds) {
  const stdNo =
    q(`SELECT standard_no FROM standards WHERE standard_id='${esc(sid)}'`)[0]?.standard_no || sid;
  const clauseTitle = Object.fromEntries(
    q(`SELECT clause_id, title FROM clauses WHERE standard_id='${esc(sid)}'`).map((c) => [
      c.clause_id,
      c.title,
    ])
  );
  const testable = q(
    `SELECT clause_id, requirement_type FROM clauses
     WHERE standard_id='${esc(sid)}' AND is_testable_item=1 ORDER BY clause_id`
  ).filter((c) => !mappedClauses.has(`${sid}#${c.clause_id}`));
  const ranked = [
    ...testable.filter((c) => c.requirement_type === "mandatory"),
    ...testable.filter((c) => c.requirement_type !== "mandatory"),
  ];
  for (const c of ranked) {
    bEntries.push({
      kind: "unmatched",
      decision: "",
      standard_id: sid,
      standard_no: stdNo,
      clause_id: c.clause_id,
      clause_title: clauseTitle[c.clause_id] || "",
      requirement_type: c.requirement_type || "",
    });
  }
}
const bTotal = bEntries.length;

// 5. 输出 JSON + 可读 md
const outDir = join(ROOT, "tests", "review-queue");
mkdirSync(outDir, { recursive: true });
const jsonPath = join(outDir, `${aid}.json`);
const mdPath = join(outDir, `${aid}.md`);
const doc = {
  alignment_id: aid,
  report_id: reportId,
  generated_at: new Date().toISOString(),
  decision_grammar: {
    confirm: "该配对正确（正样本，进 golden 飞轮）",
    reject: "该配对是错的（负样本，反哺概念/门控）",
    no_match: "该条款在本报告确无对应检测项（覆盖缺口定论）",
    "item:<id>": "改配到该检测项（也可在 app 对齐区改）",
    "": "搁置不处理",
  },
  entries: [...aEntries, ...bEntries],
};
writeFileSync(jsonPath, JSON.stringify(doc, null, 2));

let md = `# 复核队列 ${aid}\n\n- 会话：${aid} ｜ 报告：${reportId}\n- 生成：${doc.generated_at}\n- 标准：${stdIds.join("、")}\n\n`;
md +=
  "**decision 取值**：confirm=配对对 ｜ reject=配对错 ｜ no_match=条款确无对应项 ｜ item:<id>=改配 ｜ 空=搁置\n";
md +=
  '**署名**：应用前可设环境变量 `REVIEWER=你的名字` 作为人工复核署名；不设则用会话 operator。\n**填完 JSON 后应用**（仓库根执行）：\n\n```\nREVIEW_QUEUE_FILE="$PWD/tests/review-queue/' +
  `${aid}.json cargo test --manifest-path src-tauri/Cargo.toml --test apply_review_queue -- --ignored --nocapture\n` +
  "```\n\n";
md += `## A. 待复核映射（${aEntries.length}${SAMPLE_HIGH ? "，含抽检" : ""}）\n\n| # | clause | 检测项 | 置信 | 复核态 | decision |\n|---|---|---|---|---|---|\n`;
aEntries.forEach((e, i) => {
  md += `| ${i + 1} | ${e.standard_id} ${e.clause_id} | ${e.item_id} ${itemName[e.item_id] || ""} | ${e.confidence}${e.sampled ? "·抽检" : ""} | ${e.review_status} |  |\n`;
});
md += `\n## B. 未匹配可测条款（共 ${bTotal}，以下列前 ${Math.min(MAX_UNMATCHED, bTotal)}；必检优先）\n\n| # | clause | 标题 | 类型 | decision |\n|---|---|---|---|---|\n`;
bEntries.slice(0, MAX_UNMATCHED).forEach((e, i) => {
  md += `| ${aEntries.length + i + 1} | ${e.standard_id} ${e.clause_id} | ${e.clause_title} | ${e.requirement_type || "-"} |  |\n`;
});
md += `\n可选检测项（改配时挑 item:<id>）：${itemIds.map((i) => `${i} ${itemName[i]}`).join(" ｜ ")}\n`;
writeFileSync(mdPath, md);

const answered = doc.entries.length;
console.log(`队列已生成：\n  ${jsonPath}\n  ${mdPath}`);
console.log(
  `A ${aEntries.length} 条待复核映射；B ${bTotal} 条未匹配可测条款（md 展示前 ${Math.min(MAX_UNMATCHED, bTotal)}）。共 ${answered} 个待决条目。`
);
