// ============================================================================
// 标准级 scope 抽取 + 本体标引（TraceView 导入路径，阶段③）
// ----------------------------------------------------------------------------
// 后端为主，前端 JSON 导入路径为演示期留存）：
//   - 从「范围/总则」章节（chapter 1 或标题含 范围/总则/适用范围）抽取原文
//   - LLM 结构化抽取 scope_text + concepts + properties（tools + tool_choice）
//   - part / part_title 由代码从 standard_no / standard_name 确定性推导
//   - plan_ontology：概念对齐（复用/新建）+ 挂父 + 属性 → 标引条目（纯函数）。
//     全仓唯一一份规划实现：前端报告保存经 tauri 命令 plan_scope_ontology 消费它
//     （WP-09 B1 收敛，语义契约 tests/fixtures/plan_ontology.json）
//   - register_standard_ontology：upsert 概念/属性 + 写 standard_ontology
// 非致命：无范围文本 / LLM 失败 → 返回 None，不阻塞导入主流程。
// ============================================================================
use crate::import::llm;
use crate::prompt_guard::{head, untrusted};
use serde_json::{json, Value};

/// 从 clause_id 反推 chapter_id（与前端 deriveChapterId 一致）
/// "10.0.1"→"10"  "1.0.1"→"1"  "11"→"11"  "8.0.16-2"→"8"  "A-01"/"A.4.1"→None
pub fn derive_chapter_id(clause_id: &str) -> Option<String> {
    let s = clause_id.trim();
    // 去重号后缀（-N）
    let base = s
        .rsplit_once('-')
        .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .map(|(b, _)| b)
        .unwrap_or(s);
    let mut it = base.split('.');
    let first = it.next()?;
    if first.is_empty() || !first.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // 其余段必须全为数字（"A.4.1" → None）
    if it.any(|seg| seg.is_empty() || !seg.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    Some(first.to_string())
}

/// 从 clause_id 反推 chapter_id（含附录）
/// 与 derive_chapter_id 相同，但附录条款也返回章号：
/// "A.4.1"→"A"  "B.2"→"B"  "A"→"A"  "A-01"→None（前置部分合成 ID 不视为附录章）
/// 用于章节实体注册（附录也是独立章节）
pub fn derive_chapter_id_incl_appendix(clause_id: &str) -> Option<String> {
    // 先尝试标准数字章号
    if let Some(ch) = derive_chapter_id(clause_id) {
        return Some(ch);
    }
    let s = clause_id.trim();
    // 前置部分合成 ID（"A-01"、"A-02"）：单字母 + -数字，不视为附录
    if s.len() > 2 && s.as_bytes()[0].is_ascii_uppercase() && s.as_bytes().get(1) == Some(&b'-') {
        return None;
    }
    // 去重号后缀（-N）：仅对附录子条款有效（"A.1-2"→"A.1"）
    let base = s
        .rsplit_once('-')
        .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .map(|(b, _)| b)
        .unwrap_or(s);
    // 附录子条款：单大写字母 + 点分数字（"A.4.1"、"B.2"）
    if let Some(dot_pos) = base.find('.') {
        let letter = &base[..dot_pos];
        let rest = &base[dot_pos + 1..];
        if letter.len() == 1
            && letter
                .chars()
                .next()
                .map(|c| c.is_ascii_uppercase())
                .unwrap_or(false)
            && !rest.is_empty()
            && rest
                .split('.')
                .all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(letter.to_string());
        }
    }
    // 附录头条款（clause_id 本身就是单字母，如 "A"、"B"）
    if base.len() == 1
        && base
            .chars()
            .next()
            .map(|c| c.is_ascii_uppercase())
            .unwrap_or(false)
    {
        return Some(base.to_string());
    }
    None
}

/// 找范围/总则章节文本（chapter 1 或标题含「范围/总则/适用范围」），截断到 3000 字
pub fn extract_scope_text(clauses: &[Value]) -> String {
    let mut out = String::new();
    for c in clauses {
        let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
        let title = format!(
            "{}{}",
            c.get("chapter_title")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            c.get("title").and_then(|v| v.as_str()).unwrap_or("")
        );
        let is_scope = derive_chapter_id(cid).as_deref() == Some("1")
            || title.contains("范围")
            || title.contains("总则")
            || title.contains("适用范围");
        if !is_scope {
            continue;
        }
        let text = c
            .get("content")
            .and_then(|v| v.as_str())
            .or_else(|| c.get("title").and_then(|v| v.as_str()))
            .unwrap_or("");
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(text);
    }
    let cut = out
        .char_indices()
        .nth(3000)
        .map(|(i, _)| i)
        .unwrap_or(out.len());
    out[..cut].to_string()
}

/// 全角字符转半角（U+FF01~U+FF5E → ASCII）
fn to_ascii(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0xFF01..=0xFF5E).contains(&u) {
                char::from_u32(u - 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// 从标准号提取部分号（与前端 extractPart 一致）
/// "Q/GDW 11651.1—2017" → "1"；"GB/T 24001-2016" → None
pub fn extract_part(standard_no: &str) -> Option<String> {
    let s = to_ascii(standard_no);
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    for i in 0..n {
        if !chars[i].is_ascii_digit() {
            continue;
        }
        let mut j = i;
        while j < n && chars[j].is_ascii_digit() {
            j += 1;
        }
        if j >= n || chars[j] != '.' {
            continue;
        }
        let b0 = j + 1;
        let mut k = b0;
        while k < n && chars[k].is_ascii_digit() {
            k += 1;
        }
        if k == b0 {
            continue;
        }
        // 可选分隔符 — - －（全角已转半角；— 为 em dash，不在全角范围内需单独匹配）
        let mut p = k;
        if p < n && matches!(chars[p], '-' | '－' | '—') {
            p += 1;
        }
        // 可选空白
        while p < n && chars[p].is_whitespace() {
            p += 1;
        }
        if p + 4 > n {
            continue;
        }
        let year: String = chars[p..p + 4].iter().collect();
        if !year.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let tail: String = chars[p + 4..].iter().collect();
        if !tail.is_empty() && !tail.chars().all(|c| c.is_whitespace()) {
            continue;
        }
        return Some(chars[b0..k].iter().collect());
    }
    None
}

/// 从标准名截取部分标题（与前端 derivePartTitle 一致）
/// 「变电站设备验收规范 第1部分：油浸式变压器（电抗器）」→ "油浸式变压器（电抗器）"
pub fn derive_part_title(standard_name: &str) -> Option<String> {
    let s = standard_name.trim();
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if chars[i] != '第' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < n && chars[j].is_whitespace() {
            j += 1;
        }
        let d0 = j;
        while j < n && chars[j].is_ascii_digit() {
            j += 1;
        }
        if j == d0 {
            i += 1;
            continue;
        }
        let mut k = j;
        while k < n && chars[k].is_whitespace() {
            k += 1;
        }
        if k + 1 >= n || chars[k] != '部' || chars[k + 1] != '分' {
            i += 1;
            continue;
        }
        let mut m = k + 2;
        while m < n && chars[m].is_whitespace() {
            m += 1;
        }
        if m >= n || !matches!(chars[m], '：' | ':') {
            i += 1;
            continue;
        }
        let rest: String = chars[m + 1..].iter().collect();
        let t = rest.trim();
        return if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        };
    }
    None
}

/// 概念归一化 key：去空白/标点，用于概念名/别名比较（"主 变" → "主变"）
pub fn normalize_concept_key(name: &str) -> String {
    name.chars()
        .filter(|c| {
            !(c.is_whitespace()
                || *c == '\u{00A0}'
                || *c == '·'
                || *c == '-'
                || *c == '_'
                || *c == '—'
                || *c == '~'
                || *c == '～'
                || *c == '('
                || *c == ')'
                || *c == '（'
                || *c == '）')
        })
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn derive_id(prefix: &str, name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fa5}').contains(&c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let t = s.trim_matches('-');
    format!("{}{}", prefix, t.to_lowercase())
}

/// 概念 id：从 name 确定性派生（跨标准一致，天然去重）
pub fn concept_id(name: &str) -> String {
    derive_id("c-", name)
}

/// 属性 id：从 name 确定性派生
pub fn property_id(name: &str) -> String {
    derive_id("p-", name)
}

/// 概念清单行（only 非空时仅输出该 id 集合；父名注解仍在全集中查）
/// 格式：`名称（描述）` 或 `  名称（描述）（父：父名）`，描述为空时省略
fn digest_lines(concepts: &[Value], only: Option<&std::collections::HashSet<String>>) -> String {
    let mut lines = Vec::new();
    for c in concepts {
        let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(h) = only {
            if !h.contains(id) {
                continue;
            }
        }
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let desc = c
            .get("description")
            .and_then(|v| v.as_str())
            .filter(|d| !d.trim().is_empty());
        let parent_id = c.get("parent_id").and_then(|v| v.as_str());
        let parent = parent_id.and_then(|pid| {
            concepts
                .iter()
                .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(pid))
                .and_then(|p| p.get("name").and_then(|v| v.as_str()))
        });
        // 名称 + 可选描述
        let label = match desc {
            Some(d) => format!("{}（{}）", name, d),
            None => name.to_string(),
        };
        match parent {
            Some(p) => lines.push(format!("  {}（父：{}）", label, p)),
            None => lines.push(label),
        }
    }
    lines.join("\n")
}

