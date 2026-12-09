// ============================================================================
// TraceView 产物解析：项目文件夹 → 标准对象（供导入任务引擎使用）
// ----------------------------------------------------------------------------
// 项目文件夹结构（~/.TraceView/<项目名>/）：
//   project.json                { PdfPath, PdfFileName, ProjectName, ProjectPath, CreatedAt }
//   popo/popo_result.json       { status, result: { doc_id, status, tree, toc } }
//   mineru/<名>/hybrid_auto/    *_content_list.json（block 列表：text/text_level/bbox/page_idx）
// 条款树以 popo tree 为主（title/level/content/location.page），
// mineru content_list 提供页码信息（block_id → page_idx）。
// ============================================================================

/// 从标题开头提取条款编号："3.1 科技图书" → "3.1"，"1 范围" → "1"
/// 编号后必须跟空白/结尾（避免误判 "2024-06-06"、"10kV" 等）
pub fn extract_numbering(title: &str) -> Option<String> {
    let t = title.trim_start();
    let chars: Vec<char> = t.chars().collect();
    let mut i = 0;
    let mut num = String::new();
    while i < chars.len() && chars[i].is_ascii_digit() {
        num.push(chars[i]);
        i += 1;
    }
    if num.is_empty() {
        return None;
    }
    // 点号子编号：.1 .2 …
    loop {
        if i < chars.len() && chars[i] == '.' {
            let j = i + 1;
            let mut k = j;
            while k < chars.len() && chars[k].is_ascii_digit() {
                k += 1;
            }
            if k == j {
                break; // ". " 后无数字
            }
            num.push('.');
            for c in &chars[j..k] {
                num.push(*c);
            }
            i = k;
        } else {
            break;
        }
    }
    if i < chars.len() && !chars[i].is_whitespace() {
        return None;
    }
    Some(num)
}

struct ClauseBuilder {
    clauses: Vec<Value>,
    used_ids: HashMap<String, u32>,
    seq: usize,
}

impl ClauseBuilder {
    fn new() -> Self {
        Self {
            clauses: Vec::new(),
            used_ids: HashMap::new(),
            seq: 0,
        }
    }

    /// 取唯一 clause_id（重复编号追加 -2/-3 后缀）
    fn unique_id(&mut self, base: &str) -> String {
        let n = self.used_ids.entry(base.to_string()).or_insert(0);
        *n += 1;
        if *n == 1 {
            base.to_string()
        } else {
            format!("{}-{}", base, n)
        }
    }
}

/// 去重：同一 base_id（去掉 -N 后缀）+ 相同标题的条款只保留内容最长的一条
fn dedup_clauses(clauses: Vec<Value>) -> Vec<Value> {
    use std::collections::HashMap;
    // base_id → (index, content_len)
    let mut best: HashMap<String, (usize, usize)> = HashMap::new();
    for (i, c) in clauses.iter().enumerate() {
        let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
        let base = cid
            .rsplit_once('-')
            .filter(|(_, n)| n.chars().all(|c| c.is_ascii_digit()))
            .map(|(b, _)| b)
            .unwrap_or(cid);
        let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let content_len = c
            .get("content")
            .and_then(|v| v.as_str())
            .map(|s| s.len())
            .unwrap_or(0);
        let key = format!("{}|{}", base, title);
        match best.get_mut(&key) {
            Some((_, prev_len)) if *prev_len >= content_len => {} // 保留已有的
            _ => {
                best.insert(key, (i, content_len));
            }
        }
    }
    let keep: std::collections::HashSet<usize> = best.values().map(|(i, _)| *i).collect();
    clauses
        .into_iter()
        .enumerate()
        .filter(|(i, _)| keep.contains(i))
        .map(|(_, c)| c)
        .collect()
}

/// 递归遍历 popo tree 节点，收集条款
fn walk_node(
    node: &Value,
    parent_id: Option<&str>,
    chapter: &Option<(String, String)>,
    cb: &mut ClauseBuilder,
) {
    let title = node
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let level = node.get("level").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
    let content = node
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .replace("<|txt_split|>", "\n")
        .trim()
        .to_string();
    let page = node
        .get("location")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|l| l.get("page"))
        .and_then(|v| v.as_i64());
    let node_id = node.get("node_id").and_then(|v| v.as_str()).unwrap_or("");

    let numbering = extract_numbering(&title);
    let is_chapter = numbering
        .as_ref()
        .map(|n| !n.contains('.'))
        .unwrap_or(false);
    let clause_id = numbering.clone().unwrap_or_else(|| {
        cb.seq += 1;
        format!("A-{:02}", cb.seq)
    });

    let chapter = if is_chapter {
        Some((clause_id.clone(), title.clone()))
    } else {
        chapter.clone()
    };

    let children = node
        .get("children")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    if !title.is_empty() {
        let cid = cb.unique_id(&clause_id);
        cb.clauses.push(json!({
            "clause_id": cid,
            "title": title,
            "level": level,
            "parent_id": parent_id,
            "chapter_id": chapter.as_ref().map(|c| c.0.clone()),
            "chapter_title": chapter.as_ref().map(|c| c.1.clone()),
            "section_id": Value::Null,
            "section_title": Value::Null,
            "source_page": page,
            "content": if content.is_empty() { Value::Null } else { Value::String(content) },
            "node_id": node_id,
        }));
        for c in &children {
            walk_node(c, Some(&cid), &chapter, cb);
        }
    } else {
        // 无标题容器节点：仅继续下钻
        for c in &children {
            walk_node(c, parent_id, &chapter, cb);
        }
    }
}

