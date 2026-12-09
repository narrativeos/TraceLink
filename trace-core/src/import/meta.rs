// ============================================================================
// 标准编号/名称 LLM 提取（TraceView 导入路径）
// ----------------------------------------------------------------------------
// parse_standard 的规则式取值（根标题=编号、首个无编号根级标题=名称）可能误判：
//   - 根标题不是标准编号（如 OCR 把名称放在首行、编号格式异常）
//   - 名称误取「前言」「引言」等无编号章节
// 这里用 LLM 基于「根标题 + 顶层章节标题 + 开头条款正文」提取/校正标准元数据，
// 失败时由调用方回退规则式值（不阻塞主流程）。字段与 standards 表元数据对齐。
// ============================================================================
use crate::import::{llm, traceview};
use crate::prompt_guard::{head, untrusted};
use serde_json::{json, Value};

/// 结构化输出 JSON schema（对应 standards 表元数据字段）
pub fn meta_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "standard_no": { "type": "string", "description": "标准编号，如 'GB/T 24001-2016'，保留原文写法" },
            "standard_name": { "type": "string", "description": "标准中文名称" },
            "nature": { "type": ["string", "null"], "description": "'强制性' 或 '推荐性'，无法判断为 null" },
            "version_status": { "type": ["string", "null"], "description": "'现行' 或 '废止'，无法判断为 null" },
            "supersedes": { "type": ["string", "null"], "description": "本标准代替的旧版标准编号，无则 null" },
            "scope_note": { "type": ["string", "null"], "description": "适用范围一句话概括，无则 null" }
        },
        "required": ["standard_no", "standard_name"]
    })
}

/// 提取 prompt：根标题（候选编号）+ 顶层章节标题 + 开头条款正文
pub fn build_prompt(parsed: &traceview::ParsedStandard) -> String {
    // 顶层章节标题（parent_id 为空）
    let top_titles: Vec<String> = parsed
        .clauses
        .iter()
        .filter(|c| c.get("parent_id").map(|v| v.is_null()).unwrap_or(true))
        .filter_map(|c| {
            c.get("title")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
        })
        .filter(|t| !t.is_empty())
        .take(15)
        .collect();
    let top_list = top_titles
        .iter()
        .map(|t| format!("- {}", t))
        .collect::<Vec<_>>()
        .join("\n");

    // 开头正文：前 10 条条款，单条正文截断 500 字，总量预算 6000 字符
    // （局部名避开 prompt_guard::head）
    let mut opening = String::new();
    let mut budget = 6000usize;
    for c in parsed.clauses.iter().take(10) {
        let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
        let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let content = c.get("content").and_then(|v| v.as_str()).unwrap_or("");
        let cut = content
            .char_indices()
            .nth(500)
            .map(|(i, _)| i)
            .unwrap_or(content.len());
        let line = format!("- {}｜{}\n  {}\n", cid, title, &content[..cut]);
        if line.len() > budget {
            break;
        }
        budget -= line.len();
        opening.push_str(&line);
    }

    format!(
        "{}\
         项目名（常为「编号+名称」，可作参考）：{}\n\
         文档根标题（候选标准编号）：{}\n\
         顶层章节标题：\n{}\n\
         开头正文：\n{}\n\
         提取规则：\n\
         1. standard_no：本文档所属的标准编号（如 'GB/T 24001-2016'、'T/CADPA 002-2023'）。优先取根标题中的编号；根标题不是标准编号时在开头正文中查找。保留原文写法（含 - 或 — 等分隔符）。出现多个编号时取本文档所属的主标准编号，不要取引用标准。不要把 UDC、CCS、ISBN 等分类/书号编码当作标准编号（封面常印有 UDC 分类号，如 UDC 621.3:006.24）。\n\
         2. standard_name：标准中文名称（通常与标准编号相邻出现）。不要用「前言」「引言」「目次」「范围」等章节标题充当标准名称。文档以发布公告/封面页开头时，跳过公告页，在标准封面或正文中找名称，不要用公告标题（如某部公告）充当标准名称。根标题只有编号时，名称可取自项目名（去掉编号部分）或开头正文中的封面文字。\n\
         3. nature：文本含「强制性」为 '强制性'；GB/T、T/ 等推荐性标准为 '推荐性'；无法判断为 null。\n\
         4. version_status：文本表明现行为 '现行'；表明已废止为 '废止'；无法判断为 null。\n\
         5. supersedes：本标准代替的旧版标准编号（如文本写明「代替 XXXX」）；无则 null。\n\
         6. scope_note：标准适用范围的一句话概括（依据「范围」章节）；无则 null。\n\
         7. 不得臆造：文本中未出现的字段填 null。",
        head("你是标准元数据提取引擎。根据标准文档的项目名、根标题、章节标题和开头正文，提取该标准的编号与名称。"),
        untrusted(&parsed.project_name),
        untrusted(&parsed.standard_no),
        untrusted(&top_list),
        untrusted(&opening)
    )
}

