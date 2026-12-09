#!/usr/bin/env node
// ============================================================================
// WP-2 抽壳脚本 v2：把 #[tauri::command] 壳从 trace-core 搬到 desktop-app。
// ----------------------------------------------------------------------------
// v2 修复：v1 的逐字符扫描在 Ok(()) 处丢闭合 }。改为：
//   1. 预处理去掉行注释/块注释/字符串字面量（保留行结构）
//   2. 从壳的 `pub (async )?fn` 行开始做行级括号平衡（{ 计 +1，} 计 -1）
//   3. 深度归零的行即壳结束（含该行）
// 用法：node wp2-extract-shells.mjs <root> <files...>
// ============================================================================
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";

const ROOT = process.argv[2] || ".";
const DESKTOP_CMDS = join(ROOT, "desktop-app/src/commands");
mkdirSync(DESKTOP_CMDS, { recursive: true });

/** 去掉注释与字符串（保留换行结构，字符串内容换为空格占位以免括号误计） */
function stripLiterals(text) {
  let out = "";
  let inDQ = false, inSQ = false, inLine = false, inBlock = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i], n2 = text.slice(i, i + 2);
    if (inLine) { out += ch === "\n" ? "\n" : " "; if (ch === "\n") inLine = false; continue; }
    if (inBlock) { out += ch === "\n" ? "\n" : " "; if (n2 === "*/") { inBlock = false; i++; } continue; }
    if (inDQ) { out += ch === "\n" ? "\n" : ch === '"' ? '"' : " "; if (ch === '"') inDQ = false; continue; }
    if (inSQ) { out += ch === "\n" ? "\n" : ch === "'" ? "'" : " "; if (ch === "'") inSQ = false; continue; }
    if (n2 === "//") { inLine = true; out += "  "; i++; continue; }
    if (n2 === "/*") { inBlock = true; out += "  "; i++; continue; }
    if (ch === '"') { inDQ = true; out += '"'; continue; }
    if (ch === "'") { inSQ = true; out += "'"; continue; }
    out += ch;
  }
  return out;
}

/** 从 lines[start..] 找 `pub (async )?fn` 行（含 start 本身），返回行号 */
function findFnLine(lines, start) {
  for (let j = start; j < lines.length; j++) {
    if (/^\s*pub (async )?fn\s/.test(lines[j])) return j;
  }
  return -1;
}

/** 行级括号平衡：返回结束行号（含） */
function findShellEnd(strippedText, fnLine) {
  const lines = strippedText.split("\n");
  let depth = 0, started = false;
  for (let j = fnLine; j < lines.length; j++) {
    for (const ch of lines[j]) {
      if (ch === "{") { depth++; started = true; }
      else if (ch === "}") { depth--; }
    }
    if (started && depth === 0) return j;
  }
  return lines.length - 1;
}

function extractName(shell) {
  const m = /pub (async )?fn\s+([a-z0-9_]+)\s*\(/.exec(shell);
  return m ? m[2] : "?";
}

/** 抽一个文件里的所有壳：返回 { cmds, text } */
function splitFile(text) {
  const lines = text.split("\n");
  const strippedText = stripLiterals(text);
  const cmds = [];
  const removed = new Set();
  for (let i = 0; i < lines.length; i++) {
    if (/^\s*#\[tauri::command\]\s*$/.test(lines[i])) {
      const fnLine = findFnLine(lines, i + 1);
      if (fnLine < 0) { continue; }
      const endLine = findShellEnd(strippedText, fnLine);
      const shell = lines.slice(i, endLine + 1).join("\n");
      cmds.push({ text: shell, name: extractName(shell) });
      for (let k = i; k <= endLine; k++) removed.add(k);
      i = endLine;
    }
  }
  const keep = [];
  let blank = 0;
  for (let i = 0; i < lines.length; i++) {
    if (removed.has(i)) continue;
    const l = lines[i];
    if (l.trim() === "") { blank++; if (blank <= 1) keep.push(l); }
    else { blank = 0; keep.push(l); }
  }
  return { cmds, text: keep.join("\n") };
}

// ---- 逐文件处理 ----
const files = process.argv.slice(3);
const byModule = new Map();
for (const f of files) {
  const rel = f.replace(/^.*trace-core\/src\//, "");
  const text = readFileSync(f, "utf8");
  const { cmds, text: stripped } = splitFile(text);
  if (cmds.length === 0) continue;
  writeFileSync(f, stripped);
  for (const c of cmds) {
    if (!byModule.has(rel)) byModule.set(rel, []);
    byModule.get(rel).push(c.text);
  }
  console.log(`  抽壳 ${cmds.length} 个: ${rel}`);
}

// ---- 生成 desktop-app/src/commands/<原子模块>.rs（保持原模块层级）----
const TOP_USES = {
  db: "use trace_core::db::DbState;\nuse trace_core::db::*;",
  import: "use trace_core::import::*;",
  alignment: "use trace_core::alignment::*;",
  preflight: "use trace_core::preflight::*;",
  rules: "use trace_core::rules::*;",
};
for (const [rel, shells] of byModule) {
  const top = rel.split("/")[0];
  const outPath = join(DESKTOP_CMDS, rel);
  mkdirSync(join(outPath, ".."), { recursive: true });
  const header = [
    "// ============================================================================/",
    `// ${rel} 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）`,
    "// ----------------------------------------------------------------------------",
    "// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），",
    "// 注册在 desktop-app/src/lib.rs 的 generate_handler!。",
    "// ============================================================================",
    "use tauri::State;",
    TOP_USES[top] ?? "",
    "",
  ];
  writeFileSync(outPath, header.join("\n") + shells.join("\n\n") + "\n");
  console.log(`  生成 commands/${rel}（${shells.length} 个壳）`);
}
console.log(`\n合计：${[...byModule.values()].reduce((a, b) => a + b.length, 0)} 个壳 → ${byModule.size} 个 commands 文件`);