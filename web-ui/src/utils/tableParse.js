// ============================================================================
// 表格解析（popo table 节点 → 标准化表格）
// ----------------------------------------------------------------------------
// 从 popo 的 table 节点（HTML content + table_data 子节点）直接构建标准化
// 表格，绕过 LLM 提取。双源校验：HTML 完整性 × structured rows 类型信息。
// 纯规则算法，无 LLM 依赖。
//
// 标准化表格模型：
//   columns[]   —— 列定义（key / role: dim|measure / group / unit / phase）
//   dimKeys[]   —— 维度列 key 列表
//   measureKeys[] —— 测量列 key 列表
//   rows[]      —— 数据行 { dims: {col: text}, values: {col: number|null} }
//   conditions  —— 测试条件（频率/温度等，与测量数据分离）
//   notes[]     —— 备注/规程要求（文本，不参与计算）
//   validation  —— 双源校验报告
//   raw         —— popo 原始数据（审计用）
// ============================================================================

// ---- 元数据行识别规则（首列文本锚定匹配）----
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/components/MeasuredTable.jsx

const META_RULES = [
  { re: /^试验频率/, type: "frequency" },
  { re: /^试验环境|^环境温度/, type: "environment" },
  { re: /^备注/, type: "note" },
  { re: /^规程要求|^规程/, type: "note" },
  { re: /^试验人员|^试验日期/, type: "discard" },
];

/**
 * 解析 group 字符串中的单位：「高压侧测量值(pC)」→ { group, unit }
 * 兼容全角/半角括号。
 */
function parseGroupUnit(groupStr) {
  if (!groupStr) return { group: null, unit: null };
  const m = String(groupStr).match(/^(.+?)[（(](.+?)[)）]$/);
  if (m) return { group: m[1].trim(), unit: m[2].trim() };
  return { group: String(groupStr).trim(), unit: null };
}

/** 列名是否为单相标识（A / B / C） */
function detectPhase(name) {
  const s = String(name || "").trim();
  // 单字母: A / B / C
  const m1 = s.match(/^([A-Ca-c])$/);
  if (m1) return m1[1].toUpperCase();
  // 后缀模式: Ua / Ub / Uc / 相电压Ua / A相 / B相 / C相
  const m2 = s.match(/[Uu]([A-Ca-c])$/);
  if (m2) return m2[1].toUpperCase();
  const m3 = s.match(/^([A-Ca-c])相/);
  if (m3) return m3[1].toUpperCase();
  return null;
}

// ---- HTML 表格解析 ----

/**
 * 解析 HTML 表格为行列表。
 * @param {string} html `<table>...</table>` 字符串
 * @returns {Array<Array<{text: string, colspan: number, rowspan: number}>>}
 */
function parseHtmlRows(html) {
  const rows = [];
  const trRe = /<tr[^>]*>(.*?)<\/tr>/gs;
  let tm;
  while ((tm = trRe.exec(html)) !== null) {
    const rowHtml = tm[1];
    const cells = [];
    const tdRe = /<td([^>]*)>(.*?)<\/td>/gs;
    let cm;
    while ((cm = tdRe.exec(rowHtml)) !== null) {
      const attrs = cm[1];
      const text = cm[2].replace(/<[^>]*>/g, "").trim();
      const colspan = parseInt((attrs.match(/colspan="(\d+)"/) || [])[1] || "1", 10);
      const rowspan = parseInt((attrs.match(/rowspan="(\d+)"/) || [])[1] || "1", 10);
      cells.push({ text, colspan, rowspan });
    }
    rows.push(cells);
  }
  return rows;
}

// ---- 列定义构建 ----

/**
 * 从 popo headers 构建列定义。
 * 角色判定规则：group 或 unit 非空 → measure；否则 → dim。
 * group 字符串中嵌入的单位（如 "高压侧测量值(pC)"）会被提取到 unit 字段。
 */
function buildColumns(headers) {
  return headers.map((h) => {
    const { group, unit: groupUnit } = parseGroupUnit(h.group);
    const unit = h.unit || groupUnit || null;
    const role = h.group || h.unit ? "measure" : "dim";
    return {
      key: h.name,
      role,
      group: group || null,
      unit,
      phase: detectPhase(h.name),
    };
  });
}

// ---- 行分类 ----

