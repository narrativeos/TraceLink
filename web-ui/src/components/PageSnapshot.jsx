import { S } from "../data";
import { COLOR, lcg } from "../utils/status";

// 模拟版面快照：用确定性伪随机画"文字行"占位，bbox 区域高亮
export default function PageSnapshot({ side, page, bbox, headText, status }) {
  const W = S.layout.page_size.width;
  const H = S.layout.page_size.height;
  const rnd = lcg(page * 1000 + (side === "std" ? 7 : 13));

  const lines = [];
  let y = 9;
  let i = 0;
  while (y < 92) {
    const w = 52 + rnd() * 36;
    const cls = i === 0 ? "ln title" : "ln";
    lines.push(
      <div key={i} className={cls} style={{ top: y + "%", left: "12%", width: w + "%" }} />
    );
    y += 3.4 + rnd() * 3.2;
    i++;
  }

  let hl = null;
  if (bbox) {
    const x = (bbox[0] / W) * 100;
    const yy = (bbox[1] / H) * 100;
    const w = (bbox[2] / W) * 100;
    const h = (bbox[3] / H) * 100;
    const c = COLOR[status] || COLOR.gray;
    hl = (
      <div
        className="bbox-hl"
        style={{
          left: x + "%",
          top: yy + "%",
          width: w + "%",
          height: h + "%",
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
      " · bbox[x=" +
      bbox[0] +
      ", y=" +
      bbox[1] +
      ", w=" +
      bbox[2] +
      ", h=" +
      bbox[3] +
      "] · " +
      S.layout.traceview_version
    : "P." + page + " · 未定位到相关区域";

  return (
    <div className="snap-wrap">
      <div className="page-snap">
        <div className="head">{headText}</div>
        <div className="pno">
          {page} / {side === "std" ? "STD" : "RPT"}
        </div>
        {lines}
        {hl}
      </div>
      <div className="snap-cap">{cap}</div>
    </div>
  );
}
