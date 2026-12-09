// ============================================================================
// 声明标准就位检查（统一展示）：报告声明执行的标准 vs 标准库
// ----------------------------------------------------------------------------
// 两处入口共用同一设计：
//   1. AlignStep Phase 1（发起对齐前的就位检查）
//   2. 报告详情头部「声明标准 N/M 在库」chip 的点击穿透弹框
// 展示：✓ 在库（写法与库内不一致时标注「→ 库内 X」）/ ⚠ 缺失（标准库中未找到），
// 缺失时给出影响说明 + 可选「去导入标准」动作（onImportStandard）。
// ============================================================================
import { listStandardLibrary } from "../data";
import { checkDeclaredStandards } from "../utils/standardMatch";

export default function DeclaredStandardsCheck({ report, onImportStandard }) {
  const declared = (report?.declared_standards || []).filter(Boolean);
  if (!declared.length) return null;
  const cov = checkDeclaredStandards(report, listStandardLibrary());
  return (
    <div className="grid gap-1.5">
      <div className="field-label flex items-center gap-2">
        报告声明的标准
        <span className="chip gray">{declared.length} 项</span>
        {cov.matched.length > 0 && <span className="chip green">{cov.matched.length} 在库</span>}
        {cov.missing.length > 0 && <span className="chip yellow">{cov.missing.length} 缺失</span>}
      </div>
      <div className="grid gap-0.5">
        {cov.matched.map((m) => (
          <div key={m.declared_no} className="flex items-center gap-2 px-1.5 py-0.5 text-sm">
            <span style={{ color: "var(--green)" }}>✓</span>
            <span className="text-foreground">{m.declared_no}</span>
            {m.standard_no !== m.declared_no && (
              <span className="text-muted-foreground text-xs">→ 库内 {m.standard_no}</span>
            )}
          </div>
        ))}
        {cov.missing.map((d) => (
          <div key={d} className="flex items-center gap-2 px-1.5 py-0.5 text-sm">
            <span style={{ color: "var(--yellow)" }}>⚠</span>
            <span className="text-foreground">{d}</span>
            <span className="chip yellow">标准库中未找到</span>
          </div>
        ))}
      </div>
      {cov.missing.length > 0 && (
        <div className="text-muted-foreground flex flex-wrap items-center gap-2 px-1.5 text-xs">
          <span>缺失标准的条款无法参与比对，对齐结果将不完整，建议先导入缺失的标准。</span>
          {onImportStandard && (
            <button type="button" className="act-btn" onClick={onImportStandard}>
              去导入标准
            </button>
          )}
        </div>
      )}
    </div>
  );
}