/// 去除首尾空白与成对外层引号（模型有时把值包在 ASCII 或弯引号里）
fn clean_str(s: &str) -> String {
    let t = s.trim();
    let mut chars: Vec<char> = t.chars().collect();
    let quoted = |f: char, l: char| {
        (f == '"' && l == '"')
            || (f == '\'' && l == '\'')
            || (f == '\u{201C}' && l == '\u{201D}') // “ ”
            || (f == '\u{2018}' && l == '\u{2019}') // ‘ ’
    };
    if chars.len() >= 2 && quoted(chars[0], *chars.last().unwrap()) {
        chars.remove(0);
        chars.pop();
        return chars.into_iter().collect::<String>().trim().to_string();
    }
    t.to_string()
}

/// 封面分类/书号编码（非标准编号）：前缀后须为非字母边界（"UDC 621.3"、"UDC621.3" 命中；
/// "UDCP-1" 不命中，防误伤真实前缀）。命中时视为提取失败，由调用方回退规则式值。
fn is_catalog_code(s: &str) -> bool {
    let t = s.trim().to_ascii_uppercase();
    ["UDC", "CCS", "ISBN"].iter().any(|p| {
        t.strip_prefix(p).is_some_and(|rest| {
            rest.is_empty() || !rest.chars().next().unwrap().is_ascii_alphabetic()
        })
    })
}

/// 校验/规范化 LLM 响应（纯函数，便于测试）
pub fn parse_meta_response(v: Value) -> Result<Value, String> {
    let no = v
        .get("standard_no")
        .and_then(|x| x.as_str())
        .map(clean_str)
        .filter(|s| !s.is_empty())
        .filter(|s| !is_catalog_code(s))
        .ok_or("LLM 未返回有效的 standard_no（为空或 UDC/CCS/ISBN 等分类编码）")?;
    let name = v
        .get("standard_name")
        .and_then(|x| x.as_str())
        .map(clean_str)
        .filter(|s| !s.is_empty())
        .ok_or("LLM 未返回有效的 standard_name")?;
    let opt = |key: &str| {
        v.get(key)
            .and_then(|x| x.as_str())
            .map(clean_str)
            .filter(|s| !s.is_empty())
    };
    Ok(json!({
        "standard_no": no,
        "standard_name": name,
        "nature": opt("nature"),
        "version_status": opt("version_status"),
        "supersedes": opt("supersedes"),
        "scope_note": opt("scope_note"),
    }))
}

