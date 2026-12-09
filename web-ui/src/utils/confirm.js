// ============================================================================
// 确认对话框统一封装
// ----------------------------------------------------------------------------
// Tauri WKWebView（macOS）不支持浏览器原生 window.confirm/alert/prompt
// （会静默返回 false，导致删除/取消操作被静默阻止、无任何提示）。
// 本封装在 Tauri 环境使用 @tauri-apps/plugin-dialog 的 confirm()（原生对话框），
// 浏览器开发模式回退到 window.confirm()。
//
// 注意：Tauri 路径为异步，调用方必须 `await confirmDialog(...)`。
// 权限：plugin-dialog 2.7.x 的 confirm() 底层走 `message` 命令，
// 由 capability 的 `dialog:default`（含 allow-message）覆盖，无需额外权限。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/DataLibraryPanel.jsx, src/components/DomainManageDialog.jsx, src/components/Header.jsx, src/components/MatrixProgress.jsx, src/components/PipelineProgressCard.jsx, src/components/SessionHistoryPanel.jsx, src/components/import/AlignStep.jsx, src/hooks/useOntologyManage.js, src/utils/egressConfirm.js

import { isTauri } from "../persistence";

/**
 * 弹出原生确认对话框。
 * @param {string} message 提示文案（支持 \n 换行）
 * @param {string} [title="确认"] 对话框标题
 * @returns {Promise<boolean>} 用户是否点击「确定」
 */
export async function confirmDialog(message, title = "确认") {
  if (isTauri) {
    const { confirm: tauriConfirm } = await import("@tauri-apps/plugin-dialog");
    return tauriConfirm(message, { title });
  }
  return window.confirm(message);
}
