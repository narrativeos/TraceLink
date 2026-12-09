// ============================================================================
// 实测值表格（共享展示组件）：自动选择 矩阵视图 / 单行列表
// ----------------------------------------------------------------------------
// 双管线：
//   新管线（tableData）：popo table_data → parsePopoTable → 标准化表格直渲
//   旧管线（measuredValues）：LLM 提取 → pivotTable → 矩阵/列表
// 优先使用新管线（数据完整、类型正确）；无 tableData 时回退旧管线。
// 用于：TraceSection 证据卡 / ReportTablesTab / ReportItemsList / AlignmentWorkspace。
// ============================================================================
import { Fragment, useMemo } from "react";
import { pivotTable } from "../utils/tablePivot.js";
import { parsePopoTable } from "../utils/tableParse.js";

/** 新管线：标准化表格直渲（dims 作行标签，measures 作列值） */
function StandardTableView({ table, className }) {
  const dimCols = table.columns.filter((c) => c.role === "dim");
  const measureCols = table.columns.filter((c) => c.role === "measure");

  return (
    <div className={className}>
      <table className="mtable-matrix">
        <tbody>
          {/* 表头 */}
          <tr className="mt-head-row">
            {dimCols.map((c) => (
              <td key={c.key}>{c.key}</td>
            ))}
            {measureCols.map((c) => (
              <td key={c.key}>{c.key}</td>
            ))}
          </tr>
          {/* 数据行 */}
          {table.rows.map((row, i) => (
            <tr key={i}>
              {dimCols.map((c) => (
                <td key={c.key}>{row.dims[c.key] ?? "—"}</td>
              ))}
              {measureCols.map((c) => (
                <td key={c.key}>
                  {row.values[c.key] === null || row.values[c.key] === undefined ? (
                    <span style={{ color: "var(--muted)" }}>/</span>
                  ) : (
                    <b>{row.values[c.key]}</b>
                  )}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      {/* 条件 + 备注 */}
      {(table.conditions || table.notes?.length) && (
        <div
          className="mtable-meta"
          style={{ fontSize: "0.85em", color: "var(--muted)", marginTop: 4 }}
        >
          {table.conditions?.frequency && (
            <div>
              频率:{" "}
              {Object.entries(table.conditions.frequency)
                .filter(([k]) => k !== "unit")
                .map(([k, v]) => `${k}=${v}`)
                .join(", ")}{" "}
              {table.conditions.frequency.unit}
            </div>
          )}
          {table.conditions?.temperature && (
            <div>
              温度: {table.conditions.temperature.value}
              {table.conditions.temperature.unit}
            </div>
          )}
          {table.notes?.map((n, i) => (
            <div key={i}>{n}</div>
          ))}
        </div>
      )}
    </div>
  );
}

export default function MeasuredTable({ measuredValues, tableData, className = "mtable" }) {
  // 新管线：tableData 可用时直接渲染标准化表格
  const stdTable = useMemo(() => {
    if (!tableData) return null;
    try {
      return parsePopoTable(tableData);
    } catch {
      return null;
    }
  }, [tableData]);

  // 旧管线：measuredValues → pivotTable
  const values = useMemo(
    () => (Array.isArray(measuredValues) ? measuredValues : []),
    [measuredValues]
  );
  const pivot = useMemo(() => (stdTable ? null : pivotTable(values)), [values, stdTable]);

  if (stdTable) return <StandardTableView table={stdTable} className={className} />;
  if (!values.length) return null;

  // ---- 回退：单行列表 ----
  if (!pivot) {
    return (
      <table className={className}>
        <tbody>
          {values.map((v, i) =>
            typeof v === "string" ? (
              <tr key={i}>
                <td colSpan={2}>{v}</td>
              </tr>
            ) : (
              <tr key={i}>
                <td>{v.param}</td>
                <td>
                  <b>
                    {v.value}
                    {v.unit ? " " + v.unit : ""}
                  </b>
                </td>
              </tr>
            )
          )}
        </tbody>
      </table>
    );
  }

  // ---- 矩阵视图：分组头（侧 · label · 单位）+ 列头 + 数据行 ----
  return (
    <table className={className + " mtable-matrix"}>
      <tbody>
        {pivot.groups.map((g, gi) => {
          const headerText = [g.key, pivot.label, g.unit ? `（${g.unit}）` : ""]
            .filter(Boolean)
            .join(" · ");
          return (
            <Fragment key={gi}>
              {headerText ? (
                <tr className="mt-group-row">
                  <td colSpan={g.columns.length + 1}>{headerText}</td>
                </tr>
              ) : null}
              <tr className="mt-head-row">
                <td>{pivot.rowDim ? pivot.rowDim.label : ""}</td>
                {g.columns.map((c) => (
                  <td key={c}>{c}</td>
                ))}
              </tr>
              {g.rows.map((r, ri) => (
                <tr key={ri}>
                  <td>{r.key ?? "—"}</td>
                  {g.columns.map((c) => (
                    <td key={c}>
                      {r.cells[c] === null || r.cells[c] === undefined ? (
                        <span style={{ color: "var(--muted)" }}>/</span>
                      ) : (
                        <b>{r.cells[c]}</b>
                      )}
                    </td>
                  ))}
                </tr>
              ))}
            </Fragment>
          );
        })}
      </tbody>
    </table>
  );
}
