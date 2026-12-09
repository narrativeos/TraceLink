// ============================================================================
// TOC 标准化 + 条款重构（TraceView 导入路径）
// ----------------------------------------------------------------------------
// popo 结果含 toc（entries: numbering/title/level/page/confidence/source），
// 但层级可能标错、条目可能缺失；tree 的 level 字段也可能损坏（实测出现 -1/153）。
// 流程：
//   1. LLM 标准化 toc（按编号深度定层级、去噪）→ [{idx, no, title, level}]
//      失败时回退规则式标准化（编号深度定层级，保留全部条目）
//   2. restructure 按标准化 toc 重构条款（纯函数，不调 LLM）：
//      - toc 条目 ↔ 树条款匹配（node_id 直连 → 编号 → 标题+页码）
//      - 匹配到的用 toc 层级；未匹配的按编号深度/树层级（过滤损坏值）
//      - toc 有编号但树中缺失的条目 → 补 stub 条款（content 为空）
//      - 按文档序 + 层级重算 parent_id / chapter_id / chapter_title
// ============================================================================
use crate::import::{llm, traceview};
use crate::prompt_guard::{head, untrusted};
use serde_json::{json, Value};
use std::collections::HashMap;

/// 结构化输出 JSON schema
pub fn toc_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "entries": {
                "type": "array",
                "description": "标准化后的目录条目（输入的子集，按输入顺序）",
                "items": {
                    "type": "object",
                    "properties": {
                        "idx": { "type": "integer", "description": "输入条目的序号（从 0 开始）" },
                        "no": { "type": "string", "description": "条款编号（如 '1'、'3.1'、'8.2.1'）；无编号条目填 ''" },
                        "title": { "type": "string", "description": "去掉编号后的标题文字" },
                        "level": { "type": "integer", "description": "层级（从 1 开始）；有编号时按编号深度确定" }
                    },
                    "required": ["idx", "no", "title", "level"]
                }
            }
        },
        "required": ["entries"]
    })
}

/// 标准化 prompt
pub fn build_prompt(root_title: &str, raw_toc: &[Value]) -> String {
    let lines: Vec<String> = raw_toc
        .iter()
        .take(200)
        .enumerate()
        .map(|(i, e)| {
            let num = e
                .get("numbering")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let title = e.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let level = e.get("level").and_then(|v| v.as_i64()).unwrap_or(0);
            let page = e.get("page").and_then(|v| v.as_i64()).unwrap_or(0);
            let conf = e.get("confidence").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let src = e.get("source").and_then(|v| v.as_str()).unwrap_or("");
            format!(
                "- [{}] numbering=\"{}\" title=\"{}\" level={} page={} confidence={} source={}",
                i, num, title, level, page, conf, src
            )
        })
        .collect();
    format!(
        "{}\
         文档根标题：{}\n\n\
         目录条目：\n{}\n\n\
         标准化规则：\n\
         1. 逐条输出 entries，idx 为输入条目的序号（从 0 开始），按输入顺序；只保留真实目录条目（删除页眉页脚、重复的文档标题行等纯噪声）。\n\
         2. no：条款编号（如 '1'、'3.1'、'8.2.1'），保留原编号并去除首尾空白；无编号条目（前言、参考文献等）填 ''。\n\
         3. title：去掉编号后的标题文字。\n\
         4. level：层级（从 1 开始）。有编号的条目按编号深度确定（'1'→1、'3.1'→2、'8.2.1'→3）；输入的 level 可能错误，以编号深度为准。无编号条目 level=1。\n\
         5. 不得新增输入中不存在的条目。",
        head("你是标准目录标准化引擎。下列是文档解析得到的目录条目（层级可能标错、可能含噪声条目）。请输出标准化后的目录。"),
        untrusted(root_title),
        untrusted(&lines.join("\n"))
    )
}

