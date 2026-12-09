// ============================================================================
// JDM 决策表视图（Zen 规则引擎）——把 jdm JSON 渲染为可读决策表
// ============================================================================
import { useState } from "react";

const JDM_VERDICT_STYLE = {
  pass: "text-emerald-600",
  fail: "text-red-600",
  borderline: "text-amber-600",
  pending: "text-slate-400",
};

export default function JdmTableView({ jdm }) {
  const [open, setOpen] = useState(false);
  let table = null;
  try {
    const parsed = typeof jdm === "string" ? JSON.parse(jdm) : jdm;
    table = (parsed.nodes || []).find((n) => n.type === "decisionTableNode");
  } catch {
    /* 非法 JDM 不渲染 */
  }
  if (!table || !table.content) return null;
  const { inputs = [], outputs = [], rules = [] } = table.content;
  return (
    <div className="mt-1.5">
      <button
        className="flex items-center gap-1 text-[10px] text-indigo-500 hover:text-indigo-700"
        onClick={() => setOpen(!open)}
      >
        <span className="chip blue text-[9px]">zen 规则</span>
        <span>{open ? "收起决策表" : `查看 JDM 决策表（${rules.length} 行规则）`}</span>
      </button>
      {open && (
        <div className="mt-1.5 overflow-hidden rounded-md border border-indigo-100">
          <table className="w-full text-[10.5px]">
            <thead>
              <tr className="bg-indigo-50/60 text-slate-500">
                {inputs.map((inp) => (
                  <th key={inp.id} className="px-2 py-1 text-left font-medium">
                    {inp.name || inp.field}
                  </th>
                ))}
                {outputs.map((out) => (
                  <th key={out.id} className="px-2 py-1 text-left font-medium">
                    {out.name || out.field}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rules.map((rule, ri) => {
                const verdict = outputs.map((o) => rule[o.id]).join(" ");
                const vClean = verdict.replace(/"/g, "");
                return (
                  <tr key={rule._id || ri} className="border-t border-slate-100">
                    {inputs.map((inp) => (
                      <td key={inp.id} className="px-2 py-1 font-mono text-slate-600">
                        {rule[inp.id] || <span className="text-slate-300">—</span>}
                      </td>
                    ))}
                    {outputs.map((out) => (
                      <td
                        key={out.id}
                        className={
                          "px-2 py-1 font-semibold " +
                          (JDM_VERDICT_STYLE[vClean] || "text-slate-600")
                        }
                      >
                        {vClean || "—"}
                      </td>
                    ))}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
