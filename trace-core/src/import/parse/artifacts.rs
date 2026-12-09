// ============================================================================
// 解析产物自有存储（WP-B）
// ----------------------------------------------------------------------------
// 目录布局（根 = `~/.TraceLink/parse/`，见 `paths.rs`）：
//   <doc_id>/                     ← **目录名即 Popo doc_id**（folder 提交不传 doc_id 时，
//                                    Popo 用文件夹名推导；我们显式传同名，两边一致）
//     middle_json.json            ← 稳定产物（计入 sha256）
//     markdown.md                 ← 稳定产物（计入 sha256）
//     popo_result.json            ← 稳定结果树（不计入 sha256：它是派生物，去重键里另有 popo_model）
//     mineru_job.json             ← sidecar：job_id / tier / parse.* / page_range
//     popo_task.json              ← sidecar：task_id / model / orphaned_task（取消如实记录）
//     work/                       ← Popo 工作区：middle_json.json 的副本 + Popo 就地写的中间文件
//
// 为什么分 stable 区与 work 区：Popo 会把 tree/normalized/inferred/txt 等中间文件写进提交目录，
// 与稳定产物混在一起后「哪个文件是证据」就说不清了（溯源要求产物 sha256 可复算）。
// sha256 只覆盖 MinerU 稳定输入（middle_json + markdown）⇒ 同一 PDF 同 tier 重跑可复用，
// 不必再消耗一次服务端配额。
// ============================================================================
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{ErrorKind, ParseError};

/// 计入 sha256 的稳定产物（顺序固定 ⇒ 同一内容同一哈希，确定性要求）
pub const STABLE_ARTIFACTS: [&str; 2] = ["middle_json.json", "markdown.md"];

/// 文件名安全化：保留字母数字、CJK、`-`、`_`，其余折叠为 `-`，限长 64。
/// Popo 用文件夹名当 doc_id 并写进 SQLite/文件名 ⇒ 不能带 `/`、空格、控制字符。
pub fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true; // 起始的 '-' 直接丢
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.chars().count() > 64 {
        out = out.chars().take(64).collect();
        while out.ends_with('-') {
            out.pop();
        }
    }
    if out.is_empty() {
        "doc".to_string()
    } else {
        out
    }
}

/// 稳定 doc_id：`<pdf 的 sha256 前 8 位>_<名称 slug>`。
/// 同一 PDF 内容 ⇒ 同一 doc_id（跨重命名稳定），不同内容不会撞名。
pub fn doc_id_for(source_name: &str, sha8: &str) -> String {
    // 只剥扩展名，**不**按 '/' 切分：标准名里 "GB/T 33000" 这种写法很常见，
    // 用 Path::file_stem() 会把 "GB/" 当成目录丢掉，doc_id 就跟着变（等于换了个证据）。
    let stem = match source_name.rsplit_once('.') {
        Some((head, ext))
            if !head.is_empty()
                && !ext.is_empty()
                && ext.len() <= 5
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            head.to_string()
        }
        _ => source_name.to_string(),
    };
    format!("{}_{}", sha8, slugify(&stem))
}