/// 当前本体摘要（注入 prompt，供 LLM 对齐：优先复用已有概念，避免重复创建）
pub fn ontology_digest(concepts: &[Value]) -> String {
    if concepts.is_empty() {
        return "（本体为空，请新建概念）".to_string();
    }
    digest_lines(concepts, None)
}

// ============================================================================
// 本体自生长 · 概念向量检索（检索式 digest）
// ----------------------------------------------------------------------------
// 小本体（≤ FULL_DIGEST_LIMIT）→ 全量 digest（LLM 看全局结构，放置质量最优）；
// 大本体 → 文档文本向量 top-k 邻近概念 + 全部根节点（prompt 从 O(N) 变 O(k)，可扩展）；
// embedding 不可用 / 检索失败 → 降级全量 digest（非致命，不阻塞导入）。
// 概念嵌入惰性回填：首次检索时补齐全部存量概念（概念名短，一次 batch 调用即可）。
// ============================================================================
pub const CONCEPT_COLLECTION: &str = "concept";
/// ≤ 此数量概念 → 全量 digest；超过 → 检索式 digest
pub const FULL_DIGEST_LIMIT: usize = 150;
/// 检索模式：邻近概念取 top-k
pub const DIGEST_TOP_K: usize = 30;

/// 概念嵌入文本：名称 + 别名（语义检索单元）
pub fn embed_concept_text(c: &Value) -> String {
    let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let mut t = name.to_string();
    for a in parse_aliases(c.get("aliases").unwrap_or(&Value::Null)) {
        if !a.trim().is_empty() {
            t.push(' ');
            t.push_str(a.trim());
        }
    }
    t
}

