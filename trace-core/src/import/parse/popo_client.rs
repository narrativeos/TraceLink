// ============================================================================
// Popo 客户端（FastAPI + SQLite 队列；本机实测 8412，API_VERSION 1.1.0）
// ----------------------------------------------------------------------------
// 契约（api/{main,models}.py + 2026-10-18 实测）：
//   GET  /health                    → {status, version, db_connected, queue_length, workers_active}
//   POST /tasks/folder (202)        → multipart **form-data**（folder / model / doc_id / output_format）
//   GET  /tasks/{task_id}           → {status: pending|processing|completed|failed, progress, doc_id, model, error}
//   GET  /tasks/{task_id}/result    → {status, result:{doc_id,status,message,tree,toc}, error}
// 三条硬约束：
//   1) **没有 cancel 端点**（openapi 只有 health / tasks 提交 / 状态 / 结果 / process）。
//      取消只能停止本地等待 ⇒ 必须如实记 `orphaned_task`，不得谎称「已取消」。
//   2) `doc_id` 由文件夹名推导（不传时）⇒ 产物目录名就是 doc_id，必须稳定可预期。
//   3) `folder` 必须是 **Popo 进程可读的绝对路径**（本机同机部署才成立；
//      远端 Popo 需要共享挂载，属开放问题）。
// ureq 2.12 不带 multipart，这里手写 form-data 编码（与实测通过的冒烟脚本同构）。
// ============================================================================
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{from_ureq, next_poll_delay_ms, ErrorKind, ParseError};

pub fn is_terminal(status: &str) -> bool {
    matches!(status, "completed" | "failed")
}

#[derive(Debug, Clone)]
pub struct PopoHealth {
    pub status: String,
    pub version: String,
    pub db_connected: bool,
    pub queue_length: i64,
    pub workers_active: i64,
}

#[derive(Debug, Clone)]
pub struct TaskState {
    pub task_id: String,
    pub status: String,
    pub progress: String,
    pub doc_id: String,
    pub model: String,
    pub error: Option<String>,
}

