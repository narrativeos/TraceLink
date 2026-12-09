//! WP-44 RFC 3161 外部时间戳锚点 —— 抵住「本机链只由本机作证」的信任上限。
//!
//! 设计要点（`REMEDIATION_PLAN.md` WP-44 卡 + §10 H4 硬约束 2）：
//!  * **只发送摘要、不发送任何文档内容**：锚定的是链头 `row_hash`（本身已是 SHA-256 摘要），
//!    TSA 只需回答「此摘要在此时刻已存在」，与 H3 的出境约束不冲突，也不需要服务器化。
//!  * **回存原始 token**：`timestamp_anchors.token_der` 存 TSA 返回的 CMS 时间戳 token 原始
//!    DER 字节，`gen_time` 存 TSA 的生成时刻。追加式由触发器强制（v57 迁移）。
//!  * **锚点一致性维度**：[`verify_anchor`] 检查锚定的 `row_hash` 是否仍在 `conclusion_snapshots`
//!    链中 —— 本机链被整段重建时该哈希消失 ⇒ 报红。这是单机方案唯一能证明「外部世界站在
//!    另一边」的控制（D-1b 必做补偿）。
//!  * **降级路径必须显式**：无网络 / 无 TSA 时不写行，[`verify_anchor`] 报 `NotAnchored`
//!    （「未锚定」）而非静默通过（红线 R-I8：不得把「未锚定」表述为「已验证」）。
//!
//! 诚实声明（红线 R-I8）：本模块的 ASN.1 编解码是**最小实现**（只覆盖 RFC 3161 所需结构），
//! 真实取戳需可达的 TSA 服务器，本地无 TSA 时无法端到端验证 —— 单测覆盖可离线验证的部分
//! （请求编码 / 响应解码 / 锚点一致性 / 降级路径），真实 TSA 交互留待有 TSA 可达时补验。

use rusqlite::OptionalExtension;
use serde::Serialize;

use super::snapshot::last_row_hash;

// ============================================================================
// 最小 ASN.1 DER 编解码（只覆盖 RFC 3161 所需结构，不引入新依赖）
// ============================================================================

/// 一个已解析的 DER TLV（Tag, Length, Value）。
#[derive(Debug, Clone)]
struct DerTlv {
    /// 标签字节（简单标签；上下文特定标签高位置 1）
    tag: u8,
    /// 内容（值）字节
    content: Vec<u8>,
}

/// 从 `data` 的 `offset` 处解析一个 DER TLV，并把 `offset` 推进到该 TLV 之后。
fn parse_tlv(data: &[u8], offset: &mut usize) -> Result<DerTlv, String> {
    if *offset >= data.len() {
        return Err("DER 数据意外结束（tag）".to_string());
    }
    let tag = data[*offset];
    *offset += 1;

    if *offset >= data.len() {
        return Err("DER 数据意外结束（length）".to_string());
    }
    let first = data[*offset];
    *offset += 1;
    let len = if first & 0x80 == 0 {
        first as usize
    } else {
        let num_bytes = (first & 0x7f) as usize;
        if num_bytes == 0 || num_bytes > 4 {
            return Err(format!("非法 DER 长度：{num_bytes} 字节"));
        }
        let mut len_val = 0usize;
        for _ in 0..num_bytes {
            if *offset >= data.len() {
                return Err("DER 数据意外结束（length 字节）".to_string());
            }
            len_val = (len_val << 8) | data[*offset] as usize;
            *offset += 1;
        }
        len_val
    };

    if *offset + len > data.len() {
        return Err("DER 数据意外结束（value）".to_string());
    }
    let content = data[*offset..*offset + len].to_vec();
    *offset += len;

    Ok(DerTlv { tag, content })
}

/// 解析一个 DER SEQUENCE 的全部元素（给定 SEQUENCE 的内容字节）。
fn parse_sequence_elements(content: &[u8]) -> Result<Vec<DerTlv>, String> {
    let mut elements = Vec::new();
    let mut offset = 0;
    while offset < content.len() {
        let tlv = parse_tlv(content, &mut offset)?;
        elements.push(tlv);
    }
    Ok(elements)
}

