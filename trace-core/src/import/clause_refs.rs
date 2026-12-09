// ============================================================================
// 条款引用边规则抽取（L6 references）
// ----------------------------------------------------------------------------
// 扫描条款标题/正文中的引用模式（"按/见/应符合 X.Y.Z"），编号映射回 clause_id。
// 纯规则零 LLM 成本；高精度优先（触发词窗口 + 编号必须存在于本标准目录）。
// 语义边（conditions/defines）v2 用 LLM 按章批抽。
// ============================================================================
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// 引用触发词（编号须紧跟在这些词后的窗口内才算引用）；长词在前保证优先匹配（按照 先于 按）
const TRIGGERS: &[&str] = &[
    "应符合",
    "按照",
    "参照",
    "依据",
    "遵循",
    "执行",
    "符合",
    "按",
    "见",
];

/// 提取全部引用边（纯函数）：返回 (from_clause_id, to_clause_id)，去重、去自引用
pub fn extract_citations(clauses: &[Value]) -> Vec<(String, String)> {
    // 基础编号 → clause_id（重号取首个）
    let mut num_map: HashMap<String, String> = HashMap::new();
    for c in clauses {
        let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(no) = crate::import::toc::base_numbering(cid) {
            num_map.entry(no).or_insert_with(|| cid.to_string());
        }
    }
    let mut edges: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for c in clauses {
        let from = c
            .get("clause_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let own = crate::import::toc::base_numbering(&from);
        let text = format!(
            "{} {}",
            c.get("title").and_then(|v| v.as_str()).unwrap_or(""),
            c.get("content").and_then(|v| v.as_str()).unwrap_or("")
        );
        for no in find_cited_numbers(&text) {
            if own.as_deref() == Some(no.as_str()) {
                continue; // 自引用
            }
            if let Some(to) = num_map.get(&no) {
                if seen.insert((from.clone(), to.clone())) {
                    edges.push((from.clone(), to.clone()));
                }
            }
        }
    }
    edges
}

/// 扫描引用编号：触发词 + 窗口内编号（≤3 级）；排除"不符合"、标准号（GB/T 后非数字直接断窗）
fn find_cited_numbers(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        // 找 i 处开始的触发词（TRIGGERS 已按长词在前排序）
        let trigger = TRIGGERS.iter().find(|t| starts_with_chars(&chars, i, t));
        if let Some(t) = trigger {
            let tlen = t.chars().count();
            // 否定前缀："不符合" 不算引用
            let negated = i > 0 && chars[i - 1] == '不';
            if !negated {
                let mut j = i + tlen;
                // 跳过空白 / 第 / 、
                while j < chars.len()
                    && (chars[j].is_whitespace()
                        || chars[j] == '\u{3000}'
                        || chars[j] == '第'
                        || chars[j] == '、')
                {
                    j += 1;
                }
                // 读数字段
                let start = j;
                while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.') {
                    j += 1;
                }
                if j > start {
                    let num: String = chars[start..j].iter().collect();
                    // 编号后紧跟 '.' 说明是更长编号（>3 级），拒绝
                    let truncated = j < chars.len() && chars[j] == '.';
                    if !truncated && is_clause_number(&num) {
                        out.push(num);
                    }
                }
            }
            i += tlen;
        } else {
            i += 1;
        }
    }
    out
}

/// 合法条款编号：数字(.数字){0,2}，无空段、无前置零
fn is_clause_number(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    (1..=3).contains(&parts.len())
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars().all(|c| c.is_ascii_digit())
                && (!p.starts_with('0') || *p == "0")
        })
}

fn starts_with_chars(chars: &[char], i: usize, word: &str) -> bool {
    let w: Vec<char> = word.chars().collect();
    i + w.len() <= chars.len() && chars[i..i + w.len()] == w[..]
}

/// DB 写入：覆盖语义（先删该标准旧边再插入）；返回写入边数
pub fn register_clause_relations(
    conn: &mut rusqlite::Connection,
    standard_id: &str,
    clauses: &[Value],
) -> Result<usize, String> {
    let edges = extract_citations(clauses);
    conn.execute(
        "DELETE FROM clause_relations WHERE standard_id = ?1",
        [standard_id],
    )
    .map_err(|e| e.to_string())?;
    for (from, to) in &edges {
        conn.execute(
            "INSERT OR IGNORE INTO clause_relations (standard_id, from_clause_id, to_clause_id, relation)
             VALUES (?1, ?2, ?3, 'references')",
            rusqlite::params![standard_id, from, to],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(edges.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn clause(id: &str, title: &str, content: &str) -> Value {
        json!({ "clause_id": id, "title": title, "content": content })
    }

    #[test]
    fn test_extract_basic_citation() {
        let clauses = vec![
            clause("4.2.1", "试验方法", "试验方法见附录A。"),
            clause("7.1", "试验要求", "应按 4.2.1 的规定进行试验。"),
        ];
        let edges = extract_citations(&clauses);
        assert_eq!(edges, vec![("7.1".to_string(), "4.2.1".to_string())]);
    }

    #[test]
    fn test_self_reference_skipped() {
        let clauses = vec![clause("5.3", "要求", "本条按 5.3 执行。")];
        assert!(extract_citations(&clauses).is_empty());
    }

    #[test]
    fn test_std_number_not_citation() {
        let clauses = vec![
            clause("4", "引用文件", "按 GB/T 1234 的规定执行。"),
            clause("1234", "某条", "x"),
        ];
        // "GB/T 1234"：触发词后窗口被 'G' 打断 → 非条款引用
        assert!(extract_citations(&clauses).is_empty());
    }

    #[test]
    fn test_negated_not_citation() {
        let clauses = vec![
            clause("5.3", "要求", "x"),
            clause("7.2", "判定", "不符合 5.3 的要求时判为不合格。"),
        ];
        assert!(extract_citations(&clauses).is_empty());
    }

    #[test]
    fn test_chapter_citation() {
        let clauses = vec![
            clause("5", "绝缘油试验", "x"),
            clause("7.1", "要求", "按第 5 章的规定执行。"),
        ];
        let edges = extract_citations(&clauses);
        assert_eq!(edges, vec![("7.1".to_string(), "5".to_string())]);
    }

    #[test]
    fn test_dedup() {
        let clauses = vec![
            clause("4.1", "a", "x"),
            clause("4.2", "b", "x"),
            clause("7.1", "要求", "按 4.1 的规定，见 4.2，再按 4.1 执行。"),
        ];
        let edges = extract_citations(&clauses);
        assert_eq!(edges.len(), 2);
    }

    #[test]
    fn test_is_clause_number() {
        assert!(is_clause_number("5"));
        assert!(is_clause_number("4.2.1"));
        assert!(!is_clause_number("4.2.1.3"));
        assert!(!is_clause_number(".5"));
        assert!(!is_clause_number("05"));
        assert!(!is_clause_number("4..2"));
    }
}
