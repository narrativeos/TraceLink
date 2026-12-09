// ============================================================================
// LLM 端点的「本地 / 远端」归类（WP-05 · 结论归因落库）
// ----------------------------------------------------------------------------
// 与前端 src/llm/egress.js 是同一套判据的两个副本：JS 侧用于**外发告知**（保存设置前
// 弹确认），本模块用于**结论归因**（把「这条结论由本地还是某个远端主机产出」写进 sessions）。
// 两侧共用 tests/fixtures/endpoint_class.json 做契约测试，任一侧改动都必须让另一侧跟上。
//
// 为什么 Rust 侧手写解析而不复用 ureq 的 URL：ureq 2.x 未公开 URL 解析 API；
// 手写版的每一行都由那份跨语言 fixture 钉住，且**解析失败一律按 remote 处理**（fail closed），
// 宁可多标远端也不把出境写成"本地"。
// ============================================================================

pub const LOCAL: &str = "local";
pub const REMOTE: &str = "remote";
pub const UNCONFIGURED: &str = "unconfigured";

/// 提取归一化主机名：小写、去 IPv6 中括号、去 userinfo 与端口、跳过 WHATWG 的多余前导斜杠
/// （`/v1/chat` 会被判成 host=`v1`，与 WHATWG 一致）。解析不出主机 → None。
pub fn parse_host(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    // 无 scheme 时前端会补 `http://` 再解析；等价于直接取 rest 并吞掉前导斜杠
    let rest = match s.find("://") {
        Some(0) => return None, // `://x`：空 scheme，WHATWG 直接判非法
        Some(i) => {
            if !valid_scheme(&s[..i]) {
                return None; // scheme 含空格等非法字符时 WHATWG 会抛错，不能只取后半段
            }
            &s[i + 3..]
        }
        None => s,
    };
    let rest = rest.trim_start_matches('/');
    let auth_end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let mut auth = &rest[..auth_end];
    if let Some(at) = auth.rfind('@') {
        auth = &auth[at + 1..]; // 去 userinfo
    }
    if auth.is_empty() {
        return None; // `http://` 一类空 authority：WHATWG 直接抛错
    }
    let (host, ipv6) = match auth.strip_prefix('[') {
        Some(stripped) => {
            let close = stripped.find(']')?; // 残缺的 `[::1` 视为解析失败
            (&stripped[..close], true)
        }
        None => match auth.rfind(':') {
            Some(i) => (&auth[..i], false),
            None => (auth, false),
        },
    };
    let host = host.to_lowercase();
    if !valid_host(&host, ipv6) {
        return None;
    }
    Some(host)
}

/// scheme = ALPHA \*( ALPHA / DIGIT / "+" / "-" / "." )
fn valid_scheme(s: &str) -> bool {
    let mut it = s.chars();
    if !matches!(it.next(), Some(c) if c.is_ascii_alphabetic()) {
        return false;
    }
    it.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// WHATWG 的 forbidden host code point 子集（IPv6 字面量允许 `:` 与中括号内的形态）
fn valid_host(h: &str, ipv6: bool) -> bool {
    if h.is_empty() {
        return false;
    }
    h.chars().all(|c| match c {
        '\0'..='\u{1f}'
        | ' '
        | '#'
        | '/'
        | '<'
        | '>'
        | '?'
        | '@'
        | '['
        | '\\'
        | ']'
        | '^'
        | '|'
        | '%' => false,
        ':' => ipv6,
        _ => true,
    })
}

/// 点分 IPv4 回环（127/8）。必须逐段验数字：`127.0.0.1.evil.com` 以 `127.` 开头却是公网域名，
/// 用 `starts_with("127.")` 判本地会把出境写成"本地"（前端 WP-04 即犯过，见契约 fixture）。
fn is_ipv4_loopback(h: &str) -> bool {
    let parts: Vec<&str> = h.split('.').collect();
    if parts.len() < 2 || parts.len() > 4 || parts[0] != "127" {
        return false;
    }
    parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && p.len() <= 3)
        && parts
            .iter()
            .all(|p| p.parse::<u32>().is_ok_and(|v| v <= 255))
}

