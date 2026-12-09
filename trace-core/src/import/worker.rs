// ============================================================================
// 导入 worker 上下文（WP-2：把 AppHandle 的三种用途解耦为注入）
// ----------------------------------------------------------------------------
// AppHandle 在 worker 里只干三件事：
//   1. emit 事件（PROGRESS / ONTOLOGY_CHANGED / BACKEND_LOG）
//   2. 取全局 State（DbState / JobQueue / OptimizeTask）
//   3. 取 app_data_dir 解析项目目录
// 本上下文把三者抽象为引用注入，desktop-app / api-server 各自组装。
// ============================================================================
use std::path::PathBuf;
use std::sync::Arc;

use crate::db::DbState;
use crate::events::EventSink;

use super::jobs::JobQueue;
use super::ontology_optimize::OptimizeTask;

/// worker 上下文：事件通道 + 全局状态引用 + 数据根目录
pub struct WorkerContext {
    /// 事件通道（desktop = Tauri 事件；api = SSE 广播）
    pub sink: Arc<dyn EventSink>,
    pub db: Arc<DbState>,
    pub queue: Arc<JobQueue>,
    pub optimize_task: Arc<OptimizeTask>,
    /// 项目目录根（解析失败时为 None，worker 内按 TRACELINK_HOME 兜底）
    pub data_root: Option<PathBuf>,
}
