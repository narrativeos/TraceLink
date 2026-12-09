// ============================================================================
// 鉴权门集成测试（TRACELINK_API_TOKEN 共享令牌）
// ----------------------------------------------------------------------------
// 用 tower::ServiceExt::oneshot 直接打 router，不起真实端口：
//   ① 未设令牌 → 直通（本机默认形态）
//   ② 设了令牌 + 无凭证 → 401
//   ③ 设了令牌 + Bearer → 200
//   ④ 设了令牌 + ?token=（SSE 同款姿势）→ 200
//   ⑤ SSE 事件频道匿名可读（EventSource 不带自定义头）
// ============================================================================
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use api_server::routes;
use api_server::state::AppState;

/// env 是进程级的：令牌相关测试必须串行（router() 在构造时读 env）。
static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// paths::HOME 是进程级 OnceLock：首个测试定根，后续共享（测试只要求库可用，
/// 不要求隔离——list_standards 等只读断言对新库同样成立）。
fn test_state() -> std::sync::Arc<AppState> {
    let dir = std::path::PathBuf::from("/tmp/tracelink-auth-test");
    std::fs::create_dir_all(&dir).ok();
    std::env::set_var("TRACELINK_HOME", &dir);
    std::sync::Arc::new(AppState::from_env())
}

async fn post(router: axum::Router, uri: &str, body: &str) -> (StatusCode, String) {
    let resp = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn no_token_means_open() {
    let _guard = ENV_LOCK.lock().await;
    std::env::remove_var("TRACELINK_API_TOKEN");
    let state = test_state();
    let (status, body) = post(routes::router(state), "/api/list_standards", "{}").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"data\""), "应返回 data: {body}");
}

#[tokio::test]
async fn token_set_requires_credentials() {
    let _guard = ENV_LOCK.lock().await;
    std::env::set_var("TRACELINK_API_TOKEN", "smoke-token");
    let state = test_state();
    let (status, body) = post(routes::router(state), "/api/list_standards", "{}").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body.contains("unauthorized"), "应说明原因: {body}");
}

#[tokio::test]
async fn bearer_token_passes() {
    let _guard = ENV_LOCK.lock().await;
    std::env::set_var("TRACELINK_API_TOKEN", "smoke-token");
    let state = test_state();
    let router = routes::router(state);
    let resp = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/list_standards")
                .header("content-type", "application/json")
                .header("authorization", "Bearer smoke-token")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn query_token_passes() {
    let _guard = ENV_LOCK.lock().await;
    std::env::set_var("TRACELINK_API_TOKEN", "smoke-token");
    let state = test_state();
    let (status, _) = post(
        routes::router(state),
        "/api/list_standards?token=smoke-token",
        "{}",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn sse_channel_is_anonymous_public() {
    let _guard = ENV_LOCK.lock().await;
    std::env::set_var("TRACELINK_API_TOKEN", "smoke-token");
    let state = test_state();
    let resp = routes::router(state)
        .oneshot(
            Request::builder()
                .uri("/api/events/import/progress")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    // SSE 建立成功（200 + event-stream），不因缺令牌 401
    assert_eq!(resp.status(), StatusCode::OK);
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(ctype.contains("text/event-stream"), "应为 SSE: {ctype}");
}