/// 项目名形如「编号 + 名称」（如 "QGDW 11651.1—2017 变电站设备验收规范 第1部分：…"，
/// 根标题 "Q/GDW 11651.1—2017"）时，返回去掉编号后的名称部分。
/// 归一化（去非字母数字、大写）比较前缀，容忍 / 缺失、空格、—/- 差异。
fn name_from_project_name(project_name: &str, root_title: &str) -> Option<String> {
    let norm = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_uppercase()
    };
    let nr = norm(root_title);
    let np = norm(project_name);
    // 注意：归一化只含 ASCII 字母数字，中文名会被丢掉，故不能比较长度；
    // 剩余部分是否为空由下方原串扫描判定
    if nr.is_empty() || !np.starts_with(&nr) {
        return None;
    }
    // 定位归一化前缀恰好在原串中匹配完的位置，取其后剩余部分
    let mut acc = String::new();
    for (i, ch) in project_name.char_indices() {
        if !ch.is_ascii_alphanumeric() {
            continue;
        }
        acc.push(ch.to_ascii_uppercase());
        if acc == nr {
            let rest = project_name[i + ch.len_utf8()..]
                .trim()
                .trim_start_matches(['-', '—', ':', '：'])
                .trim();
            return (!rest.is_empty()).then(|| rest.to_string());
        }
    }
    None
}