/// 纯函数：余弦 top-k（rows = (ref_id, f32 小端 blob)；维度不符跳过）
pub fn cosine_top_k(query: &[f32], rows: &[(String, Vec<u8>)], k: usize) -> Vec<(String, f64)> {
    let mut scored: Vec<(String, f64)> = rows
        .iter()
        .filter_map(|(id, blob)| {
            let stored: Vec<f32> = blob
                .chunks(4)
                .filter(|&c| c.len().eq(&4))
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            if stored.len() != query.len() {
                return None;
            }
            let dot: f64 = query
                .iter()
                .zip(stored.iter())
                .map(|(a, b)| f64::from(*a) * f64::from(*b))
                .sum();
            let mag_q: f64 = query
                .iter()
                .map(|v| f64::from(*v).powi(2))
                .sum::<f64>()
                .sqrt();
            let mag_s: f64 = stored
                .iter()
                .map(|v| f64::from(*v).powi(2))
                .sum::<f64>()
                .sqrt();
            if mag_q > 0.0 && mag_s > 0.0 {
                Some((id.clone(), dot / (mag_q * mag_s)))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(k);
    scored
}

/// ⚠️ 锁纪律：本函数内部有阻塞式 embedding HTTP 调用（超时 600s），
/// 调用方**不得持有全局 DB 锁**（maintenance worker / 导入管线请用
/// ensure_concept_embeddings_state，内部短锁 + HTTP 在锁外）。
/// 确保概念在 concept 集合有嵌入（增量：缺失或嵌入文本变化 → (重)嵌入）；返回新嵌入数
pub fn ensure_concept_embeddings(
    s: &llm::LlmSettings,
    conn: &rusqlite::Connection,
    concepts: &[Value],
) -> Result<usize, String> {
    let mut stmt = conn
        .prepare("SELECT ref_id, text FROM embeddings WHERE collection = ?1")
        .map_err(|e| e.to_string())?;
    let have: std::collections::HashMap<String, Option<String>> = stmt
        .query_map(rusqlite::params![CONCEPT_COLLECTION], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    let missing: Vec<(String, String)> = concepts
        .iter()
        .filter_map(|c| {
            let id = c.get("id").and_then(|v| v.as_str())?.to_string();
            let text = embed_concept_text(c);
            if text.trim().is_empty() {
                return None;
            }
            (have.get(&id).and_then(|t| t.as_deref()) != Some(text.as_str())).then_some((id, text))
        })
        .collect();
    if missing.is_empty() {
        return Ok(0);
    }
    let texts: Vec<String> = missing.iter().map(|(_, t)| t.clone()).collect();
    let vecs = llm::embed_batch(s, &texts).map_err(|e| format!("概念嵌入失败: {}", e))?;
    for ((id, text), vec) in missing.iter().zip(vecs.iter()) {
        let blob: Vec<u8> = vec.iter().flat_map(|f| f.to_le_bytes()).collect();
        conn.execute(
            "INSERT OR REPLACE INTO embeddings (collection, ref_id, ref_context, model, dim, vector, text)
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6)",
            rusqlite::params![CONCEPT_COLLECTION, id, s.embedding_model, vec.len() as i32, blob, text],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(missing.len())
}

/// ⚠️ 锁纪律：大本体（> FULL_DIGEST_LIMIT）时内部有阻塞式 embedding HTTP 调用，
/// 调用方**不得持有全局 DB 锁**（maintenance worker / 导入管线请用 smart_digest_state）。
/// 自生长 digest：小本体 → 全量；大本体 → 根节点 + 文档文本 top-k 邻近概念；失败降级全量
pub fn smart_digest(
    s: &llm::LlmSettings,
    conn: &rusqlite::Connection,
    concepts: &[Value],
    query_text: &str,
) -> String {
    if concepts.len() <= FULL_DIGEST_LIMIT {
        return ontology_digest(concepts);
    }
    let full = || ontology_digest(concepts);
    // 1) 回填概念嵌入（非致命）
    if let Err(e) = ensure_concept_embeddings(s, conn, concepts) {
        eprintln!("[ontology] {}，使用全量 digest", e);
        return full();
    }
    // 2) 查询嵌入（文档文本截断）
    let qtext: String = query_text.chars().take(500).collect();
    if qtext.trim().is_empty() {
        return full();
    }
    let qv = match llm::embed_batch(s, &[qtext]) {
        Ok(v) => v.into_iter().next(),
        Err(e) => {
            eprintln!("[ontology] 查询嵌入失败，使用全量 digest: {}", e);
            return full();
        }
    };
    let Some(qv) = qv else {
        return full();
    };
    // 3) 检索 top-k 邻近概念
    let rows: Vec<(String, Vec<u8>)> = conn
        .prepare("SELECT ref_id, vector FROM embeddings WHERE collection = ?1 AND dim = ?2")
        .ok()
        .and_then(|mut st| {
            st.query_map(
                rusqlite::params![CONCEPT_COLLECTION, qv.len() as i32],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
            )
            .ok()
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
        })
        .unwrap_or_default();
    let hits = cosine_top_k(&qv, &rows, DIGEST_TOP_K);
    if hits.is_empty() {
        return full();
    }
    // 4) 命中概念 + 全部根节点（根节点定义顶层结构，必须始终可见）
    let mut ids: std::collections::HashSet<String> = hits.into_iter().map(|(id, _)| id).collect();
    for c in concepts {
        if concept_parent(c).is_none() {
            if let Some(id) = c.get("id").and_then(|v| v.as_str()) {
                ids.insert(id.to_string());
            }
        }
    }
    let d = digest_lines(concepts, Some(&ids));
    eprintln!(
        "[ontology] 检索式 digest: {} 概念 → {} 行（top-{} + 根节点）",
        concepts.len(),
        ids.len(),
        DIGEST_TOP_K
    );
    if d.trim().is_empty() {
        return full();
    }
    d
}

// ----------------------------------------------------------------------------
// 无锁版（maintenance worker / 导入管线专用）：
// 旧签名要求调用方传入已打开的 conn，调用方为读数据持有全局 DB 锁时，
// 本函数内部的阻塞式 embedding HTTP（超时 600s）会把锁持有数分钟 →
// 前端所有 DB 命令（list_standards/get_standard/list_sessions…）排队卡死。
// 无锁版把 DB 访问拆成短锁，HTTP 调用全部在锁外执行。
// ----------------------------------------------------------------------------

/// 无锁版：确保概念嵌入（读/写短锁，embedding HTTP 在锁外）
pub fn ensure_concept_embeddings_state(
    s: &llm::LlmSettings,
    state: &crate::db::DbState,
    concepts: &[Value],
) -> Result<usize, String> {
    let have: std::collections::HashMap<String, Option<String>> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare("SELECT ref_id, text FROM embeddings WHERE collection = ?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(rusqlite::params![CONCEPT_COLLECTION], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    let missing: Vec<(String, String)> = concepts
        .iter()
        .filter_map(|c| {
            let id = c.get("id").and_then(|v| v.as_str())?.to_string();
            let text = embed_concept_text(c);
            if text.trim().is_empty() {
                return None;
            }
            (have.get(&id).and_then(|t| t.as_deref()) != Some(text.as_str())).then_some((id, text))
        })
        .collect();
    if missing.is_empty() {
        return Ok(0);
    }
    let texts: Vec<String> = missing.iter().map(|(_, t)| t.clone()).collect();
    // 阻塞式 HTTP：锁外
    let vecs = llm::embed_batch(s, &texts).map_err(|e| format!("概念嵌入失败: {}", e))?;
    {
        let conn = state.lock();
        for ((id, text), vec) in missing.iter().zip(vecs.iter()) {
            let blob: Vec<u8> = vec.iter().flat_map(|f| f.to_le_bytes()).collect();
            conn.execute(
                "INSERT OR REPLACE INTO embeddings (collection, ref_id, ref_context, model, dim, vector, text)
                 VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6)",
                rusqlite::params![CONCEPT_COLLECTION, id, s.embedding_model, vec.len() as i32, blob, text],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(missing.len())
}

/// 无锁版自生长 digest：DB 访问全部短锁，embedding HTTP 在锁外
pub fn smart_digest_state(
    s: &llm::LlmSettings,
    state: &crate::db::DbState,
    concepts: &[Value],
    query_text: &str,
) -> String {
    if concepts.len() <= FULL_DIGEST_LIMIT {
        return ontology_digest(concepts);
    }
    let full = || ontology_digest(concepts);
    // 1) 回填概念嵌入（非致命；内部短锁 + HTTP 锁外）
    if let Err(e) = ensure_concept_embeddings_state(s, state, concepts) {
        eprintln!("[ontology] {}，使用全量 digest", e);
        return full();
    }
    // 2) 查询嵌入（文档文本截断；阻塞式 HTTP，锁外）
    let qtext: String = query_text.chars().take(500).collect();
    if qtext.trim().is_empty() {
        return full();
    }
    let qv = match llm::embed_batch(s, &[qtext]) {
        Ok(v) => v.into_iter().next(),
        Err(e) => {
            eprintln!("[ontology] 查询嵌入失败，使用全量 digest: {}", e);
            return full();
        }
    };
    let Some(qv) = qv else {
        return full();
    };
    // 3) 检索 top-k 邻近概念（短锁）
    let rows: Vec<(String, Vec<u8>)> = {
        let conn = state.lock();
        conn.prepare("SELECT ref_id, vector FROM embeddings WHERE collection = ?1 AND dim = ?2")
            .ok()
            .and_then(|mut st| {
                st.query_map(
                    rusqlite::params![CONCEPT_COLLECTION, qv.len() as i32],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
                )
                .ok()
                .map(|rows| rows.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default()
    };
    let hits = cosine_top_k(&qv, &rows, DIGEST_TOP_K);
    if hits.is_empty() {
        return full();
    }
    // 4) 命中概念 + 全部根节点（根节点定义顶层结构，必须始终可见）
    let mut ids: std::collections::HashSet<String> = hits.into_iter().map(|(id, _)| id).collect();
    for c in concepts {
        if concept_parent(c).is_none() {
            if let Some(id) = c.get("id").and_then(|v| v.as_str()) {
                ids.insert(id.to_string());
            }
        }
    }
    let d = digest_lines(concepts, Some(&ids));
    eprintln!(
        "[ontology] 检索式 digest: {} 概念 → {} 行（top-{} + 根节点）",
        concepts.len(),
        ids.len(),
        DIGEST_TOP_K
    );
    if d.trim().is_empty() {
        return full();
    }
    d
}

/// 结构化输出 JSON schema（与前端 scopeLLMSchema 一致）
pub fn scope_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "scope_text": { "type": ["string", "null"], "description": "范围章节核心原文（1~3 句，保留关键限定词）" },
            "concepts": {
                "type": "array",
                "description": "覆盖的概念（设备/系统/材料），带上下级关系；整本通用填 [{name:'通用',kind:'generic'}]",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "概念规范名（2~8 字，具体设备/系统/材料）" },
                        "description": { "type": ["string", "null"], "description": "一句话定义（≤30字，必须填写，说明该概念是什么/做什么用，如'由铜/铝导线绕制在铁心上的导电部分'）；仅当完全无法判断时填 null" },
                        "parent": { "type": ["string", "null"], "description": "父概念名（表达上下级，如 变压器 的父是 电力）；无则 null" },
                        "kind": { "type": "string", "enum": ["equipment", "material", "system", "process", "generic"], "description": "概念类型" },
                        "aliases": { "type": "array", "items": { "type": "string" }, "description": "别名（如 主变）；无则 []" }
                    },
                    "required": ["name", "kind"]
                }
            },
            "properties": {
                "type": "array",
                "description": "量化属性约束（如电压等级）；无则 []",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "属性名（如 电压等级）" },
                        "value": { "type": "string", "description": "属性值（如 750kV及以下）" },
                        "valueType": { "type": "string", "enum": ["enum", "ordered_enum", "range", "text"], "description": "值类型" },
                        "unit": { "type": ["string", "null"], "description": "单位（如 kV）；无则 null" }
                    },
                    "required": ["name", "value", "valueType"]
                }
            },
            "relations": {
                "type": "array",
                "description": "概念间横向关系（上下级之外的语义边）；无则 []",
                "items": {
                    "type": "object",
                    "properties": {
                        "from": { "type": "string", "description": "起点概念名（如 绕组）" },
                        "to": { "type": "string", "description": "终点概念名（如 变压器）" },
                        "type": { "type": "string", "enum": ["part_of", "measures", "tested_by", "uses", "applies_to", "located_in", "produces", "requires", "related_to", "equal"], "description": "part_of=from 是 to 的部件；measures=from 测量 to；tested_by=from 被 to 检测；uses=from 过程使用 to 仪器；applies_to=from 标准适用 to 设备；located_in=from 位于 to 内部；produces=from 产出 to；requires=from 需要 to 作为前置；related_to=一般关联；equal=同一实体不同名称" }
                    },
                    "required": ["from", "to", "type"]
                }
            },
            "applies_to": {
                "type": "object",
                "description": "结构化适用对象（P4c 统一 schema）：该标准适用的设备/系统/场景",
                "properties": {
                    "适用对象": {
                        "type": ["string", "array"],
                        "items": { "type": "string" },
                        "description": "标准适用的对象/范围（每项 2~8 字，可多个）；整本通用填'通用'"
                    }
                }
            }
        },
        "required": ["scope_text", "concepts", "properties"]
    })
}

/// 抽取 prompt（与前端 extractStandardScope 一致）
fn build_scope_prompt(
    standard_no: &str,
    standard_name: &str,
    scope_note: Option<&str>,
    scope_text: &str,
    existing_digest: &str,
) -> String {
    let note = scope_note
        .map(|n| format!("（{}）", untrusted(n)))
        .unwrap_or_default();
    format!(
        "{}\
         标准：{}《{}》{}\n\n\
         范围/总则章节原文：\n{}\n\n\
         当前本体概念（优先复用，避免重复创建）：\n{}\n\n\
         抽取规则：\n\
         - scope_text：范围章节核心原文（1~3 句，保留关键限定词）\n\
         - concepts：该标准覆盖的概念（设备/系统/材料），每项含 name（2~8 字规范词）、description（一句话定义≤30字，必须填写，说明该概念是什么/做什么用）、parent（父概念名，表达上下级，如 变压器 的父是 电力）、kind、aliases（别名）。整本通用填 [{{name:\"通用\",kind:\"generic\"}}]。\n\
           * 若概念已在「当前本体」中，name 必须与之一致（复用）。parent 规则（强制）：每个概念必须有 parent（除非是顶级分类如「电力设备」）；优先挂到已有概念下；部件的 parent 必须是所属设备；子试验的 parent 必须是父试验；禁止所有概念挂同一根下。\n\
         - properties：量化属性约束（如电压等级），每项含 name、value（如 \"750kV及以下\"）、valueType（ordered_enum/enum/range/text）、unit。无则 []。\\\n\\\n         - relations：概念间横向关系（上下级 parent 之外的语义边），每项含 from（起点概念名）、to（终点概念名）、type。关系类型选择指南：part_of=from 是 to 的物理部件（绕组 part_of 变压器）；measures=from 测量 to（绝缘电阻测量 measures 绕组）；tested_by=from 被 to 检测（变压器 tested_by 交接试验）；uses=from 过程使用 to 仪器（耐压试验 uses 兆欧表）；applies_to=from 标准适用 to 设备；located_in=from 位于 to 内部；produces=from 产出 to；requires=from 需要 to 作为前置；related_to=一般关联（兜底，慎用）；equal=同一实体不同名称。仅当文本明确体现上述关系时抽取，不确定时不抽（宁缺毋滥）。无则 []。\\n\\n         - applies_to：结构化适用对象，维度名固定为「适用对象」，标注该标准适用的设备/系统/场景（每项 2~8 字，可多个）；整本通用填 {{\"适用对象\":\"通用\"}}。",
        head("你是标准适用范围抽取引擎。从下列标准的「范围/总则」章节抽取结构化适用范围，并建立本体概念。"),
        standard_no,
        untrusted(standard_name),
        note,
        untrusted(scope_text),
        untrusted(existing_digest)
    )
}

/// 抽取标准级 scope + 本体标引（LLM 抽 concepts/properties + 代码推导 part/part_title）
/// 返回 { scope_text, concepts, properties, part, part_title, covers, voltage_class }；
/// 无范围文本 / LLM 失败 → None（非致命）
pub fn extract_standard_scope(
    s: &llm::LlmSettings,
    standard_no: &str,
    standard_name: &str,
    scope_note: Option<&str>,
    clauses: &[Value],
    existing_digest: &str,
) -> Option<Value> {
    let scope_text = extract_scope_text(clauses);
    if scope_text.trim().is_empty() {
        return None;
    }
    let prompt = build_scope_prompt(
        standard_no,
        standard_name,
        scope_note,
        &scope_text,
        existing_digest,
    );
    let r = llm::structured_call(s, None, &prompt, &scope_schema()).ok()?;

    let concepts: Vec<Value> = r
        .get("concepts")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let name = c.get("name").and_then(|v| v.as_str())?.trim().to_string();
                    if name.is_empty() {
                        return None;
                    }
                    let desc = c.get("description").and_then(|v| v.as_str()).map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
                    Some(json!({
                        "name": name,
                        "description": desc,
                        "parentId": c.get("parent").and_then(|v| v.as_str()).map(String::from),
                        "kind": c.get("kind").and_then(|v| v.as_str()).unwrap_or("equipment").to_string(),
                        "aliases": c.get("aliases").and_then(|v| v.as_array()).cloned().unwrap_or_default(),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let properties: Vec<Value> = r
        .get("properties")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let name = p.get("name").and_then(|v| v.as_str())?.trim().to_string();
                    let value = p.get("value").and_then(|v| v.as_str())?.to_string();
                    if name.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "name": name,
                        "value": value,
                        "valueType": p.get("valueType").and_then(|v| v.as_str()).unwrap_or("text").to_string(),
                        "unit": p.get("unit").and_then(|v| v.as_str()).map(String::from),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    let part = extract_part(standard_no);
    // 向后兼容：covers 从 concepts 派生（排除 kind=generic 的「通用」根节点——
    // 否则专标被误判「整本通用」击穿设备门控），voltage_class 从 properties 派生
    let mut covers: Vec<String> = Vec::new();
    for c in &concepts {
        let kind = c
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("equipment");
        if kind == "generic" {
            continue;
        }
        let n = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if !n.is_empty() && !covers.contains(&n.to_string()) {
            covers.push(n.to_string());
        }
    }
    let voltage_class = properties
        .iter()
        .find(|p| {
            p.get("name")
                .and_then(|v| v.as_str())
                .map(|n| n.contains("电压"))
                .unwrap_or(false)
        })
        .and_then(|p| p.get("value").and_then(|v| v.as_str()))
        .map(String::from);
    let part_title = part.as_ref().and_then(|_| {
        derive_part_title(standard_name).or_else(|| {
            (!standard_name.trim().is_empty()).then(|| standard_name.trim().to_string())
        })
    });
    // P1: 级联关系抽取 —— 第一轮抽取概念后，用已抽取的概念列表作为约束，
    // 发起第二轮 LLM 调用专门抽取关系（借鉴 Cognee cascade_extract 思路）。
    // 如果第二轮失败，回退到第一轮的关系结果。
    let first_pass_relations: Vec<Value> = r
        .get("relations")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let cascade_relations: Vec<Value> = if concepts.len() >= 2 {
        let concept_names: Vec<&str> = concepts
            .iter()
            .filter_map(|c| c.get("name").and_then(|v| v.as_str()))
            .collect();
        let concept_list = concept_names.join("、");
        let rel_prompt = format!(
            "你是关系抽取引擎。给定以下已确认的概念列表和原文，抽取概念间的语义关系。\n\n概念列表：{concept_list}\n\n原文：\n{scope_text}\n\n关系类型：part_of（部件）、measures（测量）、tested_by（被检测）、uses（使用仪器）、applies_to（适用）、located_in（位于）、produces（产出）、requires（前置）、related_to（一般关联，慎用）、equal（同一实体）。\n\n规则：\n- from 和 to 必须从概念列表中选取（不可创造新概念）\n- 仅抽取原文明确体现的关系\n- 不确定时不抽（宁缺毋滥）\n- 无关系则返回空数组",
            concept_list = concept_list,
            scope_text = scope_text,
        );
        let rel_schema = json!({
            "type": "object",
            "properties": {
                "relations": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "from": { "type": "string" },
                            "to": { "type": "string" },
                            "type": { "type": "string", "enum": ["part_of", "measures", "tested_by", "uses", "applies_to", "located_in", "produces", "requires", "related_to", "equal"] }
                        },
                        "required": ["from", "to", "type"]
                    }
                }
            },
            "required": ["relations"]
        });
        llm::structured_call(s, None, &rel_prompt, &rel_schema)
            .ok()
            .and_then(|v| v.get("relations").and_then(|v| v.as_array()).cloned())
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    // 合并：级联结果优先（更精确），第一轮结果补充（去重）
    let mut relations: Vec<Value> = cascade_relations;
    for r in &first_pass_relations {
        let from = r.get("from").and_then(|v| v.as_str()).unwrap_or("");
        let to = r.get("to").and_then(|v| v.as_str()).unwrap_or("");
        let typ = r.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let dup = relations.iter().any(|e| {
            e.get("from").and_then(|v| v.as_str()) == Some(from)
                && e.get("to").and_then(|v| v.as_str()) == Some(to)
                && e.get("type").and_then(|v| v.as_str()) == Some(typ)
        });
        if !dup {
            relations.push(r.clone());
        }
    }

    Some(json!({
        "scope_text": r.get("scope_text").and_then(|v| v.as_str()).map(String::from),
        "concepts": concepts,
        "properties": properties,
        "relations": relations,
        "part": part,
        "part_title": part_title,
        "covers": covers,
        "voltage_class": voltage_class,
    }))
}

/// 概念索引：byId / byName(含别名)
struct ConceptIndex {
    by_id: std::collections::HashMap<String, Value>,
    by_name: std::collections::HashMap<String, String>,
}

fn parse_aliases(a: &Value) -> Vec<String> {
    match a {
        Value::Array(arr) => arr
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        Value::String(s) => serde_json::from_str::<Vec<String>>(s).unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn build_concept_index(concepts: &[Value]) -> ConceptIndex {
    let mut by_id = std::collections::HashMap::new();
    let mut by_name = std::collections::HashMap::new();
    for c in concepts {
        let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if id.is_empty() {
            continue;
        }
        by_id.insert(id.to_string(), c.clone());
        let mut names = vec![name.to_string()];
        names.extend(parse_aliases(c.get("aliases").unwrap_or(&Value::Null)));
        for n in names {
            let k = normalize_concept_key(&n);
            if !k.is_empty() {
                by_name.entry(k).or_insert_with(|| id.to_string());
            }
        }
    }
    ConceptIndex { by_id, by_name }
}

fn find_concept(index: &ConceptIndex, name: &str) -> Option<Value> {
    let k = normalize_concept_key(name);
    if k.is_empty() {
        return None;
    }
    index
        .by_name
        .get(&k)
        .and_then(|id| index.by_id.get(id))
        .cloned()
}

/// 概念当前父 id（兼容两种字段名：plan 内部用 parentId，DB 读出用 parent_id）
/// 概念名/别名 → id（条款级标引解析用）
pub fn resolve_concept_id(existing_concepts: &[Value], name: &str) -> Option<String> {
    let index = build_concept_index(existing_concepts);
    find_concept(&index, name).and_then(|c| c.get("id").and_then(|v| v.as_str()).map(String::from))
}

fn concept_parent(c: &Value) -> Option<String> {
    c.get("parentId")
        .and_then(|v| v.as_str())
        .or_else(|| c.get("parent_id").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// node 是否为 ancestor 的真后代（沿父链上溯；seen 防数据中已有环导致死循环）
fn is_descendant(index: &ConceptIndex, ancestor: &str, node: &str) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut cur = index.by_id.get(node).and_then(concept_parent);
    while let Some(pid) = cur {
        if pid == ancestor {
            return true;
        }
        if !seen.insert(pid.clone()) {
            return false;
        }
        cur = index.by_id.get(&pid).and_then(concept_parent);
    }
    false
}

/// P3: 按关系类型分级置信度（结构性关系确定性高，模糊关系低）
fn rel_confidence(rel: &str) -> f64 {
    match rel {
        "part_of" | "equal" | "located_in" => 0.9,
        "measures" | "tested_by" | "applies_to" => 0.8,
        "uses" | "produces" | "requires" => 0.75,
        _ => 0.6, // related_to 兜底
    }
}

/// 纯函数：规划本体标引（对齐概念 + 挂父 + 属性）—— 全仓唯一一份实现
/// 返回 (toUpsert 概念, properties, entries, relations)；entry = { conceptId, propertyId, propertyValue }
/// （propertyId 空 = 纯概念无属性约束）
/// 语义契约：tests/fixtures/plan_ontology.json（前端 tests/test-plan-ontology-contract.mjs 读同一份）
pub fn plan_ontology(
    existing_concepts: &[Value],
    scope: &Value,
) -> (Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut index = build_concept_index(existing_concepts);
    let mut to_upsert: Vec<Value> = Vec::new();
    let mut entries: Vec<Value> = Vec::new();
    let mut local_name_to_id: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    // 本次处理过的概念 id（输入顺序、去重）：兜底标引条目按它产出。
    // 不能按 HashMap 迭代 —— 顺序随进程变化 ⇒ 同一输入两次规划给出两种形状。
    let mut processed: Vec<String> = Vec::new();
    let mut first_concept_id: Option<String> = None;

    for c in scope
        .get("concepts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
    {
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if name.trim().is_empty() {
            continue;
        }
        let parent_name = c.get("parentId").and_then(|v| v.as_str());
        let desc = c
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let is_new = find_concept(&index, name).is_none();
        let mut concept = find_concept(&index, name).unwrap_or_else(|| {
            json!({
                "id": concept_id(name),
                "name": name,
                "parentId": Value::Null,
                "kind": c.get("kind").and_then(|v| v.as_str()).unwrap_or("equipment"),
                "aliases": c.get("aliases").cloned().unwrap_or_else(|| json!([])),
                "description": if desc.is_empty() { Value::Null } else { json!(desc) },
                "source": "llm",
            })
        });
        let cid = concept
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if first_concept_id.is_none() {
            first_concept_id = Some(cid.clone());
        }
        // 已有概念补描述：描述会喂给后续 LLM 对齐（digest_lines），首次提取漏掉时应回填
        let cur_desc = concept
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let desc_backfilled = !desc.is_empty() && cur_desc.is_empty();
        if desc_backfilled {
            concept["description"] = json!(desc);
        }
        let mut parent_given = false;
        // 挂父（自维护）：parent 名 → 已有概念 或 本次已处理概念
        // 可解析 → 挂上（防环）；不可解析 →「解开、插入中间体、重建」：
        // 创建父概念并插在 C 与其当前父之间（树只细化不推倒，祖孙关系不变，标引引用 id 不受影响）
        if let Some(pn_raw) = parent_name {
            let pn = pn_raw.trim();
            if !pn.is_empty() {
                parent_given = true;
                let resolved = find_concept(&index, pn).or_else(|| {
                    local_name_to_id
                        .get(pn)
                        .and_then(|pid| index.by_id.get(pid))
                        .cloned()
                });
                match resolved {
                    Some(p) => {
                        let pid = p
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        // 防环：新父不能是自己的后代
                        if !pid.is_empty() && pid != cid && !is_descendant(&index, &cid, &pid) {
                            concept["parentId"] = json!(pid);
                        }
                    }
                    None => {
                        let pid = concept_id(pn);
                        if pid != cid {
                            // 中间体挂到 C 的当前父下（若存在），否则为根节点
                            let cur_parent = concept_parent(&concept)
                                .and_then(|s| index.by_id.get(&s).map(|_| s));
                            let p_concept = json!({
                                "id": pid,
                                "name": pn,
                                "parentId": cur_parent,
                                "kind": c.get("kind").and_then(|v| v.as_str()).unwrap_or("equipment"),
                                "aliases": Value::Array(vec![]),
                                "description": Value::Null,
                                "source": "llm",
                            });
                            eprintln!(
                                "[ontology] 插入中间体概念: {} → {} → {}",
                                cur_parent.as_deref().unwrap_or("(根)"),
                                pn,
                                name
                            );
                            let pkey = normalize_concept_key(pn);
                            if !pkey.is_empty() && !index.by_name.contains_key(&pkey) {
                                index.by_name.insert(pkey, pid.clone());
                            }
                            index.by_id.insert(pid.clone(), p_concept.clone());
                            to_upsert.push(p_concept);
                            concept["parentId"] = json!(pid);
                        }
                    }
                }
            }
        }
        if is_new || parent_given || desc_backfilled {
            to_upsert.push(concept.clone());
        }
        // 更新 index（后续概念可引用本概念）
        index.by_id.insert(cid.clone(), concept.clone());
        let key = normalize_concept_key(name);
        if !key.is_empty() && !index.by_name.contains_key(&key) {
            index.by_name.insert(key, cid.clone());
        }
        local_name_to_id.insert(name.to_string(), cid.clone());
        if !processed.contains(&cid) {
            processed.push(cid);
        }
    }

    // 属性：注册 + 挂到第一个概念
    let raw_props = scope
        .get("properties")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let props: Vec<Value> = raw_props
        .iter()
        .filter_map(|p| {
            let name = p.get("name").and_then(|v| v.as_str())?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            Some(json!({
                "id": property_id(&name),
                "name": name,
                "valueType": p.get("valueType").and_then(|v| v.as_str()).unwrap_or("text"),
                "values": Value::Null,
                "unit": p.get("unit").and_then(|v| v.as_str()),
                "source": "llm",
            }))
        })
        .collect();
    if let Some(ref first_concept) = first_concept_id {
        for p in &raw_props {
            let pname = match p.get("name").and_then(|v| v.as_str()) {
                Some(n) => n.trim().to_string(),
                None => continue,
            };
            if pname.is_empty() {
                continue;
            }
            entries.push(json!({
                "conceptId": first_concept,
                "propertyId": property_id(&pname),
                "propertyValue": p.get("value").and_then(|v| v.as_str()).map(String::from),
            }));
        }
    }
    // 兜底：未被属性条目覆盖的概念仍需一条关联记录（标记标准/报告适用于该概念）
    // 按输入顺序产出（processed），同 id 去重 ⇒ 重复调用形状稳定
    let covered: std::collections::HashSet<String> = entries
        .iter()
        .filter_map(|e| {
            e.get("conceptId")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .collect();
    for cid in &processed {
        if !covered.contains(cid) {
            entries.push(json!({ "conceptId": cid, "propertyId": Value::Null, "propertyValue": Value::Null }));
        }
    }

    // 横向关系（P5）：from/to 概念名 → id。一端缺失时创建占位概念（source=llm，待人工确认），
    // 保留关系而非静默丢弃（ONTOLOGY_GOVERNANCE_DESIGN M4 P0 的决定；此前只有前端那份实现了）
    // equal（WP-1「equal 即身份」）：可传递的身份等价，不合并概念、用边表达同一。
    // 主要来源是 WP-3 的别名挖掘（确定性），LLM 提取 equal 为次要路径。
    let valid_relations: std::collections::HashSet<String> = [
        "part_of",
        "measures",
        "tested_by",
        "uses",
        "applies_to",
        "located_in",
        "produces",
        "requires",
        "related_to",
        "equal",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mut relations: Vec<Value> = Vec::new();
    let resolve_or_placeholder = |nm: &str,
                                  index: &mut ConceptIndex,
                                  local: &std::collections::HashMap<String, String>,
                                  to_upsert: &mut Vec<Value>|
     -> Option<String> {
        let n = nm.trim();
        let hit = find_concept(index, n)
            .or_else(|| local.get(n).and_then(|pid| index.by_id.get(pid)).cloned());
        if let Some(c) = hit {
            return c.get("id").and_then(|v| v.as_str()).map(String::from);
        }
        // 占位概念：LLM 在关系中引用但未在 scope.concepts 定义
        let pid = concept_id(n);
        if index.by_id.contains_key(&pid) {
            return Some(pid);
        }
        let placeholder = json!({
            "id": pid,
            "name": n,
            "parentId": Value::Null,
            "kind": "equipment",
            "aliases": Value::Array(vec![]),
            "description": Value::Null,
            "source": "llm",
        });
        let key = normalize_concept_key(n);
        if !key.is_empty() && !index.by_name.contains_key(&key) {
            index.by_name.insert(key, pid.clone());
        }
        index.by_id.insert(pid.clone(), placeholder.clone());
        to_upsert.push(placeholder);
        Some(pid)
    };
    for r in scope
        .get("relations")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
    {
        let from_name = r.get("from").and_then(|v| v.as_str()).unwrap_or("");
        let to_name = r.get("to").and_then(|v| v.as_str()).unwrap_or("");
        let rel = r.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if !valid_relations.contains(rel) {
            continue;
        }
        // 端名为空 ⇒ 整条丢弃；必须先于解析，否则另一端会被建成幽灵概念
        // （关系没落库，本体树却多出一个没人引用的节点）。
        if from_name.trim().is_empty() || to_name.trim().is_empty() {
            continue;
        }
        let fid = resolve_or_placeholder(from_name, &mut index, &local_name_to_id, &mut to_upsert);
        let tid = resolve_or_placeholder(to_name, &mut index, &local_name_to_id, &mut to_upsert);
        if let (Some(fid), Some(tid)) = (fid, tid) {
            if fid != tid {
                relations.push(json!({
                    "fromConceptId": fid,
                    "toConceptId": tid,
                    "relation": rel,
                    "confidence": rel_confidence(rel),
                    "source": "llm",
                }));
            }
        }
    }
    (to_upsert, props, entries, relations)
}

/// DB 写入：upsert 概念/属性 + 写 standard_ontology（覆盖语义）
pub fn register_standard_ontology(
    conn: &mut rusqlite::Connection,
    standard_id: &str,
    scope: &Value,
    existing_concepts: &[Value],
) -> Result<Vec<String>, String> {
    register_ontology(
        conn,
        OntologyTarget::Standard,
        standard_id,
        scope,
        existing_concepts,
    )
}

/// DB 写入：upsert 概念/属性 + 写 report_ontology（报告侧实体标引，覆盖语义）
/// 返回新写入/变更的概念 ID 列表
pub fn register_report_ontology(
    conn: &mut rusqlite::Connection,
    report_id: &str,
    scope: &Value,
    existing_concepts: &[Value],
) -> Result<Vec<String>, String> {
    register_ontology(
        conn,
        OntologyTarget::Report,
        report_id,
        scope,
        existing_concepts,
    )
}

/// 标引写入目标（C5）：表名/列名要拼进 SQL，因此不给调用方传字符串的余地 ——
/// 只能从这两个变体里选，取值恒为 &'static 字面量，新增目标必须显式改这里。
#[derive(Clone, Copy)]
enum OntologyTarget {
    Standard,
    Report,
}

impl OntologyTarget {
    fn table(self) -> &'static str {
        match self {
            OntologyTarget::Standard => "standard_ontology",
            OntologyTarget::Report => "report_ontology",
        }
    }
    fn ref_col(self) -> &'static str {
        match self {
            OntologyTarget::Standard => "standard_id",
            OntologyTarget::Report => "report_id",
        }
    }
}

/// L5：检测项 → 概念 measures 边（item 名 → item_id，concept 名 → concept_id；属性仅复用已有）
/// 须在 report_items 入库后调用；覆盖语义（按报告）；返回写入边数
pub fn register_item_ontology(
    conn: &mut rusqlite::Connection,
    report_id: &str,
    ov: &Value,
    existing_concepts: &[Value],
) -> Result<usize, String> {
    let item_concepts = ov
        .get("item_concepts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if item_concepts.is_empty() {
        return Ok(0);
    }
    // 检测项名 → item_id
    let mut name_to_item: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT item_id, name FROM report_items WHERE report_id = ?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([report_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.filter_map(|r| r.ok()) {
            name_to_item.insert(row.1, row.0);
        }
    }
    // 属性名 → id（仅复用已有，不新建）
    let mut prop_ids: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, name FROM ontology_properties")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows.filter_map(|r| r.ok()) {
            prop_ids.insert(row.1, row.0);
        }
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM item_ontology WHERE item_id IN (SELECT item_id FROM report_items WHERE report_id = ?1)",
        [report_id],
    )
    .map_err(|e| e.to_string())?;
    let mut written = 0usize;
    for ic in &item_concepts {
        let item_name = ic.get("item").and_then(|v| v.as_str()).unwrap_or("");
        let concept_name = ic.get("concept").and_then(|v| v.as_str()).unwrap_or("");
        let item_id = match name_to_item.get(item_name) {
            Some(id) => id.clone(),
            None => continue, // 检测项名不匹配（LLM 改写）→ 跳过
        };
        if concept_name.is_empty() {
            continue;
        }
        let concept_id = resolve_concept_id(existing_concepts, concept_name)
            .unwrap_or_else(|| concept_id(concept_name));
        let property_id = ic
            .get("property")
            .and_then(|v| v.as_str())
            .and_then(|p| prop_ids.get(p).cloned())
            .unwrap_or_default();
        tx.execute(
            "INSERT OR IGNORE INTO item_ontology (item_id, concept_id, property_id, property_value, relation)
             VALUES (?1, ?2, ?3, NULL, 'measures')",
            rusqlite::params![item_id, concept_id, property_id],
        )
        .map_err(|e| e.to_string())?;
        written += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(written)
}

/// 本体概念 upsert（真 upsert：存在则 UPDATE / 不存在则 INSERT）。
/// ⚠️ 不能用 INSERT OR REPLACE：其「先删后插」会触发 concept_relations /
/// review_concept_links 两端 FK 的 ON DELETE CASCADE，静默删除引用该概念的全部关系边。
/// UPDATE 时若新 aliases 为空则保留原值（aliases 是等价合并的沉淀，不可被标引清空）。
pub fn upsert_ontology_concept(
    tx: &rusqlite::Transaction,
    id: &str,
    name: &str,
    aliases: &str,
    parent_id: Option<&str>,
    kind: Option<&str>,
    source: &str,
) -> Result<(), String> {
    if id.is_empty() {
        return Ok(());
    }
    let exists: bool = tx
        .query_row("SELECT 1 FROM ontology_concepts WHERE id=?1", [id], |_| {
            Ok(())
        })
        .is_ok();
    let res = if exists {
        if aliases.is_empty() || aliases == "[]" {
            tx.execute(
                "UPDATE ontology_concepts SET name=?2, parent_id=?3, kind=?4, source=?5 WHERE id=?1",
                rusqlite::params![id, name, parent_id, kind, source],
            )
        } else {
            tx.execute(
                "UPDATE ontology_concepts SET name=?2, aliases=?3, parent_id=?4, kind=?5, source=?6 WHERE id=?1",
                rusqlite::params![id, name, aliases, parent_id, kind, source],
            )
        }
    } else {
        tx.execute(
            "INSERT INTO ontology_concepts (id, name, aliases, parent_id, kind, source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![id, name, aliases, parent_id, kind, source],
        )
    };
    res.map_err(|e| e.to_string())?;
    Ok(())
}

/// 通用本体标引写入（表名/列名由 `OntologyTarget` 提供，不接受调用方传入字符串 —— C5）
/// 返回新写入/变更的概念 ID 列表（供前端精准动画）
fn register_ontology(
    conn: &mut rusqlite::Connection,
    target: OntologyTarget,
    ref_id: &str,
    scope: &Value,
    existing_concepts: &[Value],
) -> Result<Vec<String>, String> {
    let table = target.table();
    let ref_col = target.ref_col();
    let (to_upsert, props, entries, relations) = plan_ontology(existing_concepts, scope);
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut changed_ids: Vec<String> = Vec::new();
    for c in &to_upsert {
        let id = c
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let aliases = c
            .get("aliases")
            .and_then(|v| v.as_array())
            .map(|a| serde_json::to_string(a).unwrap_or_else(|_| "[]".to_string()))
            .unwrap_or_else(|| "[]".to_string());
        upsert_ontology_concept(
            &tx,
            &id,
            c.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            &aliases,
            c.get("parentId").and_then(|v| v.as_str()),
            c.get("kind").and_then(|v| v.as_str()),
            "llm",
        )?;
        if !id.is_empty() {
            changed_ids.push(id);
        }
    }
    for p in &props {
        tx.execute(
            "INSERT OR REPLACE INTO ontology_properties (id, name, value_type, \"values\", unit)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                p.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                p.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                p.get("valueType").and_then(|v| v.as_str()),
                Option::<String>::None,
                p.get("unit").and_then(|v| v.as_str()),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute(
        &format!("DELETE FROM {} WHERE {} = ?1", table, ref_col),
        rusqlite::params![ref_id],
    )
    .map_err(|e| e.to_string())?;
    for e in &entries {
        let pid = e.get("propertyId").and_then(|v| v.as_str()).unwrap_or("");
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO {} ({}, concept_id, property_id, property_value)
                 VALUES (?1, ?2, ?3, ?4)",
                table, ref_col
            ),
            rusqlite::params![
                ref_id,
                e.get("conceptId").and_then(|v| v.as_str()).unwrap_or(""),
                pid,
                e.get("propertyValue").and_then(|v| v.as_str()),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    // 横向关系（P5）：upsert 到 concept_relations（全局本体，非按标准/报告覆盖）
    for r in &relations {
        let fid = r
            .get("fromConceptId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let tid = r.get("toConceptId").and_then(|v| v.as_str()).unwrap_or("");
        let rel = r.get("relation").and_then(|v| v.as_str()).unwrap_or("");
        if fid.is_empty() || tid.is_empty() || fid == tid {
            continue;
        }
        tx.execute(
            "INSERT OR REPLACE INTO concept_relations (from_concept_id, to_concept_id, relation) VALUES (?1, ?2, ?3)",
            rusqlite::params![fid, tid, rel],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(changed_ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_derive_chapter_id() {
        assert_eq!(derive_chapter_id("10.0.1").as_deref(), Some("10"));
        assert_eq!(derive_chapter_id("1.0.1").as_deref(), Some("1"));
        assert_eq!(derive_chapter_id("11").as_deref(), Some("11"));
        assert_eq!(derive_chapter_id("8.0.16-2").as_deref(), Some("8"));
        assert_eq!(derive_chapter_id("A-01"), None);
        assert_eq!(derive_chapter_id("A.4.1"), None);
        assert_eq!(derive_chapter_id("附录A"), None);
        assert_eq!(derive_chapter_id(""), None);
    }

    #[test]
    fn test_extract_part() {
        assert_eq!(extract_part("Q/GDW 11651.1—2017").as_deref(), Some("1"));
        assert_eq!(extract_part("Q/GDW 11651.2-2017").as_deref(), Some("2"));
        assert_eq!(extract_part("GB/T 24001-2016"), None);
        assert_eq!(extract_part("DL/T 596—1996"), None);
    }

    #[test]
    fn test_derive_part_title() {
        assert_eq!(
            derive_part_title("变电站设备验收规范 第1部分：油浸式变压器（电抗器）").as_deref(),
            Some("油浸式变压器（电抗器）")
        );
        assert_eq!(derive_part_title("变电站设备验收规范"), None);
        assert_eq!(derive_part_title("某某标准 第2部分："), None);
    }

    #[test]
    fn test_extract_scope_text() {
        let clauses = vec![
            json!({"clause_id": "1", "title": "1 范围", "chapter_title": "范围", "content": "本标准规定了油浸式变压器的验收要求。"}),
            json!({"clause_id": "1.0.1", "title": "1.0.1 子条款", "content": "子条款正文"}),
            json!({"clause_id": "2", "title": "2 规范性引用文件", "content": "引用文件正文"}),
            json!({"clause_id": "3", "title": "3 总则", "content": "总则正文"}),
        ];
        let text = extract_scope_text(&clauses);
        assert!(text.contains("本标准规定了油浸式变压器的验收要求。"));
        assert!(text.contains("子条款正文"));
        assert!(text.contains("总则正文"));
        assert!(!text.contains("引用文件正文"));
    }

    #[test]
    fn test_concept_and_property_id() {
        assert_eq!(concept_id("油浸式变压器"), "c-油浸式变压器");
        assert_eq!(property_id("电压等级"), "p-电压等级");
        assert_eq!(normalize_concept_key("主 变"), "主变");
        assert_eq!(normalize_concept_key("ABC"), "abc");
    }

    #[test]
    fn test_plan_ontology_new_and_reuse() {
        let existing =
            vec![json!({"id": "c-电力", "name": "电力", "aliases": "[]", "parent_id": null})];
        let scope = json!({
            "concepts": [
                { "name": "电力", "parentId": null, "kind": "system", "aliases": [] },
                { "name": "油浸式变压器", "parentId": "电力", "kind": "equipment", "aliases": ["主变"] }
            ],
            "properties": [
                { "name": "电压等级", "value": "110kV及以下", "valueType": "ordered_enum", "unit": "kV" }
            ]
        });
        let (to_upsert, props, entries, _relations) = plan_ontology(&existing, &scope);
        // 电力复用（无 parent 变更）→ 不 upsert；油浸式变压器新建 + 挂父 → upsert
        assert_eq!(to_upsert.len(), 1);
        assert_eq!(to_upsert[0]["id"], "c-油浸式变压器");
        assert_eq!(to_upsert[0]["parentId"], "c-电力");
        assert_eq!(props.len(), 1);
        assert_eq!(props[0]["id"], "p-电压等级");
        // entries：1 属性（挂第一个概念"电力"）+ 1 兜底（"油浸式变压器"无属性）
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["conceptId"], "c-电力");
        assert_eq!(entries[0]["propertyId"], "p-电压等级");
        assert_eq!(entries[0]["propertyValue"], "110kV及以下");
        assert_eq!(entries[1]["conceptId"], "c-油浸式变压器");
        assert!(entries[1]["propertyId"].is_null());
    }

    // （原 `test_plan_ontology_relations` 已退役：它钉的是收敛前 Rust 的「端点缺失即丢弃」，
    //  与 ONTOLOGY_GOVERNANCE_DESIGN 的 M4 P0 占位概念决定相反。其 4 条断言由契约用例
    //  relation_endpoints_get_placeholders 覆盖并扩展，见 contract_plan_cases_all_match。）

    #[test]
    fn test_plan_ontology_alias_alignment() {
        // 已有概念「主变」（别名含「变压器」），LLM 抽「变压器」→ 应复用（实体对齐）
        let existing = vec![
            json!({"id": "c-主变", "name": "主变", "aliases": "[\"变压器\"]", "parent_id": null}),
        ];
        let scope = json!({
            "concepts": [{ "name": "变压器", "parentId": null, "kind": "equipment", "aliases": [] }],
            "properties": []
        });
        let (to_upsert, _props, entries, _relations) = plan_ontology(&existing, &scope);
        assert!(to_upsert.is_empty());
        assert_eq!(entries[0]["conceptId"], "c-主变");
    }

    #[test]
    fn test_embed_concept_text() {
        let c =
            json!({"id": "c-主变", "name": "主变", "aliases": "[\"变压器\", \"油浸式变压器\"]"});
        assert_eq!(embed_concept_text(&c), "主变 变压器 油浸式变压器");
        let bare = json!({"id": "c-x", "name": "套管", "aliases": "[]"});
        assert_eq!(embed_concept_text(&bare), "套管");
    }

    #[test]
    fn test_cosine_top_k() {
        let blob = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let rows = vec![
            ("c-a".into(), blob(&[1.0, 0.0])),
            ("c-b".into(), blob(&[0.0, 1.0])),
            ("c-c".into(), blob(&[1.0, 1.0])),
            ("c-bad".into(), blob(&[1.0])), // 维度不符 → 跳过
        ];
        let hits = cosine_top_k(&[1.0, 0.1], &rows, 2);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, "c-a"); // 最接近 [1,0]
        assert_eq!(hits[1].0, "c-c");
        assert!(hits[0].1 > hits[1].1);
    }

    #[test]
    fn test_digest_lines_selection() {
        let concepts = vec![
            json!({"id": "c-电力", "name": "电力", "aliases": "[]", "parent_id": null}),
            json!({"id": "c-变压器", "name": "变压器", "aliases": "[]", "parent_id": "c-电力"}),
            json!({"id": "c-电容器", "name": "电容器", "aliases": "[]", "parent_id": "c-电力"}),
        ];
        let mut only: std::collections::HashSet<String> = std::collections::HashSet::new();
        only.insert("c-变压器".into());
        // 选中项仍带父名注解（父不在选中集内也照写）
        assert_eq!(digest_lines(&concepts, Some(&only)), "  变压器（父：电力）");
        // 不筛选 = 全量
        assert_eq!(digest_lines(&concepts, None), ontology_digest(&concepts));
    }

    #[test]
    fn test_smart_digest_small_uses_full() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let settings = llm::LlmSettings {
            base_url: "http://localhost".into(),
            api_key: "k".into(),
            model: "m".into(),
            temperature: 0.0,
            enable_thinking: false,
            embedding_base_url: String::new(),
            embedding_api_key: String::new(),
            embedding_model: "e".into(),
            rerank_base_url: String::new(),
            rerank_api_key: String::new(),
            rerank_model: String::new(),
            vector_top_k: 10,
            vector_min_score: 0.5,
        };
        let concepts = vec![
            json!({"id": "c-电力", "name": "电力", "aliases": "[]", "parent_id": null}),
            json!({"id": "c-变压器", "name": "变压器", "aliases": "[]", "parent_id": "c-电力"}),
        ];
        // 小本体（≤ FULL_DIGEST_LIMIT）→ 全量 digest，不触碰 embedding 服务
        assert_eq!(
            smart_digest(&settings, &conn, &concepts, "任意查询"),
            ontology_digest(&concepts)
        );
    }

    #[test]
    fn test_plan_ontology_insert_intermediate() {
        // 已有：输变电设备 → 油浸式变压器；LLM 现说油浸式变压器的父是「变压器」（新概念）
        // → 创建变压器挂到输变电设备下，油浸式变压器移到变压器下（解开、插入中间体、重建）
        let existing = vec![
            json!({"id": "c-输变电设备", "name": "输变电设备", "aliases": "[]", "parent_id": null}),
            json!({"id": "c-油浸式变压器", "name": "油浸式变压器", "aliases": "[]", "parent_id": "c-输变电设备"}),
        ];
        let scope = json!({
            "concepts": [{ "name": "油浸式变压器", "parentId": "变压器", "kind": "equipment", "aliases": [] }],
            "properties": []
        });
        let (to_upsert, _props, _entries, _relations) = plan_ontology(&existing, &scope);
        assert_eq!(to_upsert.len(), 2);
        let t = to_upsert.iter().find(|c| c["id"] == "c-变压器").unwrap();
        assert_eq!(t["parentId"], "c-输变电设备");
        let y = to_upsert
            .iter()
            .find(|c| c["id"] == "c-油浸式变压器")
            .unwrap();
        assert_eq!(y["parentId"], "c-变压器");
    }

    #[test]
    fn test_plan_ontology_new_concept_new_parent() {
        // 新概念 + 新父（都不存在）→ 父为根节点，概念挂其下（保留 LLM 层级意图，不再静默丢弃）
        let scope = json!({
            "concepts": [{ "name": "气体绝缘金属封闭开关设备", "parentId": "组合电器", "kind": "equipment", "aliases": [] }],
            "properties": []
        });
        let (to_upsert, _props, _entries, _relations) = plan_ontology(&[], &scope);
        assert_eq!(to_upsert.len(), 2);
        let p = to_upsert.iter().find(|c| c["id"] == "c-组合电器").unwrap();
        assert!(p["parentId"].is_null());
        let c = to_upsert
            .iter()
            .find(|c| c["id"] == "c-气体绝缘金属封闭开关设备")
            .unwrap();
        assert_eq!(c["parentId"], "c-组合电器");
    }

    #[test]
    fn test_plan_ontology_cycle_guard() {
        // 已有：变压器 → 油浸式变压器；LLM 说变压器的父是油浸式变压器（自己的后代）→ 防环拒绝，维持现状
        let existing = vec![
            json!({"id": "c-变压器", "name": "变压器", "aliases": "[]", "parent_id": null}),
            json!({"id": "c-油浸式变压器", "name": "油浸式变压器", "aliases": "[]", "parent_id": "c-变压器"}),
        ];
        let scope = json!({
            "concepts": [{ "name": "变压器", "parentId": "油浸式变压器", "kind": "equipment", "aliases": [] }],
            "properties": []
        });
        let (to_upsert, _props, _entries, _relations) = plan_ontology(&existing, &scope);
        let t = to_upsert.iter().find(|c| c["id"] == "c-变压器").unwrap();
        assert!(
            t["parentId"].is_null(),
            "防环：父链指向自身后代的挂父必须被拒绝"
        );
    }

    #[test]
    fn test_register_standard_ontology_db() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','Q/GDW 11651.1—2017','测试')",
            [],
        )
        .unwrap();
        let existing: Vec<Value> = vec![];
        let scope = json!({
            "concepts": [
                { "name": "电力", "parentId": null, "kind": "system", "aliases": [] },
                { "name": "油浸式变压器", "parentId": "电力", "kind": "equipment", "aliases": ["主变"] }
            ],
            "properties": [
                { "name": "电压等级", "value": "110kV及以下", "valueType": "ordered_enum", "unit": "kV" }
            ]
        });
        register_standard_ontology(&mut conn, "s1", &scope, &existing).unwrap();
        let n_concepts: i64 = conn
            .query_row("SELECT COUNT(*) FROM ontology_concepts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n_concepts, 2);
        let n_props: i64 = conn
            .query_row("SELECT COUNT(*) FROM ontology_properties", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n_props, 1);
        let n_entries: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM standard_ontology WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_entries, 2);
        // 覆盖语义：重复注册不产生重复行
        register_standard_ontology(&mut conn, "s1", &scope, &existing).unwrap();
        let n2: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM standard_ontology WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n2, 2);
    }

    #[test]
    fn test_register_report_ontology_db() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        let existing: Vec<Value> = vec![];
        let scope = json!({
            "concepts": [
                { "name": "油浸式变压器", "parentId": null, "kind": "equipment", "aliases": ["主变"] }
            ],
            "properties": [
                { "name": "电压等级", "value": "110kV", "valueType": "enum", "unit": "kV" }
            ]
        });
        register_report_ontology(&mut conn, "r1", &scope, &existing).unwrap();
        let n_concepts: i64 = conn
            .query_row("SELECT COUNT(*) FROM ontology_concepts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n_concepts, 1);
        // 属性值落在 report_ontology.property_value（报告侧存实测值，标准侧存约束）
        let pv: Option<String> = conn
            .query_row(
                "SELECT property_value FROM report_ontology WHERE report_id='r1' AND property_id != ''",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pv.as_deref(), Some("110kV"));
        // 覆盖语义：重复注册不产生重复行（概念已被属性覆盖，无兜底行 → 共 1 行）
        register_report_ontology(&mut conn, "r1", &scope, &existing).unwrap();
        let n2: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM report_ontology WHERE report_id='r1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n2, 1);
    }

    /// upsert_ontology_concept：更新已有概念（挂父）不得级联删除其关系边，且空 aliases 不清空原值
    /// （旧 INSERT OR REPLACE 会触发 concept_relations/review_concept_links 的 ON DELETE CASCADE）
    #[test]
    fn test_upsert_ontology_concept_keeps_relations_and_aliases() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, aliases, parent_id, kind, source)
             VALUES ('c1','变压器','[\"主变\"]',NULL,'equipment','llm')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, kind, source) VALUES ('c2','绝缘油','material','llm')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO concept_relations (from_concept_id, to_concept_id, relation) VALUES ('c1','c2','measures')",
            [],
        )
        .unwrap();

        // 模拟重标引：已有概念 c1 带 parentId 被重新 upsert（aliases 传空）
        let tx = conn.transaction().unwrap();
        upsert_ontology_concept(
            &tx,
            "c1",
            "变压器",
            "[]",
            Some("c2"),
            Some("equipment"),
            "llm",
        )
        .unwrap();
        tx.commit().unwrap();

        // 概念行保留且父已更新
        let (parent, aliases): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT parent_id, aliases FROM ontology_concepts WHERE id='c1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(parent.as_deref(), Some("c2"));
        assert_eq!(
            aliases.as_deref(),
            Some("[\"主变\"]"),
            "空 aliases 不得清空原值"
        );
        // 关系边保留（旧 REPLACE 会级联删除）
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM concept_relations WHERE from_concept_id='c1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "concept_relations 不得被级联删除");
    }

    // ---- WP-09 跨语言契约（B1 第二处）------------------------------------
    // tests/fixtures/plan_ontology.json 是唯一事实源（与前端 tests/test-plan-ontology-contract.mjs
    // 读同一份）。收敛前两侧的 toUpsert/entries/relations 语义不同，同一份报告经
    // 前端落库与经导入管线落库会长成两种形状（见 fixture 的 //canonical 段）。

    fn plan_contract() -> Value {
        let raw = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../web-ui/tests/fixtures/plan_ontology.json"
        ))
        .expect("读取 plan_ontology 契约 fixture 失败");
        serde_json::from_str(&raw).expect("plan_ontology 契约 fixture 不是合法 JSON")
    }

    /// 单条用例与契约的差集（四段全比，空 = 相符）。抽成函数是为了能被反向探针喂一份改坏的期望。
    fn case_diff(case: &Value) -> Vec<&'static str> {
        let existing = case["existing"].as_array().cloned().unwrap_or_default();
        let scope = &case["scope"];
        let (up, props, entries, relations) = plan_ontology(&existing, scope);
        let exp = &case["expect"];
        let mut d = Vec::new();
        if Value::Array(up) != exp["toUpsert"] {
            d.push("toUpsert");
        }
        if Value::Array(props) != exp["properties"] {
            d.push("properties");
        }
        if Value::Array(entries) != exp["entries"] {
            d.push("entries");
        }
        if Value::Array(relations) != exp["relations"] {
            d.push("relations");
        }
        d
    }

    /// 单条用例是否与契约相符
    fn case_mismatch(case: &Value) -> bool {
        !case_diff(case).is_empty()
    }

    #[test]
    fn contract_plan_ids_all_match() {
        let c = plan_contract();
        let bad: Vec<String> = c["ids"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| {
                let n = r["name"].as_str().unwrap();
                concept_id(n) != r["conceptId"].as_str().unwrap()
                    || property_id(n) != r["propertyId"].as_str().unwrap()
            })
            .map(|r| r["name"].as_str().unwrap().to_string())
            .collect();
        assert!(
            bad.is_empty(),
            "concept_id/property_id 与契约不一致: {:?}",
            bad
        );
    }

    #[test]
    fn contract_plan_key_all_match() {
        let c = plan_contract();
        let bad: Vec<String> = c["key"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| {
                normalize_concept_key(r["name"].as_str().unwrap()) != r["expect"].as_str().unwrap()
            })
            .map(|r| r["name"].as_str().unwrap().to_string())
            .collect();
        assert!(
            bad.is_empty(),
            "normalize_concept_key 与契约不一致: {:?}",
            bad
        );
    }

    #[test]
    fn contract_plan_cases_all_match() {
        let c = plan_contract();
        let cases = c["cases"].as_array().unwrap();
        assert!(cases.len() >= 10, "fixture cases 段不应被删薄");
        // 只报用例名不够：必须说清是哪一段（toUpsert/properties/entries/relations）漂移。
        let bad: Vec<(String, Vec<&str>)> = cases
            .iter()
            .map(|case| (case["name"].as_str().unwrap().to_string(), case_diff(case)))
            .filter(|(_, d)| !d.is_empty())
            .collect();
        assert!(bad.is_empty(), "plan_ontology 与契约不一致: {:?}", bad);
    }

    #[test]
    fn contract_comparator_catches_perturbed_expectation() {
        // 从不报错的比对器等于没有比对器：故意改坏一条期望，比对器必须报出该用例。
        let mut c = plan_contract();
        let name = c["cases"][2]["name"].clone();
        c["cases"][2]["expect"]["entries"] = json!([{"conceptId": "c-___", "propertyId": Value::Null, "propertyValue": Value::Null}]);
        assert!(case_mismatch(&c["cases"][2]), "改坏期望后比对器必须变红");
        assert_eq!(name, c["cases"][2]["name"], "探针只改期望，不改用例名");
    }

    #[test]
    fn plan_ontology_is_repeatable() {
        // 兜底条目曾按 HashMap 顺序产出 ⇒ 同一输入两次调用给出不同 entries 顺序。
        let c = plan_contract();
        for case in c["cases"].as_array().unwrap() {
            let existing = case["existing"].as_array().cloned().unwrap_or_default();
            let scope = &case["scope"];
            let a = plan_ontology(&existing, scope);
            let b = plan_ontology(&existing, scope);
            assert_eq!(
                format!("{:?}", a.2),
                format!("{:?}", b.2),
                "{}: 重复调用 entries 不稳定",
                case["name"]
            );
            assert_eq!(a.0, b.0, "{}: 重复调用 toUpsert 不稳定", case["name"]);
            assert_eq!(a.3, b.3, "{}: 重复调用 relations 不稳定", case["name"]);
        }
    }

    /// 结构门禁：本体规划只能有一份实现（前端那份的克隆体若回来，会以别的名义出现）。
    /// 与 WP-09a 的 `preflight_does_not_carry_its_own_normalizer` 同一手法：读前端源文本断言。
    #[test]
    fn frontend_does_not_carry_its_own_planner() {
        let plan_js = include_str!("../../../web-ui/src/ontology/plan.js");
        assert!(
            !plan_js.contains("function planOntology"),
            "本体规划必须只有 Rust 这一份：前端要规划就调 plan_scope_ontology 命令"
        );
        assert!(
            plan_js.contains("conceptId"),
            "id 派生仍由前端使用（本体管理弹窗手工建概念），删了它等于改功能"
        );
        let ingest = include_str!("../../../web-ui/src/ontology/ingest.js");
        assert!(
            !ingest.contains("function planOntology") && ingest.contains("planScopeOntology"),
            "标引写入必须消费 Rust 规划结果，不得在 ingest.js 里另起一份"
        );
    }
}