/// 编码一个 DER TLV（给定标签与内容字节），用最小长度编码。
fn encode_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + content.len());
    out.push(tag);
    if content.len() < 0x80 {
        out.push(content.len() as u8);
    } else {
        let mut len_bytes = Vec::new();
        let mut len = content.len();
        while len > 0 {
            len_bytes.push(len as u8);
            len >>= 8;
        }
        len_bytes.reverse();
        out.push(0x80 | len_bytes.len() as u8);
        out.extend_from_slice(&len_bytes);
    }
    out.extend_from_slice(content);
    out
}

/// 编码一个 DER INTEGER（小正整数，最小编码）。
fn encode_integer(value: i64) -> Vec<u8> {
    let mut bytes = Vec::new();
    if value == 0 {
        bytes.push(0);
    } else {
        let mut v = value;
        while v > 0 {
            bytes.push((v & 0xff) as u8);
            v >>= 8;
        }
        bytes.reverse();
        if bytes[0] & 0x80 != 0 {
            bytes.insert(0, 0);
        }
    }
    encode_tlv(0x02, &bytes)
}

/// 解码一个 DER INTEGER（给定内容字节）。
fn decode_integer(content: &[u8]) -> Result<i64, String> {
    if content.is_empty() {
        return Err("INTEGER 内容为空".to_string());
    }
    let mut value: i64 = if content[0] & 0x80 != 0 { -1 } else { 0 };
    for &b in content {
        value = (value << 8) | b as i64;
    }
    Ok(value)
}

fn encode_null() -> Vec<u8> {
    encode_tlv(0x05, &[])
}

fn encode_boolean(value: bool) -> Vec<u8> {
    encode_tlv(0x01, &[if value { 0xff } else { 0x00 }])
}

fn encode_octet_string(data: &[u8]) -> Vec<u8> {
    encode_tlv(0x04, data)
}

/// 编码一个 DER OBJECT IDENTIFIER（从点分十进制字符串）。
fn encode_oid(oid_str: &str) -> Result<Vec<u8>, String> {
    let arcs: Vec<u32> = oid_str
        .split('.')
        .map(|s| s.parse::<u32>().map_err(|e| format!("非法 OID 弧：{e}")))
        .collect::<Result<_, _>>()?;
    if arcs.len() < 2 {
        return Err("OID 至少需要 2 个弧".to_string());
    }
    let mut content = Vec::new();
    content.push((40 * arcs[0] + arcs[1]) as u8);
    for &arc in &arcs[2..] {
        let mut bytes = Vec::new();
        let mut v = arc;
        while v >= 0x80 {
            bytes.push((v & 0x7f) as u8 | 0x80);
            v >>= 7;
        }
        bytes.push(v as u8);
        bytes.reverse();
        content.extend_from_slice(&bytes);
    }
    Ok(encode_tlv(0x06, &content))
}

/// 编码一个 DER SEQUENCE（给定各元素的已编码字节）。
fn encode_sequence(elements: &[Vec<u8>]) -> Vec<u8> {
    let content: Vec<u8> = elements.iter().flat_map(|e| e.iter()).copied().collect();
    encode_tlv(0x30, &content)
}

/// 计算输入字节的 SHA-256，返回原始 32 字节摘要。
fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

// ============================================================================
// RFC 3161 请求构造 / 响应解析
// ============================================================================