fn is_loopback(h: &str) -> bool {
    // `::` 与 `0.0.0.0` 是「监听所有网卡」的写法，作为**连接目标**时落到本机，故算本地
    h == "localhost"
        || h == "::"
        || h == "0.0.0.0"
        || h == "::1"
        || h.ends_with(".localhost")
        || is_ipv4_loopback(h)
}

/// 端点类别：`local` / `remote` / `unconfigured`。非空但解析失败 → `remote`（fail closed）。
pub fn classify(raw: &str) -> &'static str {
    let s = raw.trim();
    if s.is_empty() {
        return UNCONFIGURED;
    }
    match parse_host(s) {
        None => REMOTE,
        Some(h) => {
            if is_loopback(&h) {
                LOCAL
            } else {
                REMOTE
            }
        }
    }
}

/// 落库与展示用的归因标签：远端必须带主机名（一条记录要能回答「数据发去了哪里」），
/// 解析失败时保留原值而非静默降级成 local。
pub fn attribution_label(raw: &str) -> String {
    match classify(raw) {
        UNCONFIGURED => UNCONFIGURED.to_string(),
        LOCAL => LOCAL.to_string(),
        _ => {
            let host = parse_host(raw);
            match host {
                Some(h) => format!("remote:{h}"),
                None => format!("remote:{}", raw.trim()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::net_class::{attribution_label, classify, parse_host, LOCAL, REMOTE, UNCONFIGURED};
    use serde_json::Value;

    fn fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../web-ui/tests/fixtures/endpoint_class.json"
        );
        let raw = std::fs::read_to_string(path).expect("契约 fixture 缺失，见 WP-05/H3");
        serde_json::from_str(&raw).expect("契约 fixture 必须是合法 JSON")
    }

    /// 跨语言契约（Rust 侧）：与 src/llm/egress.js 共用 tests/fixtures/endpoint_class.json，
    /// 两侧必须对同一份用例给出同一 host 与同一类别。
    #[test]
    fn endpoint_class_fixture_cases_all_match() {
        let binding = fixture();
        let cases = binding["cases"].as_array().expect("cases 必须是数组");
        assert!(!cases.is_empty());
        let mut bad: Vec<String> = Vec::new();
        for c in cases {
            let url = c["url"].as_str().unwrap();
            let want_host = &c["expect_host"];
            let want_class = c["expect_class"].as_str().unwrap();
            let got_class = classify(url);
            let got_host = parse_host(url);
            let host_ok = if want_host.is_null() {
                got_host.is_none()
            } else {
                got_host.as_deref() == want_host.as_str()
            };
            if got_class != want_class || !host_ok {
                bad.push(format!(
                    "  {url:?} → class={got_class} host={got_host:?}（期望 class={want_class} host={want_host:?}）"
                ));
            }
        }
        assert!(
            bad.is_empty(),
            "{} 条用例与契约不符：\n{}",
            bad.len(),
            bad.join("\n")
        );
    }

    /// 落库/展示用的归因标签：远端必须带上具体主机（一条记录要能回答「数据发去了哪里」）
    #[test]
    fn attribution_label_names_the_remote_host() {
        assert_eq!(attribution_label("http://127.0.0.1:11434/v1"), LOCAL);
        assert_eq!(attribution_label(""), UNCONFIGURED);
        assert_eq!(
            attribution_label("https://api.openai.com/v1"),
            "remote:api.openai.com"
        );
        // 解析失败也要留下原值，不能静默成 local
        assert_eq!(attribution_label("not a url"), "remote:not a url");
    }

    #[test]
    fn classify_never_reports_local_for_non_loopback() {
        // 抽样几条最危险的：内网 IP、内网域名、127 前缀的同形域名
        for url in [
            "http://192.168.1.20:11434/v1",
            "http://ollama.internal:11434/v1",
            "http://127.0.0.1.evil.com/v1",
            "http://10.0.0.5:8000/v1",
        ] {
            assert_eq!(classify(url), REMOTE, "{url} 不应判为本地");
        }
    }
}
