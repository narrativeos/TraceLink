// ============================================================================
// AppState：api-server 的共享状态（DbState + 事件广播）
// ----------------------------------------------------------------------------
// 桌面端的 DbState/JobQueue/OptimizeTask 由 Tauri manage；web 端由 api-server
// 的 AppState 持有（Arc 化后同一份类型，零改动复用）。
// 事件广播：EventSink 的 SSE 实现（desktop 用 Tauri 事件，web 用 SSE 频道）。
// ============================================================================
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::broadcast;

use trace_core::db::DbState;
use trace_core::events::EventSink;
use trace_core::import::jobs::JobQueue;
use trace_core::import::ontology_optimize::OptimizeTask;
use trace_core::import::worker::WorkerContext;

/// SSE 广播通道：每个事件频道一个 broadcast Sender。
/// 频道名 = Tauri 事件名（`alignment://progress` 等），SSE 路径把 `://` 换 `/`。
pub type EventBroadcaster = broadcast::Sender<Value>;

pub struct AppState {
    pub db: DbState,
    pub queue: Arc<JobQueue>,
    pub optimize_task: Arc<OptimizeTask>,
    pub worker: Arc<WorkerContext>,
    /// 事件广播：subscribe 侧（SSE handler）每连接一份 Receiver
    pub events: EventBroadcaster,
    /// 数据根目录（paths 解析快照；根覆盖走 TRACELINK_HOME env）
    pub data_root: Option<PathBuf>,
}

/// SSE 实现的 EventSink：把事件广播到所有订阅者。
pub struct SseSink {
    tx: EventBroadcaster,
}

impl SseSink {
    pub fn new(tx: EventBroadcaster) -> Self {
        Self { tx }
    }
}

impl EventSink for SseSink {
    fn emit(&self, event: &str, payload: Value) {
        // 频道名作为 payload 的 channel 字段（SSE 客户端按频道分发）
        let mut v = payload;
        if let Some(obj) = v.as_object_mut() {
            obj.insert("channel".into(), Value::String(event.to_string()));
        }
        // 无订阅者时 send 返回 Err（静默——SSE 客户端不在线）
        let _ = self.tx.send(v);
    }
}

impl AppState {
    pub fn from_env() -> Self {
        // 数据根目录：paths 的 root_dir() 已尊重 TRACELINK_HOME 覆盖（缺省 ~/.TraceLink）。
        // 这里只做解析快照（供 worker 等需要 PathBuf 的下游），不再自行覆盖——
        // 此前把 TRACELINK_DATA_DIR 当根覆盖传进 init 是误用：它只是旧版
        // app_data_dir 的一次性迁移源（paths::compute 只用它做 legacy 迁移）。
        let data_root = trace_core::paths::resolve(None)
            .ok()
            .map(|h| h.root.clone());

        let db = DbState::init(data_root.as_deref()).expect("DbState 初始化失败");
        let queue = JobQueue::new();
        let optimize_task = OptimizeTask::new();
        let events = broadcast::channel(256).0;

        let sink = Arc::new(SseSink { tx: events.clone() });

        let worker = Arc::new(WorkerContext {
            sink: sink.clone(),
            db: Arc::new(db.clone()),
            queue: Arc::new(queue.clone()),
            optimize_task: Arc::new(optimize_task.clone()),
            data_root: data_root.clone(),
        });

        Self {
            db,
            queue: Arc::new(queue),
            optimize_task: Arc::new(optimize_task),
            worker,
            events,
            data_root,
        }
    }
}
