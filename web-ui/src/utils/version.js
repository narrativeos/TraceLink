// ============================================================================
// 应用版本号（前端单一事实来源：package.json，与 src-tauri/tauri.conf.json 保持同步）
// 供打印报告 / PDF 等展示 App 版本的位置使用，避免硬编码导致版本漂移。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/PrintReportSections.jsx

import pkg from "../../package.json";

export const APP_VERSION = pkg.version;
