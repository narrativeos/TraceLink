// ============================================================================
// 后端导入日志：同时输出到终端（AI 调试）与前端 console（用户直接观察）
// ----------------------------------------------------------------------------
// - 终端 eprintln!：供 AI/开发者在终端调试
// - 前端 console：通过 Tauri 事件 log://backend 转发，用户在 webview console 观察
//   导入任务跑在单一常驻 worker 线程，用 thread-local 持有 AppHandle，
//   使 llm/annotate/scope 等子模块无需改签名即可把日志转发到前端。
// ============================================================================
use std::cell::RefCell;
use std::sync::Arc;

use crate::events::EventSink;

/// 后端→前端日志事件名（前端 App.jsx 监听后 console.log 到 webview console）
pub const LOG_EVENT: &str = "log://backend";

thread_local! {
    static SINK: RefCell<Option<Arc<dyn EventSink>>> = const { RefCell::new(None) };
}

/// 在导入 worker 线程内调用（run_job 开头），供该线程内所有模块转发日志到前端
pub fn set_sink(sink: Arc<dyn EventSink>) {
    SINK.with(|a| *a.borrow_mut() = Some(sink));
}

/// 统一日志：终端（AI 调试）+ 前端 console（用户观察）
pub fn log(msg: &str) {
    eprintln!("{}", msg);
    SINK.with(|a| {
        if let Some(ref sink) = *a.borrow() {
            sink.emit(LOG_EVENT, serde_json::json!(msg));
        }
    });
}
