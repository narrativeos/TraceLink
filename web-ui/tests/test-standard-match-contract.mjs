// ============================================================================
// WP-09 跨语言契约（B1 第一处）：standardMatch.js ↔ alignment/standard_match.rs
// ----------------------------------------------------------------------------
// 声明标准号匹配这件事有六处消费方（预勾选、会话页 chip、导出物、预检时效性、
// Rust 对齐编排），任一侧单独改动都会让「报告声明了 X」在不同地方含义不同。
// 用例文件 tests/fixtures/standard_match.json 是唯一事实源，两侧各自读取。
// ============================================================================
import { readFileSync } from "node:fs";
import {
  checkDeclaredStandards,
  extractPart,
  normalizeStandardNo,
} from "../src/utils/standardMatch.js";

let pass = 0,
  fail = 0;
function t(name, actual, expected) {
  if (JSON.stringify(actual) === JSON.stringify(expected)) {
    pass++;
  } else {
    fail++;
    console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}
function tTrue(name, cond) {
  if (cond) pass++;
  else {
    fail++;
    console.error(`FAIL ${name}: expected truthy`);
  }
}

const contract = JSON.parse(
  readFileSync(new URL("./fixtures/standard_match.json", import.meta.url), "utf8")
);

// 比对器本身要被反向探针检验：一个从不报错的比对器等于没有比对器（WP-07/WP-10 教训）。
// 因此把三段的比对写成纯函数，既跑真值也跑「故意改坏一份副本」。
function diffNormalize(rows) {
  return rows
    .map((r) => [r.input, normalizeStandardNo(r.input), r.expect])
    .filter(([, got, want]) => JSON.stringify(got) !== JSON.stringify(want))
    .map(([input]) => input);
}
function diffExtractPart(rows) {
  return rows
    .map((r) => [r.input, extractPart(r.input), r.expect])
    .filter(([, got, want]) => JSON.stringify(got) !== JSON.stringify(want))
    .map(([input]) => input);
}
function diffDeclared(rows) {
  return rows
    .map((c) => {
      const { matched, missing } = checkDeclaredStandards(c.report, c.standards);
      const bad =
        JSON.stringify(matched) !== JSON.stringify(c.expect_matched) ||
        JSON.stringify(missing) !== JSON.stringify(c.expect_missing);
      return [c.name, bad];
    })
    .filter(([, bad]) => bad)
    .map(([name]) => name);
}

tTrue("fixture 有 normalize 段", contract.normalize.length >= 12);
tTrue("fixture 有 extract_part 段", contract.extract_part.length >= 8);
tTrue("fixture 有 declared 段", contract.declared.length >= 10);

t("JS 侧 normalize 全例一致", diffNormalize(contract.normalize), []);
t("JS 侧 extract_part 全例一致", diffExtractPart(contract.extract_part), []);
t("JS 侧 checkDeclaredStandards 全例一致", diffDeclared(contract.declared), []);

for (const c of contract.declared) {
  const { matched, missing } = checkDeclaredStandards(c.report, c.standards);
  t(`契约 declared/${c.name} matched`, matched, c.expect_matched);
  t(`契约 declared/${c.name} missing`, missing, c.expect_missing);
}

// ---- 反向探针：三个比对器都必须会因为单侧改动而变红 ----
const mutate = (rows, i, key, value) =>
  rows.map((r, j) => (j === i ? { ...r, [key]: value } : r));
t(
  "探针：改错一条 normalize 期望 ⇒ 比对器报出且只报出这一条",
  diffNormalize(mutate(contract.normalize, 0, "expect", "___perturbed___")),
  [contract.normalize[0].input]
);
t(
  "探针：改错一条 extract_part 期望 ⇒ 比对器报出",
  diffExtractPart(mutate(contract.extract_part, 1, "expect", "9")),
  [contract.extract_part[1].input]
);
t(
  "探针：改错一条 declared 期望 ⇒ 比对器报出该用例名",
  diffDeclared(
    mutate(contract.declared, 0, "expect_missing", contract.declared[0].expect_missing.concat("X"))
  ),
  [contract.declared[0].name]
);

// 部分号这条防线单独钉一句：库内同时有第 1、第 2 部分时，声明第 1 部分只能命中第 1 部分。
// （只看"命中了某条"就够不上 —— 前缀匹配很容易让它误命中另一部分。）
const partCase = contract.declared.find((c) => c.name === "part_mismatch_picks_right_part");
const partMatched = checkDeclaredStandards(partCase.report, [
  { standard_id: "s4", standard_no: "Q/GDW 11651.2—2017" },
  { standard_id: "s3", standard_no: "Q/GDW 11651.1—2017" },
]).matched;
t("部分号：只命中同部分的那条", partMatched.map((m) => m.standard_id), ["s3"]);

// ---- 契约覆盖面自证：fixture 必须真的含「只有一侧才会写错」的形态 ----// 全角、前缀短码、多部分号、CJK、空白串 —— 缺任一段都说明这份契约挡不住对应的漂移。
const forms = {
  fullwidth: contract.normalize.filter((r) => /[Ａ-Ｚａ-ｚ０-９]/.test(r.input)).length,
  prefixHit: contract.declared.filter((c) => c.expect_matched.length > 0).length,
  partGuard: contract.declared.filter((c) => /11651/.test(JSON.stringify(c.report))).length,
  cjk: contract.normalize.filter((r) => /[\u4e00-\u9fa5]/.test(r.expect)).length,
};
tTrue("fixture 覆盖全角写法", forms.fullwidth >= 2);
tTrue("fixture 覆盖前缀命中", forms.prefixHit >= 3);
tTrue("fixture 覆盖多部分号防误配", forms.partGuard >= 3);
tTrue("fixture 覆盖中文标准号", forms.cjk >= 1);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
