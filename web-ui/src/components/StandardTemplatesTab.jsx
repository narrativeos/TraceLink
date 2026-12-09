// ============================================================================
// 标准详情 -「检验模板」tab：预存检验模板列表（导入时确定性生成 / 运行时 LLM 缓存）
// 从 StandardDetailDialog 拆出（P3）
// ============================================================================
import JdmTableView from "./JdmTableView";

// 检验模板 spec 的人类可读格式化：全空（未提取到限值）返回 null
function formatSpecTemplate(spec) {
  if (!spec || typeof spec !== "object") return null;
  const parts = [];
  if (spec.op === "range" || (spec.min != null && spec.max != null)) {
    parts.push(`${spec.min} ~ ${spec.max}${spec.unit ? " " + spec.unit : ""}`);
  } else if (spec.op && spec.value != null) {
    parts.push(`${spec.op} ${spec.value}${spec.unit ? " " + spec.unit : ""}`);
  }
  if (spec.expect) parts.push(`期望 ${spec.expect}`);
  if (spec.derive) parts.push(`派生 ${spec.derive}`);
  if (spec.filter) parts.push(`过滤 ${spec.filter}`);
  if (spec.group_by) parts.push(`分组 ${spec.group_by}`);
  return parts.length ? parts.join("，") : null;
}

export default function StandardTemplatesTab({ checkTemplates }) {
  if (checkTemplates.length === 0) {
    return (
      <div className="text-muted-foreground py-10 text-center text-[11.5px]">
        无预存检验模板（导入时自动生成；运行时 LLM 方案也会缓存）
      </div>
    );
  }
  return (
    <>
      {checkTemplates.map((tpl, i) => (
        <div key={i} className="border-b border-slate-100 px-3 py-2 last:border-b-0">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="flex-none font-mono text-[11px] text-slate-400">{tpl.clause_id}</span>
            <span className="text-[12px] font-semibold text-slate-700">{tpl.check_type}</span>
            <span
              className={
                "chip flex-none text-[9px] " + (tpl.source === "import" ? "blue" : "yellow")
              }
              title={tpl.source === "import" ? "导入时确定性生成" : "运行时 LLM 生成后缓存"}
            >
              {tpl.source === "import" ? "导入" : "运行时"}
            </span>
          </div>
          {tpl.limit_text && (
            <div className="mt-1 text-[11.5px] text-slate-600">限值：{tpl.limit_text}</div>
          )}
          {tpl.spec_template && (
            <div className="mt-1 text-[11px] text-slate-600">
              {formatSpecTemplate(tpl.spec_template) || (
                <span className="text-slate-400">
                  未提取到限值（限值多在标准表格中，待表格抽取支持）
                </span>
              )}
            </div>
          )}
          {tpl.jdm && <JdmTableView jdm={tpl.jdm} />}
        </div>
      ))}
    </>
  );
}
