// ============================================================================
// WorkerContext 组装（desktop-app 侧：Tauri State → 注入）
// ----------------------------------------------------------------------------
// trace-core 的 worker / enqueue / run_startup_mining 只认识 WorkerContext；
// 这里把 AppHandle 的三种用途（事件 / 状态 / 路径）组装成注入。
// ============================================================================
use crate::sink;
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use trace_core::db::DbState;
use trace_core::import::jobs::JobQueue;
use trace_core::import::ontology_optimize::OptimizeTask;
use trace_core::import::worker::WorkerContext;

/// 从 AppHandle 组装 WorkerContext（desktop 入口统一走这里）
pub fn context(app: &AppHandle) -> Arc<WorkerContext> {
    Arc::new(WorkerContext {
        sink: sink::sink(app),
        db: {
            let s = app.state::<DbState>();
            Arc::new(DbState { conn: s.inner().conn.clone() })
        },
        queue: {
            let s = app.state::<JobQueue>();
            Arc::new(s.inner().clone())
        },
        optimize_task: {
            let s = app.state::<OptimizeTask>();
            Arc::new(s.inner().clone())
        },
        data_root: app
            .path()
            .app_data_dir()
            .ok()
            .and_then(|d| trace_core::paths::resolve(Some(&d)).ok().map(|h| h.root.clone())),
    })
}
