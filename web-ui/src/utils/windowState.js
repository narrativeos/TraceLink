// ============================================================================
// 窗口状态记忆（macOS HIG：窗口尺寸/位置是用户的选择，重启后应保留）
// ----------------------------------------------------------------------------
// 不引入 tauri-plugin-window-state（不加新依赖），用现有 window API：
//   · 启动：读 localStorage 快照 → 恢复尺寸与位置（位置先逐台校验仍落在某个显示器的
//     工作区内，避免拔外接屏 / 换分辨率后窗口开到屏幕外找不回来）；
//   · 运行：onResized/onMoved 防抖回写（物理像素 ÷ scaleFactor 存逻辑像素）。
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/main.jsx
// ============================================================================
import {
  getCurrentWindow,
  availableMonitors,
  LogicalPosition,
  LogicalSize,
} from "@tauri-apps/api/window";
import { isTauri } from "../persistence";

const KEY = "tl.windowState";

// 位置可达性：保存的是逻辑坐标，换屏（拔外接屏 / 改分辨率）后可能落在任何工作区之外，
// 那时窗口会开到看不见的地方且再也拖不回来。逐台显示器校验，命中任一才恢复。
// 用 currentMonitor() 校验是错的 —— 它返回的是窗口**当前**所在的显示器，跨屏场景必然误判。
async function isPositionReachable(x, y) {
  try {
    const monitors = await availableMonitors();
    if (!monitors?.length) return false;
    // 留 120px 余量：坐标落在屏幕最边缘时标题栏已不可见，等于找不回来
    return monitors.some(
      (m) =>
        x >= m.position.x - 60 &&
        y >= m.position.y - 60 &&
        x < m.position.x + m.size.width - 120 &&
        y < m.position.y + m.size.height - 120
    );
  } catch {
    return false; // 读不到显示器信息时宁可不恢复位置（尺寸仍会恢复）
  }
}

export async function initWindowState() {
  if (!isTauri) return;
  try {
    const w = getCurrentWindow();
    const raw = localStorage.getItem(KEY);
    // 恢复自身会触发 onResized / onMoved —— 这些回写会把「恢复动作」当成用户的新选择存下来
    let restoring = true;
    setTimeout(() => {
      restoring = false;
    }, 1000);
    if (raw) {
      const p = JSON.parse(raw);
      if (p.w > 400 && p.h > 300) await w.setSize(new LogicalSize(p.w, p.h));
      if (Number.isFinite(p.x) && Number.isFinite(p.y) && (await isPositionReachable(p.x, p.y))) {
        await w.setPosition(new LogicalPosition(p.x, p.y));
      }
    }
    let timer = null;
    const save = async () => {
      if (restoring) return;
      try {
        // 最大化时窗口尺寸 = 整屏尺寸，存下来会让下次启动直接以近全屏尺寸打开
        if (await w.isMaximized()) return;
        const [pos, size, mon] = await Promise.all([
          w.outerPosition(),
          w.innerSize(),
          w.currentMonitor(),
        ]);
        const sf = mon?.scaleFactor || 1;
        localStorage.setItem(
          KEY,
          JSON.stringify({
            x: Math.round(pos.x / sf),
            y: Math.round(pos.y / sf),
            w: Math.round(size.width / sf),
            h: Math.round(size.height / sf),
          })
        );
      } catch {
        /* 读窗口状态失败不影响使用 */
      }
    };
    const debounced = () => {
      clearTimeout(timer);
      timer = setTimeout(save, 500);
    };
    await w.onResized(debounced);
    await w.onMoved(debounced);
  } catch {
    /* 浏览器/异常环境静默跳过 */
  }
}
