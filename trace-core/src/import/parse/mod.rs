// ============================================================================
// 解析链路：TraceLink 自己向 MinerU / Popo 提交任务并自持产物
// ----------------------------------------------------------------------------
// 设计真源：`PARSE_PIPELINE_DESIGN.md`（P0 = WP-A 客户端层 + WP-B 产物自有存储）
// 契约要点（2026-10-18 真机实测）：
//   MinerU 4.0.1 @8401：`POST /v1/parse/jobs`（`local` source 需 `features.sources` 含 `local`）
//     → `GET /v1/parse/jobs/{id}` → `GET /v1/files/{file_id}/content`；可取消 `DELETE /v1/parse/jobs/{id}`
//   Popo 1.1.0 @8412：`POST /tasks/folder`（multipart form：folder / model / doc_id / output_format）
//     → `GET /tasks/{id}` → `GET /tasks/{id}/result`；**无 cancel 端点**
// 诚实边界：job/task id 是服务进程内状态，服务重启即全部失效（官方契约）⇒ 续跑只能
//   「先 attach，失败即重投」，不得假装可恢复。
// ============================================================================
pub mod artifacts;
pub mod mineru_client;
pub mod pipeline;
pub mod popo_client;
pub mod settings;

use std::fmt;

/// 解析通道错误分类。错误必须可归因：前端要能给「服务没起 / 未开 local source /
/// 任务失败 / 超时」这类可操作提示，而不是统一一句「解析失败」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// 连不上（服务未启动 / 端口错 / DNS）
    Unreachable,
    /// 请求超时（含读超时）
    Timeout,
    /// 请求被拒（400 / 422：参数非法、source 类型不支持、model 不支持）
    Rejected,
    /// 资源不存在（404：job/task id 失效 —— 服务重启后必然如此）
    NotFound,
    /// 服务暂不可用（503：模型预加载未完成 / Popo DB 断）
    Unavailable,
    /// 服务端执行失败（5xx 或任务终态 `failed`）
    ServiceFailed,
    /// 响应结构不符合契约（缺字段、类型不符）
    Protocol,
    /// 本地读写失败
    Io,
    /// 用户取消
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct ParseError {
    pub kind: ErrorKind,
    pub message: String,
}

impl ParseError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
    pub fn unreachable(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unreachable, msg)
    }
    pub fn protocol(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Protocol, msg)
    }
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "已取消")
    }
    pub fn is_cancelled(&self) -> bool {
        self.kind == ErrorKind::Cancelled
    }
    /// 给任务 error 字段用的一行文本（含分类前缀，便于事后归因）
    pub fn label(&self) -> String {
        format!("[{}] {}", kind_tag(self.kind), self.message)
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.label())
    }
}

impl std::error::Error for ParseError {}

impl From<std::io::Error> for ParseError {
    fn from(e: std::io::Error) -> Self {
        Self::new(ErrorKind::Io, format!("本地读写失败: {e}"))
    }
}

fn kind_tag(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Unreachable => "服务不可达",
        ErrorKind::Timeout => "超时",
        ErrorKind::Rejected => "请求被拒",
        ErrorKind::NotFound => "任务不存在",
        ErrorKind::Unavailable => "服务暂不可用",
        ErrorKind::ServiceFailed => "服务端失败",
        ErrorKind::Protocol => "响应契约不符",
        ErrorKind::Io => "本地读写",
        ErrorKind::Cancelled => "已取消",
    }
}

/// HTTP 状态码 → 分类（`body` 目前只用于日志上下文，分类只看状态码）
pub fn classify_status(status: u16, _body: &str) -> ErrorKind {
    match status {
        400 | 422 => ErrorKind::Rejected,
        401 | 403 => ErrorKind::Rejected,
        404 => ErrorKind::NotFound,
        502..=504 => ErrorKind::Unavailable,
        _ if status >= 500 => ErrorKind::ServiceFailed,
        _ => ErrorKind::Rejected,
    }
}

/// 把 `ureq` 错误翻成分好类的 `ParseError`（传输层错误按超时/不可达分流）
pub fn from_ureq(e: ureq::Error) -> ParseError {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp
                .into_string()
                .unwrap_or_default()
                .chars()
                .take(400)
                .collect::<String>();
            let kind = classify_status(code, &body);
            let msg = if body.trim().is_empty() {
                format!("HTTP {code}")
            } else {
                format!("HTTP {code}: {body}")
            };
            ParseError::new(kind, msg)
        }
        ureq::Error::Transport(t) => {
            let s = t.to_string();
            let lower = s.to_lowercase();
            if lower.contains("timed out") || lower.contains("timeout") {
                ParseError::new(ErrorKind::Timeout, s)
            } else {
                ParseError::new(ErrorKind::Unreachable, s)
            }
        }
    }
}

/// 轮询节奏：起始 `poll_ms`，×1.6 递增，封顶 30s（MinerU 官方建议最大 30s 间隔）。
/// 抽成纯函数便于单测（轮询本身在客户端里跑）。
pub fn next_poll_delay_ms(current_ms: u64) -> u64 {
    (current_ms * 8 / 5).clamp(500, 30_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_classification() {
        // 400 = 参数非法（如 ocr_mode 非法、source 类型不支持）
        assert_eq!(classify_status(400, ""), ErrorKind::Rejected);
        // 404 = job/task id 失效（服务重启后必然如此）
        assert_eq!(classify_status(404, ""), ErrorKind::NotFound);
        // 503 = 模型预加载未完成 / Popo DB 断
        assert_eq!(classify_status(503, ""), ErrorKind::Unavailable);
        assert_eq!(classify_status(500, ""), ErrorKind::ServiceFailed);
        assert_eq!(classify_status(418, ""), ErrorKind::Rejected);
    }

    #[test]
    fn error_label_carries_category_for_attribution() {
        let e = ParseError::new(ErrorKind::Unreachable, "connection refused");
        assert_eq!(e.label(), "[服务不可达] connection refused");
        assert_eq!(e.kind, ErrorKind::Unreachable);
    }

    #[test]
    fn poll_backoff_grows_and_caps() {
        assert_eq!(next_poll_delay_ms(1000), 1600);
        assert_eq!(next_poll_delay_ms(20_000), 30_000);
        assert_eq!(next_poll_delay_ms(30_000), 30_000, "封顶 30s");
        assert_eq!(next_poll_delay_ms(100), 500, "下限 500ms 不打爆服务");
    }
}