/// 解析 TraceView 项目文件夹为标准对象（popo tree 为主，mineru 页码兜底）
pub fn parse_standard(project: &Path) -> Result<ParsedStandard, String> {
    if !project.is_dir() {
        return Err(format!("项目文件夹不存在：{}", project.display()));
    }
    let project_name: String = read_project_json(project)
        .and_then(|v| {
            v.get("ProjectName")
                .and_then(|x| x.as_str())
                .map(String::from)
        })
        .or_else(|| project.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default();

    // ---- popo 结果（条款树主来源）----
    let popo_file = project.join("popo").join("popo_result.json");
    let popo = read_json_file(&popo_file)
        .ok_or("缺少 popo/popo_result.json（请先在 TraceView 完成解析）")?;
    let popo_status = popo.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let result = popo.get("result").ok_or("popo 结果缺少 result 字段")?;
    let result_status = result.get("status").and_then(|v| v.as_str()).unwrap_or("");
    if popo_status != "completed" || result_status != "success" {
        return Err(format!("popo 解析未完成（status={}）", popo_status));
    }
    let tree = result.get("tree").ok_or("popo 结果缺少 tree")?;
    let root_title = tree
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if root_title.is_empty() {
        return Err("popo tree 缺少根标题（无法确定标准编号）".into());
    }
    // toc 条目（目录信号，供 LLM 标准化后重构条款层级；可能缺失）
    let toc = result
        .get("toc")
        .and_then(|t| t.get("entries"))
        .and_then(|e| e.as_array())
        .cloned()
        .unwrap_or_default();

    // ---- 遍历 tree 收集条款 ----
    let mut cb = ClauseBuilder::new();
    let root_children = tree
        .get("children")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for c in &root_children {
        walk_node(c, None, &None, &mut cb);
    }
    if cb.clauses.is_empty() {
        return Err("popo tree 中未解析出任何条款".into());
    }

    // ---- 去重：同一 base_id + 相同标题的条款，保留内容更丰富的一条 ----
    cb.clauses = dedup_clauses(cb.clauses);
    if cb.clauses.is_empty() {
        return Err("去重后无剩余条款".into());
    }

    // ---- 标准名：优先项目名去掉编号的剩余部分（项目名常为「编号+名称」，
    //      根标题只有编号时树内往往没有名称，只有「声明」「前言」等章节）；
    //      否则第一个无编号的根级标题 ----
    let standard_name = name_from_project_name(&project_name, &root_title)
        .or_else(|| {
            root_children.iter().find_map(|c| {
                let t = c
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if t.is_empty() || extract_numbering(&t).is_some() {
                    None
                } else {
                    Some(t)
                }
            })
        })
        .or_else(|| {
            let p = project_name.trim();
            (!p.is_empty()).then(|| p.to_string())
        })
        .unwrap_or_else(|| root_title.clone());

    let standard_id = format!(
        "STD-{}",
        root_title.replace(|c: char| !c.is_ascii_alphanumeric(), "")
    );
    let raw = json!({
        "standard_id": standard_id,
        "standard_no": root_title,
        "standard_name": standard_name,
        "project_name": project_name,
        "clauses": cb.clauses,
    });

    Ok(ParsedStandard {
        standard_id,
        standard_no: root_title,
        standard_name,
        project_name,
        nature: None,
        version_status: None,
        supersedes: None,
        scope_note: None,
        clauses: cb.clauses,
        toc,
        raw,
    })
}

/// 解析后的报告对象（带页码标记的全文，待 LLM 标引）
/// 报告章节（popo tree 结构单元，文档顺序）
/// 章节是检测项提取分片的原子单位：章节标题与其数据表必须落在同一分片，
/// 否则 LLM 会提取出「有名称无实测值」的空壳项 + 孤立的子指标项
#[derive(Debug, Clone)]
pub struct ReportSection {
    /// 章节标题（如「5.绕组连同套管的绝缘电阻、吸收比或极化指数」；无则空）
    pub title: String,
    /// 页码（1-based；未知则 null）
    pub page: Option<i64>,
    /// 章节文本（含 [P{n}] 页码标记，与全文 content 的对应片段一致）
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ParsedReport {
    /// 报告 ID（RPT- 前缀 + 编号净化；中文编号保留汉字）
    pub report_id: String,
    /// 报告编号（TraceView 产物无独立编号字段，回退为项目名）
    pub report_no: String,
    /// 项目名
    pub report_name: String,
    /// 带 [P{n}] 页码标记的全文（标题 + 正文，文档顺序）
    pub content: String,
    /// 章节结构（文档顺序；join("\n") == content，供结构感知分片）
    pub sections: Vec<ReportSection>,
    /// 最大页码
    pub page_count: i64,
    /// 原始对象 JSON（用于 source 备份）
    pub raw: Value,
    /// 表格节点（popo tree 中的 table 节点，含 HTML content + table_data 子节点）
    /// 每个元素：{ section_ref: String, content: String, table_data: Value }
    pub tables: Vec<Value>,
}

/// 报告 ID 派生：RPT- + 编号中的字母数字（含中文）；纯符号编号回退为 djb2 哈希
pub fn report_id_of(report_no: &str) -> String {
    let s: String = report_no.chars().filter(|c| c.is_alphanumeric()).collect();
    if s.is_empty() {
        let mut h: u64 = 5381;
        for b in report_no.as_bytes() {
            h = h.wrapping_mul(33).wrapping_add(*b as u64);
        }
        format!("RPT-{:x}", h)
    } else {
        format!("RPT-{}", s)
    }
}

/// 项目名（project.json 的 ProjectName，回退为文件夹名，再回退"未命名报告"）
pub fn project_name_of(project: &Path) -> String {
    read_project_json(project)
        .and_then(|v| {
            v.get("ProjectName")
                .and_then(|x| x.as_str())
                .map(String::from)
        })
        .filter(|s| !s.trim().is_empty())
        .or_else(|| project.file_name().map(|n| n.to_string_lossy().to_string()))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "未命名报告".into())
}

/// 判断项目产物是否为报告类（供标准导入预检排除，引导到「导入报告」）
/// 依据：popo tree 根标题含"报告"，或项目名含"报告"
pub fn looks_like_report(project: &Path) -> bool {
    let popo_file = project.join("popo").join("popo_result.json");
    if let Some(popo) = read_json_file(&popo_file) {
        if let Some(tree) = popo.get("result").and_then(|r| r.get("tree")) {
            let root_title = tree
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if root_title.contains("报告") {
                return true;
            }
        }
    }
    project_name_of(project).contains("报告")
}

/// 遍历产出的文本块（文档顺序）
struct TextBlock {
    /// 带 [P{n}] 页码标记的文本
    text: String,
    /// 块标题（无则空）
    title: String,
    /// 页码（1-based；未知则 None）
    page: Option<i64>,
}

/// 按行范围切分 HTML 表格（toc 条目的 row_range 是 1-based 闭区间）
/// 返回每段独立可解析的 `<table>…</table>`；无法定位行边界时返回 None（调用方回退整表）
fn split_table_by_rows(table: &str, ranges: &[(usize, usize)]) -> Option<Vec<String>> {
    let body_start = table.find('>')?.checked_add(1)?;
    let body_end = table.rfind("</table>")?;
    let body = &table[body_start..body_end];
    let mut rows: Vec<(usize, usize, usize)> = Vec::new(); // (行号 1-based, 字节起, 字节止)
    let mut no = 0usize;
    let mut i = 0usize;
    while let Some(rel) = body[i..].find("<tr") {
        let abs = i + rel;
        let gt = body[abs..].find('>')? + abs;
        let close = body[gt..].find("</tr>")? + gt;
        no += 1;
        rows.push((no, abs, close + "</tr>".len()));
        i = close + "</tr>".len();
    }
    let mut out = Vec::new();
    for (lo, hi) in ranges {
        let s = rows.get(*lo - 1)?.1;
        let e = rows.get(*hi - 1)?.2;
        out.push(format!("<table>{}</table>", &body[s..e]));
    }
    Some(out)
}

/// 递归遍历 popo tree（文档顺序），收集带页码标记的文本块（含标题/页码结构信息）
/// 结构来源优先级：
/// 1. table 节点的 toc 旁路字段（全 table 型正文时 popo 把目录挂在 table 节点下，
///    条目含 title/numbering/level/row_range/page）→ 每个条目一个块，
///    多条目时按 row_range 切表；其重复的标题子节点跳过
/// 2. 普通节点的 title/content
fn walk_blocks(node: &Value, last_page: &mut Option<i64>, out: &mut Vec<TextBlock>) {
    let page = node
        .get("location")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|l| l.get("page"))
        .and_then(|v| v.as_i64());
    if let Some(p) = page {
        *last_page = Some(p);
    }
    let content = node
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .replace("<|txt_split|>", "\n")
        .trim()
        .to_string();

    // ---- table 节点 toc 旁路：每个 toc 条目 = 一个章节块 ----
    let toc_entries = node.get("toc").and_then(|v| v.as_array());
    let toc_entries: Vec<Value> = toc_entries
        .map(|arr| {
            arr.iter()
                .filter(|e| {
                    e.get("title")
                        .and_then(|v| v.as_str())
                        .map(|t| !t.trim().is_empty())
                        .unwrap_or(false)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if !toc_entries.is_empty() && !content.is_empty() {
        // 多条目且是 HTML 表 → 按 row_range 切表；失败回退：首条目取整表、其余空文本
        let fragments: Option<Vec<String>> =
            if toc_entries.len() > 1 && content.starts_with("<table") {
                let ranges: Vec<(usize, usize)> = toc_entries
                    .iter()
                    .filter_map(|e| {
                        let r = e.get("row_range")?.as_array()?;
                        let lo = r.first()?.as_u64()? as usize;
                        let hi = r.get(1)?.as_u64()? as usize;
                        (lo >= 1 && hi >= lo).then_some((lo, hi))
                    })
                    .collect();
                if ranges.len() == toc_entries.len() {
                    split_table_by_rows(&content, &ranges)
                } else {
                    None
                }
            } else {
                None
            };
        for (i, e) in toc_entries.iter().enumerate() {
            let title = e
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let page = e
                .get("page")
                .and_then(|v| v.as_i64())
                .filter(|p| *p > 0)
                .or(*last_page);
            let fragment = fragments.as_ref().map(|f| f[i].clone()).unwrap_or_else(|| {
                if i == 0 {
                    content.clone()
                } else {
                    String::new()
                }
            });
            if title.is_empty() && fragment.is_empty() {
                continue;
            }
            // 标题 + 表格片段（标题必须进入块文本，章节标题才会出现在 LLM 分片里）
            let mut text = title.clone();
            if !fragment.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&fragment);
            }
            if let Some(p) = page {
                text = format!("\n[P{}] {}", p, text);
            }
            out.push(TextBlock { text, title, page });
        }
        // toc 已表达章节结构，跳过重复的标题子节点
        return;
    }

    // ---- 普通节点：title/content ----
    let title = node
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if !title.is_empty() || !content.is_empty() {
        let mut text = String::new();
        if !title.is_empty() {
            text.push_str(&title);
        }
        if !content.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&content);
        }
        let page_mark = *last_page;
        if let Some(p) = page_mark {
            text = format!("\n[P{}] {}", p, text);
        }
        out.push(TextBlock {
            text,
            title,
            page: page_mark,
        });
    }
    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        for c in children {
            walk_blocks(c, last_page, out);
        }
    }
}

