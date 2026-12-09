//! 真实数据预检门禁测试：用本地 tracelink.db 的真实报告跑 P1 三规则。
//! 数据：洛口主变试验报告（RI-013 直流电阻 54 值）× 声明标准 GB 50150-2016 等。
//!
//! 环境变量与前端同一套契约（判据点 `tests/helpers/real-data.mjs`，
//! 由 `tests/test-real-data-gates.mjs` 钉住两侧不得分叉）：
//!   TRACELINK_DB               库路径，默认 macOS 应用数据目录下的 tracelink.db
//!   TRACELINK_REQUIRE_REAL_DATA=1  缺数据前置时判**失败**（默认打印 skip 并让测试通过）
//! 「库里有没有这份报告」是**环境前置条件**，不是被测行为；原先表空时 panic，
//! 本机 `./check.sh full` 因此恒红 —— 恒红的门禁会让人学会忽略红。

use trace_core::preflight;

fn require_real_data() -> bool {
    std::env::var("TRACELINK_REQUIRE_REAL_DATA").as_deref() == Ok("1")
}

/// 前置条件不成立：默认 skip（测试通过并说明原因），require 模式下判失败。
macro_rules! missing_precondition {
    ($reason:expr) => {{
        if require_real_data() {
            panic!("FAIL: 缺真实数据前置 —— {}（TRACELINK_REQUIRE_REAL_DATA=1）", $reason);
        }
        eprintln!("skip: 缺真实数据前置 —— {}", $reason);
        return;
    }};
}

fn db_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("TRACELINK_DB") {
        return std::path::PathBuf::from(p);
    }
    trace_core::paths::default_db_path().unwrap_or_default()
}

#[test]
fn real_report_preflight_p1() {
    let path = db_path();
    if !path.exists() {
        missing_precondition!(format!(
            "库文件不存在（{}，设 TRACELINK_DB 可指定）",
            path.display()
        ));
    }
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => missing_precondition!(format!("打开本地 DB 失败: {e}")),
    };
    // 确保 transition_end_date 列存在（v35 迁移，测试环境可能未跑）
    let _: Result<(), _> =
        conn.execute_batch("ALTER TABLE standards ADD COLUMN transition_end_date TEXT;");
    let _: Result<(), _> =
        conn.execute_batch("ALTER TABLE preflight_results ADD COLUMN source TEXT;");
    // v36: 时间逻辑校验日期字段
    let _: Result<(), _> = conn.execute_batch("ALTER TABLE reports ADD COLUMN received_date TEXT;");
    let _: Result<(), _> = conn.execute_batch("ALTER TABLE reports ADD COLUMN report_date TEXT;");

    // 取一份有声明标准的真实报告
    let report_id: String = match conn.query_row(
        "SELECT report_id FROM reports
         WHERE declared_standards IS NOT NULL AND declared_standards != '[]'
         ORDER BY created_at DESC LIMIT 1",
        [],
        |r| r.get(0),
    ) {
        Ok(id) => id,
        // 表空或表不存在都是环境前置，不是预检逻辑的问题
        Err(_) => missing_precondition!("库内无带声明标准的报告（reports 表空或缺列）"),
    };
    eprintln!("预检目标报告: {report_id}");

    let disabled: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let results =
        preflight::run_preflight(&conn, &report_id, None, &disabled).expect("预检执行失败");
    assert_eq!(results.len(), 8, "应产出 8 条规则结果");

    for r in &results {
        eprintln!("  [{:?}] {} → {}（{}）", r.severity, r.rule, r.status, r.detail);
        // 真实报告数据完整：完整性/格式不应 block
        if r.rule == "completeness" || r.rule == "format" {
            assert_ne!(r.status, "block", "{} 不应拦截真实完整报告: {}", r.rule, r.detail);
        }
        // 时效性：声明标准在库且现行 → pass；不在库 → block（两种都合法，只验证状态合法）
        assert!(
            ["pass", "warn", "block", "pending"].contains(&r.status.as_str()),
            "非法状态: {}",
            r.status
        );
    }

    // 时效性规则应实际匹配到标准库（detail 非空）
    let timeliness = results.iter().find(|r| r.rule == "timeliness").unwrap();
    assert!(!timeliness.detail.is_empty());
}
