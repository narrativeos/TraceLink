#!/usr/bin/env python3
"""WP-4 抽取后的批量后处理：把壳上下文的机械残留修掉。

与 scripts/wp4-extract-impls.mjs 配对使用：抽取 → 本脚本 → cargo check。
"""
import re
import os
import subprocess
from collections import defaultdict

FIXES = []


def fix_files(callback):
    n = 0
    for root, dirs, files in os.walk('trace-core/src'):
        for f in files:
            if not f.endswith('.rs'):
                continue
            path = os.path.join(root, f)
            t = open(path).read()
            orig = t
            t = callback(t, path)
            if t != orig:
                open(path, 'w').write(t)
                n += 1
    return n


# 1) 签名残留的 tauri::State / tauri 参数行 → 删
def drop_tauri_params(t, path):
    t = re.sub(r'\n\s*(db|state|app):\s*tauri::[A-Za-z:<>\'_ ]+,\n', '\n', t)
    t = re.sub(r'\n\s*(db|state|app):\s*tauri::[A-Za-z:<>\'_ ]+(?=\s*\)\s*->)', '', t)
    return t


# 2) desktop 专属行删除：allow_asset_path / runs.cancel / 多行 app.emit
def drop_desktop_only(t, path):
    t = re.sub(r'[ \t]*crate::commands::db::allow_asset_path\w*\([^)]*\);\n', '', t)
    t = re.sub(r'[ \t]*runs\.\w+\([^;]*\);\n', '', t)
    t = re.sub(r'app\.emit\([\s\S]*?\);\n', '', t)
    t = re.sub(r'[ \t]*app\.emit[^;]*;\n', '', t)
    return t


# 3) trace_core:: 漏网 → crate::
def core_paths(t, path):
    return re.sub(r'\btrace_core::', 'crate::', t)


# 4) json!/Value 缺 import → 文件头补
def ensure_json_imports(t, path):
    needs = []
    if re.search(r'\bjson!', t) and not re.search(r'use serde_json::\{[^}]*\bjson\b', t):
        needs.append('json')
    if re.search(r'(:\s*|\b)\bValue\b', t) and not re.search(r'use serde_json::\{[^}]*\bValue\b|use serde_json::Value', t):
        needs.append('Value')
    if needs:
        imp = 'use serde_json::{' + ', '.join(sorted(set(needs))) + '};'
        m = re.search(r'^use ', t, re.M)
        if m:
            t = t[:m.start()] + imp + '\n' + t[m.start():]
        else:
            t = imp + '\n' + t
    return t


# 5) EDITS_NS 消费文件（非定义文件）加 use
def edits_ns_use(t, path):
    if 'EDITS_NS' in t and 'pub const EDITS_NS' not in t and 'use crate::alignment::check_plan_edits::EDITS_NS' not in t:
        m = re.search(r'^use ', t, re.M)
        if m:
            t = t[:m.start()] + 'use crate::alignment::check_plan_edits::EDITS_NS;\n' + t[m.start():]
    return t


print('1) tauri 参数行:', fix_files(drop_tauri_params))
print('2) desktop 专属行:', fix_files(drop_desktop_only))
print('3) trace_core:::', fix_files(core_paths))
print('4) json/Value import:', fix_files(ensure_json_imports))
print('5) EDITS_NS use:', fix_files(edits_ns_use))

# 6) state 引用但签名无 state → 签名后插 let state = db;（按 cargo 错误定位）
for _round in range(4):
    r = subprocess.run(['cargo', 'check', '-p', 'trace-core', '--all-targets'], capture_output=True, text=True)
    errs = r.stderr.split('\n')
    locs = []
    i = 0
    while i < len(errs):
        if 'cannot find value `state`' in errs[i]:
            for j in range(i + 1, min(i + 6, len(errs))):
                m = re.search(r'--> (trace-core/src/[a-z_/]+\.rs):(\d+)', errs[j])
                if m:
                    locs.append((m.group(1), int(m.group(2))))
                    break
        i += 1
    if not locs:
        break
    by_file = defaultdict(set)
    for f, ln in locs:
        by_file[f].add(ln)
    inserted = 0
    for f, lns in by_file.items():
        if not os.path.exists(f):
            continue
        lines = open(f).read().split('\n')
        sigs = set()
        for ln in lns:
            start = None
            for i in range(min(ln - 1, len(lines) - 1), -1, -1):
                if re.match(r'pub (async )?fn [a-z0-9_]+\(', lines[i]):
                    start = i
                    break
            if start is None:
                continue
            sig_end = start
            while sig_end < len(lines) and not re.search(r'\)\s*->.*\{', lines[sig_end]):
                sig_end += 1
            sigs.add(sig_end)
        for sig_end in sorted(sigs, reverse=True):
            # 防重复插入
            if sig_end + 1 < len(lines) and lines[sig_end + 1].strip() == 'let state = db;':
                continue
            lines.insert(sig_end + 1, '    let state = db;')
            inserted += 1
        open(f, 'w').write('\n'.join(lines))
    print(f'6) state 绑定 round{_round}: {inserted} 处')
    if inserted == 0:
        break

r = subprocess.run(['cargo', 'check', '-p', 'trace-core', '--all-targets'], capture_output=True, text=True)
print('剩余错误:', len([l for l in r.stderr.split('\n') if l.startswith('error')]))