/// 构造 RFC 3161 TimeStampReq（DER 编码）。
///
/// 被时间戳的「消息」是 `digest_hex`（链头 `row_hash`）的 ASCII 字节；
/// 请求里的 `hashedMessage` 是这些 ASCII 字节的 SHA-256。
///
/// 结构：`SEQUENCE { version=1, messageImprint { sha256, hashedMessage }, certReq=false }`
pub fn build_timestamp_req(digest_hex: &str) -> Result<Vec<u8>, String> {
    let message = digest_hex.as_bytes();
    let hashed_message = sha256_bytes(message);

    let oid_sha256 = encode_oid("1.3.101.112")?; // id-sha256
    let hash_algorithm = encode_sequence(&[oid_sha256, encode_null()]);
    let message_imprint = encode_sequence(&[hash_algorithm, encode_octet_string(&hashed_message)]);

    let version = encode_integer(1);
    let cert_req = encode_boolean(false);
    Ok(encode_sequence(&[version, message_imprint, cert_req]))
}

/// 解析出的 RFC 3161 时间戳 token。
#[derive(Debug, Clone, Serialize)]
pub struct TimestampToken {
    /// 原始 CMS 时间戳 token（DER 编码，含外层 SEQUENCE）
    pub token_der: Vec<u8>,
    /// TSA 的生成时刻（UTCTime / GeneralizedTime 原文）
    pub gen_time: String,
    /// token 里 messageImprint 的 SHA-256 摘要（用于核对）
    pub hashed_message: Vec<u8>,
}

/// 解析 RFC 3161 TimeStampResp（DER 编码），提取时间戳 token 的 genTime 与 hashedMessage。
///
/// 导航路径：`TimeStampResp → timeStampToken(ContentInfo) → [0] → SignedData → contentInfo
/// → [0] → TimeStampTokenInfo → { messageImprint.hashedMessage, genTime }`。
pub fn parse_timestamp_resp(data: &[u8]) -> Result<TimestampToken, String> {
    let mut offset = 0;
    let resp = parse_tlv(data, &mut offset)?;
    if resp.tag != 0x30 {
        return Err(format!("期望 SEQUENCE，得到 tag 0x{:02x}", resp.tag));
    }
    let resp_elements = parse_sequence_elements(&resp.content)?;
    if resp_elements.len() < 2 {
        return Err("TimeStampResp 至少需 2 个元素（status, timeStampToken）".to_string());
    }

    // 校验 status（PKIStatus：SEQUENCE { status INTEGER, ... }）
    let status = &resp_elements[0];
    if status.tag != 0x30 {
        return Err(format!(
            "期望 PKIStatus SEQUENCE，得到 tag 0x{:02x}",
            status.tag
        ));
    }
    let status_elements = parse_sequence_elements(&status.content)?;
    if status_elements.is_empty() || status_elements[0].tag != 0x02 {
        return Err("PKIStatus 须以 INTEGER status 开头".to_string());
    }
    let status_code = decode_integer(&status_elements[0].content)?;
    if status_code != 0 {
        return Err(format!(
            "TSA 返回非 granted 状态：{status_code}（降级：未锚定）"
        ));
    }

    // timeStampToken：ContentInfo（CMS SignedData）
    let token = &resp_elements[1];
    if token.tag != 0x30 {
        return Err(format!(
            "期望 ContentInfo SEQUENCE，得到 tag 0x{:02x}",
            token.tag
        ));
    }
    let token_der = encode_tlv(0x30, &token.content);

    // ContentInfo → content [0] EXPLICIT (0xA0) → SignedData
    let ci_elements = parse_sequence_elements(&token.content)?;
    if ci_elements.len() < 2 || ci_elements[1].tag != 0xA0 {
        return Err("ContentInfo 缺少 [0] EXPLICIT content".to_string());
    }
    let mut o2 = 0;
    let signed_data = parse_tlv(&ci_elements[1].content, &mut o2)?;
    if signed_data.tag != 0x30 {
        return Err("期望 SignedData SEQUENCE".to_string());
    }
    let sd_elements = parse_sequence_elements(&signed_data.content)?;
    if sd_elements.len() < 3 || sd_elements[2].tag != 0x30 {
        return Err("SignedData 缺少 contentInfo".to_string());
    }

    // 内层 ContentInfo → content [0] EXPLICIT (0xA0) → TimeStampTokenInfo
    let inner_ci = parse_sequence_elements(&sd_elements[2].content)?;
    if inner_ci.len() < 2 || inner_ci[1].tag != 0xA0 {
        return Err("内层 ContentInfo 缺少 [0] EXPLICIT content".to_string());
    }
    let mut o3 = 0;
    let tst_info = parse_tlv(&inner_ci[1].content, &mut o3)?;
    if tst_info.tag != 0x30 {
        return Err("期望 TimeStampTokenInfo SEQUENCE".to_string());
    }

    // TimeStampTokenInfo：找 messageImprint（SEQUENCE{SEQUENCE, OCTET STRING}）与 genTime（0x17/0x18）
    let tst_elements = parse_sequence_elements(&tst_info.content)?;
    let mut hashed_message = Vec::new();
    let mut gen_time = String::new();
    for elem in &tst_elements {
        if elem.tag == 0x30 {
            if let Ok(inner) = parse_sequence_elements(&elem.content) {
                if inner.len() == 2 && inner[0].tag == 0x30 && inner[1].tag == 0x04 {
                    hashed_message = inner[1].content.clone();
                }
            }
        }
        if elem.tag == 0x17 || elem.tag == 0x18 {
            gen_time = String::from_utf8_lossy(&elem.content).to_string();
        }
    }
    if hashed_message.is_empty() {
        return Err("无法从 TimeStampTokenInfo 提取 hashedMessage".to_string());
    }
    if gen_time.is_empty() {
        return Err("无法从 TimeStampTokenInfo 提取 genTime".to_string());
    }

    Ok(TimestampToken {
        token_der,
        gen_time,
        hashed_message,
    })
}

