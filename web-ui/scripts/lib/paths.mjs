// ============================================================================
// TraceLink 专属项目文件夹路径的唯一真源（JS 侧）
// ----------------------------------------------------------------------------
// 与 Rust 侧 src-tauri/src/paths.rs 同规则：
//   TRACELINK_HOME 环境变量  >  ~/.TraceLink
// 测试/脚本的缺省库路径都从这里取 —— 各处手写副本正是历史漂移成因。
// ============================================================================
import os from "os";
import path from "path";

export const ENV_HOME = "TRACELINK_HOME";
export const HOME_DIR_NAME = ".TraceLink";
export const DB_FILE_NAME = "tracelink.db";

export function traceLinkHome() {
  const v = process.env[ENV_HOME];
  if (v && v.trim()) return v;
  return path.join(os.homedir(), HOME_DIR_NAME);
}

export function defaultDbPath() {
  return path.join(traceLinkHome(), DB_FILE_NAME);
}

/** 项目文件夹一级子目录（与 Rust 侧 paths::SUBDIRS 同步） */
export const SUBDIRS = ["files", "backups", "parse", "exports"];
