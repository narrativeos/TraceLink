#!/usr/bin/env bash
# ============================================================================
# 质量门禁：本地与 CI 的**唯一步骤真源**（WP-07 · 问题 D2）
# ----------------------------------------------------------------------------
# 用法：./check.sh [full|quick|rust|frontend|coverage]
#   full     = rust + frontend（默认）
#   rust     = cargo fmt --check + clippy(-D warnings) + cargo test（全目标）
#   frontend = ESLint + Prettier + 前端单测 + 黄金集评测 + strict 召回门禁
#   quick    = 只跑秒级静态检查（fmt / clippy / lint / prettier），不跑测试
#   coverage = rust 侧覆盖率报告（只报不设阈值 · D6；未装 cargo-llvm-cov 则跳过）
#
# 为什么 CI 改成调本脚本：原先两边各写一份步骤清单，本地比 CI 少跑三项
# （前端单测 / eval-matching / strict 召回），于是「本地绿、CI 红」成为常态 ——
# 门禁一旦不可信，开发者就开始忽略它。步骤只此一份，不可能再漂移
# （由 tests/test-gate.mjs 钉住：CI 里出现任何内联门禁命令即红）。
#
# 失败语义：所有步骤都跑完再汇总（一次运行看到全部问题），任一失败退出码 1。
# ============================================================================
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
MODE="${1:-full}"
FAILED=0

run() { # run <描述> <命令...> —— 一律以退出码判定。
    # 旧写法把 eslint 的输出喂给 `grep -qE "行:列 error"`：退出码被管道吞掉，
    # reporter 一换、或报错不带行号列格式，就静默放行。门禁只会漏到下一次真出事。
    local label="$1"; shift
    echo "▶ $label"
    if "$@" 2>&1 | sed 's/^/    /'; then
        echo "✓ $label"
    else
        echo "✗ $label"
        FAILED=1
    fi
    echo ""
}

rust_steps() {
    cd "$ROOT"
    # WP-2 后是 cargo workspace：fmt/clippy/test 在根一把跑全成员
    run "cargo fmt --check" cargo fmt --check
    run "cargo clippy --all-targets (-D warnings)" cargo clippy --all-targets -- -D warnings
    # 与 CI 同口径跑全目标：`--lib` 会漏掉 tests/ 下的集成测试（real-data-*）。
    run "cargo test（全目标）" cargo test
}

frontend_steps() {
    cd "$ROOT/web-ui"
    # WP-2 后前端在 web-ui/：ESLint/Prettier/单测/评测全在 web-ui 目录跑
    # --max-warnings 0：warning 挂账会积成噪声，噪声教会人忽略黄（与 WP-07 同族）
    run "ESLint" npx eslint src/ --max-warnings 0
    run "Prettier" npx prettier --check src/
    run "前端单测（test-*/e2e-*/eval-*）" node tests/run.mjs
    run "匹配评测（golden 集）" node tests/eval-matching.mjs
    # 预筛召回门禁已移到 Rust 侧 desktop-app/tests/golden_prefilter.rs（随 cargo test 跑，量生产 prefilter()）；
    # 原 scripts/eval/run.mjs 已于 WP-1 退役删除（它量的是已删的前端克隆件 candidateSet.js），此处不再引用。
    # WP-10：文档里那几个数字（schema 版本 / 规则数 / 文件数）由代码生成，
    # 改了代码不 --write 就红。漂移从此是可检出的，而不是"下次顺手修"。
    run "文档事实与代码一致（doc-facts）" node scripts/doc-facts.mjs --check
}

static_only() {
    cd "$ROOT"
    run "cargo fmt --check" cargo fmt --check
    run "cargo clippy --all-targets (-D warnings)" cargo clippy --all-targets -- -D warnings
    cd "$ROOT/web-ui"
    run "ESLint" npx eslint src/ --max-warnings 0
    run "Prettier" npx prettier --check src/
}

coverage_step() {
    cd "$ROOT"
    echo "▶ cargo llvm-cov（只报不设阈值）"
    if ! command -v cargo-llvm-cov >/dev/null 2>&1; then
        echo "    跳过：未安装 cargo-llvm-cov（cargo install cargo-llvm-cov）"
        echo ""
        return 0
    fi
    if cargo llvm-cov --summary-only 2>&1 | sed 's/^/    /'; then
        echo "✓ 覆盖率已报告（不设阈值：先建立可见性，再谈门限）"
    else
        echo "✗ cargo llvm-cov 运行失败"
        FAILED=1
    fi
    echo ""
}

echo "━━━ 质量门禁（${MODE}）━━━"
echo ""

case "$MODE" in
    full)     rust_steps; frontend_steps ;;
    quick)    static_only ;;
    rust)     rust_steps ;;
    frontend) frontend_steps ;;
    coverage) coverage_step ;;
    *)        echo "未知模式：${MODE}（可用：full | quick | rust | frontend | coverage）" >&2
              exit 2 ;;
esac

if [ "$FAILED" -ne 0 ]; then
    echo "━━━ ✗ 门禁未通过 ━━━"
    exit 1
else
    echo "━━━ ✓ 门禁全部通过 ━━━"
fi
