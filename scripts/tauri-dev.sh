#!/usr/bin/env bash
# ============================================================================
# tauri dev 的无 CLI 等价物
# ----------------------------------------------------------------------------
# 为什么不用 `pnpm tauri dev`：tauri-cli 的项目发现要求子目录名叫 src-tauri，
# 而三位一体布局把桌面端命名为 desktop-app/（角色命名优先）。symlink 补救也不行
# ——CLI 用逻辑路径与 cargo metadata 的真实路径做字符串匹配，symlink 永远对不上
# （2.11 与 2.13 实测同病）。
#
# tauri dev 的本质就两件事：
#   ① vite dev server（1420，beforeDevCommand 干的事）
#   ② cargo run（debug 编译 ⇒ tauri 运行时读 build.rs 内嵌的 devUrl 连 1420）
# CLI 额外注入的签名密钥等 env 只在 bundle/build 需要，dev 用不上。
# ============================================================================
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

# ① 释放 1420 端口并起 vite dev server
node "$ROOT/web-ui/scripts/free-port.mjs"
(cd "$ROOT/web-ui" && pnpm dev) &
VITE_PID=$!
cleanup() { kill "$VITE_PID" 2>/dev/null || true; wait "$VITE_PID" 2>/dev/null || true; }
trap cleanup EXIT INT TERM

# ② cargo run（与 CLI 的 DevCommand 同口径：--no-default-features）
cd "$ROOT"
exec cargo run -p tracelink --no-default-features --color always