/// 文本块 → 章节（结构感知分片的原子单位）
/// 块来源（walk_blocks）：table 节点的 toc 旁路条目优先（全 table 型正文时
/// popo 把目录挂在 table 节点下，条目含 title/row_range/page）；普通节点
/// 按 title/content 产出。
/// 规则：
/// - 正文块并入当前章节；当前章节已有标题 → 另起新章节
/// - 标题块：当前章节有正文但无标题 → 补全该章节标题（popo 报告中章节标题
///   常以子节点形式跟在正文块之后，标题前的正文同属该章节）；否则开启新章节
fn collect_sections(blocks: Vec<TextBlock>) -> Vec<ReportSection> {
    let mut sections: Vec<ReportSection> = Vec::new();
    let mut cur_title: Option<String> = None;
    let mut cur_page: Option<i64> = None;
    let mut cur_texts: Vec<String> = Vec::new();

    let flush = |sections: &mut Vec<ReportSection>,
                 title: &mut Option<String>,
                 page: &mut Option<i64>,
                 texts: &mut Vec<String>| {
        if !texts.is_empty() {
            sections.push(ReportSection {
                title: title.clone().unwrap_or_default(),
                page: *page,
                text: texts.join("\n"),
            });
        }
        *title = None;
        *page = None;
        texts.clear();
    };

    for b in blocks {
        if b.title.is_empty() {
            // 正文块：当前章节已有标题 → 另起
            if cur_title.is_some() && !cur_texts.is_empty() {
                flush(&mut sections, &mut cur_title, &mut cur_page, &mut cur_texts);
            }
            if cur_page.is_none() {
                cur_page = b.page;
            }
            cur_texts.push(b.text);
        } else if !cur_texts.is_empty() && cur_title.is_none() {
            // 标题块补全当前章节（正文在前、标题在后的 popo 报告结构）
            cur_title = Some(b.title);
            if cur_page.is_none() {
                cur_page = b.page;
            }
            cur_texts.push(b.text);
        } else {
            // 标题块开启新章节
            flush(&mut sections, &mut cur_title, &mut cur_page, &mut cur_texts);
            cur_title = Some(b.title);
            cur_page = b.page;
            cur_texts.push(b.text);
        }
    }
    flush(&mut sections, &mut cur_title, &mut cur_page, &mut cur_texts);
    sections
}

/// 章节标题的章号（「5.绕组…」→ 5；「11.有载…」→ 11；无数字前缀 → None）
fn title_numbering(title: &str) -> Option<i64> {
    let mut num = String::new();
    for c in title.chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else if c == '.' || c == '．' || c == '、' {
            break;
        } else {
            return None;
        }
    }
    if num.is_empty() {
        return None;
    }
    num.parse::<i64>().ok()
}

/// TOC（章节结构）校验 + 自动调整（报告导入阶段③，规则式、确定性）
/// 自动调整（status=adjusted，直接修改 sections）：
/// - 标题缺失 → 补「第 N 节」
/// - 页码缺失 → 沿用前一章节页码
///
/// 仅告警（status=warning，不自动修改）：
/// - 章号不连续（按标题数字前缀，报告本身缺节属正常，仅提示）
/// - 页码乱序（后章节页码小于前章节）
/// - 章节正文为空（无内容可提取检测项）
/// - 章节标题重复
///
/// 返回检查结果列表（供前端展示）：[{name, status: "ok"|"adjusted"|"warning", detail}]
pub fn check_toc(sections: &mut [ReportSection]) -> Vec<Value> {
    let mut checks: Vec<Value> = Vec::new();
    let push = |checks: &mut Vec<Value>, name: &str, status: &str, detail: String| {
        checks.push(json!({ "name": name, "status": status, "detail": detail }));
    };

    // 1. 标题完整性（缺失 → 补「第 N 节」）
    let mut fixed_titles = Vec::new();
    for (i, s) in sections.iter_mut().enumerate() {
        if s.title.trim().is_empty() {
            s.title = format!("第 {} 节", i + 1);
            fixed_titles.push(format!("第 {} 节", i + 1));
        }
    }
    if fixed_titles.is_empty() {
        push(
            &mut checks,
            "标题完整性",
            "ok",
            format!("{} 个章节标题齐全", sections.len()),
        );
    } else {
        push(
            &mut checks,
            "标题完整性",
            "adjusted",
            format!(
                "{} 个章节标题缺失，已补为：{}",
                fixed_titles.len(),
                fixed_titles.join("、")
            ),
        );
    }

    // 2. 章号连续性（仅告警）
    let nums: Vec<i64> = sections
        .iter()
        .filter_map(|s| title_numbering(&s.title))
        .collect();
    if nums.len() >= 2 {
        let (lo, hi) = (
            nums.iter().min().copied().unwrap(),
            nums.iter().max().copied().unwrap(),
        );
        let present: std::collections::BTreeSet<i64> = nums.into_iter().collect();
        let missing: Vec<i64> = (lo..=hi).filter(|n| !present.contains(n)).collect();
        if missing.is_empty() {
            push(
                &mut checks,
                "章号连续性",
                "ok",
                format!("章号 {}~{} 连续", lo, hi),
            );
        } else {
            push(
                &mut checks,
                "章号连续性",
                "warning",
                format!(
                    "章号 {}~{} 间缺：{}",
                    lo,
                    hi,
                    missing
                        .iter()
                        .map(|n| n.to_string())
                        .collect::<Vec<_>>()
                        .join("、")
                ),
            );
        }
    } else {
        push(
            &mut checks,
            "章号连续性",
            "ok",
            "章节无数字章号，跳过检查".into(),
        );
    }

    // 3. 页码（缺失 → 沿用前章节；乱序 → 告警）
    let mut filled_pages = Vec::new();
    let mut out_of_order = Vec::new();
    let mut prev_page: Option<i64> = None;
    for (i, s) in sections.iter_mut().enumerate() {
        if s.page.is_none() {
            if let Some(p) = prev_page {
                s.page = Some(p);
                filled_pages.push(format!("第 {} 节→P{}", i + 1, p));
            }
        }
        if let (Some(p), Some(prev)) = (s.page, prev_page) {
            if p < prev {
                out_of_order.push(format!("第 {} 节 P{}<P{}", i + 1, p, prev));
            }
        }
        prev_page = s.page;
    }
    if filled_pages.is_empty() && out_of_order.is_empty() {
        push(&mut checks, "页码", "ok", "页码齐全且顺序正常".into());
    } else {
        let mut detail = Vec::new();
        if !filled_pages.is_empty() {
            detail.push(format!(
                "{} 个章节页码缺失，已沿用前章节：{}",
                filled_pages.len(),
                filled_pages.join("、")
            ));
        }
        if !out_of_order.is_empty() {
            detail.push(format!("页码乱序（未调整）：{}", out_of_order.join("、")));
        }
        push(
            &mut checks,
            "页码",
            if filled_pages.is_empty() {
                "warning"
            } else {
                "adjusted"
            },
            detail.join("；"),
        );
    }

    // 4. 正文非空（仅告警）
    let empty: Vec<String> = sections
        .iter()
        .enumerate()
        .filter(|(_, s)| s.text.trim().is_empty())
        .map(|(i, _)| format!("第 {} 节", i + 1))
        .collect();
    if empty.is_empty() {
        push(&mut checks, "正文非空", "ok", "所有章节均有正文".into());
    } else {
        push(
            &mut checks,
            "正文非空",
            "warning",
            format!("{} 无正文，将提取不到检测项", empty.join("、")),
        );
    }

    // 5. 标题重复（仅告警）
    let mut seen: std::collections::HashMap<String, i32> = std::collections::HashMap::new();
    for s in sections.iter() {
        *seen.entry(s.title.clone()).or_insert(0) += 1;
    }
    let dups: Vec<String> = seen
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(t, n)| format!("「{}」×{}", t, n))
        .collect();
    if dups.is_empty() {
        push(&mut checks, "标题唯一性", "ok", "无重复章节标题".into());
    } else {
        push(
            &mut checks,
            "标题唯一性",
            "warning",
            format!("重复标题：{}", dups.join("、")),
        );
    }

    checks
}

