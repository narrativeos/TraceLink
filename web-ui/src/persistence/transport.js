// ============================================================================
// 传输层：Tauri invoke ↔ HTTP fetch 的统一抽象（WP-3）
// ----------------------------------------------------------------------------
// 三位一体（desktop / web / api-server）共用同一份前端：
//   - 桌面端（Tauri 内嵌）：走 @tauri-apps 的 invoke + listen（现状，零改动）；
//   - 浏览器端（连 api-server）：走 fetch POST /api/<cmd> + EventSource /api/events/<channel>。
// 选择逻辑：`isTauri`（`"__TAURI_INTERNALS__" in window`）——桌面端判定已有，直接复用。
// 业务侧（db.js / 事件订阅方）只 import 本文件，不直接 import @tauri-apps。
// ============================================================================

// ---- Tauri 检测（与拆分前 db.js 的判定一致）----
const isTauriEnv = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// ---- 懒加载 @tauri-apps（浏览器 bundle 不必打包它）----
let tauriInvoke = null;
let tauriListenMod = null;
async function loadTauri() {
  if (!tauriInvoke) {
    const core = await import("@tauri-apps/api/core");
    tauriInvoke = core.invoke;
  }
  if (!tauriListenMod) {
    tauriListenMod = await import("@tauri-apps/api/event");
  }
  return { invoke: tauriInvoke, listen: tauriListenMod.listen };
}

// ============================================================================
// 命令调用：invoke ↔ fetch
// ============================================================================

/**
 * 调用一个后端命令。桌面端 = Tauri invoke；浏览器 = POST /api/<cmd>。
 * 参数形态与 Tauri 一致（对象 → JSON body）。
 * 返回值：桌面端原样；浏览器端解包 `{ data }`（api-server 的响应约定）。
 */
export async function call(cmd, args) {
  if (isTauriEnv) {
    const { invoke } = await loadTauri();
    return invoke(cmd, args);
  }
  // 浏览器：fetch api-server。端点命名 = 命令名原样（不发明新语义）。
  const res = await fetch(`/api/${cmd}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(args ?? {}),
  });
  if (!res.ok) {
    let message = `请求失败：HTTP ${res.status}`;
    try {
      const body = await res.json();
      if (body.error) message = body.error;
    } catch {
      /* 非 JSON 错误体：保持默认 */
    }
    throw new Error(message);
  }
  const body = await res.json();
  // api-server 的响应约定：成功包一层 { data }；错误包一层 { error }
  return body.data !== undefined ? body.data : body;
}

// ============================================================================
// 事件订阅：listen ↔ EventSource
// ============================================================================

/**
 * 订阅一个事件频道。桌面端 = Tauri listen；浏览器 = EventSource SSE。
 * 频道名与拆分前 Tauri 事件名一致（前端 listen 频道名零改动）。
 * 返回解绑函数（与 Tauri 的 unlisten 同形）。
 *
 * SSE 端点：GET /api/events/<channel>（channel 中的 `://` 替换为 `/`，
 * 因为 EventSource 路径段不能含 `:`）。
 */
export async function onEvent(channel, handler) {
  if (isTauriEnv) {
    const { listen } = await loadTauri();
    const unlisten = await listen(channel, (e) => handler(e.payload ?? e));
    return unlisten;
  }
  // 浏览器：EventSource。频道路径 = channel 的 `://` → `/`。
  const path = channel.replace("://", "/");
  const es = new EventSource(`/api/events/${path}`);
  es.onmessage = (e) => {
    let payload;
    try {
      payload = JSON.parse(e.data);
    } catch {
      payload = e.data;
    }
    handler(payload);
  };
  es.onerror = () => {
    // 连接断开：EventSource 自动重连，无需处理；浏览器离线时自然静默。
  };
  return () => es.close();
}

// ============================================================================
// 导出
// ============================================================================

export { isTauriEnv as isTauri };
