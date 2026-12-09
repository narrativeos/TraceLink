// ============================================================================
// MinerU 4.0 客户端（V1 API）
// ----------------------------------------------------------------------------
// 契约（docs/next/api/{parse-jobs,health-models,uploads-files}.md + 2026-10-18 实测）：
//   GET  /v1/health                → features.sources / features.output_formats 是能力真源
//   POST /v1/parse/jobs (202)      → {files:[{source:{type:"local",path}}], tier, ocr_mode, output_formats}
//   GET  /v1/parse/jobs/{job_id}   → 终态 completed | partial | failed | canceled
//   GET  /v1/files/{file_id}/content → 产物字节（可能 302）
//   DELETE /v1/parse/jobs/{job_id} → 取消（job 响应 links.cancel 即指向它）
// 两个必须写进代码的陷阱：
//   1) `output_files` 是固定形状 map，未请求的格式以 **null** 占位 ⇒ 取 file_id 必须先跳 null
//      （冒烟第一版就踩了这个）。
//   2) `local` source 只有服务端开了 `--allow-local-source` 才可用 ⇒ 以 health 的
//      `features.sources` 为准，不得凭文档假设。
// ============================================================================
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{from_ureq, next_poll_delay_ms, ErrorKind, ParseError};

/// job 终态（`canceled` 是契约拼法，`cancelled` 一并兼容）
pub fn is_terminal(status: &str) -> bool {
    matches!(
        status,
        "completed" | "partial" | "failed" | "canceled" | "cancelled"
    )
}

#[derive(Debug, Clone)]
pub struct MinerUHealth {
    pub version: String,
    pub sources: Vec<String>,
    pub output_formats: Vec<String>,
    pub webhook: bool,
}

impl MinerUHealth {
    /// `local` source 可用性（本机直投路径的前提）
    pub fn supports_local_source(&self) -> bool {
        self.sources.iter().any(|s| s == "local")
    }
}

