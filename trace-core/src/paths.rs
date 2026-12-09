// ============================================================================
// TraceLink 专属项目文件夹（home）：路径解析 + 目录布局 + 一次性迁移
// ----------------------------------------------------------------------------
// 为什么要有它（2026-10-18）：
//   1. 解析链路（MinerU / Popo）走「本地路径直读」——**服务进程要能读到我们的产物目录**，
//      路径必须稳定、可浏览、可整目录搬移（见 PARSE_PIPELINE_DESIGN.md）。
//   2. 库、备份、导入源文件原先散在 Tauri app_data_dir 根下（备份直接躺在根目录），
//      没有分层，也没法一眼看清「这个应用在我机器上放了什么」。
//   3. 与 TraceView 的 `~/.TraceView` 同风格，用户/服务两侧都好指路径。
//
// 解析优先级（唯一真源，别再各处手写路径 —— 手写副本正是历史漂移成因）：
//   TRACELINK_HOME 环境变量  >  ~/.TraceLink
//
// 兼容：旧位置（Tauri app_data_dir；macOS 为
//   ~/Library/Application Support/com.narrativeos.tracelink）里已有库而新位置没有时，
//   做**一次性、幂等、不删原件**的迁移：`VACUUM INTO` 快照拷贝（不复制 WAL，得到干净库）
//   + `files/` 复制 + 写 `MIGRATION.md` 说明旧文件在哪。
//   旧备份文件留在原地不搬（命名与新 `backups/` 的过滤规则不兼容，搬了反而在备份列表里
//   看不见 —— 如实留在原地并注明）。
// ============================================================================
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 专属项目文件夹名（与 `~/.TraceView` 同风格）
pub const HOME_DIR_NAME: &str = ".TraceLink";
/// 主库文件名
pub const DB_FILE_NAME: &str = "tracelink.db";
/// 覆盖项目文件夹位置的环境变量（多实例 / 测试 / 搬机用）
pub const ENV_HOME: &str = "TRACELINK_HOME";
/// 一级子目录（布局固定，创建与列举都以此为准）
pub const SUBDIRS: [&str; 4] = ["files", "backups", "parse", "exports"];

static HOME: OnceLock<Home> = OnceLock::new();

#[derive(Debug, Clone)]
pub struct Home {
    pub root: PathBuf,
    /// 本次启动执行了迁移时记录来源目录（旧 app_data_dir）；未迁移为 None
    pub migrated_from: Option<PathBuf>,
}

/// 解析（并确保创建）专属项目文件夹。首次调用计算 + 迁移，之后复用缓存。
/// `app_data_dir` 传 Tauri 的旧数据目录，仅用于「旧库迁移」兼容路径。
pub fn resolve(app_data_dir: Option<&Path>) -> Result<&'static Home, String> {
    if let Some(h) = HOME.get() {
        return Ok(h);
    }
    let home = compute(app_data_dir)?;
    if let Some(from) = &home.migrated_from {
        eprintln!(
            "[TraceLink] 项目文件夹迁移：{:?} → {:?}（旧文件保留未删）",
            from, home.root
        );
    }
    let _ = HOME.set(home);
    Ok(HOME.get().expect("HOME 刚设置"))
}

/// 已解析过则直接返回；未解析时按默认规则算（不创建、不迁移）—— 给测试/脚本用。
pub fn default_root() -> Result<PathBuf, String> {
    if let Some(h) = HOME.get() {
        return Ok(h.root.clone());
    }
    root_dir()
}

/// 默认库路径（`TRACELINK_DB` 类测试与脚本的缺省值，唯一真源）
pub fn default_db_path() -> Result<PathBuf, String> {
    Ok(default_root()?.join(DB_FILE_NAME))
}

pub fn db_path(root: &Path) -> PathBuf {
    root.join(DB_FILE_NAME)
}
pub fn files_dir(root: &Path) -> PathBuf {
    root.join("files")
}
/// 数据库备份目录（不再散在项目根）
pub fn backups_dir(root: &Path) -> PathBuf {
    root.join("backups")
}
/// MinerU / Popo 解析产物根目录：`parse/<doc_sha8>_<doc_id>/`
pub fn parse_dir(root: &Path) -> PathBuf {
    root.join("parse")
}
pub fn exports_dir(root: &Path) -> PathBuf {
    root.join("exports")
}

/// 项目文件夹路径（环境变量优先，其次 `~/.TraceLink`）
pub fn root_dir() -> Result<PathBuf, String> {
    if let Some(v) = std::env::var_os(ENV_HOME) {
        if !v.is_empty() {
            return Ok(PathBuf::from(v));
        }
    }
    Ok(user_home_dir()?.join(HOME_DIR_NAME))
}