/// 解析 TraceView 项目文件夹为报告对象（popo tree → 带页码标记全文）
pub fn parse_report(project: &Path) -> Result<ParsedReport, String> {
    if !project.is_dir() {
        return Err(format!("项目文件夹不存在：{}", project.display()));
    }
    let project_name = project_name_of(project);

    // ---- popo 结果（全文主来源，与 parse_standard 相同的完成度校验）----
    let popo_file = project.join("popo").join("popo_result.json");
    let popo = read_json_file(&popo_file)
        .ok_or("缺少 popo/popo_result.json（请先在 TraceView 完成解析）")?;
    let popo_status = popo.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let result = popo.get("result").ok_or("popo 结果缺少 result 字段")?;
    let result_status = result.get("status").and_then(|v| v.as_str()).unwrap_or("");
    if popo_status != "completed" || result_status != "success" {
        return Err(format!("popo 解析未完成（status={}）", popo_status));
    }
    let tree = result.get("tree").ok_or("popo 结果缺少 tree")?;

    // ---- 遍历 tree 收集全文 + 章节结构（文档顺序，页码标记）----
    let mut last_page = None;
    let mut blocks: Vec<TextBlock> = Vec::new();
    walk_blocks(tree, &mut last_page, &mut blocks);
    let content = blocks
        .iter()
        .map(|b| b.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if content.trim().is_empty() {
        return Err("popo tree 中未解析出任何报告正文".into());
    }
    let sections = collect_sections(blocks);
    let page_count = last_page.unwrap_or(0);

    // ---- 提取表格节点（popo tree 中的 table 节点，含 section 上下文）----
    let tables = extract_tables(tree);

    // 报告编号：TraceView 产物无独立编号字段，回退为项目名（预检界面可见，导入后可在报告库修改）
    let report_no = project_name.clone();
    let report_id = report_id_of(&report_no);
    let raw = json!({
        "report_id": report_id,
        "report_no": report_no,
        "page_count": page_count,
        "content_length": content.chars().count(),
        "section_count": sections.len(),
        "table_count": tables.len(),
    });

    Ok(ParsedReport {
        report_id,
        report_no,
        report_name: project_name,
        content,
        sections,
        page_count,
        raw,
        tables,
    })
}

/// 从 popo tree 提取所有 table 节点（含 section 上下文）。
/// 每个输出元素：{ section_ref, content, table_data }
/// section_ref 取 table 节点最近的祖先标题（用于匹配 report_items.section_ref）。
fn extract_tables(tree: &Value) -> Vec<Value> {
    let mut tables = Vec::new();
    walk_tables(tree, "", &mut tables);
    tables
}

fn walk_tables(node: &Value, section_ref: &str, out: &mut Vec<Value>) {
    let node_type = node.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let content = node.get("content").and_then(|v| v.as_str()).unwrap_or("");

    // 更新 section_ref：标题节点（level 1-3）作为新的 section 上下文
    let level = node.get("level").and_then(|v| v.as_u64()).unwrap_or(0) as i64;
    let current_section = if (1..=3).contains(&level) && !content.trim().is_empty() {
        content.trim().to_string()
    } else {
        section_ref.to_string()
    };

    // 收集 table 节点
    if node_type == "table" {
        if let Some(td) = node
            .get("children")
            .and_then(|c| c.as_array())
            .and_then(|arr| {
                arr.iter()
                    .find(|c| c.get("type").and_then(|v| v.as_str()) == Some("table_data"))
            })
        {
            out.push(json!({
                "section_ref": current_section,
                "content": content,
                "table_data": {
                    "content": content,
                    "children": [{
                        "type": "table_data",
                        "title": td.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                        "headers": td.get("headers").cloned().unwrap_or(Value::Array(vec![])),
                        "rows": td.get("rows").cloned().unwrap_or(Value::Array(vec![])),
                    }]
                }
            }));
        }
    }

    // 递归子节点
    if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
        for child in children {
            walk_tables(child, &current_section, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(s: &str, n: usize) -> String {
        s.chars().take(n).collect()
    }

    #[test]
    fn test_extract_numbering() {
        assert_eq!(
            extract_numbering("3.1 科技图书 science book"),
            Some("3.1".into())
        );
        assert_eq!(extract_numbering("1 范围"), Some("1".into()));
        assert_eq!(extract_numbering("8.0.10 绕组电阻"), Some("8.0.10".into()));
        assert_eq!(extract_numbering("2024-06-06"), None);
        assert_eq!(extract_numbering("T/CADPA XXXX—XXXX"), None);
        assert_eq!(extract_numbering("10kV"), None);
        assert_eq!(extract_numbering("前言"), None);
    }

    #[test]
    fn test_name_from_project_name() {
        // QGDW 案例：项目名「编号+名称」，根标题只有编号（/ 缺失、— 差异容忍）
        assert_eq!(
            name_from_project_name(
                "QGDW 11651.1—2017 变电站设备验收规范 第1部分：油浸式变压器（电抗器）",
                "Q/GDW 11651.1—2017"
            ),
            Some("变电站设备验收规范 第1部分：油浸式变压器（电抗器）".into())
        );
        // 项目名与根标题一致（无名称剩余）→ None
        assert_eq!(
            name_from_project_name("GB/T 24001-2016", "GB/T 24001-2016"),
            None
        );
        // 项目名不以编号开头 → None
        assert_eq!(
            name_from_project_name("我的标准文档", "GB/T 24001-2016"),
            None
        );
        // 编号后紧跟分隔符 → 去除
        assert_eq!(
            name_from_project_name("GB/T 24001-2016：环境管理体系", "GB/T 24001-2016"),
            Some("环境管理体系".into())
        );
    }

    #[test]
    fn test_parse_real_project() {
        let home = std::env::var("HOME").unwrap_or_default();
        let root = Path::new(&home).join(".TraceView");
        let project = std::fs::read_dir(&root).ok().and_then(|entries| {
            entries.flatten().map(|e| e.path()).find(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().contains("科技图书内容对象交互应用要求"))
                    .unwrap_or(false)
            })
        });
        let Some(project) = project else {
            eprintln!("skip: 测试项目不存在");
            return;
        };
        let parsed = parse_standard(&project).expect("解析失败");
        println!("standard_no={}", parsed.standard_no);
        println!("standard_name={}", parsed.standard_name);
        println!("clause_count={}", parsed.clauses.len());
        for c in parsed.clauses.iter().take(20) {
            println!(
                "  {:<8} | L{} | {:<36} | page={:?}",
                c["clause_id"],
                c["level"],
                short(c["title"].as_str().unwrap_or(""), 34),
                c["source_page"]
            );
        }
        assert!(!parsed.standard_no.is_empty());
        assert!(parsed.clauses.len() >= 10);
    }

    #[test]
    fn test_report_id_of() {
        assert_eq!(report_id_of("洛口主变试验报告"), "RPT-洛口主变试验报告");
        assert_eq!(report_id_of("RPT-2026-001 报告"), "RPT-RPT2026001报告");
        // 纯符号 → 哈希兜底（非空且稳定）
        let h1 = report_id_of("___");
        let h2 = report_id_of("___");
        assert!(h1.starts_with("RPT-") && h1.len() > 4);
        assert_eq!(h1, h2);
    }

    #[test]
    fn test_parse_real_report_project() {
        let home = std::env::var("HOME").unwrap_or_default();
        let root = Path::new(&home).join(".TraceView");
        let project = std::fs::read_dir(&root).ok().and_then(|entries| {
            entries.flatten().map(|e| e.path()).find(|p| {
                p.file_name()
                    .map(|n| {
                        n.to_string_lossy().contains("洛口主变试验报告")
                            && !n.to_string_lossy().contains('_')
                    })
                    .unwrap_or(false)
            })
        });
        let Some(project) = project else {
            eprintln!("skip: 测试项目不存在");
            return;
        };
        let parsed = parse_report(&project).expect("解析失败");
        println!("report_no={}", parsed.report_no);
        println!("report_id={}", parsed.report_id);
        println!(
            "page_count={} content_len={} sections={}",
            parsed.page_count,
            parsed.content.chars().count(),
            parsed.sections.len()
        );
        for s in parsed.sections.iter().take(15) {
            println!("  [{:<4}] p{:?}", short(&s.title, 20), s.page);
        }
        assert!(!parsed.report_no.is_empty());
        assert!(parsed.content.chars().count() > 100);
        assert!(parsed.content.contains("[P"));
        // 章节结构：join 与全文一致（不丢字、不重复）
        let joined = parsed
            .sections
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(joined, parsed.content, "章节 join 应与全文一致");
        assert!(parsed.sections.len() >= 5, "应解析出多个章节");
        assert!(
            parsed
                .sections
                .iter()
                .filter(|s| !s.title.is_empty())
                .count()
                >= 5,
            "应有多个带标题章节"
        );
        // toc 旁路驱动：章节标题来自 table 节点 toc 条目（含第 5 节绝缘电阻）
        assert!(
            parsed
                .sections
                .iter()
                .any(|s| s.title.contains("绕组连同套管的绝缘电阻")),
            "toc 条目应成为章节标题"
        );
        // 该章节的文本必须同时含标题与数据表（标题+数据同章节）
        let sec5 = parsed
            .sections
            .iter()
            .find(|s| s.title.contains("绕组连同套管的绝缘电阻"))
            .expect("第 5 节章节");
        assert!(
            sec5.text.contains("绕组连同套管的绝缘电阻"),
            "章节文本应含标题"
        );
        assert!(sec5.text.contains("<table"), "章节文本应含数据表");

        // TOC 校验（导入阶段③）：真实项目跑一遍，打印检查结果
        let mut secs = parsed.sections.clone();
        let checks = check_toc(&mut secs);
        for c in &checks {
            println!(
                "  check {:<8} {:<8} {}",
                c["name"], c["status"], c["detail"]
            );
        }
        assert_eq!(checks.len(), 5);
        // 校验只调整 title/page，不改 text（join 不变式保持）
        let joined = secs
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(joined, parsed.content, "check_toc 不应改动章节文本");
    }

    #[test]
    fn test_check_toc() {
        let sec = |title: &str, page: Option<i64>, text: &str| ReportSection {
            title: title.into(),
            page,
            text: text.into(),
        };
        // 全部正常 → 5 项检查均 ok
        let mut secs = vec![
            sec("1.设备参数", Some(2), "参数表"),
            sec("2.试验依据", Some(2), "依据"),
            sec("3.直流电阻", Some(3), "数据"),
        ];
        let checks = check_toc(&mut secs);
        assert_eq!(checks.len(), 5);
        assert!(checks.iter().all(|c| c["status"] == "ok"));

        // 标题缺失 → 补「第 N 节」（adjusted）
        let mut secs = vec![sec("1.A", Some(1), "x"), sec("", Some(2), "y")];
        let checks = check_toc(&mut secs);
        assert_eq!(secs[1].title, "第 2 节");
        assert_eq!(checks[0]["status"], "adjusted");
        assert!(checks[0]["detail"].as_str().unwrap().contains("第 2 节"));

        // 页码缺失 → 沿用前章节（adjusted）；页码乱序 → warning
        let mut secs = vec![
            sec("1.A", Some(3), "x"),
            sec("2.B", None, "y"),
            sec("3.C", Some(2), "z"),
        ];
        let checks = check_toc(&mut secs);
        assert_eq!(secs[1].page, Some(3), "缺失页码沿用前章节");
        let page_check = checks.iter().find(|c| c["name"] == "页码").unwrap();
        assert_eq!(page_check["status"], "adjusted");
        assert!(page_check["detail"].as_str().unwrap().contains("乱序"));

        // 章号不连续 → warning（不自动修改）
        let mut secs = vec![sec("1.A", Some(1), "x"), sec("4.D", Some(2), "y")];
        let checks = check_toc(&mut secs);
        let num_check = checks.iter().find(|c| c["name"] == "章号连续性").unwrap();
        assert_eq!(num_check["status"], "warning");
        assert!(num_check["detail"].as_str().unwrap().contains("2、3"));

        // 正文为空 → warning；标题重复 → warning
        let mut secs = vec![sec("1.A", Some(1), ""), sec("1.A", Some(2), "y")];
        let checks = check_toc(&mut secs);
        assert_eq!(
            checks.iter().find(|c| c["name"] == "正文非空").unwrap()["status"],
            "warning"
        );
        assert_eq!(
            checks.iter().find(|c| c["name"] == "标题唯一性").unwrap()["status"],
            "warning"
        );
    }

    #[test]
    fn test_title_numbering() {
        assert_eq!(title_numbering("5.绕组连同套管"), Some(5));
        assert_eq!(title_numbering("11.有载调压"), Some(11));
        assert_eq!(title_numbering("2．全角点"), Some(2));
        assert_eq!(title_numbering("Default Title"), None);
        assert_eq!(title_numbering("前言"), None);
    }

    #[test]
    fn test_split_table_by_rows() {
        let table = "<table><tr><td>h1</td></tr><tr><td>r2</td></tr><tr><td>r3</td></tr><tr><td>r4</td></tr></table>";
        let frags = split_table_by_rows(table, &[(1, 2), (3, 4)]).expect("切分成功");
        assert_eq!(frags.len(), 2);
        assert_eq!(
            frags[0],
            "<table><tr><td>h1</td></tr><tr><td>r2</td></tr></table>"
        );
        assert_eq!(
            frags[1],
            "<table><tr><td>r3</td></tr><tr><td>r4</td></tr></table>"
        );
        // 行号越界 → None（调用方回退整表）
        assert!(split_table_by_rows(table, &[(1, 99)]).is_none());
        // 非表格 → None
        assert!(split_table_by_rows("不是表格", &[(1, 1)]).is_none());
    }

    #[test]
    fn test_collect_sections() {
        // popo 报告结构：正文块在前、标题块（子节点）在后 → 同属一个章节
        let blocks = vec![
            TextBlock {
                text: "\n[P1] 封面文字".into(),
                title: "Default Title".into(),
                page: Some(1),
            },
            TextBlock {
                text: "\n[P2] <table>第3节数据</table>".into(),
                title: String::new(),
                page: Some(2),
            },
            TextBlock {
                text: "\n[P2] 3.直流电阻".into(),
                title: "3.直流电阻".into(),
                page: Some(2),
            },
            TextBlock {
                text: "\n[P3] <table>第4节数据</table>".into(),
                title: String::new(),
                page: Some(3),
            },
            TextBlock {
                text: "\n[P3] 4.电压比".into(),
                title: "4.电压比".into(),
                page: Some(3),
            },
        ];
        let secs = collect_sections(blocks);
        // 封面独立成节；数据表与其后续标题同节
        assert_eq!(secs.len(), 3);
        assert_eq!(secs[0].title, "Default Title");
        assert_eq!(secs[1].title, "3.直流电阻");
        assert!(secs[1].text.contains("<table>第3节数据</table>"));
        assert_eq!(secs[2].title, "4.电压比");
        assert!(secs[2].text.contains("<table>第4节数据</table>"));
        // join 与块序列一致
        let joined = secs
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let expected = [
            "\n[P1] 封面文字",
            "\n[P2] <table>第3节数据</table>",
            "\n[P2] 3.直流电阻",
            "\n[P3] <table>第4节数据</table>",
            "\n[P3] 4.电压比",
        ]
        .join("\n");
        assert_eq!(joined, expected);
    }

    #[test]
    fn test_project_name_of_and_looks_like_report() {
        let home = std::env::var("HOME").unwrap_or_default();
        let root = Path::new(&home).join(".TraceView");
        let find = |pred: fn(&str) -> bool| {
            std::fs::read_dir(&root).ok().and_then(|entries| {
                entries.flatten().map(|e| e.path()).find(|p| {
                    p.file_name()
                        .map(|n| pred(&n.to_string_lossy()))
                        .unwrap_or(false)
                })
            })
        };
        // 报告项目（项目名含"报告"）→ 判定为报告类
        let report = find(|n| n.contains("洛口主变试验报告") && !n.contains('_'));
        if let Some(project) = report {
            assert!(looks_like_report(&project), "报告项目应判定为报告类");
            assert!(!project_name_of(&project).is_empty());
        } else {
            eprintln!("skip: 报告测试项目不存在");
        }
        // 标准项目（项目名/根标题均不含"报告"）→ 不判定为报告类
        let std_proj = find(|n| n.contains("科技图书内容对象交互应用要求"));
        if let Some(project) = std_proj {
            assert!(!looks_like_report(&project), "标准项目不应判定为报告类");
        } else {
            eprintln!("skip: 标准测试项目不存在");
        }
    }
}

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 项目扫描结果（scan_traceview_projects 返回项）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub path: String,
    pub name: String,
    pub created_at: Option<String>,
    pub has_popo: bool,
    pub has_mineru: bool,
    pub popo_status: Option<String>,
}

