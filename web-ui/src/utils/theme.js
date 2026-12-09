// ============================================================================
// 主题（macOS HIG：跟随系统浅色/深色外观）
// ----------------------------------------------------------------------------
// 监听 prefers-color-scheme，在 <html> 上挂/摘 .dark class —— styles.css 的
// .dark 令牌块与 slate 覆盖层据此生效。系统外观切换即时响应，无需重启。
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/main.jsx
// ============================================================================
export function initTheme() {
  const mq = window.matchMedia("(prefers-color-scheme: dark)");
  const apply = () => document.documentElement.classList.toggle("dark", mq.matches);
  apply();
  if (mq.addEventListener) mq.addEventListener("change", apply);
  else if (mq.addListener) mq.addListener(apply); // 兜底旧 WebKit
}
