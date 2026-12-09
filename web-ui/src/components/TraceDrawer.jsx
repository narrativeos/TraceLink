import { useEffect, useRef, useState } from "react";
import { ChevronDown, ChevronUp, X } from "lucide-react";
import { S, clauseByKey } from "../data";
import { pairFrom } from "../utils/status";
import { Button } from "@/components/ui/button";
import TraceSection from "./TraceSection";

// 底部抽屉：溯源证据链
// 选中项时自动展开；手动折叠保留选中（三栏连线保留，抽屉收成细条可再展开）；
// 顶部拖拽柄可手动调整高度（120px ~ 70vh），松手后持久化到 localStorage
const STORE_KEY = "tracelink-drawer-height";
const MIN_H = 120;
const COLLAPSED_H = 42; // 折叠细条高度（拖拽柄 5px + 头部）

export default function TraceDrawer({ selected, onClear, onOpenCheckpoint }) {
  const [open, setOpen] = useState(!!selected);
  const [dragging, setDragging] = useState(false);
  const [height, setHeight] = useState(() => {
    const saved = Number(localStorage.getItem(STORE_KEY));
    return saved >= MIN_H ? saved : Math.round(window.innerHeight * 0.38);
  });
  const drawerRef = useRef(null);

  // 每次选中新项自动展开
  useEffect(() => {
    if (selected) setOpen(true);
  }, [selected]);

  // 拖拽顶部边缘调整高度：抽屉底边固定（footer 之上），高度 = 底边 - 指针 y
  const onHandlePointerDown = (e) => {
    e.preventDefault();
    const el = drawerRef.current;
    if (!el) return;
    const bottom = el.getBoundingClientRect().bottom;
    const maxH = Math.round(window.innerHeight * 0.7);
    let h = height;
    setDragging(true);
    const onMove = (ev) => {
      h = Math.min(maxH, Math.max(MIN_H, bottom - ev.clientY));
      setHeight(h);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      setDragging(false);
      localStorage.setItem(STORE_KEY, String(h));
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    document.body.style.cursor = "ns-resize";
    document.body.style.userSelect = "none";
  };

  if (!selected) return null;

  const pair = pairFrom(selected);
  const cInfo = pair.clauseKey ? clauseByKey[pair.clauseKey] : null;
  const tInfo = pair.itemId ? S.itemById[pair.itemId] : null;
  // 持久化高度可能超出当前视窗（如窗口变小），渲染时再钳一次
  const h = Math.min(height, Math.round(window.innerHeight * 0.7));

  return (
    <div
      ref={drawerRef}
      className="trace-drawer"
      style={{ height: open ? h : COLLAPSED_H, transition: dragging ? "none" : undefined }}
    >
      <div className="drawer-resize" onPointerDown={onHandlePointerDown} title="拖拽调整高度" />
      <div className="drawer-h">
        <h2>
          溯源证据链 · {cInfo ? cInfo.std.standard_no + " #" + cInfo.clause.clause_id : "—"} {"↔"}{" "}
          {tInfo ? (
            tInfo.item_id + " " + tInfo.name
          ) : (
            <span style={{ color: "var(--red)" }}>报告未覆盖</span>
          )}
        </h2>
        <div className="drawer-btns">
          <Button
            variant="ghost"
            size="icon-sm"
            title={open ? "折叠" : "展开"}
            onClick={() => setOpen(!open)}
          >
            {open ? <ChevronDown /> : <ChevronUp />}
          </Button>
          <Button variant="ghost" size="icon-sm" title="关闭（取消选中）" onClick={onClear}>
            <X />
          </Button>
        </div>
      </div>
      {open && (
        <div className="drawer-b">
          <TraceSection selected={selected} onOpenCheckpoint={onOpenCheckpoint} />
        </div>
      )}
    </div>
  );
}
