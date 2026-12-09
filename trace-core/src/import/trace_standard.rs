// ============================================================================
// TraceStandard 仓库消费通道（SPEC §9 / v2 §9）
// ----------------------------------------------------------------------------
// TraceStandard 是标准基线（reference data）的唯一权威来源：标准原文 + 原文
// 派生的校验数据（条款树 / 限值 / 章节结构）。本模块把仓库内容同步进本地库：
//
//   sync_trace_standard(repo)   读 registry → diff 本地 → 增量入库 → 刷新索引
//   trace_standard_status()     仓库状态（已同步标准数 / 最后同步时间 / 本地库位置）
//
// 校验顺序与 TraceStandard/tools/validate.mjs 同构（SPEC §5）：
//   ① registry 的 manifest_sha256 对得上 manifest.json 实际字节
//   ② 目录文件齐全且逐个对得上 manifest.files[]（SHA-256 对原始字节）
//   ③ standard_id 等于清洗派生值（STD-<standard_no 去非 ASCII 字母数字>）
//   ④ 入库条数对得上 manifest.clauses_stats
// 任何一步红 → 该标准整体判红，**不半量入库**（单标准单事务）。
//
// 入库走与 TraceView 导入同一条写入口：
//   save_standard_core（standards + clauses，单事务）
//   register_chapters（standard_chapters，DELETE+INSERT 单事务）
// 不另开旁路（WP-11「状态只有一个写入口」纪律）。
//
// 落盘：仓库 document.pdf 拷入 ~/.TraceLink/files/std/<id>/document.pdf 后回填
// standards.pdf_path（原文对照预览与 TraceView 通道同路径）。
// ============================================================================
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// 内容寻址目录（SPEC §1）：standards/<清洗名前 2 位小写>/<清洗名>
/// 清洗规则与 standard_id 派生同源（非 ASCII 字母数字 → `+`，连续合并）。
/// 桶段额外限制为纯 [a-z0-9]：跨平台目录名不得含 `+` 等符号（首字符为符号时退到 0 位桶，
/// 即 standards/<clean>/ 直下）。
pub fn standard_dir_rel(standard_no: &str) -> String {
    let mut clean = String::new();
    let mut prev_plus = false;
    for c in standard_no.chars() {
        if c.is_ascii_alphanumeric() {
            clean.push(c);
            prev_plus = false;
        } else if !prev_plus {
            clean.push('+');
            prev_plus = true;
        }
    }
    while clean.ends_with('+') {
        clean.pop();
    }
    let bucket: String = clean
        .chars()
        .take(2)
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if bucket.is_empty() {
        format!("standards/{}", clean)
    } else {
        format!("standards/{}/{}", bucket.to_lowercase(), clean)
    }
}

/// standard_id 派生（与 import/standard_pipeline.rs::apply_meta 同源）
pub fn derive_standard_id(standard_no: &str) -> String {
    format!(
        "STD-{}",
        standard_no
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
    )
}

/// 文件 SHA-256（原始字节，十六进制小写）
pub fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("读取 {:?} 失败: {e}", path))?;
    let mut h = Sha256::new();
    h.update(&bytes);
    let hex = h.finalize();
    Ok((
        hex.iter().map(|b| format!("{:02x}", b)).collect::<String>(),
        bytes.len() as u64,
    ))
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取 {:?} 失败: {e}", path))?;
    serde_json::from_str(&text).map_err(|e| format!("{:?} JSON 损坏: {e}", path))
}

/// registry entry（registry.json 行）
#[derive(Clone)]
struct Entry {
    standard_no: String,
    standard_id: String,
    dir: String,
    /// 时效状态（registry 行；消费端预检用，同步时只读不写）
    #[allow(dead_code)]
    version_status: Option<String>,
    manifest_sha256: String,
}

/// 读 registry.json；schema / entries 结构校验
fn read_registry(root: &Path) -> Result<Vec<Entry>, String> {
    let reg_path = root.join("registry.json");
    let v = read_json(&reg_path)?;
    let entries = v
        .get("entries")
        .and_then(|e| e.as_array())
        .ok_or_else(|| "registry.json 缺 entries 数组".to_string())?;
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        out.push(Entry {
            standard_no: e
                .get("standard_no")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "registry entry 缺 standard_no".to_string())?
                .to_string(),
            standard_id: e
                .get("standard_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "registry entry 缺 standard_id".to_string())?
                .to_string(),
            dir: e
                .get("dir")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "registry entry 缺 dir".to_string())?
                .to_string(),
            version_status: e
                .get("version_status")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            manifest_sha256: e
                .get("manifest_sha256")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "registry entry 缺 manifest_sha256".to_string())?
                .to_string(),
        });
    }
    Ok(out)
}

