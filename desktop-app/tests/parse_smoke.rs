// ============================================================================
// 解析链路冒烟（P0 直投）：真打 MinerU + Popo，不 mock
// ----------------------------------------------------------------------------
// 为什么单独一个文件：单测测的是「我们对契约的理解」（null 占位、状态分类、错误归类），
// 这里测的是「契约本身有没有变」——版本升级把 `local` source 摘掉、multipart 字段改名、
// result 少 tree 字段，单测一个都抓不到。
//
// 默认 `#[ignore]`：CI 上没有这两个服务。跑法：
//   TRACELINK_MINERU_URL=http://127.0.0.1:8401 \
//   TRACELINK_POPO_URL=http://127.0.0.1:8412 \
//   TRACELINK_SMOKE_PDF=/path/to/one-page.pdf \
//   cargo test --test parse_smoke -- --ignored --nocapture
//
// 前置条件契约与 tests/helpers/real-data.mjs 同语义：缺环境变量 / 服务不可达 ⇒
// 打印 `SKIP: <原因>` 并 pass（不是 fail —— 「服务没起」不是代码的错，但也不许当成通过）。
// ============================================================================
use std::path::PathBuf;
use std::time::{Duration, Instant};

use trace_core::import::parse::artifacts::{
    doc_id_for, sha256_hex_of_file, tree_stats, ArtifactDir,
};
use trace_core::import::parse::mineru_client::MinerUClient;
use trace_core::import::parse::popo_client::PopoClient;
use trace_core::import::parse::{ErrorKind, ParseError};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn skip(reason: &str) {
    println!("SKIP: {reason}");
}