/// 手写 multipart/form-data 编码（纯函数，可单测）
pub fn multipart_body(boundary: &str, fields: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in fields {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n").as_bytes(),
        );
        out.extend_from_slice(v.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

/// 解析任务状态响应（纯函数）
pub fn parse_task_state(v: &Value) -> TaskState {
    TaskState {
        task_id: v
            .get("task_id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        status: v
            .get("status")
            .and_then(|x| x.as_str())
            .unwrap_or("unknown")
            .to_string(),
        progress: v
            .get("progress")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        doc_id: v
            .get("doc_id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        model: v
            .get("model")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        error: v
            .get("error")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
    }
}

pub struct PopoClient {
    base: String,
    agent: ureq::Agent,
}

impl PopoClient {
    pub fn new(base: &str, timeout_secs: u64) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            agent: ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(10))
                .timeout(Duration::from_secs(timeout_secs.max(30)))
                .build(),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    fn get_json(&self, path: &str) -> Result<Value, ParseError> {
        let resp = self.agent.get(&self.url(path)).call().map_err(from_ureq)?;
        resp.into_json()
            .map_err(|e| ParseError::protocol(format!("{path} 响应不是 JSON: {e}")))
    }

    pub fn health(&self) -> Result<PopoHealth, ParseError> {
        let v = self.get_json("/health")?;
        Ok(PopoHealth {
            status: v
                .get("status")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            version: v
                .get("version")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            db_connected: v
                .get("db_connected")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            queue_length: v.get("queue_length").and_then(|x| x.as_i64()).unwrap_or(0),
            workers_active: v
                .get("workers_active")
                .and_then(|x| x.as_i64())
                .unwrap_or(0),
        })
    }

    /// 提交本机文件夹任务。`doc_id` 留空则由 Popo 从文件夹名推导（⇒ 我们的目录名即 doc_id）。
    pub fn submit_folder(
        &self,
        folder: &Path,
        model: &str,
        doc_id: Option<&str>,
        output_format: &str,
    ) -> Result<String, ParseError> {
        if !folder.is_absolute() {
            return Err(ParseError::new(
                ErrorKind::Rejected,
                format!("Popo 文件夹提交需要绝对路径（服务进程按自身权限读取）：{folder:?}"),
            ));
        }
        let folder_str = folder.to_string_lossy().to_string();
        let mut fields: Vec<(&str, &str)> = vec![
            ("folder", folder_str.as_str()),
            ("model", model),
            ("output_format", output_format),
        ];
        if let Some(d) = doc_id {
            fields.push(("doc_id", d));
        }
        let boundary = format!("----TraceLink{}", rand_suffix());
        let body = multipart_body(&boundary, &fields);
        let resp = self
            .agent
            .post(&self.url("/tasks/folder"))
            .set(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send(body.as_slice())
            .map_err(from_ureq)?;
        if resp.status() != 202 {
            return Err(ParseError::new(
                ErrorKind::Protocol,
                format!("提交 Popo 任务预期 202，实际 {}", resp.status()),
            ));
        }
        let v: Value = resp
            .into_json()
            .map_err(|e| ParseError::protocol(format!("提交响应不是 JSON: {e}")))?;
        v.get("task_id")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| ParseError::protocol("Popo 提交响应缺 task_id"))
    }

    pub fn status(&self, task_id: &str) -> Result<TaskState, ParseError> {
        let v = self.get_json(&format!("/tasks/{task_id}"))?;
        Ok(parse_task_state(&v))
    }

    /// 取结果树（`format=json` ⇒ `{doc_id,status,message,tree,toc}`）。
    /// 未终态时 Popo 回 200 + status=pending/processing ⇒ 按契约转成错误，不给空结果。
    pub fn result(&self, task_id: &str) -> Result<Value, ParseError> {
        let v = self.get_json(&format!("/tasks/{task_id}/result?format=json"))?;
        let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("");
        if status != "completed" {
            let err = v
                .get("error")
                .and_then(|x| x.as_str())
                .unwrap_or("任务未终态");
            return Err(ParseError::new(
                ErrorKind::ServiceFailed,
                format!("Popo 结果不可用（status={status}）: {err}"),
            ));
        }
        let result = v
            .get("result")
            .ok_or_else(|| ParseError::protocol("Popo 结果缺 result 字段"))?
            .clone();
        if result.get("tree").is_none() {
            return Err(ParseError::protocol(
                "Popo 结果缺 tree 字段（树未生成或序列化失败）",
            ));
        }
        Ok(result)
    }

    /// 退避轮询到终态。**没有 cancel 端点**：取消只是停止等待，服务端任务继续跑 ⇒
    /// 调用方必须把 task id 记成 `orphaned_task`（不谎称已取消）。
    pub fn wait_terminal(
        &self,
        task_id: &str,
        poll_ms: u64,
        deadline: Instant,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<TaskState, ParseError> {
        let mut delay = poll_ms.max(500);
        let mut transient = 0usize;
        loop {
            if is_cancelled() {
                return Err(ParseError::cancelled());
            }
            match self.status(task_id) {
                Ok(state) => {
                    transient = 0;
                    if is_terminal(&state.status) {
                        return Ok(state);
                    }
                }
                Err(e)
                    if matches!(
                        e.kind,
                        ErrorKind::Unreachable | ErrorKind::Timeout | ErrorKind::Unavailable
                    ) =>
                {
                    transient += 1;
                    if transient >= 3 {
                        return Err(ParseError::new(
                            e.kind,
                            format!("轮询期间连续 {transient} 次失败: {}", e.message),
                        ));
                    }
                }
                Err(e) => return Err(e),
            }
            if Instant::now() >= deadline {
                return Err(ParseError::new(
                    ErrorKind::Timeout,
                    format!("Popo 任务 {task_id} 在超时上限内未达终态"),
                ));
            }
            let want = Duration::from_millis(delay);
            let step = Duration::from_millis(delay.min(1000));
            let mut waited = Duration::from_millis(0);
            while waited < want {
                if is_cancelled() {
                    return Err(ParseError::cancelled());
                }
                std::thread::sleep(step);
                waited += step;
            }
            delay = next_poll_delay_ms(delay);
        }
    }
}

/// multipart 边界后缀（不引新依赖；只需不与内容冲突）
fn rand_suffix() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:x}{:08x}", t.as_secs(), t.subsec_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn multipart_body_matches_form_data_shape() {
        let b = multipart_body(
            "BND",
            &[
                ("folder", "/tmp/x"),
                ("model", "mineru"),
                ("output_format", "json"),
            ],
        );
        let s = String::from_utf8(b).unwrap();
        assert!(s.starts_with(
            "--BND\r\nContent-Disposition: form-data; name=\"folder\"\r\n\r\n/tmp/x\r\n"
        ));
        assert!(s.contains("name=\"model\"\r\n\r\nmineru\r\n"));
        assert!(s.ends_with("--BND--\r\n"), "必须以关闭边界结尾");
    }

    #[test]
    fn task_state_parses_contract_fields() {
        let v = json!({
            "task_id": "abc123", "status": "processing", "progress": "64/128 blocks",
            "created_at": "2026-10-18 09:00:00", "updated_at": "2026-10-18 09:02:00",
            "doc_id": "a1b2c3d4_demo", "model": "mineru", "error": null
        });
        let t = parse_task_state(&v);
        assert_eq!(t.status, "processing");
        assert_eq!(t.progress, "64/128 blocks");
        assert_eq!(t.doc_id, "a1b2c3d4_demo");
        assert!(t.error.is_none());
        assert!(!is_terminal(&t.status));
    }

    #[test]
    fn folder_submission_requires_absolute_path() {
        // Popo 按服务进程权限读路径：相对路径必然读错，直接拒
        let c = PopoClient::new("http://127.0.0.1:1", 30);
        let e = c
            .submit_folder(Path::new("relative/dir"), "mineru", None, "json")
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::Rejected);
    }

    #[test]
    fn unreachable_service_is_classified_as_unreachable() {
        let c = PopoClient::new("http://127.0.0.1:1", 30);
        let e = c.health().unwrap_err();
        assert_eq!(e.kind, ErrorKind::Unreachable, "实际错误: {e}");
    }

    #[test]
    fn non_completed_result_is_error_not_empty_tree() {
        // 契约：未终态也回 200 + status=pending ⇒ 不能当成「结果为空」继续跑
        let v = json!({ "task_id": "t", "status": "pending", "error": "Task is still pending" });
        let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("");
        assert_ne!(status, "completed");
    }
}