pub fn sha256_hex_of_file(path: &Path) -> Result<String, ParseError> {
    let mut f = std::fs::File::open(path)
        .map_err(|e| ParseError::new(ErrorKind::Io, format!("读 {path:?} 失败: {e}")))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = std::io::Read::read(&mut f, &mut buf)
            .map_err(|e| ParseError::new(ErrorKind::Io, format!("读 {path:?} 失败: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 产物目录（stable 区 + work 区）
#[derive(Debug, Clone)]
pub struct ArtifactDir {
    pub doc_id: String,
    pub dir: PathBuf,
}

impl ArtifactDir {
    pub fn new(parse_root: &Path, doc_id: &str) -> Self {
        Self {
            doc_id: doc_id.to_string(),
            dir: parse_root.join(doc_id),
        }
    }

    pub fn work_dir(&self) -> PathBuf {
        self.dir.join("work")
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn ensure(&self) -> Result<(), ParseError> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| ParseError::new(ErrorKind::Io, format!("建产物目录失败: {e}")))
    }

    /// 稳定产物的复合 sha256（去重复用键）。缺文件 ⇒ 报错，不得把「缺证据」算成哈希。
    pub fn stable_sha256(&self) -> Result<String, ParseError> {
        let mut joined = String::new();
        for name in STABLE_ARTIFACTS {
            let p = self.path(name);
            if !p.is_file() {
                return Err(ParseError::new(
                    ErrorKind::Protocol,
                    format!("稳定产物缺失: {name}"),
                ));
            }
            joined.push_str(&format!("{name}:{}\n", sha256_hex_of_file(&p)?));
        }
        let mut hasher = Sha256::new();
        hasher.update(joined.as_bytes());
        Ok(hex(&hasher.finalize()))
    }

    /// 准备 Popo 工作区：清空重建，只放 `middle_json.json` 副本。
    /// 清空是刻意的：上一轮的 tree/normalized 中间文件留着会让 Popo 读到陈旧中间态。
    pub fn prepare_popo_work(&self) -> Result<PathBuf, ParseError> {
        let work = self.work_dir();
        if work.exists() {
            std::fs::remove_dir_all(&work).map_err(|e| {
                ParseError::new(ErrorKind::Io, format!("清理 Popo 工作区失败: {e}"))
            })?;
        }
        std::fs::create_dir_all(&work)
            .map_err(|e| ParseError::new(ErrorKind::Io, format!("建 Popo 工作区失败: {e}")))?;
        let src = self.path("middle_json.json");
        if !src.is_file() {
            return Err(ParseError::new(
                ErrorKind::Protocol,
                "提交 Popo 前缺少 middle_json.json",
            ));
        }
        std::fs::copy(&src, work.join("middle_json.json"))
            .map_err(|e| ParseError::new(ErrorKind::Io, format!("复制 middle_json 失败: {e}")))?;
        Ok(work)
    }

    pub fn write_json(&self, name: &str, value: &Value) -> Result<(), ParseError> {
        self.ensure()?;
        let text = serde_json::to_string_pretty(value)
            .map_err(|e| ParseError::new(ErrorKind::Io, format!("序列化 {name} 失败: {e}")))?;
        std::fs::write(self.path(name), text)
            .map_err(|e| ParseError::new(ErrorKind::Io, format!("写 {name} 失败: {e}")))
    }

    /// 读 sidecar / 结果文件（不存在 = None；坏 JSON 也返回 None，调用方按「无证据」处理）
    pub fn read_json(&self, name: &str) -> Option<Value> {
        let raw = std::fs::read_to_string(self.path(name)).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn exists(&self) -> bool {
        self.dir.is_dir()
    }
}

/// 结果树统计（`adapt` 阶段 P0 只做统计与留证，真正的适配层是 WP-C）。
/// 统计口径写在这里而不是前端，是为了让「不劣化 diff」有可比数字。
pub fn tree_stats(result: &Value) -> Value {
    let mut nodes = 0i64;
    let mut grids = 0i64;
    let mut locations = 0i64;
    let mut block_ids = 0i64;
    let mut pages: std::collections::BTreeSet<i64> = Default::default();
    let mut types: serde_json::Map<String, Value> = Default::default();
    let mut stack: Vec<&Value> = vec![result.get("tree").unwrap_or(&Value::Null)];
    while let Some(n) = stack.pop() {
        if !n.is_object() {
            continue;
        }
        nodes += 1;
        if let Some(t) = n.get("type").and_then(|x| x.as_str()) {
            let e = types.entry(t.to_string()).or_insert_with(|| json!(0));
            *e = json!(e.as_i64().unwrap_or(0) + 1);
        }
        if n.get("grid").is_some() {
            grids += 1;
        }
        if let Some(locs) = n.get("location").and_then(|x| x.as_array()) {
            locations += locs.len() as i64;
            for l in locs {
                if let Some(p) = l.get("page").and_then(|x| x.as_i64()) {
                    pages.insert(p);
                }
            }
        }
        if let Some(b) = n.get("block_ids").and_then(|x| x.as_array()) {
            block_ids += b.len() as i64;
        }
        if let Some(children) = n.get("children").and_then(|x| x.as_array()) {
            stack.extend(children.iter());
        }
    }
    let toc_entries = count_toc(result.get("toc"));
    json!({
        "node_count": nodes,
        "grid_count": grids,
        "location_count": locations,
        "block_id_count": block_ids,
        "page_count": pages.len() as i64,
        "toc_entry_count": toc_entries,
        "node_types": Value::Object(types),
    })
}

/// 文档级 TOC 条目数（Popo 的 toc 是对象，形状随版本变；按「带 title 的节点」计数最稳）
fn count_toc(v: Option<&Value>) -> i64 {
    let mut n = 0i64;
    let mut stack: Vec<&Value> = vec![v.unwrap_or(&Value::Null)];
    while let Some(x) = stack.pop() {
        match x {
            Value::Object(m) => {
                if m.contains_key("title") {
                    n += 1;
                }
                stack.extend(m.values());
            }
            Value::Array(a) => stack.extend(a.iter()),
            _ => {}
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "tl-parse-art-{}-{tag}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn doc_id_is_stable_and_filesystem_safe() {
        // 同一 PDF 内容 ⇒ 同一 doc_id（跨重命名稳定）；空格/斜杠/括号必须被折叠
        assert_eq!(
            doc_id_for("GB/T 33000(2016).pdf", "a1b2c3d4"),
            "a1b2c3d4_GB-T-33000-2016"
        );
        assert_eq!(doc_id_for("标准 报告.pdf", "ff00"), "ff00_标准-报告");
        assert_eq!(doc_id_for("///", "ff00"), "ff00_doc");
        let long = doc_id_for(&"x".repeat(200), "ff00");
        assert!(
            long.chars().count() <= 70,
            "doc_id 限长，防路径爆: {}",
            long.chars().count()
        );
    }

    #[test]
    fn stable_sha_covers_only_stable_artifacts() {
        let root = tmpdir("sha");
        let a = ArtifactDir::new(&root, "ff00_doc");
        a.ensure().unwrap();
        std::fs::write(
            a.path("middle_json.json"),
            "{\"schema\":\"docvortex.middle\"}",
        )
        .unwrap();
        std::fs::write(a.path("markdown.md"), "# hi").unwrap();
        let sha = a.stable_sha256().unwrap();
        assert_eq!(sha.len(), 64);
        // sidecar 与结果树变化不改变哈希（它们是派生物，不是解析输入）
        a.write_json("mineru_job.json", &json!({ "job_id": "j1" }))
            .unwrap();
        assert_eq!(a.stable_sha256().unwrap(), sha);
    }

    #[test]
    fn missing_stable_artifact_is_error_not_zero_hash() {
        let root = tmpdir("missing");
        let a = ArtifactDir::new(&root, "ff00_doc");
        a.ensure().unwrap();
        let e = a.stable_sha256().unwrap_err();
        assert_eq!(e.kind, ErrorKind::Protocol, "缺证据不得算成哈希: {e}");
    }

    #[test]
    fn popo_work_dir_gets_fresh_copy_only() {
        let root = tmpdir("work");
        let a = ArtifactDir::new(&root, "ff00_doc");
        a.ensure().unwrap();
        std::fs::write(a.path("middle_json.json"), "{}").unwrap();
        let work = a.prepare_popo_work().unwrap();
        assert!(work.join("middle_json.json").is_file());
        // 上一轮 Popo 就地写的中间文件必须被清掉（读到陈旧中间态 = 静默错结果）
        std::fs::write(work.join("tree.json"), "stale").unwrap();
        let work2 = a.prepare_popo_work().unwrap();
        assert!(!work2.join("tree.json").exists());
    }

    #[test]
    fn tree_stats_counts_new_popo_fields() {
        let result = json!({
            "doc_id": "d1",
            "tree": {
                "type": "document", "node_id": "r",
                "children": [
                    { "type": "table_data", "grid": { "columns": [], "rows": [] },
                      "location": [{ "bbox": [0.0,0.0,1.0,1.0], "page": 3 }],
                      "block_ids": ["b1","b2"] },
                    { "type": "text", "location": [{ "bbox": [0.0,0.0,1.0,1.0], "page": 3 }] }
                ]
            },
            "toc": { "items": [{ "title": "1 范围" }, { "title": "2 术语" }] }
        });
        let s = tree_stats(&result);
        assert_eq!(s["node_count"], 3);
        assert_eq!(
            s["grid_count"], 1,
            "grid 是 WP-E 的直接入口，必须先能数出来"
        );
        assert_eq!(s["location_count"], 2);
        assert_eq!(s["block_id_count"], 2);
        assert_eq!(s["page_count"], 1);
        assert_eq!(s["toc_entry_count"], 2);
        assert_eq!(s["node_types"]["table_data"], 1);
    }
}