#[test]
#[ignore]
fn parse_pipeline_smoke() {
    let mineru_url = match env("TRACELINK_MINERU_URL") {
        Some(v) => v,
        None => return skip("未设置 TRACELINK_MINERU_URL（解析冒烟需要真实 MinerU 服务）"),
    };
    let popo_url = match env("TRACELINK_POPO_URL") {
        Some(v) => v,
        None => return skip("未设置 TRACELINK_POPO_URL（解析冒烟需要真实 Popo 服务）"),
    };
    let pdf = match env("TRACELINK_SMOKE_PDF") {
        Some(v) => v,
        None => return skip("未设置 TRACELINK_SMOKE_PDF（需要一个真实 PDF 才能测整链路）"),
    };
    let pdf_path = PathBuf::from(&pdf);
    if !pdf_path.is_file() {
        return skip(&format!("TRACELINK_SMOKE_PDF 指向的文件不存在: {pdf}"));
    }

    let mc = MinerUClient::new(&mineru_url, env("TRACELINK_MINERU_API_KEY"), 60);
    let health = match mc.health() {
        Ok(h) => h,
        Err(e) => return skip(&format!("MinerU 不可达（{mineru_url}）: {}", e.message)),
    };
    println!("MinerU version={} sources={:?}", health.version, health.sources);
    if !health.supports_local_source() {
        return skip(&format!(
            "MinerU 未开启 local source（sources={:?}）⇒ 本机直投需要服务端以 --allow-local-source 启动",
            health.sources
        ));
    }

    let pc = PopoClient::new(&popo_url, 60);
    let phealth = match pc.health() {
        Ok(h) => h,
        Err(e) => return skip(&format!("Popo 不可达（{popo_url}）: {}", e.message)),
    };
    println!(
        "Popo version={} queue={} workers={}",
        phealth.version, phealth.queue_length, phealth.workers_active
    );

    // ---- 契约点 1：失效 id 必须归成 NotFound（续跑据此重投，不能当成「还在跑」）----
    match mc.job("tracelink-smoke-dead-job") {
        Err(e) => assert_eq!(e.kind, ErrorKind::NotFound, "失效 job id 应归 NotFound，实际 {e:?}"),
        Ok(s) => panic!("失效 job id 竟然可查: {s:?}"),
    }
    match pc.status("tracelink-smoke-dead-task") {
        Err(e) => assert_eq!(e.kind, ErrorKind::NotFound, "失效 task id 应归 NotFound，实际 {e:?}"),
        Ok(s) => panic!("失效 task id 竟然可查: {s:?}"),
    }

    // ---- 产物目录用临时 root，不污染 ~/.TraceLink ----
    let stamp =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("tracelink-parse-smoke-{stamp}"));
    let pdf_sha = sha256_hex_of_file(&pdf_path).expect("读 PDF 失败");
    let name = pdf_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "doc".into());
    let doc_id = doc_id_for(&name, &pdf_sha[..8]);
    let dir = ArtifactDir::new(&root, &doc_id);
    dir.ensure().expect("建产物目录失败");

    // ---- MinerU：本机直投 ⇒ 轮询到终态 ⇒ 只下载稳定产物 ----
    let formats: Vec<String> = vec!["markdown".to_string(), "middle_json".to_string()];
    let submitted =
        mc.submit_local(&pdf_path, "standard", "auto", &formats).expect("MinerU 本机直投失败");
    println!("MinerU job={} status={}", submitted.job_id, submitted.status);
    let job = mc
        .wait_terminal(&submitted.job_id, 1000, Instant::now() + Duration::from_secs(600), &|| {
            false
        })
        .expect("MinerU 轮询失败");
    let errs: Vec<Option<String>> = job.files.iter().map(|f| f.error.clone()).collect();
    assert_eq!(job.status, "completed", "MinerU 未成功: {errs:?}");
    assert!(!job.files.is_empty(), "MinerU 终态但没有任何文件条目");
    for f in &job.files {
        for o in &f.outputs {
            assert!(!o.file_id.is_empty(), "契约里的 null 占位漏进了 outputs（解析器退化）");
        }
    }
    let mut downloaded: Vec<String> = Vec::new();
    for f in &job.files {
        for o in &f.outputs {
            let target = match o.format.as_str() {
                "middle_json" => "middle_json.json",
                "markdown" => "markdown.md",
                other => {
                    println!("（按 P0 策略跳过非稳定产物格式: {other}）");
                    continue;
                }
            };
            let written =
                mc.download(&o.file_id, &dir.path(target), o.bytes).expect("下载产物失败");
            assert!(written > 0, "产物 {target} 是 0 字节");
            downloaded.push(target.to_string());
        }
    }
    assert!(downloaded.contains(&"middle_json.json".to_string()), "服务端没给 middle_json");
    assert!(downloaded.contains(&"markdown.md".to_string()), "服务端没给 markdown");

    let raw = std::fs::read_to_string(dir.path("middle_json.json")).expect("读 middle_json");
    let middle: serde_json::Value = raw.parse().expect("middle_json 不是合法 JSON");
    assert!(middle.is_object(), "middle_json 顶层应为对象");
    let md = std::fs::read_to_string(dir.path("markdown.md")).expect("读 markdown");
    assert!(!md.trim().is_empty(), "markdown 为空 ⇒ 该 PDF 没有可用文本证据");
    let sha = dir.stable_sha256().expect("稳定产物哈希失败");
    assert_eq!(sha.len(), 64, "复合哈希应是 sha256 hex");

    // ---- Popo：work 区只放 middle_json.json（清空重建）----
    let work = dir.prepare_popo_work().expect("准备 Popo 工作区失败");
    assert!(work.join("middle_json.json").is_file(), "work 区缺 middle_json.json");
    let task_id =
        pc.submit_folder(&work, "mineru", Some(&doc_id), "json").expect("Popo 文件夹提交失败");
    println!("Popo task={task_id}");
    let st = pc
        .wait_terminal(&task_id, 2000, Instant::now() + Duration::from_secs(900), &|| false)
        .expect("Popo 轮询失败");
    assert_eq!(st.status, "completed", "Popo 任务未成功: {:?}", st.error);
    let result: serde_json::Value = pc.result(&task_id).expect("Popo 结果不可用");
    let tree = result.get("tree").expect("Popo 结果缺 tree");
    assert!(tree.is_object() || tree.is_array(), "tree 结构异常");
    dir.write_json("popo_result.json", &result).expect("写 popo_result 失败");
    dir.write_json("popo_task.json", &serde_json::json!({ "task_id": task_id, "model": "mineru" }))
        .expect("写 popo_task 失败");

    let stats = tree_stats(&result);
    println!("tree_stats={stats}");
    assert!(stats["node_count"].as_i64().unwrap_or(0) > 0, "树节点数为 0 ⇒ 结果不可用作对齐证据");
    for f in ["middle_json.json", "markdown.md", "popo_result.json", "popo_task.json"] {
        assert!(dir.path(f).is_file(), "产物目录缺 {f}");
    }
    println!("OK: 解析冒烟通过 doc_id={doc_id} artifact_sha={sha} dir={}", dir.dir.display());
}

/// 活体错误分类：地址合法但端口没人听 ⇒ 必须是 Unreachable（前端据此提示「服务没起」）
#[test]
#[ignore]
fn parse_error_classification_live() {
    let url = match env("TRACELINK_MINERU_URL") {
        Some(v) => v,
        None => return skip("未设置 TRACELINK_MINERU_URL"),
    };
    let host = url.trim_end_matches('/').replacen("http://", "", 1);
    let dead = format!("http://{host}:1");
    let c = MinerUClient::new(&dead, None, 10);
    let e: ParseError = c.health().unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unreachable, "空端口应归 Unreachable，实际 {e:?}");
    println!("OK: 空端口归类 Unreachable");
}

// 流水线级冒烟（run_parse_job_core + 真迁移库）在 src/import/parse/pipeline.rs 的
// #[ignore] 单测里：那层要用 crate::db（crate 私有模块），集成测试进不去。