/// 校验/规范化 LLM 响应（纯函数，便于测试）
pub fn parse_response(v: Value, raw_count: usize) -> Result<Vec<Value>, String> {
    let arr = v
        .get("entries")
        .and_then(|e| e.as_array())
        .ok_or("LLM 未返回 entries")?;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for e in arr {
        let Some(idx) = e.get("idx").and_then(|x| x.as_i64()) else {
            continue;
        };
        let idx = idx as usize;
        if idx >= raw_count || !seen.insert(idx) {
            continue; // 越界或重复：跳过
        }
        let no = e
            .get("no")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let title = e
            .get("title")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let level = e
            .get("level")
            .and_then(|x| x.as_i64())
            .unwrap_or(1)
            .clamp(1, 10) as i32;
        if no.is_empty() && title.is_empty() {
            continue;
        }
        out.push(json!({ "idx": idx, "no": no, "title": title, "level": level }));
    }
    out.sort_by_key(|e| e["idx"].as_u64().unwrap_or(0));
    if out.is_empty() {
        return Err("LLM 未返回有效目录条目".into());
    }
    Ok(out)
}

/// LLM 标准化目录（temperature 0；失败由调用方回退规则式）
pub fn standardize_toc(
    s: &llm::LlmSettings,
    root_title: &str,
    raw_toc: &[Value],
) -> Result<Vec<Value>, String> {
    let prompt = build_prompt(root_title, raw_toc);
    let res = llm::structured_call(s, Some(0.0), &prompt, &toc_schema())
        .map_err(|e| format!("目录标准化失败: {}", e))?;
    parse_response(res, raw_toc.len())
}

/// 编号深度："1"→1，"3.1"→2，"8.2.1"→3；空编号→1
pub fn numbering_depth(no: &str) -> i32 {
    if no.is_empty() {
        return 1;
    }
    no.matches('.').count() as i32 + 1
}

/// 规则式标准化（LLM 失败兜底）：层级按编号深度，保留全部非空条目
pub fn rule_standardize(raw_toc: &[Value]) -> Vec<Value> {
    raw_toc
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let title = e
                .get("title")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())?;
            let num = e
                .get("numbering")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_default();
            let no = if num.is_empty() {
                traceview::extract_numbering(&title).unwrap_or_default()
            } else {
                num
            };
            let level = numbering_depth(&no);
            let clean_title = if !no.is_empty() {
                title.trim_start_matches(&no).trim().to_string()
            } else {
                title.clone()
            };
            Some(json!({ "idx": i, "no": no, "title": clean_title, "level": level }))
        })
        .collect()
}

/// 标题归一化（匹配用）：去除全部空白（含全角空格，处理 OCR 空格如 "参 考 文 献"）
fn norm_title(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{3000}')
        .collect()
}

/// 条款的基础编号：去掉重号后缀（"6.2-2"→"6.2"）；非数字编号返回 None
pub(crate) fn base_numbering(clause_id: &str) -> Option<String> {
    let base = match clause_id.rfind('-') {
        Some(pos) => &clause_id[..pos],
        None => clause_id,
    };
    if !base.is_empty() && base.chars().all(|c| c.is_ascii_digit() || c == '.') {
        Some(base.to_string())
    } else {
        None
    }
}

/// 标准化条目的原始 toc 页码（经 idx 回指）
fn raw_page(std_entry: &Value, raw_toc: &[Value]) -> Option<i64> {
    let idx = std_entry.get("idx").and_then(|v| v.as_u64())? as usize;
    raw_toc.get(idx)?.get("page").and_then(|v| v.as_i64())
}

