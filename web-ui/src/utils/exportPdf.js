// 一键导出：屏幕外打印版式（#print-root）截图（html2canvas）→ A4 多页 PDF（jspdf）→ 保存
// 打印版式为单栏线性文档（components/PrintReport.jsx），不再截网页界面
// Tauri 环境：系统保存对话框 + fs 插件写文件；浏览器环境：直接触发下载
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/PdfPreviewDialog.jsx

import { S, getSessionDataVersion } from "../data";

// ===== PDF 缓存 =====
// key = report_no + dataVersion；数据变更（bumpSessionDataVersion）后自动失效
let pdfCache = null; // { key: string, blob: Blob, dataUrl: string, pageCount: number }

function cacheKey() {
  const r = S.report;
  return `${r?.report_no || ""}::${getSessionDataVersion()}`;
}

/** 获取缓存的 PDF（若有效），否则返回 null */
export function getCachedPdf() {
  if (pdfCache && pdfCache.key === cacheKey()) return pdfCache;
  return null;
}

/** 写入缓存 */
function setCachedPdf(result) {
  pdfCache = { key: cacheKey(), ...result };
}

// 文件名：TraceLink_对齐检验报告_<报告编号>_<产品型号>.pdf
export function exportFileName() {
  const r = S.report;
  const safe = (s) => String(s || "").replace(/[\\/:*?"<>|\s]+/g, "_");
  return `TraceLink_对齐检验报告_${safe(r.report_no)}_${safe(r.product_model)}.pdf`;
}

// A4 几何（CSS px @96dpi）：794 × 1123
// 顶边距 27px（≈20pt）、底部页脚条 32px（≈24pt），每页内容高 = 1064px
const PAGE_W = 794;
const PAGE_H = 1123;
const MARGIN_TOP = 27;
const FOOTER_H = 32;
const CONTENT_H = PAGE_H - MARGIN_TOP - FOOTER_H;
// 「页首」元素（章节标题 / 表头）距页底不足该距离时整体推到下一页
const BEFORE_ZONE = 90;

// 智能分页：分页边界不切断 data-pb-avoid 元素（表格行 / 分组头 / 指标块），
// data-pb-before 元素（章节标题 / 表头）不孤悬页底
function computePageBreaks(root, totalH) {
  const pages = Math.max(1, Math.ceil(totalH / CONTENT_H));
  const rr = root.getBoundingClientRect();
  const rectsOf = (sel) =>
    [...root.querySelectorAll(sel)].map((el) => {
      const r = el.getBoundingClientRect();
      return { top: r.top - rr.top, bottom: r.bottom - rr.top };
    });
  const avoid = rectsOf("[data-pb-avoid]");
  const before = rectsOf("[data-pb-before]").map((a) => a.top);

  const breaks = [];
  for (let i = 1; i < pages; i++) {
    let b = i * CONTENT_H;
    // 两轮：「页首」调整后再复核「不切断」（调整可能引入新的切穿）
    for (let pass = 0; pass < 2; pass++) {
      for (const a of avoid) {
        if (b > a.top + 4 && b < a.bottom - 4) {
          b = b - a.top < a.bottom - b ? a.top : a.bottom;
        }
      }
      for (const t of before) {
        if (t > b - BEFORE_ZONE && t < b + 4) b = t;
      }
    }
    breaks.push(b);
  }
  // 单调保护：边界调整可能与前一页边界重叠
  for (let i = 1; i < breaks.length; i++) {
    if (breaks[i] <= breaks[i - 1]) breaks[i] = breaks[i - 1] + 1;
  }
  return breaks;
}

/**
 * 异步生成 PDF（不阻塞 UI），带缓存
 * @param {function} [onProgress] 进度回调 (current, total) => void
 * @returns {Promise<{ blob: Blob, dataUrl: string, pageCount: number }>}
 */
export async function generatePdf(onProgress) {
  // 缓存命中：直接返回
  const cached = getCachedPdf();
  if (cached) {
    if (onProgress) onProgress(cached.pageCount, cached.pageCount);
    return cached;
  }

  const [html2canvasMod, { jsPDF }] = await Promise.all([import("html2canvas"), import("jspdf")]);
  const html2canvas = html2canvasMod.default;
  const root = document.getElementById("print-root");
  if (!root) throw new Error("打印版式未就绪");

  const totalH = root.scrollHeight;
  // 超长文档防 canvas 超浏览器上限：必要时降 scale（1588×H 面积 < 150MP）
  const scale = PAGE_W * 2 * (totalH * 2) > 150e6 ? 1 : 2;
  const breaks = computePageBreaks(root, totalH);
  const bounds = [0, ...breaks, totalH];
  const n = bounds.length - 1;

  const pdf = new jsPDF({ orientation: "portrait", unit: "pt", format: "a4" });
  const pageW = pdf.internal.pageSize.getWidth(); // 595.28
  const pageH = pdf.internal.pageSize.getHeight(); // 841.89
  const k = pageW / PAGE_W; // 每 CSS px 对应 pt

  for (let i = 0; i < n; i++) {
    if (i > 0) pdf.addPage();
    const y0 = bounds[i];
    const h = bounds[i + 1] - y0;
    // 逐页截图（每张 canvas ≈3.4MP，规避超长文档单 canvas 尺寸上限）
    const canvas = await html2canvas(root, {
      scale,
      useCORS: true,
      backgroundColor: "#ffffff",
      x: 0,
      y: y0,
      width: PAGE_W,
      height: h,
      windowWidth: PAGE_W,
    });
    pdf.addImage(canvas.toDataURL("image/jpeg", 0.92), "JPEG", 0, MARGIN_TOP * k, pageW, h * k);
    // 页脚（仅 ASCII，jsPDF 默认字体安全）
    pdf.setFontSize(8);
    pdf.setTextColor(120, 120, 120);
    pdf.text("TraceLink - Alignment Report", 40, pageH - 12);
    pdf.text(`Page ${i + 1} / ${n}`, pageW - 40, pageH - 12, { align: "right" });

    // 进度回调 + 让出主线程（避免连续截图卡死 UI）
    if (onProgress) onProgress(i + 1, n);
    if (i < n - 1) {
      await new Promise((r) => requestAnimationFrame(r));
    }
  }

  const blob = pdf.output("blob");
  const dataUrl = pdf.output("dataurlstring");
  const result = { blob, dataUrl, pageCount: n };
  setCachedPdf(result);
  return result;
}

/**
 * 保存 PDF 到磁盘（Tauri: 系统保存对话框；浏览器: 下载）
 * @param {Blob} blob
 * @returns {Promise<string|null>} 保存路径/文件名，null 表示用户取消
 */
export async function savePdf(blob) {
  const filename = exportFileName();

  if (window.__TAURI_INTERNALS__) {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const { invoke } = await import("@tauri-apps/api/core");
    const path = await save({
      defaultPath: filename,
      filters: [{ name: "PDF 文档", extensions: ["pdf"] }],
    });
    if (!path) return null; // 用户取消
    const bytes = new Uint8Array(await blob.arrayBuffer());
    await invoke("save_export_file", { path, data: bytes });
    return path;
  }

  // 浏览器环境：直接下载
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = filename;
  a.click();
  URL.revokeObjectURL(a.href);
  return filename;
}

/**
 * 一键导出（兼容旧调用）：生成 + 保存
 */
export async function exportPrintReport() {
  const { blob } = await generatePdf();
  return savePdf(blob);
}
