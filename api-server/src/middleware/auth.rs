// ============================================================================
// 鉴权门（TRACELINK_API_TOKEN 共享令牌，v1）
// ----------------------------------------------------------------------------
// 形态选择：LangFixer 的网关鉴权（评审令牌 / 会话 cookie / 租户）是为多租户
// 评审场景设计的；TraceLink 是自托管小团队工具，v1 用「共享令牌门」即可：
//   - TRACELINK_API_TOKEN 未设 → 全开放（本机默认，与桌面端零差异）；
//   - 设了 → POST /api/* 要求 Authorization: Bearer <token> 或 ?token=<token>。
// SSE 事件频道（/api/events/*）保持匿名可读：EventSource 不能带自定义头，
// 且事件负载只有进度/状态，敏感度低；改写类命令才过门。
// ============================================================================
use axum::extract::Request;
use axum::http::header;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// 鉴权中间件：State 为 `Option<String>`（None = 未设令牌，直通）。
pub async fn auth_gate(
    axum::extract::State(token): axum::extract::State<Option<String>>,
    req: Request,
    next: Next,
) -> Response {
    let Some(expected) = token.as_deref().filter(|t| !t.is_empty()) else {
        return next.run(req).await; // 未设令牌：零变化直通
    };

    let path = req.uri().path();
    if !path.starts_with("/api/") || path.starts_with("/api/events/") {
        return next.run(req).await; // 静态资源与 SSE 事件不过门
    }

    let bearer_ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| t == expected);

    let query_ok = req
        .uri()
        .query()
        .and_then(|q| {
            q.split('&').find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                (k == "token").then_some(v)
            })
        })
        .is_some_and(|t| t == expected);

    if bearer_ok || query_ok {
        return next.run(req).await;
    }

    (
        StatusCode::UNAUTHORIZED,
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"error":"unauthorized: 需要 Bearer 令牌或 ?token="}"#,
    )
        .into_response()
}