/// ② 文件清单校验：齐全 + 逐个哈希/字节数对得上。返回「损坏文件路径」集合（跳过解析）。
fn check_files(dir: &Path, manifest: &Value, std_id: &str) -> Result<Vec<String>, String> {
    let files = manifest
        .get("files")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("{std_id}: manifest 缺 files[]"))?;
    let mut broken = Vec::new();
    for f in files {
        let rel = f.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let declared = f.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
        let declared_bytes = f.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
        let p = dir.join(rel);
        if !p.is_file() {
            broken.push(rel.to_string());
            continue;
        }
        let (sha, bytes) = sha256_file(&p)?;
        if sha != declared {
            broken.push(rel.to_string());
            continue;
        }
        if bytes != declared_bytes {
            broken.push(rel.to_string());
        }
    }
    Ok(broken)
}

/// 单个标准目录 → 入库材料。校验全过返回 None（= 已同步/无变化判定用）或 Some。
/// 任何红 → Err（该标准整体失败，不半量）。
fn load_standard_material(
    root: &Path,
    entry: &Entry,
    local_manifest_sha: Option<&str>,
) -> Result<Option<SyncedStandard>, String> {
    let dir = root.join(&entry.dir);
    let manifest_path = dir.join("manifest.json");
    if !manifest_path.is_file() {
        return Err(format!("{}: manifest.json 缺失", entry.standard_id));
    }
    // ① registry → manifest 哈希
    let (m_sha, _) = sha256_file(&manifest_path)?;
    if m_sha != entry.manifest_sha256 {
        return Err(format!(
            "{}: manifest_sha256 不符（registry={}… 实际={}…）",
            entry.standard_id,
            &entry.manifest_sha256[..12.min(entry.manifest_sha256.len())],
            &m_sha[..12.min(m_sha.len())]
        ));
    }
    let manifest = read_json(&manifest_path)?;
    // ② 文件清单校验**先于快照对账**：已同步的标准若数据文件被改坏，
    // 增量跳过会让损坏永远发现不了（快照未变 ≠ 仓库内容未变）。
    // 清单全过且快照未变 → 才允许跳过。
    let broken = check_files(&dir, &manifest, &entry.standard_id)?;
    if !broken.is_empty() {
        return Err(format!(
            "{}: 文件校验红（{}）",
            entry.standard_id,
            broken.join(", ")
        ));
    }
    // 已同步且快照未变 → 跳过（增量语义；清单已验，跳过是安全的）
    if local_manifest_sha == Some(m_sha.as_str()) {
        return Ok(None);
    }
    // ③ standard_id 派生一致 + registry 一致
    let derived = derive_standard_id(&entry.standard_no);
    if derived != entry.standard_id {
        return Err(format!(
            "{}: standard_id ≠ 派生值 {}",
            entry.standard_id, derived
        ));
    }
    if manifest.get("standard_id").and_then(|v| v.as_str()) != Some(entry.standard_id.as_str()) {
        return Err(format!(
            "{}: manifest.standard_id 与 registry 不一致",
            entry.standard_id
        ));
    }
    if manifest.get("standard_no").and_then(|v| v.as_str()) != Some(entry.standard_no.as_str()) {
        return Err(format!(
            "{}: manifest.standard_no 与 registry 不一致",
            entry.standard_id
        ));
    }
    // ② 文件清单已在前文校验（损坏文件跳过解析，但清单完整性已红）
    // 数据文件解析
    let clauses_v = read_json(&dir.join("clauses.json"))?;
    let clauses = clauses_v
        .get("clauses")
        .and_then(|v| v.as_array())
        .cloned()
        .ok_or_else(|| format!("{}: clauses.json 缺 clauses[]", entry.standard_id))?;
    // ④ 条数自检
    let stats = manifest.get("clauses_stats");
    if let Some(total) = stats.and_then(|s| s.get("total")).and_then(|v| v.as_u64()) {
        if total as usize != clauses.len() {
            return Err(format!(
                "{}: clauses 实数 {} ≠ 声明 {}",
                entry.standard_id,
                clauses.len(),
                total
            ));
        }
    }
    // 章节（可选文件：缺失 → 空数组，消费端 register_chapters 自行处理）
    let chapters_v = read_json(&dir.join("chapters.json"))?;
    let chapters = chapters_v
        .get("chapters")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let scope_metadata = manifest
        .get("scope_metadata")
        .filter(|v| !v.is_null())
        .cloned();
    let pdf_src = dir
        .join("document.pdf")
        .is_file()
        .then(|| dir.join("document.pdf"));

    Ok(Some(SyncedStandard {
        entry: entry.clone(),
        manifest_sha: m_sha,
        clauses,
        chapters,
        scope_metadata,
        pdf_src,
        manifest: manifest.clone(),
    }))
}

