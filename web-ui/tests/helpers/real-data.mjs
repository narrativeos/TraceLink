// ============================================================================
// 真实数据测试的前置条件接缝（唯一判据点）
// ----------------------------------------------------------------------------
// 「本机 tracelink.db 里有没有这份数据」是**环境前置条件**，不是行为断言。
// 原先每个测试各写一份守卫（只看 DB 文件在不在），结果：文件在、表空 ⇒ 崩或假绿，
// 本机 `./check.sh full` 恒红 ⇒ 人会学会忽略红（WP-07「只会绿的门禁」的反面同族）。
//
// 契约（Rust 侧 src-tauri/tests/real-data-preflight.rs 实现同一份环境变量，
// 由 tests/test-real-data-gates.mjs 钉住两侧不得分叉）：
//   TRACELINK_DB=路径              指定库；不存在 ⇒ 前置不成立
//   TRACELINK_REQUIRE_REAL_DATA=1  前置不成立 ⇒ 红（默认 exit 1）
//                                  用于"这台机器本该有数据"的场合 —— skip 不能是藏红的第二个抽屉
//   默认                           前置不成立 ⇒ 打印 `SKIP: <原因>` 并 exit 0
// 判据是**具体那一行数据在不在**（标准 / 条款 / 报告），不是"DB 文件在不在"。
// ============================================================================
import { execSync } from "child_process";
import { existsSync } from "fs";
import { defaultDbPath } from "../../scripts/lib/paths.mjs";

export const REQUIRE_ENV = "TRACELINK_REQUIRE_REAL_DATA";

/** 库路径（测试自己不需要判在不在，交给 precondition / query） */
export const dbPath = () => process.env.TRACELINK_DB || defaultDbPath();

/**
 * 前置条件是否成立 —— 唯一入口。
 * `probe()` 是「这份数据在不在」的查询，返回真值表示可以跑。
 * 不成立时**就地结束进程**（按契约 skip 或 fail），调用点之后的代码不再执行。
 */
export function requireRealData(label, probe) {
  const path = dbPath();
  let ok = false;
  let reason = "";
  if (!existsSync(path)) {
    reason = `库文件不存在（${path}，设 TRACELINK_DB 可指定）`;
  } else {
    try {
      ok = Boolean(probe(path));
    } catch (e) {
      // sqlite3 CLI 缺失 / 表不存在：同样是环境前置，而不是被测行为
      reason = `查不到「${label}」（${String(e.message).split("\n")[0]}）`;
    }
    if (!ok && !reason) reason = `库内无「${label}」`;
  }
  if (ok) return path;
  finishMissing(reason);
}

/** 前置不成立时的终局：默认显式 skip，require 模式下红。 */
export function finishMissing(reason) {
  if (process.env[REQUIRE_ENV] === "1") {
    console.log(`FAIL: 缺真实数据前置 —— ${reason}（${REQUIRE_ENV}=1）`);
    process.exit(1);
  }
  console.log(`SKIP: 缺真实数据前置 —— ${reason}`);
  process.exit(0);
}

/** 跑 sqlite3 取行；调用点用于取数据，不用于判前置（前置走 requireRealData）。 */
export function query(sql) {
  const o = execSync(`sqlite3 -json "${dbPath()}" "${sql}"`, {
    encoding: "utf8",
    maxBuffer: 50 * 1024 * 1024,
  }).trim();
  return o ? JSON.parse(o) : [];
}

/**
 * 工具类前置条件（如 sqlite3 CLI 不在 PATH）。
 * 与数据前置同一套措辞和退出码 —— 否则运行器数不到它，skip 就又变成静默的。
 */
export function requireTool(cmd, versionArgs = ["--version"]) {
  try {
    execSync(`${cmd} ${versionArgs.join(" ")}`, { stdio: "ignore" });
  } catch {
    finishMissing(`命令不可用：${cmd}`);
  }
}
