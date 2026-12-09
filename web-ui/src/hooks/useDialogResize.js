// ============================================================================
// useDialogResize：整个对话框窗口可拖拽调整宽高（右下角手柄）
// ----------------------------------------------------------------------------
// 返回 { size, style, handleProps, reset }：
//   style       应用到 DialogContent：固定 width/height + flex 列布局 + 隐藏溢出
//   handleProps 应用到右下角手柄（onMouseDown 启动拖拽）
//   reset       复位到初始尺寸（弹窗关闭时调用，保证下次打开是默认大小）
// 拖拽期间给 <body> 加 .dlg-resizing（全局 nwse-resize 光标 + 禁文本选中）。
// 注意：内容区分栏需设为 flex:1 / min-height:0 以填满对话框高度（见各详情弹窗）。
// 初始尺寸与上限按「当前视口」实时计算（弹窗常驻挂载，主窗口可能被用户放大/缩小，
// 不能在挂载时固定一次，否则上限会停留在旧的小视口上导致 resize 受限）。
// ============================================================================
import { useState, useRef, useCallback } from "react";

const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));

export default function useDialogResize({ minWidth = 680, minHeight = 420 } = {}) {
  // 初始尺寸与上限：每次调用按当前视口重新计算
  const getBounds = useCallback(() => {
    const vw = typeof window !== "undefined" ? window.innerWidth : 1440;
    const vh = typeof window !== "undefined" ? window.innerHeight : 900;
    return {
      initial: { width: Math.min(1080, vw - 80), height: Math.min(720, vh - 80) },
      maxWidth: Math.max(minWidth, vw - 40),
      maxHeight: Math.max(minHeight, vh - 40),
    };
  }, [minWidth, minHeight]);

  const [size, setSize] = useState(() => getBounds().initial);
  const sizeRef = useRef(size);

  const reset = useCallback(() => {
    const { initial } = getBounds();
    sizeRef.current = initial;
    setSize(initial);
  }, [getBounds]);

  const onHandleMouseDown = useCallback(
    (e) => {
      e.preventDefault();
      e.stopPropagation();
      const start = {
        x: e.clientX,
        y: e.clientY,
        w: sizeRef.current.width,
        h: sizeRef.current.height,
      };
      const onMove = (ev) => {
        const { maxWidth, maxHeight } = getBounds();
        const next = {
          width: clamp(start.w + (ev.clientX - start.x), minWidth, maxWidth),
          height: clamp(start.h + (ev.clientY - start.y), minHeight, maxHeight),
        };
        sizeRef.current = next;
        setSize(next);
      };
      const onUp = () => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        document.body.classList.remove("dlg-resizing");
      };
      document.body.classList.add("dlg-resizing");
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [minWidth, minHeight, getBounds]
  );

  return {
    size,
    style: {
      width: size.width,
      height: size.height,
      maxWidth: "none",
      maxHeight: "none",
      display: "flex",
      flexDirection: "column",
      overflow: "hidden",
    },
    handleProps: { onMouseDown: onHandleMouseDown },
    reset,
  };
}
