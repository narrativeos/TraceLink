// ============================================================================
// api-server 入口（WP-4：web 端的后端，Axum）
// ----------------------------------------------------------------------------
// 三位一体中的 web 端：浏览器连这个服务，与桌面端共用 trace-core 引擎。
// 路由命名与 156 个 Tauri 命令一一对应（POST /api/<cmd> ↔ <cmd>），不发明新语义。
// 事件订阅：GET /api/events/<channel>（SSE），频道名与 Tauri 事件名一致。
// 静态资源：web-ui/dist 由本服务直接服务（LangFixer 同姿势）。
// ============================================================================
use std::sync::Arc;

use api_server::{routes, state::AppState};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(4802);

    let state = Arc::new(AppState::from_env());

    let app = routes::router(state);

    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
    tracing::info!("TraceLink api-server 监听 {addr}");
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
