import { useEffect, useState } from "react";
import { S } from "../data";
import { COLOR } from "../utils/status";
import { isPdfAvailable, renderPdfPage } from "../utils/pdfRender";
import PageSnapshot from "./PageSnapshot";

// 真实 PDF 页面渲染 + TraceView bbox 高亮
// bbox 数据基于 595×842 网格（x,y,w,h），按真实页面尺寸等比映射到 PDF 版面
export default function PdfPage({ pdfPath, side, page, bbox, headText, status }) {
  const [state, setState] = useState({ phase: "idle" }); // idle | loading | ok | fallback
  const canLoad = isPdfAvailable() && pdfPath;

  useEffect(() => {
    let cancelled = false;
    if (!canLoad) {
      setState({ phase: "fallback" });
      return;
    }
    setState({ phase: "loading" });
    renderPdfPage(pdfPath, page)
      .then((r) => !cancelled && setState({ phase: "ok", ...r }))
      .catch((e) => {
        console.error(
          "PDF 页面加载失败",
          pdfPath,
          page,
          "name=" + (e && e.name),
          "msg=" + (e && e.message),
          "stack=" + (e && e.stack)
        );
        if (!cancelled)
          setState({ phase: "fallback", reason: e && e.message ? e.message : String(e) });
      });
    return () => {
      cancelled = true;
    };
  }, [pdfPath, page, canLoad]);

  if (state.phase !== "ok") {
    // 加载中 / 无 PDF / 加载失败：回退模拟版面快照
    return (
      <>
        <PageSnapshot side={side} page={page} bbox={bbox} headText={headText} status={status} />
        {state.phase === "loading" && (
          <div className="snap-cap" style={{ color: "var(--accent)" }}>
            正在加载真实 PDF 页面…
          </div>
        )}
        {state.phase === "fallback" && (
          <div className="snap-cap" style={{ color: "var(--muted)" }}>
            {pdfPath ? "PDF 加载失败，显示模拟版面" : "无真实 PDF（显示模拟版面）"}
          </div>
        )}
      </>
    );
  }

  // 真实页面：图片 + bbox 高亮（595×842 网格 → 真实页面尺寸）
  const W = S.layout.page_size.width;
  const H = S.layout.page_size.height;
  const sx = state.width / W;
  const sy = state.height / H;
  let hl = null;
  if (bbox) {
    const c = COLOR[status] || COLOR.gray;
    hl = (
      <div
        className="bbox-hl"
        style={{
          left: ((bbox[0] * sx) / state.width) * 100 + "%",
          top: ((bbox[1] * sy) / state.height) * 100 + "%",
          width: ((bbox[2] * sx) / state.width) * 100 + "%",
          height: ((bbox[3] * sy) / state.height) * 100 + "%",
          borderColor: c,
          background: c + "1f",
        }}
      >
        <span className="lbl" style={{ background: c }}>
          TraceView 定位
        </span>
      </div>
    );
  }

  const cap = bbox
    ? "P." +
      page +
      " · 真实 PDF 页面（" +
      Math.round(state.width) +
      "×" +
      Math.round(state.height) +
      "pt）· bbox[x=" +
      bbox[0] +
      ", y=" +
      bbox[1] +
      ", w=" +
      bbox[2] +
      ", h=" +
      bbox[3] +
      " @595×842网格] · " +
      S.layout.traceview_version
    : "P." + page + " · 真实 PDF 页面 · 未定位到相关区域";

  return (
    <div className="snap-wrap">
      <div className="page-snap" style={{ aspectRatio: state.width + "/" + state.height }}>
        <img
          src={state.dataUrl}
          alt={"P." + page}
          style={{ position: "absolute", inset: 0, width: "100%", height: "100%" }}
        />
        {hl}
      </div>
      <div className="snap-cap">{cap}</div>
    </div>
  );
}
