#!/usr/bin/env node
// WP-4 路由扩展（重做）：把 desktop-app 的命令壳抽为 trace-core 的 *_impl。
//
// 策略（比第一次更安全）：
//  1. 只抽「core 里还没有同名 impl」的壳（防重复）。
//  2. impl 签名 = 壳签名去掉 Tauri 专属参数（State<AppHandle/Emitter/Manager>），
//     首个参数补 `db: &crate::db::DbState`（壳里 `db.lock()` 的 body 原样保留）。
//  3. 函数体原样保留，只做三类机械替换：
//     - `trace_core::` → `crate::`
//     - `app.emit(...)` 行 → 删除（事件由宿主 sink 负责）
//     - `app.path().app_data_dir()...` → `crate::paths::resolve(None)...`
//  4. app 依赖的线程 spawn（app.clone()）→ 用 db.clone()。
//  5. 写文件后立即 cargo check，错误按类型批修。
import { readFileSync, writeFileSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';

const CMD_DIR = 'desktop-app/src/commands';
const CORE_DIR = 'trace-core/src';

function walk(dir) {
  const out = [];
  for (const e of readdirSync(dir)) {
    const p = join(dir, e);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    else if (p.endsWith('.rs')) out.push(p);
  }
  return out;
}

// 壳的 Tauri 专属参数类型
const TAURI_TYPES = [
  /^State</, /^AppHandle/, /^tauri::AppHandle/, /^Emitter/, /^tauri::Emitter/,
  /^Manager/, /^tauri::Manager/, /^Window/, /^tauri::Window/,
];

function isTauriParam(type) {
  return TAURI_TYPES.some((re) => re.test(type));
}

// 解析 `#[tauri::command]` 壳：返回 { name, params, ret, body }
function parseShells(src) {
  const shells = [];
  const lines = src.split('\n');
  for (let i = 0; i < lines.length; i++) {
    if (!/#\[tauri::command\]/.test(lines[i])) continue;
    // 收集签名直到 `-> ... {`
    let j = i + 1;
    let sig = '';
    let depth = 0;
    let retLine = '';
    while (j < lines.length) {
      const l = lines[j];
      sig += l + '\n';
      if (l.includes(') ->') || /\)\s*->/.test(l)) { retLine = l; break; }
      j++;
    }
    if (!retLine) continue;
    // 参数：sig 是 `pub fn name(\n a: T,\n ...`
    const m = sig.match(/pub fn ([a-z0-9_]+)\(/);
    if (!m) continue;
    const name = m[1];
    // 参数解析：按逗号分割顶层
    const paramText = sig.slice(m.index + m[0].length);
    const params = splitTopLevel(paramText);
    // 函数体：从 j 行开始配平花括号
    let k = j;
    let bodyDepth = 0;
    const bodyLines = [];
    let started = false;
    for (; k < lines.length; k++) {
      const l = lines[k];
      if (!started && l.includes('{')) { started = true; }
      if (started) {
        bodyDepth += (l.match(/\{/g) || []).length - (l.match(/\}/g) || []).length;
        bodyLines.push(l);
        if (bodyDepth <= 0 && started && bodyLines.length > 2) break;
      }
    }
    shells.push({ name, params, retLine, body: bodyLines.join('\n'), startLine: i, endLine: k });
    i = k;
  }
  return shells;
}

function splitTopLevel(text) {
  // 深度：(<{ +1，)>} -1；depthParen < 0 的 `)` = 参数列表收尾
  let depth = 0;
  let cur = '';
  const params = [];
  for (const ch of text) {
    if (ch === '(' || ch === '<' || ch === '{') { depth++; cur += ch; continue; }
    if (ch === ')' || ch === '>' || ch === '}') {
      depth--;
      if (ch === ')' && depth < 0) {
        if (cur.trim()) params.push(cur.trim());
        break;
      }
      cur += ch;
      continue;
    }
    if (ch === ',' && depth === 0) {
      if (cur.trim()) params.push(cur.trim());
      cur = '';
      continue;
    }
    cur += ch;
  }
  return params.filter((p) => p.includes(':'));
}

// 从 core 已有 impl 收集名字
function existingImpls() {
  const set = new Set();
  for (const f of walk(CORE_DIR)) {
    const src = readFileSync(f, 'utf8');
    for (const m of src.matchAll(/pub fn ([a-z0-9_]+_impl)\s*\(/g)) set.add(m[1]);
  }
  return set;
}

const existing = existingImpls();
let extracted = 0;
const touchedFiles = new Set();

for (const shellPath of walk(CMD_DIR)) {
  const rel = shellPath.slice(CMD_DIR.length + 1);
  const corePath = join(CORE_DIR, rel);
  let coreSrc;
  try { coreSrc = readFileSync(corePath, 'utf8'); } catch { continue; }
  const shells = parseShells(readFileSync(shellPath, 'utf8'));
  const additions = [];
  for (const s of shells) {
    if (existing.has(s.name + '_impl')) continue;
    if (!s.body || s.body.trim().split('\n').filter((l) => l.trim()).length < 3) {
      console.warn(`  跳过空 body: ${s.name}`);
      continue;
    }
    // 签名：去 Tauri 参数 + 首参 db
    const kept = [];
    for (const p of s.params) {
      const idx = p.indexOf(':');
      const aname = p.slice(0, idx).trim();
      const atype = p.slice(idx + 1).trim().replace(/,$/, '');
      if (isTauriParam(atype)) continue;
      // 去掉引用噪音：String 保持，&str 保持
      kept.push(`${aname}: ${atype}`);
    }
    const params = ['db: &crate::db::DbState', ...kept].join(',\n    ');
    // 函数体机械替换（首行是 retLine，已进签名 → 去掉）
    const bodyLines0 = s.body.split('\n');
    // 首行是 retLine（含 {），尾行是收尾 } —— 模板自带 → 都去掉
    let body = bodyLines0.slice(1).join('\n').replace(/\n\}\s*$/, '')
      .replace(/trace_core::/g, 'crate::')
      .replace(/app\.emit\([\s\S]*?\);/g, '')
      .replace(/^\s*app\.emit[^;]*;\s*$/gm, '')
      .replace(/app\.path\(\)\.app_data_dir\(\)\.ok\(\)\.as_deref\(\)/g, 'None');
    // `let app2 = app.clone();` → `let app2 = db.clone();`
    body = body.replace(/let app2 = app\.clone\(\);/g, 'let app2 = db.clone();');
    // app2.state::<X>() → (*app2) 或直接 app2（Arc<DbState> deref）
    body = body.replace(/app2\.state::<([A-Za-z]+)>\(\)/g, '(*app2)');
    // 剩余的 app.state::<X>() → db（db 是 &DbState，state::<X>() 返回 &X——同类型直用）
    body = body.replace(/app\.state::<[A-Za-z]+>\(\)/g, 'db');
    // 剩余裸 app. 引用逐个报告
    const appLeftovers = body.match(/app\.[a-z_]+/g) || [];
    additions.push({
      text:
        `\n// ---- WP-4 抽取（壳 ${shellPath} → impl）----\n` +
        `pub fn ${s.name}_impl(\n    ${params},\n) ${s.retLine.replace(/^.*?\)\s*->/, '->').replace(/\{\s*$/, '').replace(/\{\s*$/, '')} {\n${body}\n}\n`,
      leftovers: appLeftovers,
    });
  }
  if (additions.length) {
    let block = additions.map((a) => a.text).join('\n');
    // 插到 #[cfg(test)] 前（无则文件尾）
    const testIdx = coreSrc.indexOf('\n#[cfg(test)]');
    if (testIdx > 0) {
      coreSrc = coreSrc.slice(0, testIdx) + '\n' + block + coreSrc.slice(testIdx);
    } else {
      coreSrc += '\n' + block;
    }
    writeFileSync(corePath, coreSrc);
    touchedFiles.add(rel);
    extracted += additions.length;
    const leftovers = additions.flatMap((a) => a.leftovers);
    if (leftovers.length) console.warn(`  ${rel}: 残留 app 引用 ${JSON.stringify([...new Set(leftovers)])}`);
  }
}
console.log(`抽取 ${extracted} 个 impl，涉及 ${touchedFiles.size} 个文件`);