/// 按标准化目录重构条款（纯函数）
/// - toc 条目 ↔ 树条款匹配（node_id 直连 → 编号 → 标题+页码）
/// - 匹配到的用 toc 层级；未匹配的按编号深度/树层级（过滤损坏值）
/// - toc 有编号但树中缺失的条目 → 补 stub 条款（content 为空，_toc_stub 标记）
/// - 按文档序 + 层级重算 parent_id / chapter_id / chapter_title
pub fn restructure(parsed: &mut traceview::ParsedStandard, std_toc: &[Value]) {
    if std_toc.is_empty() || parsed.clauses.is_empty() {
        return;
    }
    let clauses = std::mem::take(&mut parsed.clauses);
    let n = clauses.len();

    // ---- 匹配 toc 条目 → 树条款 ----
    let mut matched: Vec<Option<usize>> = vec![None; std_toc.len()]; // toc_idx -> clause_idx
    let mut used: Vec<bool> = vec![false; n];

    // 1) node_id 直连（toc.node_ids ∩ clause.node_id）
    for (ti, e) in std_toc.iter().enumerate() {
        let Some(raw_idx) = e.get("idx").and_then(|v| v.as_u64()) else {
            continue;
        };
        let Some(raw) = parsed.toc.get(raw_idx as usize) else {
            continue;
        };
        let node_ids = raw
            .get("node_ids")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if node_ids.is_empty() {
            continue;
        }
        for (ci, c) in clauses.iter().enumerate() {
            if used[ci] {
                continue;
            }
            let cid = c.get("node_id").and_then(|v| v.as_str()).unwrap_or("");
            if !cid.is_empty() && node_ids.iter().any(|id| id.as_str() == Some(cid)) {
                matched[ti] = Some(ci);
                used[ci] = true;
                break;
            }
        }
    }

    // 2) 编号匹配（页码差最小者优先）
    for (ti, e) in std_toc.iter().enumerate() {
        if matched[ti].is_some() {
            continue;
        }
        let no = e
            .get("no")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if no.is_empty() {
            continue;
        }
        let tp = raw_page(e, &parsed.toc).unwrap_or(i64::MAX);
        let mut best: Option<(usize, i64)> = None;
        for (ci, c) in clauses.iter().enumerate() {
            if used[ci] {
                continue;
            }
            let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            if base_numbering(cid) != Some(no.clone()) {
                continue;
            }
            let cp = c
                .get("source_page")
                .and_then(|v| v.as_i64())
                .unwrap_or(i64::MAX);
            let diff = (tp - cp).abs();
            if best.map(|(_, d)| diff < d).unwrap_or(true) {
                best = Some((ci, diff));
            }
        }
        if let Some((ci, _)) = best {
            matched[ti] = Some(ci);
            used[ci] = true;
        }
    }

    // 3) 标题+页码匹配（无编号条目，如 前言/参考文献；页码差 ≤ 3）
    for (ti, e) in std_toc.iter().enumerate() {
        if matched[ti].is_some() {
            continue;
        }
        let no = e
            .get("no")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if !no.is_empty() {
            continue;
        }
        let nt = norm_title(e.get("title").and_then(|v| v.as_str()).unwrap_or(""));
        if nt.is_empty() {
            continue;
        }
        let tp = raw_page(e, &parsed.toc).unwrap_or(i64::MAX);
        let mut best: Option<(usize, i64)> = None;
        for (ci, c) in clauses.iter().enumerate() {
            if used[ci] {
                continue;
            }
            let ct = norm_title(c.get("title").and_then(|v| v.as_str()).unwrap_or(""));
            if ct != nt {
                continue;
            }
            let cp = c
                .get("source_page")
                .and_then(|v| v.as_i64())
                .unwrap_or(i64::MAX);
            let diff = (tp - cp).abs();
            if diff <= 3 && best.map(|(_, d)| diff < d).unwrap_or(true) {
                best = Some((ci, diff));
            }
        }
        if let Some((ci, _)) = best {
            matched[ti] = Some(ci);
            used[ci] = true;
        }
    }

    // ---- 构建最终条款列表（文档序，toc 缺失的编号条目补 stub）----
    let mut used_ids: HashMap<String, u32> = clauses
        .iter()
        .map(|c| {
            (
                c.get("clause_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                1u32,
            )
        })
        .collect();
    let mut out: Vec<Value> = Vec::new();
    let mut toc_cursor = 0usize;

    let make_stub = |e: &Value, used_ids: &mut HashMap<String, u32>| -> Option<Value> {
        let no = e
            .get("no")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if no.is_empty() {
            return None; // 无编号条目不补 stub（前言等通常已在树中）
        }
        let title = e
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let page = raw_page(e, &parsed.toc);
        let mut id = no.clone();
        let cnt = used_ids.entry(id.clone()).or_insert(0);
        *cnt += 1;
        if *cnt > 1 {
            id = format!("{}-{}", id, cnt);
        }
        Some(json!({
            "clause_id": id,
            "title": if title.is_empty() { no } else { format!("{} {}", no, title) },
            "level": e.get("level").and_then(|v| v.as_i64()).unwrap_or(1),
            "parent_id": Value::Null,
            "chapter_id": Value::Null,
            "chapter_title": Value::Null,
            "section_id": Value::Null,
            "section_title": Value::Null,
            "source_page": page,
            "content": Value::Null,
            "node_id": Value::Null,
            "_toc_stub": true,
        }))
    };

    for (ci, c) in clauses.iter().enumerate() {
        // 该条款匹配到的 toc 条目（若有）
        let my_toc = matched.iter().position(|m| *m == Some(ci));
        if let Some(t) = my_toc {
            // 先补它之前未匹配的编号 toc 条目
            while toc_cursor < t {
                if let Some(stub) = make_stub(&std_toc[toc_cursor], &mut used_ids) {
                    out.push(stub);
                }
                toc_cursor += 1;
            }
            toc_cursor = t + 1;
            let mut nc = c.clone();
            nc["level"] = json!(std_toc[t]
                .get("level")
                .and_then(|v| v.as_i64())
                .unwrap_or(1)
                .clamp(1, 10));
            out.push(nc);
        } else {
            // 未匹配的树条款：编号深度优先，其次树层级（过滤损坏值）
            let mut nc = c.clone();
            let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            let tree_level = c.get("level").and_then(|v| v.as_i64()).unwrap_or(0);
            let lvl = match base_numbering(cid) {
                Some(b) if !b.is_empty() => numbering_depth(&b),
                _ => {
                    if (1..=10).contains(&tree_level) {
                        tree_level as i32
                    } else {
                        1
                    }
                }
            };
            nc["level"] = json!(lvl);
            out.push(nc);
        }
    }
    // 尾部未匹配的编号 toc 条目
    while toc_cursor < std_toc.len() {
        if let Some(stub) = make_stub(&std_toc[toc_cursor], &mut used_ids) {
            out.push(stub);
        }
        toc_cursor += 1;
    }

    // ---- 重算 parent_id / chapter（文档序 + 层级）----
    let ids: Vec<String> = out
        .iter()
        .map(|c| {
            c.get("clause_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let mut at_level: Vec<Vec<usize>> = vec![Vec::new(); 11]; // 1..=10
    let mut chapter: Option<(String, String)> = None;
    let mut chapter_start: usize = 0;
    for (i, c) in out.iter_mut().enumerate() {
        let lvl = c
            .get("level")
            .and_then(|v| v.as_i64())
            .unwrap_or(1)
            .clamp(1, 10) as usize;
        let cid = ids[i].clone();
        let title = c
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if lvl == 1 && base_numbering(&cid).is_some() {
            chapter = Some((cid.clone(), title.clone()));
            chapter_start = i;
        }
        let parent_id: Option<String> = if lvl <= 1 {
            None
        } else {
            at_level[lvl - 1]
                .iter()
                .rev()
                .find(|&&p| p >= chapter_start)
                .map(|&p| ids[p].clone())
        };
        c["parent_id"] = json!(parent_id);
        if let Some(ch) = &chapter {
            c["chapter_id"] = json!(ch.0.clone());
            c["chapter_title"] = json!(ch.1.clone());
        }
        at_level[lvl].push(i);
    }

    parsed.clauses = out;
    parsed.raw["clauses"] = json!(parsed.clauses);
}

/// TOC（条款结构）校验 + 自动调整（标准导入阶段③，规则式、确定性）
/// 自动调整（status=adjusted，直接修改 clauses）：
/// - 标题缺失 → 补条款编号
/// - 页码缺失 → 沿用前一条款页码
///
/// 仅告警（status=warning，不自动修改）：
/// - 章号不连续（level=1 且编号为纯数字的顶层章）
/// - 层级跳变（level 比前一条款高 2 级以上，如 1 → 3）
/// - 正文为空（toc 有编号但树中缺失的 stub 条款）
///
/// 返回检查结果列表（供前端展示）：[{name, status: "ok"|"adjusted"|"warning", detail}]
pub fn check_toc_clauses(clauses: &mut [Value]) -> Vec<Value> {
    let mut checks: Vec<Value> = Vec::new();
    let push = |checks: &mut Vec<Value>, name: &str, status: &str, detail: String| {
        checks.push(json!({ "name": name, "status": status, "detail": detail }));
    };

    // 1. 标题完整性（缺失 → 补条款编号）
    let mut fixed_titles: Vec<String> = Vec::new();
    for c in clauses.iter_mut() {
        let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
        if title.is_empty() {
            let cid = c
                .get("clause_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !cid.is_empty() {
                c["title"] = json!(cid);
                fixed_titles.push(cid);
            }
        }
    }
    if fixed_titles.is_empty() {
        push(
            &mut checks,
            "标题完整性",
            "ok",
            format!("{} 条条款标题齐全", clauses.len()),
        );
    } else {
        let shown = fixed_titles
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        push(
            &mut checks,
            "标题完整性",
            "adjusted",
            format!(
                "{} 条条款标题缺失，已补为条款编号（{}{}）",
                fixed_titles.len(),
                shown,
                if fixed_titles.len() > 5 { "…" } else { "" }
            ),
        );
    }

    // 2. 章号连续性（level=1 且编号纯数字的顶层章；仅告警）
    let nums: Vec<i64> = clauses
        .iter()
        .filter(|c| c.get("level").and_then(|v| v.as_i64()) == Some(1))
        .filter_map(|c| {
            c.get("clause_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<i64>().ok())
        })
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
                format!("顶层章号 {}~{} 连续", lo, hi),
            );
        } else {
            let shown = missing
                .iter()
                .take(8)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join("、");
            push(
                &mut checks,
                "章号连续性",
                "warning",
                format!(
                    "顶层章号 {}~{} 间缺 {} 个（{}{}）",
                    lo,
                    hi,
                    missing.len(),
                    shown,
                    if missing.len() > 8 { "…" } else { "" }
                ),
            );
        }
    } else {
        push(
            &mut checks,
            "章号连续性",
            "ok",
            "无数字编号顶层章，跳过检查".into(),
        );
    }

    // 3. 页码（缺失 → 沿用前条款；乱序 → 告警）
    let mut filled_pages = 0usize;
    let mut out_of_order = 0usize;
    let mut prev_page: Option<i64> = None;
    for c in clauses.iter_mut() {
        let page = c.get("source_page").and_then(|v| v.as_i64());
        if page.is_none() {
            if let Some(p) = prev_page {
                c["source_page"] = json!(p);
                filled_pages += 1;
            }
        }
        if let (Some(p), Some(prev)) = (c.get("source_page").and_then(|v| v.as_i64()), prev_page) {
            if p < prev {
                out_of_order += 1;
            }
        }
        prev_page = c.get("source_page").and_then(|v| v.as_i64());
    }
    if filled_pages == 0 && out_of_order == 0 {
        push(&mut checks, "页码", "ok", "页码齐全且顺序正常".into());
    } else {
        let mut detail = Vec::new();
        if filled_pages > 0 {
            detail.push(format!("{} 条页码缺失，已沿用前条款", filled_pages));
        }
        if out_of_order > 0 {
            detail.push(format!("{} 处页码乱序（未调整）", out_of_order));
        }
        push(
            &mut checks,
            "页码",
            if filled_pages > 0 {
                "adjusted"
            } else {
                "warning"
            },
            detail.join("；"),
        );
    }

    // 4. 层级跳变（level 比前一条款高 2 级以上；仅告警）
    let mut jumps: Vec<String> = Vec::new();
    let mut prev_level: i64 = 0;
    for c in clauses.iter() {
        let lvl = c.get("level").and_then(|v| v.as_i64()).unwrap_or(1);
        if prev_level > 0 && lvl > prev_level + 1 {
            let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            jumps.push(format!("{}（L{}→L{}）", cid, prev_level, lvl));
        }
        prev_level = lvl;
    }
    if jumps.is_empty() {
        push(&mut checks, "层级连续性", "ok", "无层级跳变".into());
    } else {
        let shown = jumps.iter().take(5).cloned().collect::<Vec<_>>().join("、");
        push(
            &mut checks,
            "层级连续性",
            "warning",
            format!(
                "{} 处层级跳变（{}{}）",
                jumps.len(),
                shown,
                if jumps.len() > 5 { "…" } else { "" }
            ),
        );
    }

    // 5. 正文非空（toc 有编号但树中缺失的 stub 条款；仅告警）
    let stubs: Vec<String> = clauses
        .iter()
        .filter(|c| {
            c.get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .is_empty()
        })
        .filter_map(|c| {
            c.get("clause_id")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .collect();
    if stubs.is_empty() {
        push(&mut checks, "正文非空", "ok", "所有条款均有正文".into());
    } else {
        let shown = stubs.iter().take(8).cloned().collect::<Vec<_>>().join("、");
        push(
            &mut checks,
            "正文非空",
            "warning",
            format!(
                "{} 条 stub 条款无正文（{}{}）",
                stubs.len(),
                shown,
                if stubs.len() > 8 { "…" } else { "" }
            ),
        );
    }

    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_toc_clauses_all_ok() {
        let mut clauses = vec![
            json!({"clause_id": "1", "level": 1, "title": "范围", "source_page": 1, "content": "x"}),
            json!({"clause_id": "1.1", "level": 2, "title": "子条款", "source_page": 2, "content": "x"}),
            json!({"clause_id": "2", "level": 1, "title": "术语", "source_page": 3, "content": "x"}),
        ];
        let checks = check_toc_clauses(&mut clauses);
        assert_eq!(checks.len(), 5);
        assert!(checks.iter().all(|c| c["status"] == "ok"), "{:?}", checks);
    }

    #[test]
    fn check_toc_clauses_fixes_and_warns() {
        let mut clauses = vec![
            json!({"clause_id": "1", "level": 1, "title": "范围", "source_page": 1, "content": "x", "chapter_id": "1"}),
            json!({"clause_id": "2", "level": 1, "title": "", "source_page": Value::Null, "content": "x", "chapter_id": "2"}),
            json!({"clause_id": "4", "level": 1, "title": "四", "source_page": 5, "content": "", "chapter_id": "4"}),
            json!({"clause_id": "4.1.1", "level": 3, "title": "子子条款", "source_page": 4, "content": "x", "chapter_id": "4"}),
        ];
        let checks = check_toc_clauses(&mut clauses);
        let status = |name: &str| {
            checks
                .iter()
                .find(|c| c["name"] == name)
                .map(|c| c["status"].as_str().unwrap().to_string())
                .unwrap_or_default()
        };
        // 标题缺失 → 补条款编号
        assert_eq!(clauses[1]["title"], "2");
        assert_eq!(status("标题完整性"), "adjusted");
        // 页码缺失 → 沿用前条款
        assert_eq!(clauses[1]["source_page"], 1);
        // 章号 3 缺失
        assert_eq!(status("章号连续性"), "warning");
        // 页码：1 条补齐 + 1 处乱序（4 < 5）
        assert_eq!(status("页码"), "adjusted");
        // 层级跳变 1 → 3
        assert_eq!(status("层级连续性"), "warning");
        // stub 条款
        assert_eq!(status("正文非空"), "warning");
    }

    fn raw_entry(title: &str, numbering: Option<&str>, level: i64, page: i64) -> Value {
        json!({
            "title": title,
            "numbering": numbering,
            "level": level,
            "page": page,
            "node_ids": [],
        })
    }

    fn clause(id: &str, title: &str, level: i64, page: i64) -> Value {
        json!({
            "clause_id": id,
            "title": title,
            "level": level,
            "parent_id": null,
            "chapter_id": null,
            "chapter_title": null,
            "section_id": null,
            "section_title": null,
            "source_page": page,
            "content": "正文",
            "node_id": "",
        })
    }

    #[test]
    fn test_numbering_depth() {
        assert_eq!(numbering_depth(""), 1);
        assert_eq!(numbering_depth("1"), 1);
        assert_eq!(numbering_depth("3.1"), 2);
        assert_eq!(numbering_depth("8.2.1"), 3);
    }

    #[test]
    fn test_rule_standardize_fixes_levels() {
        let raw = vec![
            raw_entry("1 范围", Some("1 "), 3, 4), // level 标错
            raw_entry("3.1 术语", None, 1, 5),     // 无 numbering，从标题提取；level 标错
            raw_entry("前言", None, 1, 3),
        ];
        let out = rule_standardize(&raw);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0]["no"], "1");
        assert_eq!(out[0]["title"], "范围");
        assert_eq!(out[0]["level"], 1);
        assert_eq!(out[1]["no"], "3.1");
        assert_eq!(out[1]["level"], 2);
        assert_eq!(out[2]["no"], "");
        assert_eq!(out[2]["title"], "前言");
        assert_eq!(out[2]["level"], 1);
    }

    #[test]
    fn test_parse_response() {
        let v = json!({
            "entries": [
                { "idx": 1, "no": "1", "title": "范围", "level": 1 },
                { "idx": 0, "no": "", "title": "前言", "level": 1 },
                { "idx": 99, "no": "x", "title": "越界", "level": 1 },
                { "idx": 1, "no": "dup", "title": "重复", "level": 1 },
                { "idx": 2, "no": "", "title": "", "level": 1 }
            ]
        });
        let out = parse_response(v, 3).unwrap();
        // 越界/重复/空条目被过滤，按 idx 排序
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["idx"], 0);
        assert_eq!(out[1]["no"], "1");
        assert!(parse_response(json!({ "entries": [] }), 3).is_err());
        assert!(parse_response(json!({}), 3).is_err());
    }

    #[test]
    fn test_build_prompt_contains_entries() {
        let raw = vec![raw_entry("1 范围", Some("1"), 1, 4)];
        let p = build_prompt("GB/T 1234—2024 测试", &raw);
        assert!(p.contains("GB/T 1234—2024 测试"));
        assert!(p.contains("1 范围"));
        assert!(p.contains("编号深度"));
    }

    /// 综合重构：层级修正 + 缺失章节补 stub + 垃圾层级过滤 + 父/章重算
    #[test]
    fn test_restructure() {
        let toc = vec![
            raw_entry("前言", None, 1, 3),
            raw_entry("1 范围", Some("1"), 1, 4),
            raw_entry("3 术语", Some("3"), 1, 5), // 树中缺失 → 应补 stub
            raw_entry("3.1 术语", Some("3.1"), 1, 5), // toc level 标错（应为 2）
            raw_entry("4 要求", Some("4"), 1, 6),
        ];
        let std_toc = vec![
            json!({ "idx": 0, "no": "", "title": "前言", "level": 1 }),
            json!({ "idx": 1, "no": "1", "title": "范围", "level": 1 }),
            json!({ "idx": 2, "no": "3", "title": "术语", "level": 1 }),
            json!({ "idx": 3, "no": "3.1", "title": "术语", "level": 2 }),
            json!({ "idx": 4, "no": "4", "title": "要求", "level": 1 }),
        ];
        let mut parsed = traceview::ParsedStandard {
            standard_id: "s".into(),
            standard_no: "GB/T 1".into(),
            standard_name: "测试".into(),
            project_name: String::new(),
            nature: None,
            version_status: None,
            supersedes: None,
            scope_note: None,
            clauses: vec![
                clause("A-01", "前言", 1, 3),
                clause("1", "1 范围", 1, 4),
                clause("3.1", "3.1 术语", 1, 5), // 树层级错（应为 2）
                clause("4", "4 要求", 153, 6),   // 树层级损坏
                clause("4.1", "4.1 子条", 2, 6), // toc 缺失，按编号深度定层级
            ],
            toc,
            raw: json!({ "clauses": [] }),
        };
        restructure(&mut parsed, &std_toc);

        let ids: Vec<&str> = parsed
            .clauses
            .iter()
            .map(|c| c["clause_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["A-01", "1", "3", "3.1", "4", "4.1"]);

        let get = |id: &str| {
            parsed
                .clauses
                .iter()
                .find(|c| c["clause_id"] == id)
                .unwrap()
        };
        // 缺失章节补 stub
        let stub = get("3");
        assert_eq!(stub["_toc_stub"], true);
        assert_eq!(stub["content"], Value::Null);
        assert_eq!(stub["source_page"], 5);
        // 层级修正
        assert_eq!(get("3.1")["level"], 2);
        assert_eq!(get("4")["level"], 1); // 153 → 1
        assert_eq!(get("4.1")["level"], 2);
        // 父/章重算
        assert_eq!(get("3.1")["parent_id"], "3");
        assert_eq!(get("3.1")["chapter_id"], "3");
        assert_eq!(get("4.1")["parent_id"], "4");
        assert_eq!(get("4.1")["chapter_title"], "4 要求");
        assert_eq!(get("1")["chapter_id"], "1");
        assert_eq!(get("A-01")["chapter_id"], Value::Null);
        // raw 备份同步
        assert_eq!(parsed.raw["clauses"].as_array().unwrap().len(), 6);
    }

    /// 空 toc / 空条款：不改动
    #[test]
    fn test_restructure_noop() {
        let mut parsed = traceview::ParsedStandard {
            standard_id: "s".into(),
            standard_no: "n".into(),
            standard_name: "n".into(),
            project_name: String::new(),
            nature: None,
            version_status: None,
            supersedes: None,
            scope_note: None,
            clauses: vec![clause("1", "1 范围", 1, 4)],
            toc: vec![],
            raw: json!({}),
        };
        restructure(&mut parsed, &[]);
        assert_eq!(parsed.clauses.len(), 1);
    }

    /// 端到端：真实 TraceView 项目 + 真实 LLM（ollama 默认配置）
    /// 验证 toc 读取 → LLM 标准化 → 条款重构（层级/父/章/stub）
    #[test]
    #[ignore = "需要本地 LLM 服务，手动运行: cargo test -- --ignored"]
    fn test_standardize_toc_real() {
        let home = std::env::var("HOME").unwrap_or_default();
        let root = std::path::Path::new(&home).join(".TraceView");
        let project = std::fs::read_dir(&root)
            .ok()
            .and_then(|entries| {
                entries.flatten().map(|e| e.path()).find(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().contains("科技图书内容对象交互应用要求"))
                        .unwrap_or(false)
                })
            })
            .expect("测试项目不存在");
        let mut parsed = traceview::parse_standard(&project).expect("解析失败");
        println!(
            "[toc] 原始: {} 条款 / {} toc 条目",
            parsed.clauses.len(),
            parsed.toc.len()
        );

        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);")
            .unwrap();
        let s = llm::load_settings(&conn).unwrap();
        let std_toc = match standardize_toc(&s, &parsed.standard_no, &parsed.toc) {
            Ok(v) => {
                println!("[toc] LLM 标准化: {} 条目", v.len());
                v
            }
            Err(e) => {
                println!("[toc] LLM 标准化失败（回退规则式）: {}", e);
                rule_standardize(&parsed.toc)
            }
        };
        for e in &std_toc {
            println!(
                "  [{}] {} {} (level {})",
                e["idx"], e["no"], e["title"], e["level"]
            );
        }

        restructure(&mut parsed, &std_toc);
        println!("[toc] 重构后: {} 条款", parsed.clauses.len());
        for c in &parsed.clauses {
            println!(
                "  {} | L{} | parent={:?} | ch={:?} | p{} | stub={} | {}",
                c["clause_id"],
                c["level"],
                c["parent_id"].as_str(),
                c["chapter_id"].as_str(),
                c["source_page"],
                c.get("_toc_stub")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                c["title"].as_str().unwrap_or("")
            );
        }
    }
}
