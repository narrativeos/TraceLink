import { useEffect, useRef } from "react";
import { ChevronDown, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useBackendLogs, clearBackendLogs } from "../llm/backendLogStore";

// 后端日志面板：底部固定高度抽屉（StatusBar 上方），全局可用。
// 数据来自 backendLogStore（外部 store）——新日志只重渲染本面板，不重渲染整个 App。
// 后端 blog::log 的 log://backend 事件由 App 层监听后 push 进来；终端 eprintln! 仍同步输出供调试。
function formatTime(t) {
  const d = new Date(t);
  const p = (n) => String(n).padStart(2, "0");
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

export default function BackendLogPanel({ open, onClose }) {
  const lines = useBackendLogs();
  const bodyRef = useRef(null);

  // 新日志到达时，若用户停在底部附近则自动滚到底（否则不打断用户回看历史）
  useEffect(() => {
    const el = bodyRef.current;
    if (!el) return;
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 40) {
      el.scrollTop = el.scrollHeight;
    }
  }, [lines]);

  if (!open) return null;

  return (
    <div className="log-panel">
      <div className="drawer-h">
        <h2>后端日志 · {lines.length} 行</h2>
        <div className="drawer-btns">
          <Button variant="ghost" size="icon-sm" title="清空日志" onClick={clearBackendLogs}>
            <Trash2 />
          </Button>
          <Button variant="ghost" size="icon-sm" title="关闭日志面板" onClick={onClose}>
            <ChevronDown />
          </Button>
        </div>
      </div>
      <div className="log-body" ref={bodyRef}>
        {lines.length === 0 ? (
          <div className="log-empty">暂无日志 —— 后端导入 / 对齐 / LLM 调用时会实时显示在这里</div>
        ) : (
          lines.map((l) => (
            <div key={l.id} className="log-line">
              <span className="log-time">{formatTime(l.t)}</span>
              <span className="log-msg">{l.msg}</span>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
