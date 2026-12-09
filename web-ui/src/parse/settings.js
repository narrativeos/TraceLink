// ============================================================================
// 解析链路设置（MinerU / Popo）：读取 / 保存 / 探活
// ----------------------------------------------------------------------------
// 真源在 Rust（`src-tauri/src/import/parse/settings.rs`）：非密钥字段存 settings 表，
// MinerU apiKey 走 WP-32 密钥存储。`get_parse_settings` 视图**不回传密钥明文**，只回传
// `has_mineru_api_key` + `secret_storage` ⇒ 表单里密钥框留空即「不改动」（红线 R-I8：
// 不得声称已入钥匙串，除非后端这么报）。
// 纯逻辑（默认值 / 出境判定 / 探活提示）在 `defaults.js` 与 `egress.js`，本文件只做 IO
// 并原样再导出：组件从这一处取，测试则直接测纯逻辑层（不经 Tauri 封装）。
// ============================================================================
import { db, isTauri } from "../persistence";
import { PARSE_DEFAULTS } from "./defaults.js";

export { PARSE_DEFAULTS, POPO_MODELS, OCR_MODES } from "./defaults.js";
export { remoteParseHosts, parseEgressNote, probeIssueNote } from "./egress.js";

/**
 * 读取解析设置（浏览器模式返回 null：解析链路只在桌面端存在）
 */
export async function loadParseSettings() {
  if (!isTauri) return null;
  const raw = await db.getParseSettings();
  return raw ? { ...PARSE_DEFAULTS, ...raw } : null;
}

/**
 * 保存解析设置（部分字段合并；mineru_api_key 空串 = 不改动密钥）
 * 返回保存后的最新视图，表单直接以返回值回填
 */
export async function saveParseSettings(patch) {
  return db.saveParseSettings(patch);
}

/**
 * 探活两个解析服务：服务未起不算命令失败，返回 { mineru: {ok:false,error}, popo: {...} }
 */
export async function probeParseServices() {
  return db.probeParseServices();
}