fn user_home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "无法确定用户主目录（HOME / USERPROFILE 均未设置）".to_string())
}

/// 创建一级子目录（幂等）
pub fn ensure_layout(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| format!("无法创建项目文件夹 {:?}: {e}", root))?;
    for sub in SUBDIRS {
        std::fs::create_dir_all(root.join(sub))
            .map_err(|e| format!("无法创建 {:?}: {e}", root.join(sub)))?;
    }
    Ok(())
}

fn compute(app_data_dir: Option<&Path>) -> Result<Home, String> {
    let root = root_dir()?;
    ensure_layout(&root)?;
    let migrated_from = maybe_migrate(&root, app_data_dir)?;
    Ok(Home {
        root,
        migrated_from,
    })
}

/// 一次性迁移：新位置无库 + 旧位置有库 ⇒ 快照拷贝 + `files/` 复制 + 留说明。
/// 返回 `Some(旧目录)` 表示本次执行了迁移。
fn maybe_migrate(root: &Path, app_data_dir: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let new_db = db_path(root);
    if new_db.exists() {
        return Ok(None); // 已迁移过或本就是新库 ⇒ 幂等空操作
    }
    let Some(legacy_dir) = app_data_dir else {
        return Ok(None);
    };
    if !legacy_dir.is_dir() {
        return Ok(None);
    }
    let legacy_db = legacy_dir.join(DB_FILE_NAME);
    if !legacy_db.is_file() || legacy_db == new_db {
        return Ok(None);
    }
    migrate_db(&legacy_db, &new_db)?;
    copy_tree_if_absent(&legacy_dir.join("files"), &files_dir(root))?;
    let note = root.join("MIGRATION.md");
    if !note.exists() {
        let _ = std::fs::write(
            &note,
            format!(
                "# 迁移说明（{}）\n\n\
                 本目录是 TraceLink 的专属项目文件夹（可用环境变量 {} 覆盖位置）。\n\n\
                 - 数据库与 `files/` 已从旧位置快照拷贝过来：`{}`\n\
                 - **旧目录未删除**，其中 `tracelink.db.backup-*` / `pre-*` 等历史备份留在原地\n\
                   （命名与新 `backups/` 的过滤规则不兼容，搬过来会在备份列表里看不见，故如实留在原地）。\n\
                 - 确认新目录无误后，旧目录可自行归档。\n",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                ENV_HOME,
                legacy_dir.display()
            ),
        );
    }
    Ok(Some(legacy_dir.to_path_buf()))
}

/// 用 `VACUUM INTO` 做快照拷贝：先对旧库跑 `integrity_check`，不干净就拒绝迁移
/// （宁可启动报错，也不把坏库复制成新库）。
fn migrate_db(legacy_db: &Path, new_db: &Path) -> Result<(), String> {
    let conn = rusqlite::Connection::open_with_flags(
        legacy_db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|e| format!("迁移：无法打开旧库 {:?}: {e}", legacy_db))?;
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| format!("迁移：旧库 integrity_check 失败: {e}"))?;
    if integrity != "ok" {
        return Err(format!("迁移中止：旧库 integrity_check 报 '{}'", integrity));
    }
    conn.execute("VACUUM INTO ?1", [new_db.to_string_lossy().to_string()])
        .map_err(|e| format!("迁移：VACUUM INTO {:?} 失败: {e}", new_db))?;
    Ok(())
}

/// 递归复制目录；目标已存在且非空则跳过（幂等，不覆盖用户后来的改动）
fn copy_tree_if_absent(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.is_dir() {
        return Ok(());
    }
    let dst_busy = std::fs::read_dir(dst)
        .map(|mut r| r.next().is_some())
        .unwrap_or(true);
    if dst.is_dir() && dst_busy {
        return Ok(());
    }
    copy_tree(src, dst)
}

fn copy_tree(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("创建 {:?} 失败: {e}", dst))?;
    for entry in std::fs::read_dir(src).map_err(|e| format!("读 {:?} 失败: {e}", src))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| format!("拷贝 {:?} 失败: {e}", from))?;
        }
    }
    Ok(())
}