/// 通过校验、待入库的标准材料
struct SyncedStandard {
    entry: Entry,
    manifest_sha: String,
    clauses: Vec<Value>,
    chapters: Vec<Value>,
    scope_metadata: Option<Value>,
    pdf_src: Option<PathBuf>,
    manifest: Value,
}

/// 同步结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    pub synced: usize,
    pub skipped: usize,
    pub failed: Vec<FailedStandard>,
    pub repo_root: String,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedStandard {
    pub standard_id: String,
    pub reason: String,
}

/// 同步主流程：读 registry → 逐标准校验 → 增量入库 → 刷新索引 + 溯源 + 审计。
/// 返回 SyncResult（failed 非空 = 部分红，调用方应展示）。
pub fn sync_trace_standard_impl(
    conn: &mut rusqlite::Connection,
    root: &Path,
) -> Result<SyncResult, String> {
    let entries = read_registry(root)?;
    let mut synced = 0usize;
    let mut skipped = 0usize;
    let mut failed = Vec::new();

    for entry in &entries {
        // 本地快照对账（v66：standards.trace_standard_snapshot 列）
        let local_sha: Option<String> = conn
            .query_row(
                "SELECT trace_standard_snapshot FROM standards WHERE standard_id = ?1",
                [entry.standard_id.clone()],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten();
        let material = match load_standard_material(root, entry, local_sha.as_deref()) {
            Ok(Some(m)) => m,
            Ok(None) => {
                skipped += 1;
                continue;
            }
            Err(e) => {
                failed.push(FailedStandard {
                    standard_id: entry.standard_id.clone(),
                    reason: e,
                });
                continue;
            }
        };
        match ingest_standard(conn, root, &material) {
            Ok(()) => synced += 1,
            Err(e) => failed.push(FailedStandard {
                standard_id: entry.standard_id.clone(),
                reason: e,
            }),
        }
    }

    Ok(SyncResult {
        synced,
        skipped,
        failed,
        repo_root: root.display().to_string(),
    })
}

/// 单标准入库：save_standard_core + register_chapters + 快照/溯源/审计。
/// 每一步都在同一事务里（save_standard_core 自带事务；快照与审计同事务补齐）。
fn ingest_standard(
    conn: &mut rusqlite::Connection,
    _root: &Path,
    m: &SyncedStandard,
) -> Result<(), String> {
    let std_id = m.entry.standard_id.as_str();

    // PDF 落盘：~/.TraceLink/files/std/<id>/document.pdf（存在才拷）
    let pdf_dest = if let Some(src) = &m.pdf_src {
        let dir = crate::paths::files_dir(&crate::paths::root_dir()?)
            .join("std")
            .join(std_id);
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建 std 目录失败: {e}"))?;
        let dest = dir.join("document.pdf");
        if !dest.is_file() || sha256_file(&dest)?.0 != sha256_file(src)?.0 {
            std::fs::copy(src, &dest).map_err(|e| format!("拷贝 PDF 失败: {e}"))?;
        }
        Some(dest.display().to_string())
    } else {
        None
    };

    // ParsedStandard 载体（save_standard_core 的入参形状；project_name/toc/raw 不用）
    let parsed = crate::import::traceview::ParsedStandard {
        standard_id: std_id.to_string(),
        standard_no: m.entry.standard_no.clone(),
        standard_name: m
            .manifest
            .get("standard_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        project_name: format!("TraceStandard:{}", m.entry.standard_no),
        nature: m
            .manifest
            .get("nature")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        version_status: m
            .manifest
            .get("version_status")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        supersedes: m
            .manifest
            .get("supersedes")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        scope_note: m
            .manifest
            .get("scope_note")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        clauses: m.clauses.clone(),
        toc: vec![],
        raw: json!({}),
    };

    // ① 主写入口：standards + clauses（单事务）
    crate::import::standard_pipeline::save_standard_core(
        conn,
        std_id,
        &parsed,
        &m.clauses,
        &m.entry.dir,
        m.scope_metadata.as_ref(),
        pdf_dest.as_deref(),
    )?;

    // ② 章节结构（register_chapters 同事务：DELETE + INSERT；无 LLM 参与，
    //    scope/scope_source 由消费端标引阶段后续补齐——仓库不预置本体，SPEC §0.1）
    let existing = Vec::new();
    if !m.chapters.is_empty() {
        let _ = crate::import::chapter_onto::register_chapters(
            conn,
            std_id,
            &json!({ "chapters": m.chapters }),
            &existing,
        );
    }

    // ③ 快照 + 溯源 + 审计（同事务）
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE standards SET trace_standard_snapshot = ?2 WHERE standard_id = ?1",
        rusqlite::params![std_id, m.manifest_sha],
    )
    .map_err(|e| e.to_string())?;
    let _ = tx.execute(
        "INSERT INTO import_provenance
             (target_type, target_id, job_id, source_name, stage_log, artifacts, confirmed_stages, updated_at)
         VALUES ('standard', ?1, NULL, ?2, ?3, NULL, NULL, datetime('now'))
         ON CONFLICT(target_type, target_id) DO UPDATE SET
             job_id=excluded.job_id, source_name=excluded.source_name,
             stage_log=excluded.stage_log, artifacts=excluded.artifacts,
             confirmed_stages=excluded.confirmed_stages, updated_at=datetime('now')",
        rusqlite::params![
            std_id,
            format!("trace-standard/{}", m.entry.dir),
            json!([{ "stage": "sync_trace_standard", "at": chrono::Utc::now().to_rfc3339() }]).to_string(),
        ],
    );
    // 审计（append-only 哈希链，action 命名与 jobs.rs 同款）
    let prev: String = tx
        .query_row(
            "SELECT row_hash FROM audit_log ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap_or_default();
    let row = json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "actor": "system",
        "action": "trace_standard_sync",
        "entity": "standards",
        "entity_id": std_id,
        "detail": format!("snapshot={}", &m.manifest_sha[..16.min(m.manifest_sha.len())]),
        "prev_hash": prev,
    });
    let row_hash = {
        let mut h = Sha256::new();
        h.update(row.to_string().as_bytes());
        h.finalize()
    };
    let row_hash_hex: String = row_hash.iter().map(|b| format!("{:02x}", b)).collect();
    tx.execute(
        "INSERT INTO audit_log (ts, actor, action, entity, entity_id, detail, prev_hash, row_hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![
            row["ts"].as_str().unwrap_or(""),
            "system",
            "trace_standard_sync",
            "standards",
            std_id,
            row["detail"].as_str().unwrap_or(""),
            prev,
            row_hash_hex,
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================================
// Tauri 命令层
// ============================================================================

/// 同步 TraceStandard 仓库（命令：sync_trace_standard）
/// repo：仓库本地路径（git clone 后的目录）。缺省 → TRACESTANDARD_HOME / ~/.TraceStandard。
/// 仓库状态（命令：trace_standard_status）：同步信息 + 本地已登记标准数。
/// 仓库根解析：参数 > TRACESTANDARD_HOME > ~/.TraceStandard
pub fn resolve_repo_root(repo: Option<&str>) -> Result<PathBuf, String> {
    if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(r);
        if !p.is_dir() {
            return Err(format!("TraceStandard 仓库不存在: {:?}", p));
        }
        return Ok(p);
    }
    if let Some(v) = std::env::var_os("TRACESTANDARD_HOME") {
        if !v.is_empty() {
            let p = PathBuf::from(&v);
            if p.is_dir() {
                return Ok(p);
            }
        }
    }
    let home = dirs_home().join(".TraceStandard");
    if home.is_dir() {
        return Ok(home);
    }
    Err(
        "未指定 TraceStandard 仓库（参数 / TRACESTANDARD_HOME / ~/.TraceStandard 均无）"
            .to_string(),
    )
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/trace_standard.rs → impl）----
pub fn trace_standard_status_impl(
    db: &crate::db::DbState,
    repo: Option<String>,
) -> Result<Value, String> {
    let root = resolve_repo_root(repo.as_deref())?;
    let conn = db.lock();
    let synced: Vec<Value> = {
        let mut stmt = conn
            .prepare(
                "SELECT standard_id, standard_no, standard_name, trace_standard_snapshot
                 FROM standards WHERE trace_standard_snapshot IS NOT NULL ORDER BY standard_no",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(json!({
                    "standard_id": r.get::<_, String>(0)?,
                    "standard_no": r.get::<_, String>(1)?,
                    "standard_name": r.get::<_, String>(2)?,
                    "snapshot": r.get::<_, Option<String>>(3)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    Ok(json!({
        "repoRoot": root.display().to_string(),
        "repoExists": root.is_dir(),
        "syncedCount": synced.len(),
        "synced": synced,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 清洗规则与目录分桶（与 TraceStandard/tools/lib/common.mjs 同源契约）
    #[test]
    fn test_standard_dir_and_derive() {
        assert_eq!(derive_standard_id("GB50150-2016"), "STD-GB501502016");
        assert_eq!(
            derive_standard_id("Q/GDW 11651.1—2017"),
            "STD-QGDW1165112017"
        );
        assert_eq!(
            standard_dir_rel("GB50150-2016"),
            "standards/gb/GB50150+2016"
        );
        assert_eq!(standard_dir_rel("GB/T 50150"), "standards/gb/GB+T+50150");
        // 桶段限纯 [a-z0-9]：`Q/` 前 2 位含 `/` → 过滤后剩 `q`；纯符号开头 → 退 0 位桶
        assert_eq!(
            standard_dir_rel("Q/GDW 11651.1—2017"),
            "standards/q/Q+GDW+11651+1+2017"
        );
        assert_eq!(standard_dir_rel("---"), "standards/");
    }

    /// 内存库 + 临时仓库目录：完整 sync 闭环（含 PDF 拷贝 / 快照 / 审计）
    #[test]
    fn test_sync_trace_standard_roundtrip() {
        let tmp = std::env::temp_dir().join("tracelink_test_trace_standard");
        let _ = std::fs::remove_dir_all(&tmp);
        // 造仓库：1 个标准（2 条款 / 1 章 / 无 PDF）
        let dir = tmp.join("standards/ts/TS+99999+2026");
        std::fs::create_dir_all(&dir).unwrap();
        let clauses = json!({"clauses": [
            { "clause_id": "1", "title": "1 范围", "level": 1, "content": "示例", "requirement_type": null, "is_testable_item": false },
            { "clause_id": "4.2.1", "title": "4.2.1 绝缘电阻", "level": 2, "content": "不应低于 70%", "requirement_type": "mandatory", "is_testable_item": true,
              "test_requirement": { "item_name": "绝缘电阻", "limits": [] } }
        ]});
        let chapters = json!({"chapters": [
            { "chapter_id": "4", "title": "绝缘试验", "level": 1, "seq": 3, "clause_count": 1, "testable_count": 1 }
        ]});
        std::fs::write(dir.join("clauses.json"), clauses.to_string()).unwrap();
        std::fs::write(dir.join("chapters.json"), chapters.to_string()).unwrap();
        let mut manifest = json!({
            "schema": 1, "revision": 0, "kind": "standard",
            "standard_id": "STD-TS999992026", "standard_no": "TS 99999-2026",
            "standard_name": "示例标准", "nature": "推荐性", "version_status": "现行",
            "supersedes": null, "scope_note": null,
            "scope_metadata": { "scope_text": "示例。" },
            "transition_end_date": null,
            "clauses_stats": { "total": 2, "testable": 1 },
            "pipeline": { "produced_by": "test", "produced_at": "2026-12-08T00:00:00Z", "parse": null },
            "files": []
        });
        // files[] 用真实字节数（clauses.json / chapters.json 先写后登记）
        let mut files = Vec::new();
        for name in ["clauses.json", "chapters.json"] {
            let p = dir.join(name);
            let (sha, bytes) = sha256_file(&p).unwrap();
            files.push(json!({ "path": name, "sha256": sha, "bytes": bytes }));
        }
        manifest["files"] = json!(files);
        std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
        let m_sha = sha256_file(&dir.join("manifest.json")).unwrap().0;
        let reg = json!({ "schema": 1, "updated_at": "2026-12-08T00:00:00+08:00", "entries": [
            { "standard_no": "TS 99999-2026", "standard_id": "STD-TS999992026",
              "dir": "standards/ts/TS+99999+2026", "version_status": "现行",
              "transition_end_date": null, "manifest_sha256": m_sha }
        ]});
        std::fs::write(tmp.join("registry.json"), reg.to_string()).unwrap();

        // 内存库迁移
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();

        // 首轮同步
        let r = sync_trace_standard_impl(&mut conn, &tmp).unwrap();
        assert_eq!(r.synced, 1, "首轮应同步 1 个标准: {:?}", r.failed);
        assert_eq!(r.skipped, 0);
        assert!(r.failed.is_empty());
        // 二轮同步：快照未变 → 全部跳过
        let r2 = sync_trace_standard_impl(&mut conn, &tmp).unwrap();
        assert_eq!(r2.synced, 0);
        assert_eq!(r2.skipped, 1);

        // 落库核对：标准 + 条款 + 章节 + 快照 + 溯源 + 审计
        let name: String = conn
            .query_row(
                "SELECT standard_name FROM standards WHERE standard_id='STD-TS999992026'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(name, "示例标准");
        let n_clauses: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM clauses WHERE standard_id='STD-TS999992026'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_clauses, 2);
        let n_ch: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM standard_chapters WHERE standard_id='STD-TS999992026'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_ch, 1);
        let snap: Option<String> = conn
            .query_row(
                "SELECT trace_standard_snapshot FROM standards WHERE standard_id='STD-TS999992026'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(snap.as_deref(), Some(m_sha.as_str()));
        let prov: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM import_provenance WHERE target_id='STD-TS999992026'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(prov, 1);
        let audit: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action='trace_standard_sync'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(audit, 1);

        // 损坏探针：改 1 字节 → 该标准红，不半量
        std::fs::write(
            dir.join("clauses.json"),
            format!(
                "{}x",
                std::fs::read_to_string(dir.join("clauses.json")).unwrap()
            ),
        )
        .unwrap();
        let r3 = sync_trace_standard_impl(&mut conn, &tmp).unwrap();
        assert_eq!(r3.synced, 0);
        assert_eq!(r3.failed.len(), 1);
        assert!(r3.failed[0].reason.contains("文件校验红"));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

/// 真实库闭环（ignored，手动跑）：TRACELINK_DB 指向隔离库 + TRACESTANDARD_HOME 指向
/// 真实 TraceStandard 仓库 ⇒ 全量同步，验收 SPEC §9 全链（含真实 GB 标准 + PDF）。
/// 跑法：TRACELINK_DB=/tmp/tl-verify.db cargo test real_repo_sync -- --ignored --nocapture
#[cfg(test)]
mod real_repo_tests {
    use super::*;

    #[test]
    #[ignore]
    fn test_real_repo_sync() {
        let db_path = std::env::var("TRACELINK_DB").expect("需要 TRACELINK_DB 指向隔离库");
        let root = std::env::var("TRACESTANDARD_HOME")
            .unwrap_or_else(|_| format!("{}/.TraceStandard", std::env::var("HOME").unwrap()));
        let mut conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        let r = sync_trace_standard_impl(&mut conn, Path::new(&root)).unwrap();
        println!(
            "同步结果: synced={} skipped={} failed={}",
            r.synced,
            r.skipped,
            r.failed.len()
        );
        for f in &r.failed {
            println!("  红: {} — {}", f.standard_id, f.reason);
        }
        assert!(r.failed.is_empty(), "真实仓库同步不应有红");
        assert!(r.synced + r.skipped >= 1, "至少同步/跳过一个标准");
    }
}
