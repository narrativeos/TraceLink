// ============================================================================
// LatexText：渲染含内联 LaTeX 的文本（无 $...$ 定界符的裸 LaTeX）
// ----------------------------------------------------------------------------
// PDF 文本层抽取产物常含裸 LaTeX 命令（\mathrm { S F } _ { 6 }、U _ { \mathrm { m } }、
// \tan \delta 等），且字符间带抽取空格（1 0、m i n）。本组件：
//   1. 检测「含 \command 的连续数学字符段」（CJK / 全角标点 / 换行天然截断）；
//   2. 数学段用 KaTeX 渲染（数学模式下空格被忽略，抽取空格无影响）；
//   3. 渲染失败逐级回退：整段失败 → 按 \command 边界拆分逐段渲染 → 仍失败显示原文，
//      保证损坏数据（如 \Omegao）不破坏布局。
// 无反斜杠的文本走快速路径（原样输出，零开销）。
// ============================================================================
import { useMemo } from "react";
import katex from "katex";
import "katex/dist/katex.min.css";

// 数学字符集：ASCII 字母/数字/空格 + 常见数学符号（含 / ：U_m / \sqrt{3} 这类分式）。
// 不含换行（防止数学段跨行吞并下一行文本）、不含引号（防止引号内文本误判）。
const MATH_CHAR = /[A-Za-z0-9 \t{}^_\\~|()[\]=+*.,:;!?<>&%$#@/-]/;
const HAS_CMD = /\\[a-zA-Z]/;

// 切分文本为 [{type:'math'|'text', value}] 段
function splitSegments(text) {
  const segs = [];
  let i = 0;
  const n = text.length;
  while (i < n) {
    if (MATH_CHAR.test(text[i])) {
      let j = i;
      while (j < n && MATH_CHAR.test(text[j])) j++;
      const run = text.slice(i, j);
      segs.push({ type: HAS_CMD.test(run) ? "math" : "text", value: run });
      i = j;
    } else {
      let j = i;
      while (j < n && !MATH_CHAR.test(text[j])) j++;
      segs.push({ type: "text", value: text.slice(i, j) });
      i = j;
    }
  }
  return segs;
}

// trust:false 显式写出（当前 KaTeX 0.18.7 的默认值）：它是「输出去哪」的开关——
// \href / \includegraphics / \url 会渲染成可点击链接与外部图片请求。输入是不可信
// PDF 的文本层，一旦 KaTeX 升级改了默认值，这里就成了 XSS 出口（WP-02 / E1）。
// 其余 KaTeX 选项不写：未知键会被静默忽略，写了等于没写。
function tryKatex(s) {
  try {
    return katex.renderToString(s, { throwOnError: true, strict: false, trust: false });
  } catch {
    return null;
  }
}

const katexSpan = (html, key) => <span key={key} dangerouslySetInnerHTML={{ __html: html }} />;
const textSpan = (text, key) => <span key={key}>{text}</span>;

// 渲染单个命令片段：整段失败时尝试「更短的命令名前缀」——
// 抽取污染会把杂字符粘进命令名（如 \Omegao = \Omega + 杂字符 o），
// 找到能渲染的最长前缀后，剩余字符按普通文本展示（\Omegao → Ω + "o"）
function renderCommandPart(part, key) {
  const html = tryKatex(part);
  if (html != null) return [katexSpan(html, key)];
  const m = part.match(/^\\[a-zA-Z]+/);
  if (m) {
    const cmd = m[0];
    const rest = part.slice(cmd.length);
    for (let len = cmd.length - 1; len >= 2; len--) {
      const html2 = tryKatex(cmd.slice(0, len) + rest);
      if (html2 != null) return [katexSpan(html2, key), textSpan(cmd.slice(len), key + "r")];
    }
  }
  return [textSpan(part, key)]; // 彻底失败：原文展示
}

// 渲染单个数学段 → React 节点数组
// 整段渲染失败时按 \command 边界拆分，逐段尝试（如 "2 0 \mu \Omegao" → "20 μΩ" + "o"）
function renderMathSegment(seg) {
  const whole = tryKatex(seg);
  if (whole != null) return [katexSpan(whole, "w")];
  const parts = seg.split(/(?=\\[a-zA-Z]+)/).filter(Boolean);
  return parts.flatMap((part, i) =>
    part.startsWith("\\") ? renderCommandPart(part, i) : [textSpan(part, i)]
  );
}

export default function LatexText({ text, className }) {
  const nodes = useMemo(() => {
    if (!text || typeof text !== "string" || !text.includes("\\")) return null;
    return splitSegments(text).map((seg, i) =>
      seg.type === "math" ? (
        <span key={i} className="latex-seg">
          {renderMathSegment(seg.value)}
        </span>
      ) : (
        <span key={i}>{seg.value}</span>
      )
    );
  }, [text]);

  if (!nodes) return <span className={className}>{text}</span>;
  return <span className={className}>{nodes}</span>;
}