/// 解析后的原始标准对象（clauses 无富元数据，待 LLM 标引）
#[derive(Debug, Clone)]
pub struct ParsedStandard {
    pub standard_id: String,
    pub standard_no: String,
    pub standard_name: String,
    /// TraceView 项目名（常为「编号+名称」，供 meta 提取参考）
    pub project_name: String,
    pub nature: Option<String>,
    pub version_status: Option<String>,
    pub supersedes: Option<String>,
    pub scope_note: Option<String>,
    pub clauses: Vec<Value>,
    /// popo toc 原始条目（目录信号，供标准化后重构条款层级）
    pub toc: Vec<Value>,
    /// 原始标准对象 JSON（用于 source 备份）
    pub raw: Value,
}

/// 扫描 ~/.TraceView 下含 project.json 的项目目录
pub fn scan_projects(root: &Path) -> Vec<ProjectInfo> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if !path.join("project.json").is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let created_at = read_project_json(&path).and_then(|v| {
            v.get("CreatedAt")
                .and_then(|x| x.as_str())
                .map(String::from)
        });
        let popo_file = path.join("popo").join("popo_result.json");
        let has_popo = popo_file.is_file();
        let popo_status = has_popo
            .then(|| read_json_file(&popo_file))
            .flatten()
            .and_then(|v| v.get("status").and_then(|x| x.as_str()).map(String::from));
        let has_mineru = find_mineru_content_list(&path).is_some();
        out.push(ProjectInfo {
            path: path.to_string_lossy().to_string(),
            name,
            created_at,
            has_popo,
            has_mineru,
            popo_status,
        });
    }
    out.sort_by(|a, b| b.path.cmp(&a.path));
    out
}

