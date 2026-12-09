// ============================================================================
// useSplit：左右分栏可拖拽调整宽度（标准 / 报告详情「原文对照」用）
// ----------------------------------------------------------------------------
// 返回 { pct, containerRef, dividerProps }：
//   pct          左栏占容器宽度百分比（受 minPct / maxPct 约束）
//   containerRef 挂在最外层 flex 容器上（拖拽时测量其宽度）
//   dividerProps 挂在中间分隔条上（onMouseDown 启动拖拽，onDoubleClick 复位）
// 拖拽期间给 <body> 加 .split-dragging（全局 col-resize 光标 + 禁文本选中）。
// 左栏宽度变化会触发 PDF 侧 ResizeObserver 按新宽度重渲染（见各详情弹窗）。
// ============================================================================
import { useState, useRef, useCallback } from "react";

export default function useSplit({ initialPct = 58, minPct = 25, maxPct = 75 } = {}) {
  const [pct, setPct] = useState(initialPct);
  const containerRef = useRef(null);

  const onDividerMouseDown = useCallback(
    (e) => {
      e.preventDefault();
      const container = containerRef.current;
      if (!container) return;
      const rect = container.getBoundingClientRect();
      if (rect.width <= 0) return;
      const onMove = (ev) => {
        const p = ((ev.clientX - rect.left) / rect.width) * 100;
        setPct(Math.max(minPct, Math.min(maxPct, p)));
      };
      const onUp = () => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        document.body.classList.remove("split-dragging");
      };
      document.body.classList.add("split-dragging");
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [minPct, maxPct]
  );

  const dividerProps = {
    onMouseDown: onDividerMouseDown,
    onDoubleClick: () => setPct(initialPct),
  };

  return { pct, containerRef, dividerProps };
}