/// 项目文件夹布局（给设置页展示 / 排障用）
pub fn layout_json(root: &Path) -> serde_json::Value {
    serde_json::json!({
        "root": root.to_string_lossy(),
        "db": db_path(root).to_string_lossy(),
        "files": files_dir(root).to_string_lossy(),
        "backups": backups_dir(root).to_string_lossy(),
        "parse": parse_dir(root).to_string_lossy(),
        "exports": exports_dir(root).to_string_lossy(),
        "envOverride": std::env::var(ENV_HOME).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("tl_home_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn root_prefers_env_over_home_dir() {
        let dir = tmp("env");
        std::env::set_var(ENV_HOME, &dir);
        let got = root_dir().unwrap();
        std::env::remove_var(ENV_HOME);
        assert_eq!(got, dir);
    }

    #[test]
    fn root_defaults_to_dot_tracelink_under_home() {
        std::env::remove_var(ENV_HOME);
        let home = user_home_dir().unwrap();
        assert_eq!(root_dir().unwrap(), home.join(".TraceLink"));
    }

    #[test]
    fn ensure_layout_creates_all_subdirs() {
        let dir = tmp("layout");
        ensure_layout(&dir).unwrap();
        for sub in SUBDIRS {
            assert!(dir.join(sub).is_dir(), "缺子目录 {sub}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn migrate_copies_db_snapshot_and_files_and_is_idempotent() {
        let legacy = tmp("mig_legacy");
        let new = tmp("mig_new");
        // 造旧库（带 WAL）+ 旧 files/
        {
            let c = rusqlite::Connection::open(legacy.join(DB_FILE_NAME)).unwrap();
            c.execute_batch(
                "PRAGMA journal_mode=WAL; CREATE TABLE t(a TEXT); INSERT INTO t VALUES('keep');",
            )
            .unwrap();
        }
        let fdir = legacy.join("files/rpt/R-1");
        std::fs::create_dir_all(&fdir).unwrap();
        std::fs::write(fdir.join("traceview_source.json"), "{\"a\":1}").unwrap();

        let from = maybe_migrate(&new, Some(&legacy)).unwrap();
        assert_eq!(from.as_deref(), Some(legacy.as_path()));
        let c = rusqlite::Connection::open_with_flags(
            db_path(&new),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let v: String = c.query_row("SELECT a FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "keep", "快照拷贝应带数据");
        drop(c);
        assert!(files_dir(&new)
            .join("rpt/R-1/traceview_source.json")
            .is_file());
        assert!(new.join("MIGRATION.md").is_file());
        assert!(legacy.join(DB_FILE_NAME).is_file(), "旧库原件不得删");

        // 幂等：再跑一次不再迁移
        assert!(maybe_migrate(&new, Some(&legacy)).unwrap().is_none());
        std::fs::remove_dir_all(&legacy).ok();
        std::fs::remove_dir_all(&new).ok();
    }

    #[test]
    fn migrate_refuses_corrupt_db() {
        let legacy = tmp("bad_legacy");
        let new = tmp("bad_new");
        std::fs::write(legacy.join(DB_FILE_NAME), b"definitely not a sqlite file").unwrap();
        let err = maybe_migrate(&new, Some(&legacy)).unwrap_err();
        assert!(
            err.contains("integrity_check") || err.contains("无法打开旧库"),
            "报错应说明原因: {err}"
        );
        assert!(!db_path(&new).exists(), "坏库不得产出新库");
        std::fs::remove_dir_all(&legacy).ok();
        std::fs::remove_dir_all(&new).ok();
    }

    #[test]
    fn no_migrate_when_no_legacy_dir() {
        let new = tmp("nolegacy");
        assert!(maybe_migrate(&new, None).unwrap().is_none());
        std::fs::remove_dir_all(&new).ok();
    }

    /// 真实迁移（开发工具）：设 `TRACELINK_HOME_MIGRATE=1` 时，把旧 app_data_dir 的库
    /// 快照 + `files/` 迁到专属项目文件夹（幂等；未设环境变量时直接跳过，不影响 CI）。
    /// 用法：TRACELINK_HOME_MIGRATE=1 cargo test migrate_real_home -- --ignored --nocapture
    #[test]
    #[ignore = "会写用户主目录下的 ~/.TraceLink，需手动运行"]
    fn migrate_real_home_if_requested() {
        if std::env::var("TRACELINK_HOME_MIGRATE").unwrap_or_default() != "1" {
            eprintln!("skip: 未设 TRACELINK_HOME_MIGRATE=1");
            return;
        }
        let legacy = std::path::PathBuf::from(std::env::var("HOME").expect("HOME 未设置"))
            .join("Library/Application Support/com.narrativeos.tracelink");
        let home = compute(Some(&legacy)).expect("迁移失败");
        println!("项目文件夹: {:?}", home.root);
        println!("迁移来源: {:?}", home.migrated_from);
        println!("布局: {}", layout_json(&home.root));
        let conn = rusqlite::Connection::open_with_flags(
            db_path(&home.root),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("新库打不开");
        let ver: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        println!("新库 user_version = {ver}, integrity = {integrity}");
        assert_eq!(integrity, "ok", "新库必须完整");
    }
}