fn read_json_file(path: &Path) -> Option<Value> {
    let s = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&s).ok()
}

pub(crate) fn read_project_json(path: &Path) -> Option<Value> {
    read_json_file(&path.join("project.json"))
}

/// 从 source_file 解析原始 PDF 路径（标准 / 报告详情「原文对照」共用）
/// source_file 存的是 "traceview/<项目文件夹>"，PDF 路径取自项目内 project.json 的
/// PdfPath（回退 PdfFileName 相对项目目录拼接）；相对路径按项目目录解析。
/// 若 source_file 是直接文件路径（如手动补录的 PDF 绝对路径）则直接使用。
/// 返回 { path, fileName, exists }；source_file 未记录或 project.json 无 PDF 字段时返回 None。
pub fn resolve_pdf_path_from_source(source_file: &str) -> Option<Value> {
    let sf = source_file.trim();
    if sf.is_empty() {
        return None;
    }
    let project = Path::new(sf.strip_prefix("traceview/").unwrap_or(sf));
    // 直接文件路径（如手动补录的 PDF 绝对路径）：直接使用，无需 project.json
    if project.is_file() {
        return Some(json!({
            "path": project.to_string_lossy().to_string(),
            "fileName": project.file_name().map(|n| n.to_string_lossy().to_string()),
            "exists": true,
        }));
    }
    let pj = read_project_json(project);
    let pdf_str = pj
        .as_ref()
        .and_then(|v| v.get("PdfPath").and_then(|x| x.as_str()))
        .filter(|s| !s.trim().is_empty())
        .map(String::from)
        .or_else(|| {
            pj.as_ref()
                .and_then(|v| v.get("PdfFileName").and_then(|x| x.as_str()))
                .filter(|s| !s.trim().is_empty())
                .map(|name| project.join(name).to_string_lossy().to_string())
        });
    let pdf_str = pdf_str?;
    let p = Path::new(&pdf_str);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        project.join(p)
    };
    Some(json!({
        "path": abs.to_string_lossy().to_string(),
        "fileName": abs.file_name().map(|n| n.to_string_lossy().to_string()),
        "exists": abs.is_file(),
    }))
}

