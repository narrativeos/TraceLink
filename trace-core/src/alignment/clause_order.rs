// ============================================================================
// 条款号自然序 + 矩阵行排序（P5-C2a）
// ----------------------------------------------------------------------------
// 移植自前端 utils/clauseOrder.js（语义逐行对齐）：
//   条款号格式：前置部分 A-01 / 附录（无字母）；正文 1 / 1.0.1 / 8.0.4（点分数字，
//   自然序 8.0.4 < 8.0.15）+ -N 去重后缀；附录 附录A / A.4.1；其他字符串序兜底。
//   排序规则：前置部分 → 正文 → 附录 → 其他
// derive_chapter_id 复用 import::scope（与前端 deriveChapterId 已验证一致）。
// ============================================================================
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
enum ClausePart {
    /// 前置部分（A-01 / 附录）：base 为序号
    Front { base: Vec<u64>, suffix: u64 },
    /// 正文（点分数字 + 可选 -N 后缀）
    Body { base: Vec<u64>, suffix: u64 },
    /// 附录（附录A 头 / A.4.1 子条款）
    Appendix {
        letter: char,
        base: Vec<u64>,
        suffix: u64,
    },
    /// 其他格式（字符串序兜底）
    Other(String),
}

/// 点分数字段解析（全段非空且全数字）
fn parse_dotted(s: &str) -> Option<Vec<u64>> {
    let mut segs = s.split('.');
    let first = segs.next()?;
    if first.is_empty() || !first.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if !segs.all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    Some(s.split('.').map(|x| x.parse().unwrap()).collect())
}

/// 拆 -N 去重后缀（与 JS rsplit 语义一致：仅末段全数字时拆）
fn split_suffix(s: &str) -> (&str, u64) {
    match s.rsplit_once('-') {
        Some((m, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
            (m, n.parse().unwrap())
        }
        _ => (s, 0),
    }
}

fn parse_clause_id(id: &str) -> ClausePart {
    let s = id.trim();
    // 前置部分：A-01（合成 ID）；「附录」无字母（封面等，排最前）
    if let Some(n) = s.strip_prefix("A-") {
        if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
            return ClausePart::Front {
                base: vec![n.parse().unwrap()],
                suffix: 0,
            };
        }
    }
    if s == "附录" {
        return ClausePart::Front {
            base: vec![0],
            suffix: 0,
        };
    }
    // 正文：纯数字点分，可带 -N 去重后缀
    let (main, suffix) = split_suffix(s);
    if let Some(base) = parse_dotted(main) {
        return ClausePart::Body { base, suffix };
    }
    // 附录：附录A（头）
    if let Some(rest) = s.strip_prefix("附录") {
        if rest.len() == 1 {
            let letter = rest.chars().next().unwrap();
            if letter.is_ascii_uppercase() {
                return ClausePart::Appendix {
                    letter,
                    base: vec![],
                    suffix: 0,
                };
            }
        }
    }
    // A.4.1（附录 A 子条款，按字母 → 数字）
    if let Some(dot_pos) = s.find('.') {
        let letter = s[..dot_pos].chars().next().unwrap_or('\0');
        if s[..dot_pos].len() == 1 && letter.is_ascii_uppercase() {
            let rest = &s[dot_pos + 1..];
            let (main, suffix) = split_suffix(rest);
            if let Some(base) = parse_dotted(main) {
                return ClausePart::Appendix {
                    letter,
                    base,
                    suffix,
                };
            }
        }
    }
    // 其他格式：字符串序兜底
    ClausePart::Other(s.to_string())
}

