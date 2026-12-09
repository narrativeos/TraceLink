// ============================================================================
// usePdfCompare：原文对照分栏公共逻辑（标准 / 报告详情共用）
// ----------------------------------------------------------------------------
// 封装：PDF 路径查询 + 页面渲染 + 左栏宽度自适应 + 分栏拖拽 + 对话框缩放
// 参数：
//   open          对话框是否打开
//   pdfPathQuery  异步函数，返回 { path, fileName, exists } | null
//   logPrefix     控制台日志前缀（如 "StandardDetail"）
// 返回：
//   pdfInfo, pdfReady, page, setPage, numPages, pageState, paneWidth,
//   jumpInput, setJumpInput, pdfBoxRef, pdfUrl,
//   pct, containerRef, dividerProps,       ← useSplit
//   resizeStyle, handleProps, resetSize,   ← useDialogResize
//   gotoPage
// ============================================================================
import { useState, useRef, useEffect, useCallback } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { isTauri } from "../persistence";
import { renderPdfPage } from "../utils/pdfRender";
import useSplit from "./useSplit";
import useDialogResize from "./useDialogResize";

export default function usePdfCompare({ open, pdfPathQuery, logPrefix = "PdfCompare" }) {
  const [pdfInfo, setPdfInfo] = useState(null);
  const [pdfReady, setPdfReady] = useState(false);
  const [page, setPage] = useState(1);
  const [numPages, setNumPages] = useState(0);
  const [pageState, setPageState] = useState({ phase: "idle" });
  const [jumpInput, setJumpInput] = useState("");
  const [paneWidth, setPaneWidth] = useState(0);
  const pdfBoxRef = useRef(null);
  const resizeTimer = useRef(null);

  const { pct, containerRef, dividerProps } = useSplit();
  const { style: resizeStyle, handleProps, reset: resetSize } = useDialogResize();

  // ---- 打开时重置 + 查询 PDF 路径 ----
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    setPdfReady(false);
    setPdfInfo(null);
    setPage(1);
    setNumPages(0);
    setPageState({ phase: "idle" });
    setJumpInput("");
    setPaneWidth(0);
    (async () => {
      const info = isTauri ? await pdfPathQuery().catch(() => null) : null;
      if (!cancelled) {
        setPdfInfo(info);
        setPdfReady(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [open, pdfPathQuery]);

  // ---- 左栏宽度自适应：按面板实测宽度渲染 PDF（1:1 清晰），窗口/面板变化时防抖重渲染 ----
  useEffect(() => {
    if (!open) return;
    let ro = null;
    let retryIv = null;
    const trySetup = () => {
      const node = pdfBoxRef.current;
      if (!node) return false;
      const measure = () => {
        const w = Math.floor(node.clientWidth - 24);
        if (w > 0) setPaneWidth((prev) => (Math.abs(prev - w) >= 8 ? w : prev));
      };
      measure();
      ro = new ResizeObserver(() => {
        clearTimeout(resizeTimer.current);
        resizeTimer.current = setTimeout(measure, 200);
      });
      ro.observe(node);
      return true;
    };
    if (!trySetup()) {
      let n = 0;
      retryIv = setInterval(() => {
        if (trySetup() || ++n >= 10) clearInterval(retryIv);
      }, 100);
    }
    return () => {
      ro?.disconnect();
      if (retryIv) clearInterval(retryIv);
      clearTimeout(resizeTimer.current);
    };
  }, [open]);

  // 兜底：1.5s 后仍没测到宽度 → 用默认宽度
  useEffect(() => {
    if (!open) return;
    const t = setTimeout(() => {
      setPaneWidth((w) => {
        if (w > 0) return w;
        console.warn(`[${logPrefix}] paneWidth 测量失败，回退默认宽度 900`);
        return 900;
      });
    }, 1500);
    return () => clearTimeout(t);
  }, [open, logPrefix]);

  // ---- PDF 页面渲染 ----
  const pdfUrl = pdfInfo?.exists && isTauri ? convertFileSrc(pdfInfo.path) : null;
  useEffect(() => {
    if (!open || !pdfUrl || !paneWidth) return;
    let cancelled = false;
    setPageState({ phase: "loading" });
    console.info(`[${logPrefix}] 开始渲染 page=${page} width=${paneWidth}`);
    const timer = setTimeout(() => {
      if (!cancelled) {
        console.error(`[${logPrefix}] PDF 渲染超时（30s）`);
        setPageState({ phase: "error", reason: "加载超时（30 秒），请关闭后重试" });
      }
    }, 30000);
    renderPdfPage(pdfUrl, page, paneWidth)
      .then((r) => {
        if (cancelled) return;
        clearTimeout(timer);
        console.info(`[${logPrefix}] 渲染完成 page=${page} (${r.width}x${r.height})`);
        setPageState({ phase: "ok", ...r });
        if (r.numPages) setNumPages(r.numPages);
      })
      .catch((e) => {
        if (cancelled) return;
        clearTimeout(timer);
        console.error(`[${logPrefix}] PDF 渲染失败`, e);
        if (numPages && page > numPages) {
          setPage(numPages);
          return;
        }
        setPageState({ phase: "error", reason: e?.message || String(e) });
      });
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [open, pdfUrl, page, paneWidth, numPages, logPrefix]);

  const gotoPage = useCallback(
    (p) => {
      const n = parseInt(p, 10);
      if (!n || n < 1) return;
      setPage(numPages ? Math.min(n, numPages) : n);
    },
    [numPages]
  );

  return {
    pdfInfo,
    pdfReady,
    page,
    setPage,
    numPages,
    pageState,
    paneWidth,
    jumpInput,
    setJumpInput,
    pdfBoxRef,
    pdfUrl,
    pct,
    containerRef,
    dividerProps,
    resizeStyle,
    handleProps,
    resetSize,
    gotoPage,
  };
}