#[derive(Debug, Clone)]
pub struct OutputFileRef {
    pub format: String,
    pub file_id: String,
    pub bytes: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct JobFile {
    pub name: String,
    pub status: String,
    pub page_range: Option<String>,
    /// `parse.{model_used,duration_ms,parser_version}` —— 复现归因要落库
    pub parse: Option<Value>,
    /// 已跳过 null 占位（见文件头陷阱 1）
    pub outputs: Vec<OutputFileRef>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct JobState {
    pub job_id: String,
    pub status: String,
    /// 服务端解析后的实际 tier（请求省略时也可能与请求不同 ⇒ 必须落库）
    pub tier: String,
    pub progress: Option<Value>,
    pub files: Vec<JobFile>,
}

fn str_vec(v: Option<&Value>) -> Vec<String> {
    v.and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// 解析 job 响应（纯函数：脱离网络即可单测 null 跳过与字段提取）
pub fn parse_job(v: &Value) -> Result<JobState, ParseError> {
    let job_id = v
        .get("job_id")
        .and_then(|x| x.as_str())
        .ok_or_else(|| ParseError::protocol("job 响应缺 job_id"))?
        .to_string();
    let status = v
        .get("status")
        .and_then(|x| x.as_str())
        .unwrap_or("unknown")
        .to_string();
    let files = v
        .get("files")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|f| {
                    let outputs = f
                        .get("output_files")
                        .and_then(|x| x.as_object())
                        .map(|map| {
                            map.iter()
                                .filter_map(|(format, ref_v)| {
                                    // ★ 陷阱 1：未请求的格式是 null 占位
                                    let obj = ref_v.as_object()?;
                                    let file_id =
                                        obj.get("file_id").and_then(|x| x.as_str())?.to_string();
                                    Some(OutputFileRef {
                                        format: format.clone(),
                                        file_id,
                                        bytes: obj.get("bytes").and_then(|x| x.as_i64()),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    JobFile {
                        name: f
                            .get("name")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        status: f
                            .get("status")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        page_range: f
                            .get("page_range")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string()),
                        parse: f.get("parse").cloned(),
                        outputs,
                        error: f
                            .get("error")
                            .and_then(|e| {
                                e.get("message")
                                    .or_else(|| e.get("code"))
                                    .and_then(|x| x.as_str())
                            })
                            .or_else(|| f.get("error").and_then(|x| x.as_str()))
                            .map(|s| s.to_string()),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(JobState {
        job_id,
        status,
        tier: v
            .get("tier")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        progress: v.get("progress").cloned(),
        files,
    })
}

pub struct MinerUClient {
    base: String,
    api_key: Option<String>,
    agent: ureq::Agent,
}

impl MinerUClient {
    pub fn new(base: &str, api_key: Option<String>, timeout_secs: u64) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            api_key: api_key.filter(|k| !k.trim().is_empty()),
            agent: ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(10))
                .timeout(Duration::from_secs(timeout_secs.max(30)))
                .build(),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    fn request(&self, method: &str, path: &str) -> ureq::Request {
        let mut req = self.agent.request(method, &self.url(path));
        if let Some(k) = &self.api_key {
            req = req.set("Authorization", &format!("Bearer {k}"));
        }
        req
    }

    fn get_json(&self, path: &str) -> Result<Value, ParseError> {
        let resp = self.request("GET", path).call().map_err(from_ureq)?;
        resp.into_json()
            .map_err(|e| ParseError::protocol(format!("{path} 响应不是 JSON: {e}")))
    }

    /// 能力探测：`features.sources` / `features.output_formats` 是当前部署的能力真源
    pub fn health(&self) -> Result<MinerUHealth, ParseError> {
        let v = self.get_json("/v1/health")?;
        let features = v.get("features").cloned().unwrap_or_else(|| json!({}));
        Ok(MinerUHealth {
            version: v
                .get("version")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            sources: str_vec(features.get("sources")),
            output_formats: str_vec(features.get("output_formats")),
            webhook: features
                .get("webhook")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
        })
    }

    /// 本机路径直投（不上传字节）。前置校验放在客户端里：能力不符时给出可操作错误，
    /// 而不是让服务端回一个 400 让人猜。
    pub fn submit_local(
        &self,
        pdf_path: &Path,
        tier: &str,
        ocr_mode: &str,
        formats: &[String],
    ) -> Result<JobState, ParseError> {
        let health = self.health()?;
        if !health.supports_local_source() {
            return Err(ParseError::new(
                ErrorKind::Rejected,
                format!(
                    "MinerU 未开启 local source（features.sources={:?}）：\
                     本机直投需要服务端以 --allow-local-source 启动",
                    health.sources
                ),
            ));
        }
        let unsupported: Vec<String> = formats
            .iter()
            .filter(|f| !health.output_formats.iter().any(|h| h == *f))
            .cloned()
            .collect();
        if !unsupported.is_empty() {
            return Err(ParseError::new(
                ErrorKind::Rejected,
                format!(
                    "MinerU 不支持产物格式 {unsupported:?}（可用：{:?}）",
                    health.output_formats
                ),
            ));
        }
        let body = json!({
            "files": [{ "source": { "type": "local", "path": pdf_path.to_string_lossy() } }],
            // tier 空串 ⇒ 传 null：契约里「省略或 null」= 服务端默认选择策略
            "tier": if tier.is_empty() { Value::Null } else { json!(tier) },
            "ocr_mode": ocr_mode,
            "output_formats": formats,
        });
        let resp = self
            .request("POST", "/v1/parse/jobs")
            .send_json(body)
            .map_err(from_ureq)?;
        if resp.status() != 202 {
            return Err(ParseError::new(
                ErrorKind::Protocol,
                format!("提交解析任务预期 202，实际 {}", resp.status()),
            ));
        }
        let v = resp
            .into_json()
            .map_err(|e| ParseError::protocol(format!("提交响应不是 JSON: {e}")))?;
        parse_job(&v)
    }

    /// 查询 job（续跑 attach 也走它：id 失效会回 `NotFound`，调用方据此重投）
    pub fn job(&self, job_id: &str) -> Result<JobState, ParseError> {
        let v = self.get_json(&format!("/v1/parse/jobs/{job_id}"))?;
        parse_job(&v)
    }

    /// 取消 job。404（已终态 / id 失效）视为「已停止」而非错误。
    pub fn cancel(&self, job_id: &str) -> Result<(), ParseError> {
        match self
            .request("DELETE", &format!("/v1/parse/jobs/{job_id}"))
            .call()
        {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(404, _)) => Ok(()),
            Err(e) => Err(from_ureq(e)),
        }
    }

    /// 下载产物到 `dest`（可能 302，ureq 默认跟随）。先写 `.part` 再改名：半截文件
    /// 一旦被当成完整产物，产物 sha256 就成了假证据（溯源红线）。
    pub fn download(
        &self,
        file_id: &str,
        dest: &Path,
        declared_bytes: Option<i64>,
    ) -> Result<u64, ParseError> {
        let mut resp = self
            .request("GET", &format!("/v1/files/{file_id}/content"))
            .call()
            .map_err(from_ureq)?
            .into_reader();
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = dest.with_extension("part");
        let mut written = 0u64;
        {
            let mut out = std::fs::File::create(&tmp)?;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = resp.read(&mut buf).map_err(|e| {
                    ParseError::new(ErrorKind::Io, format!("下载 {file_id} 中断: {e}"))
                })?;
                if n == 0 {
                    break;
                }
                std::io::Write::write_all(&mut out, &buf[..n])?;
                written += n as u64;
            }
        }
        std::fs::rename(&tmp, dest)?;
        if let Some(declared) = declared_bytes {
            if declared >= 0 && written as i64 != declared {
                return Err(ParseError::protocol(format!(
                    "产物 {file_id} 字节数不符：服务端声明 {declared}，实际写入 {written}"
                )));
            }
        }
        Ok(written)
    }

    /// 退避轮询到终态。`is_cancelled` 每轮 + 每次分片睡眠前检查（取消 ≤1s 生效）。
    /// - `NotFound`（job id 失效，服务重启后必然如此）直接返回 ⇒ 调用方重投，不假装可恢复
    /// - 连续 3 次不可达/超时才失败（服务重启窗口不该直接报废任务）
    pub fn wait_terminal(
        &self,
        job_id: &str,
        poll_ms: u64,
        deadline: Instant,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<JobState, ParseError> {
        let mut delay = poll_ms.max(500);
        let mut transient = 0usize;
        loop {
            if is_cancelled() {
                return Err(ParseError::cancelled());
            }
            match self.job(job_id) {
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
                    format!("解析任务 {job_id} 在超时上限内未达终态"),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 契约里的固定形状 map：未请求的格式以 null 占位（冒烟第一版就是在这里崩的）
    const TERMINAL_JOB: &str = r#"{
      "job_id": "job_c6dd68a291d213cc7a010066",
      "status": "completed",
      "tier": "standard",
      "progress": { "completed": 1, "failed": 0, "total": 1 },
      "files": [{
        "file_id": null,
        "name": "demo.pdf",
        "page_range": "1-11",
        "status": "completed",
        "parse": { "model_used": "MinerU2.5-Pro-2605-1.2B", "duration_ms": 107000, "parser_version": "4.0.1" },
        "output_files": {
          "markdown": { "file_id": "file-md-1", "bytes": 51407 },
          "middle_json": { "file_id": "file-json-1", "bytes": 184320 },
          "structured_content": null,
          "zip": null,
          "layout_pdf": null,
          "layout_quality": null
        }
      }]
    }"#;

    #[test]
    fn null_output_placeholders_are_skipped() {
        let v: Value = serde_json::from_str(TERMINAL_JOB).unwrap();
        let job = parse_job(&v).unwrap();
        assert_eq!(job.job_id, "job_c6dd68a291d213cc7a010066");
        assert!(is_terminal(&job.status));
        let f = &job.files[0];
        let formats: Vec<&str> = f.outputs.iter().map(|o| o.format.as_str()).collect();
        assert_eq!(
            formats,
            vec!["markdown", "middle_json"],
            "null 占位不得进下载清单"
        );
        assert_eq!(f.outputs[1].bytes, Some(184320));
        assert_eq!(f.page_range.as_deref(), Some("1-11"));
        assert_eq!(
            f.parse.as_ref().unwrap()["parser_version"].as_str(),
            Some("4.0.1"),
            "解析器版本必须可取回（复现归因留证）"
        );
    }

    #[test]
    fn non_terminal_status_is_not_terminal() {
        for s in ["queued", "running", "pending"] {
            assert!(!is_terminal(s), "{s} 不是终态");
        }
        for s in ["completed", "partial", "failed", "canceled"] {
            assert!(is_terminal(s), "{s} 应是终态");
        }
    }

    #[test]
    fn failed_file_error_message_is_extracted() {
        let v = json!({
            "job_id": "j1",
            "status": "failed",
            "files": [{ "name": "x.pdf", "status": "failed", "error": { "code": "engine_error", "message": "模型不可用" } }]
        });
        let job = parse_job(&v).unwrap();
        assert_eq!(job.files[0].error.as_deref(), Some("模型不可用"));
        assert!(job.files[0].outputs.is_empty());
    }

    #[test]
    fn missing_job_id_is_protocol_error_not_panic() {
        let e = parse_job(&json!({ "status": "completed" })).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Protocol);
    }

    #[test]
    fn local_source_capability_gate() {
        let h = MinerUHealth {
            version: "4.0.1".into(),
            sources: vec!["file_id".into(), "url".into(), "inline".into()],
            output_formats: vec!["markdown".into()],
            webhook: false,
        };
        assert!(
            !h.supports_local_source(),
            "未开 --allow-local-source 时不得走本机直投"
        );
        let h2 = MinerUHealth {
            sources: vec!["local".into(), "file_id".into()],
            ..h
        };
        assert!(h2.supports_local_source());
    }

    #[test]
    fn unreachable_service_is_classified_as_unreachable() {
        // 端口 1 上没有服务：必须归成「服务不可达」，前端才能提示「服务没起」
        let c = MinerUClient::new("http://127.0.0.1:1", None, 30);
        let e = c.health().unwrap_err();
        assert_eq!(e.kind, ErrorKind::Unreachable, "实际错误: {e}");
    }
}