/**
 * 判断首列文本是否为元数据行。
 * @returns {null | {type: string}} 元数据类型或 null（数据行）
 */
function classifyMeta(firstText) {
  const s = String(firstText || "").trim();
  if (!s) return null;
  for (const rule of META_RULES) {
    if (rule.re.test(s)) return { type: rule.type };
  }
  return null;
}

// ---- 值类型化 ----

/**
 * 将原始文本/类型化值转为 number | null。
 * 优先使用 structured row 的 typed value；回退到 parseFloat。
 * "/" / "—" / 空 → null（缺失）。
 */
function toNumber(rawText, typedValue) {
  if (typeof typedValue === "number") return typedValue;
  const text = String(rawText ?? "").trim();
  if (text === "" || text === "/" || text === "—" || text === "-") return null;
  const n = parseFloat(text);
  return isFinite(n) ? n : null;
}

// ---- 数据行构建 ----

/**
 * 从 structured row 或 HTML cells 构建标准化数据行。
 * @param {object|null} sRow  structured row（popo rows 数组元素）
 * @param {Array|null} htmlCells  HTML 行 cells（parseHtmlRows 输出的一行）
 * @param {Array} columns  列定义
 * @returns {{dims: Object<string,string>, values: Object<string,number|null>}}
 */
function buildDataRow(sRow, htmlCells, columns) {
  const dims = {};
  const values = {};
  for (let i = 0; i < columns.length; i++) {
    const col = columns[i];
    let raw;
    let typed;
    if (sRow) {
      const cell = sRow.cells[col.key];
      raw = cell?.raw ?? (cell?.value != null ? String(cell.value) : "");
      typed = cell?.value;
    } else if (htmlCells && htmlCells[i]) {
      raw = htmlCells[i].text;
      typed = undefined;
    } else {
      raw = "";
      typed = undefined;
    }
    if (col.role === "dim") {
      dims[col.key] = raw;
    } else {
      values[col.key] = toNumber(raw, typed);
    }
  }
  return { dims, values };
}

// ---- 元数据提取 ----

/**
 * 从元数据行提取 conditions / notes。
 */
function extractMeta(sRow, htmlCells, columns, metaType, conditions, notes) {
  if (metaType === "discard") return;
  const getCell = (i) => {
    if (sRow) {
      const cell = sRow.cells?.[columns[i]?.key];
      return cell?.raw ?? (cell?.value != null ? String(cell.value) : "");
    }
    return htmlCells?.[i]?.text ?? "";
  };
  if (metaType === "frequency") {
    const freq = {};
    for (let i = 0; i < columns.length; i++) {
      if (columns[i].role === "measure") {
        const v = toNumber(getCell(i));
        if (v !== null) freq[columns[i].key] = v;
      }
    }
    const unit = columns.find((c) => c.role === "measure")?.unit || "Hz";
    conditions.frequency = { ...freq, unit };
  } else if (metaType === "environment") {
    const text = columns.map((_, i) => getCell(i)).join(" ");
    const m = text.match(/温度[:：]?\s*(\d+(?:\.\d+)?)\s*℃?/);
    if (m) conditions.temperature = { value: parseFloat(m[1]), unit: "℃" };
  } else if (metaType === "note") {
    const text = columns
      .map((_, i) => getCell(i))
      .join(" ")
      .trim();
    if (text) notes.push(text);
  }
}

// ---- 双源校验 ----

/**
 * 对比 HTML 行与 structured rows，报告差异。
 */
function validate(htmlRows, structuredRows, headerCount, dataRows) {
  const warnings = [];
  const htmlTotal = htmlRows.length;
  const structTotal = structuredRows.length;
  const htmlDataRegion = htmlTotal - headerCount;
  if (htmlDataRegion !== structTotal) {
    const diff = htmlDataRegion - structTotal;
    warnings.push(
      diff > 0
        ? `HTML 数据区 ${htmlDataRegion} 行 > structured ${structTotal} 行（${diff} 行仅在 HTML 中）`
        : `structured ${structTotal} 行 > HTML 数据区 ${htmlDataRegion} 行（异常）`
    );
  }
  // 抽样校验：首行 + 末行值一致性
  const samples = [
    ...new Set([structuredRows[0], structuredRows[structuredRows.length - 1]]),
  ].filter(Boolean);
  for (const sr of samples) {
    const htmlRow = htmlRows[sr.row_index];
    if (!htmlRow) {
      warnings.push(`row_index ${sr.row_index} 在 HTML 中未找到`);
      continue;
    }
    const firstKey = Object.keys(sr.cells || {})[0];
    if (firstKey) {
      const sv = String(sr.cells[firstKey]?.raw ?? "");
      const hv = htmlRow[0]?.text ?? "";
      if (sv && hv && sv !== hv) {
        warnings.push(`row_index ${sr.row_index} 首列不一致: structured="${sv}" html="${hv}"`);
      }
    }
  }
  return {
    htmlRowCount: htmlTotal,
    structuredRowCount: structTotal,
    parsedDataRows: dataRows.length,
    warnings,
  };
}

