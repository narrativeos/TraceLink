import { useCallback, useEffect, useState } from "react";
import { S } from "../data";
import { clauseStatus, itemStatus, COLOR } from "../utils/status";

// 溯源连线叠加层：只画当前选中项的映射连线，起止点锚定三栏中的状态点
// 标准侧 .dot(std:KEY) → 矩阵 .light(mx:KEY) → 报告侧 .dot(item:ID)
// 线段颜色 = 非矩阵端的状态色（std↔mx 用条款状态，mx↔item 用报告项状态）

// 越界代位点外移量（px）：容器边缘向外，需大于引导箭头向内容侧的延伸量（15px）+ 真实点半径余量
const OUTSET = 20;
export default function TraceOverlay({ scopeRef, selected, filterMode, session, openStds }) {
  const [paths, setPaths] = useState([]);

  const recompute = useCallback(() => {
    try {
      const scope = scopeRef.current;
      if (!scope || !selected) {
        setPaths([]);
        return;
      }
      const scopeRect = scope.getBoundingClientRect();
      // 最近的滚动/裁剪祖先（overflow-y 为 auto/scroll/hidden），即锚点实际可见范围的边界
      const clipAncestor = (el) => {
        let p = el.parentElement;
        while (p && p !== scope && scope.contains(p)) {
          const ov = getComputedStyle(p).overflowY;
          if (ov === "auto" || ov === "scroll" || ov === "hidden") return p;
          p = p.parentElement;
        }
        return null;
      };
      const pos = (anchor) => {
        const el = scope.querySelector('[data-anchor="' + anchor + '"]');
        // 锚点不可见（如所属标准分组处于 Collapse 折叠态，内容被卸载）→ 视为不存在
        if (!el || !el.getClientRects().length) return null;
        const r = el.getBoundingClientRect();
        if (!r.width && !r.height) return null;
        const a = {
          x: r.left - scopeRect.left,
          y: r.top - scopeRect.top,
          w: r.width,
          h: r.height,
          ex: 0,
          dir: 0,
        };
        // 锚点被滚出所在容器可视范围时（对所有锚点生效）：
        // ex 记录越界距离（px，供连线"随距离渐淡"），dir 记录实际锚点方向（-1 上 / 1 下，供引导箭头）；
        // 代位点外移到容器边缘外 OUTSET px（需大于引导箭头向内容侧的延伸量），避免与内容中的真实点重合
        const sc = clipAncestor(el);
        if (sc) {
          const sr = sc.getBoundingClientRect();
          const top = sr.top - scopeRect.top;
          const bottom = sr.bottom - scopeRect.top;
          const cy = a.y + a.h / 2;
          if (cy < top) {
            a.ex = top - cy;
            a.dir = -1;
            a.y = top - OUTSET - a.h / 2;
          } else if (cy > bottom) {
            a.ex = cy - bottom;
            a.dir = 1;
            a.y = bottom + OUTSET - a.h / 2;
          }
          // Collapse 特殊处理：分组内容下方无空间，底部越界的代位点不能外移（会压到下一组标题），
          // 钳回分组底边（圆半径 5.5px 落进 6px 组间隙，不碰下一标题）；
          // 顶部越界保持外移，落在本组自己的头部上
          if (a.dir === 1 && sc.classList.contains("std-collapse-b")) {
            const gr = sc.parentElement.getBoundingClientRect();
            a.y = Math.min(a.y + a.h / 2, gr.bottom - scopeRect.top) - a.h / 2;
          }
        }
        return a;
      };
      // 左锚 → 右锚 的横向贝塞尔（存四个曲线点 + 两端越界距离，供渲染时分割实线/虚线、渐淡）
      // 在界锚点连其左/右缘；越界锚点（点不可见）两侧统一汇聚到中心点，
      // 保证共用锚点（如矩阵灯）的代位点唯一
      const curve = (a, b) => {
        const x1 = a.ex > 0 ? a.x + a.w / 2 : a.x + a.w;
        const y1 = a.y + a.h / 2;
        const x2 = b.ex > 0 ? b.x + b.w / 2 : b.x;
        const y2 = b.y + b.h / 2;
        const dx = Math.max(40, Math.abs(x2 - x1) * 0.5);
        return {
          p0: [x1, y1],
          p1: [x1 + dx, y1],
          p2: [x2 - dx, y2],
          p3: [x2, y2],
          exA: a.ex,
          dirA: a.dir,
          exB: b.ex,
          dirB: b.dir,
        };
      };

      const segs = [];
      // 标准侧锚点：优先条款状态点（越界钳制已在 pos 中统一处理）；
      // 所属分组折叠（点不可见）时，回退到 Collapse 标准名
      const usedHeads = new Set();
      const stdAnchor = (K) => {
        const a = pos("std:" + K);
        if (a) return a;
        const sid = K.split("#")[0];
        if (usedHeads.has(sid)) return null; // 同一折叠标准的多个条款共享一条到标准名的线
        usedHeads.add(sid);
        return pos("stdhead:" + sid);
      };
      if (selected.kind === "clause") {
        const K = selected.key;
        const stdA = stdAnchor(K);
        const mxA = pos("mx:" + K);
        if (stdA && mxA) segs.push({ ...curve(stdA, mxA), color: COLOR[clauseStatus(K)] });
        S.data.mapping_layer.mappings.forEach((m) => {
          const ck = m.standard_ref.standard_id + "#" + m.standard_ref.clause_id;
          if (ck !== K || !mxA) return;
          const itemA = pos("item:" + m.report_ref.item_id);
          if (itemA)
            segs.push({ ...curve(mxA, itemA), color: COLOR[itemStatus(m.report_ref.item_id)] });
        });
        // 缺失条款无报告侧锚点，只画 std→mx 半段（已在上方处理）
      } else if (selected.kind === "item") {
        const I = selected.id;
        const itemA = pos("item:" + I);
        const seen = new Set();
        S.data.mapping_layer.mappings.forEach((m) => {
          if (m.report_ref.item_id !== I) return;
          const K = m.standard_ref.standard_id + "#" + m.standard_ref.clause_id;
          if (seen.has(K)) return;
          seen.add(K);
          const mxA = pos("mx:" + K);
          const stdA = stdAnchor(K);
          if (mxA && itemA) segs.push({ ...curve(mxA, itemA), color: COLOR[itemStatus(I)] });
          if (stdA && mxA) segs.push({ ...curve(stdA, mxA), color: COLOR[clauseStatus(K)] });
        });
      }
      setPaths(segs);
    } catch (err) {
      // DOM 过渡态（弹窗打开/关闭、面板折叠）下 getBoundingClientRect 可能抛 NotFoundError
      console.warn("[TraceOverlay] recompute 异常:", err);
    }
    // filterMode/session/openStds 不在回调体内引用，但影响可见锚点布局：
    // 列入依赖使这些状态变化时 recompute 身份变化 → 下方 effect 重跑重算连线
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 有意包含布局相关 props（见上注释）
  }, [scopeRef, selected, filterMode, session, openStds]);

  useEffect(() => {
    recompute();
    // Collapse 展开/收起有动画，首帧重算时布局未到位，动画结束后补算一次
    const t = setTimeout(recompute, 300);
    let raf = 0;
    const schedule = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(recompute);
    };
    // 捕获阶段监听 scroll：一个监听器覆盖两侧面板的内部滚动
    window.addEventListener("scroll", schedule, true);
    window.addEventListener("resize", schedule);
    return () => {
      clearTimeout(t);
      cancelAnimationFrame(raf);
      window.removeEventListener("scroll", schedule, true);
      window.removeEventListener("resize", schedule);
    };
  }, [recompute]);

  // 越界距离 → 端点透明度：0px 不透明，400px 淡到 20%（随距离线性变化）
  const FADE_SPAN = 400;
  const fadeOp = (ex) => (ex <= 0 ? 1 : Math.max(0.2, 1 - ex / FADE_SPAN));
  const pathD = (p0, p1, p2, p3) =>
    `M ${p0[0]} ${p0[1]} C ${p1[0]} ${p1[1]}, ${p2[0]} ${p2[1]}, ${p3[0]} ${p3[1]}`;
  // 三次贝塞尔中点分割（de Casteljau）→ [前半(A侧), 后半(B侧)]，
  // 用于越界半段画虚线、在界半段保留实线
  const splitCubic = (p0, p1, p2, p3) => {
    const lerp = (a, b) => a + (b - a) / 2;
    const q0 = [lerp(p0[0], p1[0]), lerp(p0[1], p1[1])];
    const q1 = [lerp(p1[0], p2[0]), lerp(p1[1], p2[1])];
    const q2 = [lerp(p2[0], p3[0]), lerp(p2[1], p3[1])];
    const r0 = [lerp(q0[0], q1[0]), lerp(q0[1], q1[1])];
    const r1 = [lerp(q1[0], q2[0]), lerp(q1[1], q2[1])];
    const m = [lerp(r0[0], r1[0]), lerp(r0[1], r1[1])];
    return [
      `M ${p0[0]} ${p0[1]} C ${q0[0]} ${q0[1]}, ${r0[0]} ${r0[1]}, ${m[0]} ${m[1]}`,
      `M ${m[0]} ${m[1]} C ${r1[0]} ${r1[1]}, ${q2[0]} ${q2[1]}, ${p3[0]} ${p3[1]}`,
    ];
  };

  // 越界端引导：空心圆（线端）+ 指向实际锚点方向的小箭头，透明度与线端渐淡同步
  const endGuide = (x, y, dir, color, op, id) => (
    <g key={id} opacity={op}>
      <circle cx={x} cy={y} r={5.5} fill="#fff" stroke={color} strokeWidth={1.6} />
      <path
        d={
          dir < 0
            ? `M ${x - 4} ${y + 10} L ${x} ${y + 15} L ${x + 4} ${y + 10}` // 点在上方 → ∨
            : `M ${x - 4} ${y - 10} L ${x} ${y - 15} L ${x + 4} ${y - 10}` // 点在下方 → ∧
        }
        fill="none"
        stroke={color}
        strokeWidth={1.6}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </g>
  );

  // 收集所有越界端并按 位置+方向 去重：std→mx 与 mx→item 共用矩阵灯锚点时只保留一个引导
  const guides = [];
  const seenGuide = new Set();
  paths.forEach((p) => {
    if (p.exA > 0) {
      const k = p.p0[0] + "," + p.p0[1] + "," + p.dirA;
      if (!seenGuide.has(k)) {
        seenGuide.add(k);
        guides.push({ x: p.p0[0], y: p.p0[1], dir: p.dirA, color: p.color, op: fadeOp(p.exA) });
      }
    }
    if (p.exB > 0) {
      const k = p.p3[0] + "," + p.p3[1] + "," + p.dirB;
      if (!seenGuide.has(k)) {
        seenGuide.add(k);
        guides.push({ x: p.p3[0], y: p.p3[1], dir: p.dirB, color: p.color, op: fadeOp(p.exB) });
      }
    }
  });

  return (
    <svg className="trace-overlay" aria-hidden="true">
      {paths.map((p, i) => {
        const clamped = p.exA > 0 || p.exB > 0;
        if (!clamped)
          return (
            <path
              key={i}
              d={pathD(p.p0, p.p1, p.p2, p.p3)}
              fill="none"
              stroke={p.color}
              strokeWidth={2.2}
              strokeLinecap="round"
              opacity={0.9}
            />
          );
        // 有端点越界：曲线中点分割——越界半段虚线、在界半段保留实线；
        // 两半共享同一 userSpaceOnUse 渐变，渐淡连续不断层
        const [dA, dB] = splitCubic(p.p0, p.p1, p.p2, p.p3);
        const gid = `tlg-${i}`;
        return (
          <g key={i}>
            <linearGradient
              id={gid}
              gradientUnits="userSpaceOnUse"
              x1={p.p0[0]}
              y1={p.p0[1]}
              x2={p.p3[0]}
              y2={p.p3[1]}
            >
              <stop offset="0" stopColor={p.color} stopOpacity={fadeOp(p.exA)} />
              <stop offset="1" stopColor={p.color} stopOpacity={fadeOp(p.exB)} />
            </linearGradient>
            <path
              d={dA}
              fill="none"
              stroke={`url(#${gid})`}
              strokeWidth={2.2}
              strokeLinecap="round"
              opacity={0.9}
              strokeDasharray={p.exA > 0 ? "7 5" : undefined}
            />
            <path
              d={dB}
              fill="none"
              stroke={`url(#${gid})`}
              strokeWidth={2.2}
              strokeLinecap="round"
              opacity={0.9}
              strokeDasharray={p.exB > 0 ? "7 5" : undefined}
            />
          </g>
        );
      })}
      {/* 越界端引导图形：多段线共用同一锚点（如矩阵灯）时只画一个 */}
      {guides.map((g, i) => endGuide(g.x, g.y, g.dir, g.color, g.op, `g-${i}`))}
    </svg>
  );
}