/// LLM 提取标准编号/名称（temperature 0；失败由调用方回退规则式值）
pub fn extract_meta(
    s: &llm::LlmSettings,
    parsed: &traceview::ParsedStandard,
) -> Result<Value, String> {
    let prompt = build_prompt(parsed);
    let res = llm::structured_call(s, Some(0.0), &prompt, &meta_schema())
        .map_err(|e| format!("标准元数据提取失败: {}", e))?;
    parse_meta_response(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_parsed() -> traceview::ParsedStandard {
        traceview::ParsedStandard {
            standard_id: "STD-TEST".into(),
            standard_no: "GB/T 24001-2016".into(),
            standard_name: "测试标准".into(),
            project_name: String::new(),
            nature: None,
            version_status: None,
            supersedes: None,
            scope_note: None,
            clauses: vec![
                json!({"clause_id": "1", "title": "1 范围", "level": 1, "parent_id": null, "content": "本标准规定了测试标准的适用范围。"}),
                json!({"clause_id": "1.1", "title": "1.1 子条款", "level": 2, "parent_id": "1", "content": "正文内容"}),
            ],
            toc: vec![],
            raw: json!({}),
        }
    }

    #[test]
    fn test_build_prompt_contains_key_info() {
        let p = build_prompt(&fake_parsed());
        assert!(p.contains("GB/T 24001-2016"));
        assert!(p.contains("1 范围"));
        assert!(p.contains("本标准规定了测试标准的适用范围"));
        assert!(p.contains("不得臆造"));
        assert!(p.contains("UDC")); // 分类编码防误规则
        assert!(p.contains("公告")); // 公告页跳过规则
    }

    #[test]
    fn test_parse_meta_response() {
        let ok = parse_meta_response(json!({
            "standard_no": " GB/T 24001-2016 ",
            "standard_name": "测试标准",
            "nature": "推荐性",
            "version_status": null,
            "supersedes": null,
            "scope_note": null
        }))
        .unwrap();
        assert_eq!(ok["standard_no"], "GB/T 24001-2016");
        assert_eq!(ok["standard_name"], "测试标准");
        assert_eq!(ok["nature"], "推荐性");
        assert!(ok["version_status"].is_null());

        // 编号/名称为空或 null 均视为无效
        assert!(parse_meta_response(json!({"standard_no": "  ", "standard_name": "X"})).is_err());
        assert!(parse_meta_response(json!({"standard_no": "A", "standard_name": null})).is_err());
        assert!(parse_meta_response(json!({})).is_err());

        // 封面分类/书号编码视为无效（GB50150 案例：LLM 把封面 UDC 分类号当成标准编号）
        assert!(parse_meta_response(
            json!({"standard_no": "UDC 621.3:006.24", "standard_name": "X"})
        )
        .is_err());
        assert!(
            parse_meta_response(json!({"standard_no": "UDC621.3", "standard_name": "X"})).is_err()
        );
        assert!(parse_meta_response(
            json!({"standard_no": "ISBN 978-7-111-12345-6", "standard_name": "X"})
        )
        .is_err());
        // 前缀后紧跟字母的不误伤（真实前缀）
        assert!(
            parse_meta_response(json!({"standard_no": "UDCP-1-2020", "standard_name": "X"}))
                .is_ok()
        );

        // 模型把值包在引号里时去除外层引号（ASCII + 弯引号）
        let q = parse_meta_response(json!({
            "standard_no": "\"GB/T 24001-2016\"",
            "standard_name": "'测试标准'"
        }))
        .unwrap();
        assert_eq!(q["standard_no"], "GB/T 24001-2016");
        assert_eq!(q["standard_name"], "测试标准");
        let q2 = parse_meta_response(json!({
            "standard_no": "\u{201C}GB/T 24001-2016\u{201D}",
            "standard_name": "\u{2018}测试标准\u{2019}"
        }))
        .unwrap();
        assert_eq!(q2["standard_no"], "GB/T 24001-2016");
        assert_eq!(q2["standard_name"], "测试标准");
    }

    /// 真实项目 + 真实 LLM：对比规则式与 LLM 提取的编号/名称（手动运行: cargo test -- --ignored）
    #[test]
    #[ignore = "需要本地 LLM 服务，手动运行: cargo test -- --ignored"]
    fn test_extract_meta_real() {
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
        let parsed = traceview::parse_standard(&project).expect("解析失败");
        println!(
            "[meta] 规则式: {} | {}",
            parsed.standard_no, parsed.standard_name
        );

        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);")
            .unwrap();
        let s = llm::load_settings(&conn).unwrap();
        let meta = extract_meta(&s, &parsed).expect("meta 提取失败");
        println!(
            "[meta] LLM: {} | {} | nature={:?} version_status={:?} supersedes={:?} scope_note={:?}",
            meta["standard_no"].as_str().unwrap_or("?"),
            meta["standard_name"].as_str().unwrap_or("?"),
            meta["nature"],
            meta["version_status"],
            meta["supersedes"],
            meta["scope_note"]
        );
    }
}
