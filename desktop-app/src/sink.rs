// ============================================================================
// Tauri AppHandle → trace_core::events::EventSink 适配（WP-2）
// ----------------------------------------------------------------------------
// 引擎侧只认识 EventSink；desktop-app 在此注入 Tauri 事件实现。
// 事件名与拆分前一致（trace-core::events::event_names::*），前端 listen 频道不变。
// ============================================================================
use serde_json::Value;
use tauri::{AppHandle, Emitter};
use trace_core::events::EventSink;

/// AppHandle 包装：`emit(event, payload)` → Tauri 事件
#[derive(Clone)]
pub struct AppSink(pub AppHandle);

impl EventSink for AppSink {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.0.emit(event, payload);
    }
}

/// 便捷：`AppHandle → Arc<AppSink>`
pub fn sink(app: &AppHandle) -> std::sync::Arc<AppSink> {
    std::sync::Arc::new(AppSink(app.clone()))
}