// ============================================================================
// 取戳请求 / 锚点一致性校验
// ============================================================================

/// 锚点一致性校验结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum AnchorStatus {
    /// 锚点存在，且锚定的链头哈希仍在链中
    Anchored {
        gen_time: String,
        tsa_url: String,
        anchor_hash: String,
    },
    /// 无锚点（降级路径：未锚定，不静默通过）
    NotAnchored,
    /// 锚点存在，但锚定的哈希已不在链中（本机链被整段重建）
    Mismatch { reason: String },
}

/// 校验时间戳锚点一致性：锚定的 `row_hash` 是否仍在 `conclusion_snapshots` 链中。
///
/// 无锚点 ⇒ [`AnchorStatus::NotAnchored`]（降级，显式报「未锚定」）；
/// 锚定哈希不在链中 ⇒ [`AnchorStatus::Mismatch`]（本机链被整段重建，报红）。
pub fn verify_anchor(conn: &rusqlite::Connection) -> Result<AnchorStatus, String> {
    let anchor: Option<(String, String, String)> = conn
        .query_row(
            "SELECT anchor_hash, tsa_url, gen_time FROM timestamp_anchors ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let (anchor_hash, tsa_url, gen_time) = match anchor {
        Some(a) => a,
        None => return Ok(AnchorStatus::NotAnchored),
    };

    let in_chain: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM conclusion_snapshots WHERE row_hash = ?1",
            [anchor_hash.clone()],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;

    if in_chain > 0 {
        Ok(AnchorStatus::Anchored {
            gen_time,
            tsa_url,
            anchor_hash,
        })
    } else {
        Ok(AnchorStatus::Mismatch {
            reason: format!(
                "锚定的链头哈希 {anchor_hash} 已不在 conclusion_snapshots 链中（本机链被整段重建）"
            ),
        })
    }
}

