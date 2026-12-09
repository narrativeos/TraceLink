// PDF 加载与页面渲染（pdfjs-dist，动态导入，仅实际加载 PDF 时拉取）
// PDF 为项目内静态资源（public/pdfs），fetch 加载 —— Tauri 与浏览器环境通用，无需 fs 授权

// pdfjs 会打印若干“无害但刷屏”的告警，这里精确过滤（保留其它所有告警），
// 避免污染控制台。若希望恢复某条提示，从该列表移除对应子串即可。
//  - "Setting up fake worker."：本方案把 worker 放到主线程运行，属预期行为。
//  - "Unknown type 1 charstring command"：个别 Type1 字体 charstring 解析告警，
//    不影响文本抽取/渲染（已验证 CJK 文本可正常提取）。
//  - "Cannot load system font"：PDF 引用了未内嵌的系统字体（如 SimSun/宋体），
//    macOS 默认未安装该 Windows 字体，pdfjs 会回退到系统 CJK 字体，渲染不受影响。
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/PdfPage.jsx, src/hooks/usePdfCompare.js, src/hooks/useReportDetailData.js

const BENIGN_PDFJS_WARNINGS = [
  "Setting up fake worker",
  "Unknown type 1 charstring command",
  "Cannot load system font",
];
const _origConsoleWarn = console.warn.bind(console);
console.warn = (...args) => {
  const msg = typeof args[0] === "string" ? args[0] : "";
  if (BENIGN_PDFJS_WARNINGS.some((s) => msg.includes(s))) {
    return;
  }
  _origConsoleWarn(...args);
};

let pdfjsPromise = null;
async function getPdfjs() {
  if (!pdfjsPromise) {
    pdfjsPromise = (async () => {
      // 1) 先补齐较新的内置 API（Map.prototype.getOrInsertComputed 等），
      //    必须在 pdfjs 主库 / worker 代码运行前生效。
      await import("./mapPolyfill.js");
      // 2) 主库与 worker 均在“主线程”加载：worker 模块执行后会把
      //    WorkerMessageHandler 挂到 globalThis.pdfjsWorker，pdfjs 检测到后
      //    会自动走“主线程 worker”（fake worker），从而复用同一份 polyfill，
      //    避免独立 worker 上下文缺少该 API 导致
      //    "getOrInsertComputed is not a function"。
      const [pdfjs] = await Promise.all([
        import("pdfjs-dist"),
        import("pdfjs-dist/build/pdf.worker.min.mjs"),
      ]);
      return pdfjs;
    })();
  }
  return pdfjsPromise;
}

const docCache = new Map(); // url -> PDFDocumentProxy
const pageCache = new Map(); // url#page -> { dataUrl, width, height }

export function isPdfAvailable() {
  return true; // fetch 在 Tauri webview 与浏览器中均可用
}

/**
 * 提取 PDF 文本（预检门禁签字识别用）。
 * @param {string} url PDF 地址（与 renderPdfPage 同源）
 * @param {number} [pageNum] 页码（1-based）；缺省取末页（签字/签章通常在末页）
 * @returns {Promise<string>} 页面文本；失败返回空串
 */
export async function extractPdfText(url, pageNum) {
  try {
    const doc = await getPdfDoc(url);
    const n = pageNum || doc.numPages;
    const page = await doc.getPage(Math.min(n, doc.numPages));
    const content = await page.getTextContent();
    return content.items.map((it) => it.str).join(" ");
  } catch (e) {
    console.warn("[pdf] extractPdfText 失败:", e);
    return "";
  }
}

async function getPdfDoc(url) {
  if (docCache.has(url)) {
    console.log("[pdf] docCache HIT", url);
    return docCache.get(url);
  }
  console.log("[pdf] getPdfDoc START fetch", url);
  const [pdfjs, resp] = await Promise.all([getPdfjs(), fetch(url)]);
  console.log("[pdf] fetch done", url, "status", resp.status);
  if (!resp.ok) throw new Error("PDF 下载失败 HTTP " + resp.status + ": " + url);
  const bytes = new Uint8Array(await resp.arrayBuffer());
  console.log("[pdf] getDocument START", url, "bytes", bytes.length);
  const doc = await pdfjs.getDocument({
    data: bytes,
    // 中文标准 PDF 使用 CID 字体，需要 CMap 文件把字符码映射到 Unicode，
    // 否则报 "Ensure that the cMapUrl API parameter is provided"。
    // cmaps 已随项目分发（public/cmaps → dist/cmaps），与 pdfs/ 同为相对静态资源。
    cMapUrl: "cmaps/",
    cMapPacked: true,
  }).promise;
  console.log("[pdf] getDocument OK", url, "numPages", doc.numPages);
  docCache.set(url, doc);
  return doc;
}

// 进行中的渲染（cacheKey → Promise）：并发去重
// StrictMode 双执行 / 快速翻页可能对同一 (页,宽) 发起多次渲染，共享同一 Promise，
// 避免 pdfjs 对同一页并发 render 造成卡死
const pendingRenders = new Map();

// 渲染指定页（1-based）为 dataURL，按 targetWidth 等比缩放
// 缓存键含 targetWidth：同一页在不同渲染宽度下互不污染（窗口自适应场景）
export function renderPdfPage(path, pageNum, targetWidth = 900) {
  const cacheKey = path + "#" + pageNum + "@" + targetWidth;
  if (pageCache.has(cacheKey)) {
    console.log("[pdf] pageCache HIT", cacheKey);
    return Promise.resolve(pageCache.get(cacheKey));
  }
  if (pendingRenders.has(cacheKey)) {
    console.log("[pdf] render in-flight, dedup", cacheKey);
    return pendingRenders.get(cacheKey);
  }
  const p = doRenderPdfPage(path, pageNum, targetWidth, cacheKey).finally(() =>
    pendingRenders.delete(cacheKey)
  );
  pendingRenders.set(cacheKey, p);
  return p;
}

async function doRenderPdfPage(path, pageNum, targetWidth, cacheKey) {
  console.log("[pdf] renderPdfPage START", path, "page", pageNum, "width", targetWidth);
  const doc = await getPdfDoc(path);
  console.log("[pdf] getPage START", path, "page", pageNum);
  const page = await doc.getPage(pageNum);
  console.log("[pdf] getPage OK", path, "page", pageNum);
  const base = page.getViewport({ scale: 1 });
  const scale = targetWidth / base.width;
  const viewport = page.getViewport({ scale });

  const canvas = document.createElement("canvas");
  canvas.width = Math.floor(viewport.width);
  canvas.height = Math.floor(viewport.height);
  const ctx = canvas.getContext("2d");
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  console.log(
    "[pdf] render START",
    path,
    "page",
    pageNum,
    "canvas",
    canvas.width + "x" + canvas.height
  );
  await page.render({ canvas, canvasContext: ctx, viewport }).promise;
  console.log("[pdf] render OK", path, "page", pageNum);

  const result = {
    dataUrl: canvas.toDataURL("image/jpeg", 0.85),
    // 真实页面尺寸（PDF 点），用于把 595×842 网格的 bbox 映射到真实版面
    width: base.width,
    height: base.height,
    // 文档总页数（页码导航用）
    numPages: doc.numPages,
  };
  pageCache.set(cacheKey, result);
  return result;
}