// ---- 主函数 ----

/**
 * 解析 popo table 节点为标准化表格。
 *
 * @param {object} tableNode popo tree 中的 table 节点：
 *   - content: HTML 字符串（`<table>...</table>`）
 *   - children: 子节点数组（含 table_data 节点）
 * @returns {null | {
 *   title: string,
 *   page: number|null,
 *   columns: Array<{key, role, group, unit, phase}>,
 *   dimKeys: string[],
 *   measureKeys: string[],
 *   rows: Array<{dims: Object, values: Object}>,
 *   conditions: Object,
 *   notes: string[],
 *   validation: {htmlRowCount, structuredRowCount, parsedDataRows, warnings: string[]},
 *   raw: {headers: Array, rows: Array}
 * }}
 */
export function parsePopoTable(tableNode) {
  if (!tableNode) return null;
  const html = tableNode.content || "";
  const td = (tableNode.children || []).find((c) => c.type === "table_data");
  if (!td) return null;

  const headers = td.headers || [];
  const sRows = td.rows || [];
  if (headers.length === 0) return null;

  // Step 1: 解析 HTML
  const htmlRows = parseHtmlRows(html);

  // Step 2: 确定表头行数（首个 structured data row 的 row_index 之前的行）
  const firstRowIdx = sRows.length > 0 ? sRows[0].row_index : htmlRows.length;
  const headerCount = Math.min(firstRowIdx, htmlRows.length);

  // Step 3: 构建列定义
  const columns = buildColumns(headers);
  const dimKeys = columns.filter((c) => c.role === "dim").map((c) => c.key);
  const measureKeys = columns.filter((c) => c.role === "measure").map((c) => c.key);

  // Step 4: 逐行处理（跳过表头行）
  const rows = [];
  const conditions = {};
  const notes = [];
  const structRowMap = new Map();
  for (const sr of sRows) structRowMap.set(sr.row_index, sr);

  for (let i = headerCount; i < htmlRows.length; i++) {
    const htmlCells = htmlRows[i];
    const sRow = structRowMap.get(i) || null;

    // 获取首列文本（用于元数据判定）
    const firstText = sRow
      ? dimKeys.length > 0
        ? (sRow.cells[dimKeys[0]]?.raw ?? "")
        : (Object.values(sRow.cells || {})[0]?.raw ?? "")
      : (htmlCells[0]?.text ?? "");

    const meta = classifyMeta(firstText);
    if (meta) {
      extractMeta(sRow, htmlCells, columns, meta.type, conditions, notes);
      continue;
    }
    rows.push(buildDataRow(sRow, htmlCells, columns));
  }

  // 补充：structured rows 中有但 HTML 遍历未覆盖的行（防御性处理）
  const coveredIdx = new Set();
  for (let i = headerCount; i < htmlRows.length; i++) coveredIdx.add(i);
  for (const sr of sRows) {
    if (!coveredIdx.has(sr.row_index)) {
      const ft = dimKeys.length > 0 ? (sr.cells[dimKeys[0]]?.raw ?? "") : "";
      if (!classifyMeta(ft)) rows.push(buildDataRow(sr, null, columns));
    }
  }

  // Step 5: 双源校验
  const validation = validate(htmlRows, sRows, headerCount, rows);
  const page = sRows.length > 0 ? (sRows[0].page ?? null) : null;

  return {
    title: td.title || "",
    page,
    columns,
    dimKeys,
    measureKeys,
    rows,
    conditions,
    notes,
    validation,
    raw: { headers, rows: sRows },
  };
}