/// 定位 mineru 产物中的 content_list.json（mineru/*/hybrid_auto/*_content_list.json）
fn find_mineru_content_list(project: &Path) -> Option<PathBuf> {
    let mineru = project.join("mineru");
    let entries = std::fs::read_dir(&mineru).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let hybrid = p.join("hybrid_auto");
        let files = match std::fs::read_dir(&hybrid) {
            Ok(f) => f,
            Err(_) => continue,
        };
        for f in files.flatten() {
            let fp = f.path();
            let is_json = fp.extension().map(|x| x == "json").unwrap_or(false);
            let is_content_list = fp
                .file_name()
                .map(|n| n.to_string_lossy().ends_with("_content_list.json"))
                .unwrap_or(false);
            if is_json && is_content_list {
                return Some(fp);
            }
        }
    }
    None
}

/// mineru content_list → block_id → page_idx（1-based）映射（页码兜底用）
#[allow(dead_code)] // v1 预留：popo location 缺失时的页码兜底
pub fn mineru_page_map(project: &Path) -> HashMap<String, i64> {
    let mut map = HashMap::new();
    let Some(file) = find_mineru_content_list(project) else {
        return map;
    };
    let Some(list) = read_json_file(&file).and_then(|v| v.as_array().cloned()) else {
        return map;
    };
    for block in list {
        let page = match block.get("page_idx").and_then(|v| v.as_i64()) {
            Some(p) => p + 1,
            None => continue,
        };
        if let Some(id) = block.get("block_id").and_then(|v| v.as_str()) {
            map.insert(id.to_string(), page);
        }
    }
    map
}