/// 向 TSA 取时间戳并回存。锚定当前链头 `row_hash`。
///
/// 降级路径：TSA 不可达 / 返回非 granted 状态时返回 Err（不写行），
/// 由 [`verify_anchor`] 报 `NotAnchored`，不静默通过。
pub fn request_timestamp_anchor_impl(
    conn: &rusqlite::Connection,
    tsa_url: &str,
) -> Result<TimestampToken, String> {
    let anchor_hash = last_row_hash(conn)?;
    if anchor_hash == super::audit::GENESIS_HASH {
        return Err("结论快照链为空，无可锚定的链头（先产生结论再取戳）".to_string());
    }

    let req = build_timestamp_req(&anchor_hash)?;
    let resp = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .post(tsa_url)
        .set("Content-Type", "application/timestamp-query")
        .send(req.as_slice())
        .map_err(|e| format!("TSA 请求失败（降级：未锚定）：{e}"))?;
    let mut resp_bytes = Vec::new();
    resp.into_reader()
        .read_to_end(&mut resp_bytes)
        .map_err(|e| format!("读取 TSA 响应失败：{e}"))?;

    let token = parse_timestamp_resp(&resp_bytes)?;

    // 核对：token 的 hashedMessage 应等于链头哈希 ASCII 字节的 SHA-256
    let expected = sha256_bytes(anchor_hash.as_bytes());
    if token.hashed_message != expected.to_vec() {
        return Err("TSA 返回的摘要与请求不符（token 被篡改或 TSA 异常）".to_string());
    }

    conn.execute(
        "INSERT INTO timestamp_anchors (anchor_hash, tsa_url, token_der, gen_time)
         VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![anchor_hash, tsa_url, token.token_der, token.gen_time],
    )
    .map_err(|e| format!("锚点写入失败：{e}"))?;

    Ok(token)
}

