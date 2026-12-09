// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
// WP-1：引擎已下沉 trace-core（无 Tauri 依赖）；本包 = Tauri 壳（命令注册 + 生命周期）。
pub mod commands;

use tauri::Manager;
use trace_core::db::DbState;

pub mod sink;
pub mod worker;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // 初始化数据库并注入为全局 State（失败 → 启动失败并提示原因，不 panic）
            let db_state = DbState::init(app.handle().path().app_data_dir().ok().as_deref())?;
            app.manage(db_state);
            // 导入任务队列（后台 worker 常驻，串行执行）
            app.manage(trace_core::import::jobs::JobQueue::new());
            // 对齐进度事件通道（P5 阶段 B：Rust 侧节流 + alignment://progress 事件）
            app.manage(trace_core::alignment::progress::AlignmentProgressState::default());
            // 对齐运行注册表（取消标志：alignment_id → AtomicBool）
            app.manage(trace_core::alignment::pipeline::AlignmentRunRegistry::default());
            // 本体闭环优化任务（启停控制）
            app.manage(trace_core::import::ontology_optimize::OptimizeTask::new());
            // 启动时把上次未跑完的导入任务标记为 interrupted（可断点续跑）
            {
                let db = app.state::<DbState>();
                let conn = db.lock();
                trace_core::import::jobs::mark_interrupted_on_startup(&conn);
                // 软删除的兜底回收（HIG：可撤销的删除不等于永久删除）：超过保留期的打标行
                // 连同检查点一并物理清理。失败不影响启动 —— 下次启动还会再试。
                if let Err(e) = trace_core::db::sessions::purge_deleted_sessions_impl(
                    &conn,
                    trace_core::db::sessions::SOFT_DELETE_RETENTION_DAYS,
                ) {
                    eprintln!("[TraceLink] 软删除会话清理失败（不影响启动）: {e}");
                }
            }
            // WP-6 实时动态图谱：启动期后台快挖掘（alias+共现）→ 发图变更事件
            trace_core::import::jobs::run_startup_mining(worker::context(app.handle()));
            // 桌面规范（HIG §1）：完整菜单栏。找不到功能的 Mac 用户第一站是菜单栏，
            // 默认预置菜单只有 App/Edit/Window 基础项，核心命令必须显式挂上去。
            app.set_menu(build_menu(app.handle())?)?;
            Ok(())
        })
        // 菜单命令 → 前端路由（与全局快捷键共用同一命令表，见 src/utils/desktopCommands.js）
        .on_menu_event(|app, event| {
            use tauri::Emitter;
            const COMMANDS: [&str; 7] = [
                "open_settings",
                "import_standard",
                "import_report",
                "open_library",
                "open_history",
                "export_pdf",
                "open_help",
            ];
            let id = event.id().as_ref();
            if COMMANDS.contains(&id) {
                let _ = app.emit("menu://command", id);
            }
        })
        .invoke_handler(tauri::generate_handler![
            // 标准
            commands::db::standards::save_standard,
            commands::db::standards::save_clauses,
            commands::db::standards::get_standard,
            commands::db::standards::rerun_standard_ontology,
            commands::db::standards::check_ontology_integrity,
            commands::db::standards::list_standards,
            commands::db::standards::delete_standard,
            commands::db::standards::get_standard_pdf_path,
            // TraceStandard 仓库（标准基线唯一权威来源，SPEC §9）
            commands::import::trace_standard::sync_trace_standard,
            commands::import::trace_standard::trace_standard_status,
            // 报告
            commands::db::reports::save_report,
            commands::db::reports::save_report_items,
            commands::db::reports::get_report,
            commands::db::reports::rerun_report_ontology,
            commands::db::reports::get_report_pdf_path,
            commands::db::reports::list_reports,
            commands::db::reports::delete_report,
            // 会话 + 映射 + 检查
            commands::db::sessions::save_session,
            commands::db::sessions::save_mappings,
            commands::db::sessions::update_mapping_review,
            commands::db::sessions::add_mapping,
            commands::db::sessions::remove_mapping,
            commands::db::sessions::change_mapping,
            commands::db::sessions::save_unmatched,
            commands::db::sessions::save_check_results,
            commands::db::sessions::save_matrix,
            commands::db::sessions::save_evidence_chains,
            commands::db::sessions::list_sessions,
            commands::db::sessions::get_data_health,
            commands::db::sessions::get_session_full,
            commands::db::sessions::update_session_status,
            commands::db::sessions::delete_session,
            commands::db::sessions::restore_session,
            // 送签 · 自签留痕（审计发现 4 · 产品决策 2026-11-21）：本人自签写 audit_log，留痕可回读
            commands::db::sessions::sign_session_cmd,
            commands::db::sessions::latest_session_signature,
            // 桌面规范：菜单项可用性随应用状态联动（HIG Rule 1.3，如无活跃会话时禁用导出）
            set_menu_command_enabled,
            // WP-39 结论快照哈希链完整性校验
            commands::db::snapshot::verify_integrity,
            // P2 LLM 判定评测（ground truth 标注 + Precision/Recall/假红率）
            commands::db::eval::add_eval_label_cmd,
            commands::db::eval::list_eval_labels_cmd,
            commands::db::eval::compute_session_eval_metrics_cmd,
            // WP-05 整跑确定性核验（对比 N 个 alignment 的 matrix_rows 是否逐行一致）
            commands::db::determinism::compare_matrix_determinism,
            // WP-44 RFC 3161 外部时间戳锚点（向 TSA 取当前链头时间戳并回存）
            commands::db::timestamp::request_timestamp_anchor,
            // LangGraph 检查点
            commands::db::checkpoints::checkpoint_put,
            commands::db::checkpoints::checkpoint_put_writes,
            commands::db::checkpoints::checkpoint_get_tuple,
            commands::db::checkpoints::checkpoint_list,
            commands::db::checkpoints::checkpoint_delete_thread,
            // 检查点认证修正（CHECKPOINT_PANEL_DESIGN 切片 4）
            commands::db::check_plan_edits::save_checkpoint_edit,
            commands::db::check_plan_edits::list_checkpoint_edits,
            // 向量
            commands::db::vectors::upsert_embedding,
            commands::db::vectors::vector_search,
            commands::db::vectors::get_embedding,
            commands::db::vectors::delete_embedding,
            commands::db::vectors::list_collection_embeddings,
            // 设置
            commands::db::settings::get_setting,
            commands::db::settings::set_setting,
            commands::db::settings::get_all_settings,
            // WP-32 密钥入 OS 钥匙串（API key / 签名私钥，跨平台 + 降级回退）
            commands::db::secret::get_secret,
            commands::db::secret::set_secret,
            commands::db::secret::delete_secret,
            commands::db::secret::secret_storage_mode_cmd,
            // 文件管理
            commands::db::files::save_source_file,
            commands::db::backup::backup_database,
            commands::db::backup::verify_backup,
            commands::db::backup::list_backups,
            commands::db::files::get_data_dir,
            commands::db::files::get_home_layout,
            commands::db::files::save_export_file,
            // 领域
            commands::db::domains::list_domains,
            commands::db::domains::create_domain,
            commands::db::domains::delete_domain,
            commands::db::domains::assign_domain,
            commands::db::domains::unbind_domain,
            commands::db::domains::save_domain_suggestion,
            commands::db::domains::resolve_domain_suggestion,
            commands::db::domains::list_pending_suggestions,
            commands::db::domains::list_standard_domains,
            // 本体（Ontology：动态概念树 + 属性 + 标准/报告标引）
            commands::db::ontology::list_ontology_concepts,
            commands::db::ontology::upsert_ontology_concepts,
            commands::db::ontology::delete_ontology_concept,
            commands::db::ontology::list_ontology_properties,
            commands::db::ontology::upsert_ontology_properties,
            commands::db::ontology::delete_ontology_property,
            commands::db::ontology::save_standard_ontology,
            commands::db::ontology::get_standard_ontology,
            commands::db::ontology::save_report_ontology,
            commands::db::ontology::get_report_ontology,
            commands::db::ontology::get_concept_references,
            commands::db::ontology::merge_ontology_concepts,
            commands::db::ontology::get_referenced_concept_ids,
            commands::db::ontology::list_concept_relations,
            commands::db::ontology::save_concept_relations,
            commands::db::ontology::delete_concept_relation,
            commands::db::ontology::accept_concept_relation,
            commands::db::ontology::reject_concept_relation,
            commands::db::ontology::clear_mined_edges,
            commands::db::ontology::prune_low_confidence_edges,
            commands::db::ontology::list_ontology_provenance,
            commands::db::ontology::plan_scope_ontology,
            commands::db::ontology::save_review_feedback,
            commands::db::ontology::list_review_concept_links,
            commands::db::ontology::list_review_negatives,
            commands::db::ontology::get_standard_chapters,
            // 本体闭环优化（后台持续任务，启停控制）
            commands::import::ontology_optimize::start_optimize,
            commands::import::ontology_optimize::stop_optimize,
            commands::import::ontology_optimize::get_optimize_status,
            commands::db::standards::get_check_templates,
            commands::db::standards::save_check_templates,
            commands::db::standards::generate_check_templates,
            // Zen 规则引擎（JDM 决策表：检验判定规则确定性求值）
            commands::rules::evaluate::evaluate_check_rules,
            commands::rules::evaluate::compile_check_spec_cmd,
            // 预检门禁（对齐前规则前置层：完整性/格式/标准时效性）
            commands::preflight::run_preflight_cmd,
            commands::preflight::list_preflight_results,
            commands::db::standards::save_verification_plan,
            commands::db::standards::save_verification_plans,
            commands::db::standards::get_verification_plans,
            commands::db::standards::update_verification_plan,
            commands::db::standards::delete_verification_plans,
            commands::db::ontology::get_clause_ontology,
            commands::db::ontology::get_item_ontology,
            commands::db::ontology::get_clause_relations,
            // 后台导入任务（TraceView 产物：标准 / 报告）
            commands::import::jobs::scan_traceview_projects,
            commands::import::jobs::precheck_traceview_import,
            commands::import::jobs::precheck_traceview_report_import,
            commands::import::jobs::start_standard_import_job,
            commands::import::jobs::start_report_import_job,
            commands::import::jobs::resume_import_job,
            commands::import::jobs::cancel_import_job,
            commands::import::jobs::delete_import_job,
            commands::import::jobs::list_import_jobs,
            commands::import::jobs::get_import_job,
            commands::import::jobs::confirm_import_stage,
            commands::import::jobs::revise_report_item,
            commands::import::jobs::get_import_revisions,
            commands::import::jobs::get_import_provenance,
            // 解析链路（自提 MinerU / Popo 任务 · PARSE_PIPELINE_DESIGN WP-A/WP-B）
            commands::import::parse::settings::get_parse_settings,
            commands::import::parse::settings::save_parse_settings,
            commands::import::parse::settings::probe_parse_services,
            commands::import::parse::pipeline::start_parse_job,
            commands::import::parse::pipeline::list_parse_artifacts,
            commands::import::parse::pipeline::get_parse_artifact,
            commands::import::llm::llm_structured_call,
            commands::import::llm::llm_usage_stats,
            commands::import::llm::llm_chat,
            commands::import::llm::llm_list_models,
            // 本体关系边自动挖掘（WP-3：全自动本体维护，无人在环）
            commands::import::ontology_mine::mine_ontology_edges,
            // 对齐进度事件通道（P5 阶段 B：实时披露，Rust 侧节流）
            commands::alignment::progress::emit_alignment_progress,
            commands::alignment::progress::close_alignment_progress,
            // 对齐流水线（P5-C4：后台化 ③ 匹配 + ④ 验证 + 会话组装）
            commands::alignment::pipeline::run_alignment,
            commands::alignment::pipeline::cancel_alignment,
            // 对齐两阶段（UI 重设计 §5.3 阶段 D）：匹配确认 + 阶段读取
            commands::alignment::pipeline::confirm_match,
            commands::alignment::pipeline::get_alignment_phase,
            // scope 门控退役观测（P4c 退役判据）
            commands::db::scope_diff::log_scope_diff,
            commands::db::scope_diff::list_scope_diff_log,
            commands::db::scope_diff::scope_diff_stats,
            // 数据规模观测（架构决策可观测性，REMEDIATION_PLAN #29）
            commands::db::scale::db_scale_metrics,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app_handle, event| {
            // 退出拦截：有进行中的导入任务时阻止退出（任务在后台继续，
            // 下次启动时会被标记为 interrupted 并可断点续跑）
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                if let Some(db) = app_handle.try_state::<DbState>() {
                    let conn = db.lock();
                    let active = trace_core::import::jobs::count_active(&conn);
                    if active > 0 {
                        eprintln!("[TraceLink] 有 {} 个导入任务进行中，阻止退出", active);
                        api.prevent_exit();
                    }
                }
            }
        });
}