/// 点分数组逐段数值比较（缺段按 0）
fn cmp_base(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

/// 条款号自然序比较器（与前端 compareClauseIds 一致）
pub fn compare_clause_ids(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering as O;
    let (pa, pb) = (parse_clause_id(a), parse_clause_id(b));
    // group：前置 0 → 正文 1 → 附录 2 → 其他 3
    let group = |p: &ClausePart| match p {
        ClausePart::Front { .. } => 0,
        ClausePart::Body { .. } => 1,
        ClausePart::Appendix { .. } => 2,
        ClausePart::Other(_) => 3,
    };
    let (ga, gb) = (group(&pa), group(&pb));
    if ga != gb {
        return ga.cmp(&gb);
    }
    if let (ClausePart::Other(sa), ClausePart::Other(sb)) = (&pa, &pb) {
        return sa.cmp(sb);
    }
    if let (ClausePart::Appendix { letter: la, .. }, ClausePart::Appendix { letter: lb, .. }) =
        (&pa, &pb)
    {
        if la != lb {
            return la.cmp(lb);
        }
    }
    let (ba, bb) = match (&pa, &pb) {
        (ClausePart::Front { base: ba, .. }, ClausePart::Front { base: bb, .. }) => (ba, bb),
        (ClausePart::Body { base: ba, .. }, ClausePart::Body { base: bb, .. }) => (ba, bb),
        (ClausePart::Appendix { base: ba, .. }, ClausePart::Appendix { base: bb, .. }) => (ba, bb),
        _ => return O::Equal,
    };
    let d = cmp_base(ba, bb);
    if d != O::Equal {
        return d;
    }
    let suffix = |p: &ClausePart| match p {
        ClausePart::Front { suffix, .. }
        | ClausePart::Body { suffix, .. }
        | ClausePart::Appendix { suffix, .. } => *suffix,
        ClausePart::Other(_) => 0,
    };
    suffix(&pa).cmp(&suffix(&pb))
}

/// 从矩阵行 item 字段提取条款号（item 形如「项目名称 (条款号)」；无匹配 → 空串）
pub fn extract_clause_id(item: &str) -> String {
    // 匹配 /\(([^)]+)\)\s*$/（取最后一个括号，且其后仅空白）
    if let Some(open) = item.rfind('(') {
        if let Some(close_rel) = item[open..].find(')') {
            let close = open + close_rel;
            let inner = &item[open + 1..close];
            if inner.is_empty() {
                return String::new();
            }
            if item[close + 1..].trim().is_empty() {
                return inner.to_string();
            }
        }
    }
    String::new()
}

/// 矩阵行排序：按标准顺序（standards 数组序）→ 条款号自然序（稳定排序）
/// rows: [{standard, item, ...}]；standards: [{standard_no, ...}]
pub fn sort_matrix_rows(rows: &[Value], standards: &[Value]) -> Vec<Value> {
    let std_index: std::collections::HashMap<&str, usize> = standards
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            s.get("standard_no")
                .and_then(|v| v.as_str())
                .map(|no| (no, i))
        })
        .collect();
    let mut indexed: Vec<(usize, &Value)> = rows.iter().enumerate().collect();
    indexed.sort_by(|(_, a), (_, b)| {
        let ia = a
            .get("standard")
            .and_then(|v| v.as_str())
            .and_then(|no| std_index.get(no))
            .copied()
            .unwrap_or(usize::MAX);
        let ib = b
            .get("standard")
            .and_then(|v| v.as_str())
            .and_then(|no| std_index.get(no))
            .copied()
            .unwrap_or(usize::MAX);
        ia.cmp(&ib).then_with(|| {
            compare_clause_ids(
                &extract_clause_id(a.get("item").and_then(|v| v.as_str()).unwrap_or("")),
                &extract_clause_id(b.get("item").and_then(|v| v.as_str()).unwrap_or("")),
            )
        })
    });
    indexed.into_iter().map(|(_, r)| r.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    fn ord(a: &str, b: &str) -> Ordering {
        compare_clause_ids(a, b)
    }

    /// 前置部分排最前（A-01 合成 ID / 附录无字母）
    #[test]
    fn front_group_first() {
        assert_eq!(ord("A-01", "1"), Ordering::Less);
        assert_eq!(ord("附录", "A-01"), Ordering::Less);
        assert_eq!(ord("A-02", "A-10"), Ordering::Less, "数值序非字符串序");
    }

    /// 正文自然序：8.0.4 < 8.0.15（点分逐段数值比较）
    #[test]
    fn body_natural_order() {
        assert_eq!(ord("8.0.4", "8.0.15"), Ordering::Less);
        assert_eq!(ord("1.0.1", "10.0.1"), Ordering::Less);
        assert_eq!(ord("11", "2"), Ordering::Greater);
    }

    /// -N 去重后缀：排在同号条款之后
    #[test]
    fn dedup_suffix_after_base() {
        assert_eq!(ord("1", "1-2"), Ordering::Less);
        assert_eq!(ord("1-2", "1-10"), Ordering::Less);
        assert_eq!(ord("10.0.6-2", "10.0.7"), Ordering::Less);
    }

    /// 附录：按字母 → 数字；附录头排附录子条款前；正文先于附录
    #[test]
    fn appendix_order() {
        assert_eq!(ord("附录A", "A.4.1"), Ordering::Less);
        assert_eq!(ord("A.4.1", "A.4.10"), Ordering::Less);
        assert_eq!(ord("A.4.1", "B.1"), Ordering::Less);
        assert_eq!(ord("8.0.4", "附录A"), Ordering::Less);
    }

    /// 其他格式：字符串序兜底，排最后
    #[test]
    fn other_group_last() {
        assert_eq!(ord("1", "XYZ"), Ordering::Less);
        assert_eq!(ord("XYZ", "ABC"), Ordering::Greater);
    }

    /// extract_clause_id：「项目名称 (条款号)」→ 条款号；无括号/括号后带文本 → 空
    #[test]
    fn extract() {
        assert_eq!(extract_clause_id("绝缘电阻 (4.1.2)"), "4.1.2");
        assert_eq!(extract_clause_id("项目 (8.0.4-2)"), "8.0.4-2");
        assert_eq!(extract_clause_id("无括号"), "");
        assert_eq!(extract_clause_id("前 (1.1) 后"), "");
    }

    /// sort_matrix_rows：标准顺序 → 条款号自然序
    #[test]
    fn sort_rows() {
        let standards = vec![
            serde_json::json!({"standard_no": "GB/T 1094"}),
            serde_json::json!({"standard_no": "DL/T 596"}),
        ];
        let rows = vec![
            serde_json::json!({"standard": "GB/T 1094", "item": "x (8.0.15)"}),
            serde_json::json!({"standard": "DL/T 596", "item": "y (2)"}),
            serde_json::json!({"standard": "GB/T 1094", "item": "z (8.0.4)"}),
            serde_json::json!({"standard": "GB/T 1094", "item": "w (1)"}),
        ];
        let sorted = sort_matrix_rows(&rows, &standards);
        let items: Vec<&str> = sorted.iter().map(|r| r["item"].as_str().unwrap()).collect();
        assert_eq!(items, vec!["w (1)", "z (8.0.4)", "x (8.0.15)", "y (2)"]);
    }
}
