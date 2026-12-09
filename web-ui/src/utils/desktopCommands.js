// ============================================================================
// 桌面命令分发（macOS HIG §1/§1.2）：菜单栏事件 + 全局快捷键 → 应用动作
// ----------------------------------------------------------------------------
// 两条入口共用同一命令表：
//   1. Rust 菜单栏（src-tauri/src/lib.rs::build_menu）经 `menu://command` 事件转发；
//   2. 全局 keydown —— 浏览器模式下的兜底，也负责菜单未挂的 ⌘1-9；Tauri 下两条入口
//      可能都命中同一命令，故 fire() 内做 300ms 去重（见下）。
//      文本编辑场景让位：可编辑目标里只保留「设置 / 帮助」两条应用级命令。
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/App.jsx, src/components/ShortcutHelpDialog.jsx
// ============================================================================
import { useCallback, useEffect, useRef } from "react";
import { onEvent } from "../persistence/transport.js";
import { isTauri } from "../persistence";

// 快捷键总览（菜单「帮助 → 快捷键总览」与 ⌘⇧/ 共用）。渲染成常驻弹窗（ShortcutHelpDialog）
// 而不是 toast —— 参考类内容不该在用户读完之前就自己消失（HIG：让用户按自己的节奏读）。
export const SHORTCUT_HELP = [
  ["⌘I", "导入标准产物"],
  ["⌘⇧I", "导入报告产物"],
  ["⌘E", "导出 PDF"],
  ["⌘,", "设置"],
  ["⌘⇧L", "数据资料库"],
  ["⌘⇧H", "会话历史"],
  ["⌘1 – 8", "按列表序切换会话"],
  ["⌘9", "切到最新会话"],
  ["⌘⇧/", "打开本总览"],
];

// keydown → 命令 id 映射（[键, 是否要求 Shift]）；⌘/Ctrl 均可
const KEY_MAP = [
  [",", false, "open_settings"],
  ["i", false, "import_standard"],
  ["i", true, "import_report"],
  ["e", false, "export_pdf"],
  ["l", true, "open_library"],
  ["h", true, "open_history"],
  ["/", true, "open_help"],
];

// 快捷键在文本编辑场景让位（HIG：快捷键不得劫持输入）：可编辑目标里只保留这两条
// 应用级命令，其余（导入 / 导出 / ⌘1-9 切会话）交回输入框，避免打字时弹窗跳出来。
const EDITABLE_ALLOWED = new Set(["open_settings", "open_help"]);

function isEditableTarget(el) {
  if (!el) return false;
  if (el.isContentEditable) return true;
  const tag = (el.tagName || "").toUpperCase();
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
}

/**
 * @param {Record<string, function>} actions 命令 id → 处理函数；
 *   特殊命令 select_session(n:1-9) 由调用方按会话列表解析。
 */
export function useDesktopCommands(actions) {
  const ref = useRef(actions);
  ref.current = actions;
  // 双触发去重：Tauri 下菜单 accelerator 与 window keydown 可能都命中同一命令。
  // 打开弹窗类动作幂等，但导出等动作跑两遍代价不小 ⇒ 同一命令 300ms 内只执行一次。
  const lastAt = useRef(new Map());

  const fire = useCallback((id, ...args) => {
    const fn = ref.current[id];
    if (!fn) return;
    const now = Date.now();
    if (now - (lastAt.current.get(id) || 0) < 300) return;
    lastAt.current.set(id, now);
    fn(...args);
  }, []);

  // 入口 1：Rust 菜单事件（仅 Tauri）
  useEffect(() => {
    if (!isTauri) return;
    let unlisten = null;
    onEvent("menu://command", (payload) => fire(payload))
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, [fire]);

  // 入口 2：全局快捷键（浏览器兜底 + 菜单未挂的 ⌘1-9）
  useEffect(() => {
    const onKey = (e) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
      const editable = isEditableTarget(e.target);
      const k = (e.key || "").toLowerCase();
      for (const [key, shift, cmd] of KEY_MAP) {
        if (k === key && e.shiftKey === shift) {
          if (editable && !EDITABLE_ALLOWED.has(cmd)) return;
          if (!ref.current[cmd]) return;
          e.preventDefault();
          fire(cmd);
          return;
        }
      }
      if (!e.shiftKey && k >= "1" && k <= "9") {
        if (editable) return; // 打字时不劫持 ⌘数字（切会话会丢弃当前视图）
        if (!ref.current.select_session) return;
        e.preventDefault();
        fire("select_session", Number(k));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [fire]);
}