/// 桌面规范（HIG §1/§1.2）：App / File / Edit / View / Window / Help 完整菜单栏。
/// 每个自定义命令项都带快捷键；命令事件统一以 `menu://command` 转发给前端路由。
/// 菜单命令注册表：build_menu 把 7 个命令项存这里，set_menu_command_enabled 直接查。
/// 为什么不用 app.menu().get(id)：Menu::get 只查**顶层**，export_pdf 等全在
/// 「文件」子菜单里 —— 查不到 ⇒ 调试构建每轮误报「未知菜单命令 id」。
static MENU_COMMANDS: std::sync::OnceLock<
    std::collections::HashMap<String, tauri::menu::MenuItem<tauri::Wry>>,
> = std::sync::OnceLock::new();

fn build_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{MenuBuilder, MenuItem, PredefinedMenuItem, SubmenuBuilder};

    let settings = MenuItem::with_id(app, "open_settings", "设置…", true, Some("CmdOrCtrl+,"))?;
    let import_std =
        MenuItem::with_id(app, "import_standard", "导入标准…", true, Some("CmdOrCtrl+I"))?;
    let import_rpt =
        MenuItem::with_id(app, "import_report", "导入报告…", true, Some("CmdOrCtrl+Shift+I"))?;
    let library =
        MenuItem::with_id(app, "open_library", "数据资料库…", true, Some("CmdOrCtrl+Shift+L"))?;
    let history =
        MenuItem::with_id(app, "open_history", "会话历史…", true, Some("CmdOrCtrl+Shift+H"))?;
    let export_pdf = MenuItem::with_id(app, "export_pdf", "导出 PDF…", true, Some("CmdOrCtrl+E"))?;
    let help = MenuItem::with_id(app, "open_help", "快捷键总览", true, Some("CmdOrCtrl+Shift+/"))?;

    // 命令注册表（供 set_menu_command_enabled 跨子菜单查找）
    let registry: std::collections::HashMap<String, MenuItem<tauri::Wry>> = [
        ("open_settings", settings.clone()),
        ("import_standard", import_std.clone()),
        ("import_report", import_rpt.clone()),
        ("open_library", library.clone()),
        ("open_history", history.clone()),
        ("export_pdf", export_pdf.clone()),
        ("open_help", help.clone()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let _ = MENU_COMMANDS.set(registry);

    let about = PredefinedMenuItem::about(app, Some("关于 TraceLink"), None)?;
    let quit = PredefinedMenuItem::quit(app, Some("退出 TraceLink"))?;
    let close_window = PredefinedMenuItem::close_window(app, None)?;

    // 首个子菜单在 macOS 上即应用菜单（About/设置/服务/隐藏/退出）
    // 非 macOS 下 services/hide 那组预置项不存在 ⇒ 变量不会被重新赋值，显式豁免 unused_mut
    // （CI 只跑 macOS，但 Linux 构建不该为此红）
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app_menu =
        SubmenuBuilder::new(app, "TraceLink").item(&about).separator().item(&settings).separator();
    #[cfg(target_os = "macos")]
    {
        app_menu = app_menu.services().separator().hide().hide_others().show_all().separator();
    }
    let app_menu = app_menu.item(&quit).build()?;

    let file = SubmenuBuilder::new(app, "文件")
        .item(&import_std)
        .item(&import_rpt)
        .separator()
        .item(&library)
        .item(&history)
        .separator()
        .item(&export_pdf)
        .separator()
        .item(&close_window)
        .build()?;

    let edit = SubmenuBuilder::new(app, "编辑")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;

    let view = SubmenuBuilder::new(app, "显示").fullscreen().build()?;

    let window = SubmenuBuilder::new(app, "窗口").minimize().maximize().build()?;

    let help_menu = SubmenuBuilder::new(app, "帮助").item(&help).build()?;

    MenuBuilder::new(app).items(&[&app_menu, &file, &edit, &view, &window, &help_menu]).build()
}

/// 菜单项可用性联动（HIG Rule 1.3）：前端在状态变化时调用，如
/// `set_menu_command_enabled("export_pdf", session != null)`。未知 id 静默通过。
#[tauri::command]
fn set_menu_command_enabled(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    // 命令注册表优先（覆盖子菜单内的 7 个命令项）
    if let Some(item) = MENU_COMMANDS.get().and_then(|m| m.get(id.as_str())) {
        return item.set_enabled(enabled).map_err(|e| e.to_string());
    }
    if let Some(menu) = app.menu() {
        use tauri::menu::MenuItemKind;
        match menu.get(id.as_str()) {
            Some(item) => match item {
                MenuItemKind::MenuItem(m) => m.set_enabled(enabled).map_err(|e| e.to_string())?,
                MenuItemKind::Submenu(s) => s.set_enabled(enabled).map_err(|e| e.to_string())?,
                MenuItemKind::Check(c) => c.set_enabled(enabled).map_err(|e| e.to_string())?,
                MenuItemKind::Icon(i) => i.set_enabled(enabled).map_err(|e| e.to_string())?,
                // 预置项（退出/关闭窗口等）恒可用，不在命令表内
                MenuItemKind::Predefined(_) => {}
            },
            // 命令 id 拼错会静默失效（最难查的一类 bug）：调试构建里直接喊出来
            None => {
                #[cfg(debug_assertions)]
                eprintln!("[TraceLink] set_menu_command_enabled: 未知菜单命令 id「{id}」");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod security_config_tests {
    //! WP-02（E1）：桌面端安全配置基线的回归断言。
    //! 这几项是纯配置，改回去既不报错也不编译失败，只会在交付时暴露 —— 故在此钉住，
    //! 防止后续为「某处渲染不出来」把 asset scope 重新放开到 `$HOME/**`。

    fn config() -> serde_json::Value {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tauri.conf.json");
        let raw = std::fs::read_to_string(path).expect("读取 tauri.conf.json 失败");
        serde_json::from_str(&raw).expect("tauri.conf.json 不是合法 JSON")
    }

    #[test]
    fn csp_is_set_and_connect_src_has_no_wildcard() {
        let cfg = config();
        let csp = cfg["app"]["security"]["csp"]
            .as_str()
            .expect("csp 不得为 null：渲染进程必须有任何内容安全策略");
        for directive in ["default-src 'self'", "script-src", "connect-src", "object-src"] {
            assert!(csp.contains(directive), "CSP 缺少 {directive}：{csp}");
        }
        // connect-src 不得含 http: / https: / * 通配 —— 否则任意远端都成了外发出口
        let connect =
            csp.split(';').find(|s| s.trim().starts_with("connect-src")).expect("connect-src");
        for token in connect.split_whitespace().skip(1) {
            assert!(
                !matches!(token, "*" | "http:" | "https:"),
                "connect-src 不得允许 {token} 通配：{connect}"
            );
        }
    }

    #[test]
    fn asset_scope_has_no_directory_wildcard() {
        let cfg = config();
        let scope = &cfg["app"]["security"]["assetProtocol"]["scope"];
        let allow = scope["allow"].as_array().expect("asset scope.allow 必须是数组");
        for p in allow {
            let s = p.as_str().unwrap_or_default();
            assert!(
                !s.starts_with("$HOME") && !s.ends_with("/**") && s != "*",
                "asset scope 不得按目录通配放行（实际读取由 trace_core::db::allow_asset_path 按需登记）：{s}"
            );
        }
        assert_eq!(
            scope["requireLiteralLeadingDot"].as_bool(),
            Some(true),
            "点开头目录不得被通配匹配命中"
        );
    }
}
