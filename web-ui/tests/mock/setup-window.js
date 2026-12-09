// 在 db.js 求值前设置 window.__TAURI_INTERNALS__，使 isTauri=true（db 调用走 mock invoke）。
// 本模块无依赖，作为 harness 首个 import 保证副作用先于 matchingGraph 的依赖执行。
globalThis.window = globalThis.window || {};
globalThis.window.__TAURI_INTERNALS__ = globalThis.window.__TAURI_INTERNALS__ || {};