// ============================================================================
// 单测
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;
    use rusqlite::Connection;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn
    }

    /// 构造一枚本模块解析器可导航的最小 CMS 时间戳 token（TimeStampResp）。
    fn mock_resp(hashed_message: &[u8], gen_time: &str) -> Vec<u8> {
        let oid_sha256 = encode_oid("1.3.101.112").unwrap();
        let hash_algorithm = encode_sequence(&[oid_sha256, encode_null()]);
        let message_imprint =
            encode_sequence(&[hash_algorithm.clone(), encode_octet_string(hashed_message)]);
        let tst_info = encode_sequence(&[
            encode_integer(1),
            message_imprint,
            encode_integer(12345),
            encode_tlv(0x17, gen_time.as_bytes()),
        ]);
        let oid_tst = encode_oid("1.3.6.1.4.1.4146.9.2").unwrap();
        let inner_ci = encode_sequence(&[oid_tst, encode_tlv(0xA0, &tst_info)]);
        let signed_data = encode_sequence(&[
            encode_integer(1),
            encode_tlv(0x31, &hash_algorithm),
            inner_ci,
            encode_tlv(0x31, &[]),
        ]);
        let oid_sd = encode_oid("1.2.840.113549.1.7.2").unwrap();
        let content_info = encode_sequence(&[oid_sd, encode_tlv(0xA0, &signed_data)]);
        encode_sequence(&[encode_sequence(&[encode_integer(0)]), content_info])
    }

    #[test]
    fn build_req_has_expected_structure() {
        let req = build_timestamp_req("abc123").unwrap();
        let mut off = 0;
        let outer = parse_tlv(&req, &mut off).unwrap();
        assert_eq!(outer.tag, 0x30);
        let elems = parse_sequence_elements(&outer.content).unwrap();
        assert_eq!(elems.len(), 3);
        // version = 1
        assert_eq!(elems[0].tag, 0x02);
        assert_eq!(decode_integer(&elems[0].content).unwrap(), 1);
        // messageImprint = SEQUENCE { hashAlgorithm, hashedMessage(32B) }
        assert_eq!(elems[1].tag, 0x30);
        let imprint = parse_sequence_elements(&elems[1].content).unwrap();
        assert_eq!(imprint.len(), 2);
        assert_eq!(imprint[0].tag, 0x30);
        assert_eq!(imprint[1].tag, 0x04);
        assert_eq!(imprint[1].content.len(), 32);
        assert_eq!(imprint[1].content, sha256_bytes(b"abc123").to_vec());
        // certReq = false
        assert_eq!(elems[2].tag, 0x01);
        assert_eq!(elems[2].content, vec![0x00]);
    }

    #[test]
    fn parse_mock_resp_extracts_fields() {
        let digest = sha256_bytes(b"chain-head-hash");
        let resp = mock_resp(&digest, "260928120000Z");
        let token = parse_timestamp_resp(&resp).unwrap();
        assert_eq!(token.gen_time, "260928120000Z");
        assert_eq!(token.hashed_message, digest.to_vec());
        assert!(!token.token_der.is_empty());
    }

    #[test]
    fn parse_rejects_non_granted_status() {
        // status = 2（rejection）→ 必须报非 granted
        let oid_sha256 = encode_oid("1.3.101.112").unwrap();
        let hash_algorithm = encode_sequence(&[oid_sha256, encode_null()]);
        let message_imprint = encode_sequence(&[hash_algorithm, encode_octet_string(&[0u8; 32])]);
        let tst_info = encode_sequence(&[
            encode_integer(1),
            message_imprint,
            encode_integer(1),
            encode_tlv(0x17, b"260928120000Z"),
        ]);
        let oid_tst = encode_oid("1.3.6.1.4.1.4146.9.2").unwrap();
        let inner_ci = encode_sequence(&[oid_tst, encode_tlv(0xA0, &tst_info)]);
        let signed_data = encode_sequence(&[
            encode_integer(1),
            encode_tlv(0x31, &[]),
            inner_ci,
            encode_tlv(0x31, &[]),
        ]);
        let oid_sd = encode_oid("1.2.840.113549.1.7.2").unwrap();
        let content_info = encode_sequence(&[oid_sd, encode_tlv(0xA0, &signed_data)]);
        let resp = encode_sequence(&[encode_sequence(&[encode_integer(2)]), content_info]);
        let err = parse_timestamp_resp(&resp).unwrap_err();
        assert!(err.contains("非 granted"), "应报非 granted：{err}");
    }

    #[test]
    fn verify_anchor_not_anchored_when_empty() {
        let conn = setup();
        assert_eq!(verify_anchor(&conn).unwrap(), AnchorStatus::NotAnchored);
    }

    #[test]
    fn verify_anchor_anchored_when_hash_in_chain() {
        let conn = setup();
        conn.execute(
            "INSERT INTO conclusion_snapshots (alignment_id, ts, snapshot_hash, prev_hash, row_hash)
             VALUES ('a1', '2026-09-28T00:00:00Z', 'snap', '0', 'head1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO timestamp_anchors (anchor_hash, tsa_url, token_der, gen_time)
             VALUES ('head1', 'http://tsa.example', X'00', '260928120000Z')",
            [],
        )
        .unwrap();
        assert_eq!(
            verify_anchor(&conn).unwrap(),
            AnchorStatus::Anchored {
                gen_time: "260928120000Z".into(),
                tsa_url: "http://tsa.example".into(),
                anchor_hash: "head1".into(),
            }
        );
    }

    #[test]
    fn verify_anchor_mismatch_when_chain_rebuilt() {
        let conn = setup();
        // 锚点指向旧链头，但链已被整段重建（该哈希已不在链中）
        conn.execute(
            "INSERT INTO conclusion_snapshots (alignment_id, ts, snapshot_hash, prev_hash, row_hash)
             VALUES ('a1', '2026-09-28T00:00:00Z', 'snap', '0', 'newhead')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO timestamp_anchors (anchor_hash, tsa_url, token_der, gen_time)
             VALUES ('oldhead', 'http://tsa.example', X'00', '260928120000Z')",
            [],
        )
        .unwrap();
        match verify_anchor(&conn).unwrap() {
            AnchorStatus::Mismatch { reason } => assert!(reason.contains("整段重建")),
            other => panic!("期望 Mismatch，得到 {other:?}"),
        }
    }

    #[test]
    fn request_rejects_empty_chain() {
        let conn = setup();
        let err = request_timestamp_anchor_impl(&conn, "http://tsa.example").unwrap_err();
        assert!(err.contains("链为空"), "空链应拒绝取戳：{err}");
    }
}
