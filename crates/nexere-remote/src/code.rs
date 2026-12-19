//! 连接码：把地址、端口和一次性授权码打包成一段可直接复制给对方的文本。
//!
//! 直连连接码以 `NXR1-` 开头，编码 `host:port:auth_code`；
//! 自建中继连接码以 `NXR2-` 开头，编码 `relay_host:relay_port:relay_token:auth_code`。

use crate::error::{Error, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rand::{Rng, RngCore};

/// 直连连接码前缀。
pub const CODE_PREFIX: &str = "NXR1-";
/// 自建中继连接码前缀。
pub const RELAY_CODE_PREFIX: &str = "NXR2-";
/// 生成授权码时使用的字符集：去掉了 0/O/1/I 等易混淆字符。
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// 授权码长度（8 位约 40 bit 随机性，且每轮会话后轮换）。
pub const AUTH_CODE_LEN: usize = 8;
/// 中继令牌随机字节数（128 bit）。
pub const RELAY_TOKEN_BYTES: usize = 16;

/// 随机生成一次性授权码，按 4 位分组便于阅读，例如 `ABCD-EFGH`。
pub fn generate_auth_code() -> String {
    let mut rng = rand::thread_rng();
    let chars: Vec<char> = (0..AUTH_CODE_LEN)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
        .collect();
    format!(
        "{}-{}",
        chars[..4].iter().collect::<String>(),
        chars[4..].iter().collect::<String>()
    )
}

/// 归一化用户输入的授权码：去掉空白和分隔符并统一为大写。
pub fn normalize_auth_code(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_uppercase()
}

/// 随机生成中继令牌（128 bit，URL-safe base64）。
pub fn generate_relay_token() -> String {
    let mut bytes = [0u8; RELAY_TOKEN_BYTES];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn validate_auth_code(auth_code: &str) -> Result<String> {
    let auth_code = normalize_auth_code(auth_code);
    if auth_code.len() != AUTH_CODE_LEN || !auth_code.chars().all(|c| ALPHABET.contains(&(c as u8)))
    {
        return Err(Error::Code("授权码格式无效".into()));
    }
    Ok(auth_code)
}

fn validate_host(host: &str) -> Result<String> {
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    if host.is_empty() {
        return Err(Error::Code("缺少主机地址".into()));
    }
    Ok(host)
}

/// 把主机、端口和授权码打包成直连连接码。
pub fn encode_code(host: &str, port: u16, auth_code: &str) -> Result<String> {
    if host.trim().is_empty() {
        return Err(Error::Code("主机地址不能为空".into()));
    }
    if port == 0 {
        return Err(Error::Code("端口必须是 1-65535 的数字".into()));
    }
    let payload = format!("{}:{}:{}", host.trim(), port, auth_code.trim());
    Ok(format!(
        "{}{}",
        CODE_PREFIX,
        URL_SAFE_NO_PAD.encode(payload)
    ))
}

/// 把中继地址、中继令牌和授权码打包成中继连接码。
pub fn encode_relay_code(
    relay_host: &str,
    relay_port: u16,
    token: &str,
    auth_code: &str,
) -> Result<String> {
    if relay_host.trim().is_empty() {
        return Err(Error::Code("中继地址不能为空".into()));
    }
    if relay_port == 0 {
        return Err(Error::Code("中继端口必须是 1-65535 的数字".into()));
    }
    if !valid_relay_token(token.trim()) {
        return Err(Error::Code("中继令牌格式无效".into()));
    }
    let auth_code = validate_auth_code(auth_code)?;
    let payload = format!(
        "{}:{}:{}:{}",
        relay_host.trim(),
        relay_port,
        token.trim(),
        auth_code
    );
    Ok(format!(
        "{}{}",
        RELAY_CODE_PREFIX,
        URL_SAFE_NO_PAD.encode(payload)
    ))
}

fn valid_relay_token(token: &str) -> bool {
    if token.is_empty() || token.len() > 64 {
        return false;
    }
    if !token
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return false;
    }
    match URL_SAFE_NO_PAD.decode(token) {
        Ok(bytes) => bytes.len() >= RELAY_TOKEN_BYTES,
        Err(_) => false,
    }
}

/// 解析后的连接信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCode {
    /// 直连时是被控端主机；中继时是中继服务器主机。
    pub host: String,
    /// 直连时是被控端端口；中继时是中继端口。
    pub port: u16,
    pub auth_code: String,
    /// 是否经由自建中继连接。
    pub relay: bool,
    /// 中继令牌；直连时为空字符串。
    pub token: String,
}

/// 解析连接码（`NXR1-...` / `NXR2-...`）。也兼容手工输入的 `host:port` 加独立授权码的形式。
pub fn decode_code(input: &str) -> Result<ParsedCode> {
    let text = input.trim();
    if text.is_empty() {
        return Err(Error::Code("连接码不能为空".into()));
    }
    if let Some(rest) = text.strip_prefix(RELAY_CODE_PREFIX) {
        let raw = URL_SAFE_NO_PAD
            .decode(rest.trim())
            .map_err(|_| Error::Code("连接码内容无法解码，请确认复制完整".into()))?;
        let payload =
            String::from_utf8(raw).map_err(|_| Error::Code("连接码内容不是有效文本".into()))?;
        return parse_relay_payload(&payload);
    }
    if let Some(rest) = text.strip_prefix(CODE_PREFIX) {
        let raw = URL_SAFE_NO_PAD
            .decode(rest.trim())
            .map_err(|_| Error::Code("连接码内容无法解码，请确认复制完整".into()))?;
        let payload =
            String::from_utf8(raw).map_err(|_| Error::Code("连接码内容不是有效文本".into()))?;
        return parse_payload(&payload);
    }
    if text.contains(':') {
        return parse_payload(text);
    }
    Err(Error::Code("连接码应以 NXR1- 或 NXR2- 开头".into()))
}

fn parse_payload(payload: &str) -> Result<ParsedCode> {
    // 从右侧拆分两次，IPv6 地址中的冒号会保留在 host 中。
    let mut parts = payload.rsplitn(3, ':');
    let auth_code = parts
        .next()
        .map(|s| s.trim().to_string())
        .ok_or_else(|| Error::Code("缺少授权码".into()))?;
    let port_text = parts.next().ok_or_else(|| Error::Code("缺少端口".into()))?;
    let host = parts
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Code("缺少主机地址".into()))?;
    let port: u16 = port_text
        .trim()
        .parse()
        .map_err(|_| Error::Code("端口必须是 1-65535 的数字".into()))?;
    if port == 0 {
        return Err(Error::Code("端口必须是 1-65535 的数字".into()));
    }
    let host = validate_host(&host)?;
    let auth_code = validate_auth_code(&auth_code)?;
    Ok(ParsedCode {
        host,
        port,
        auth_code,
        relay: false,
        token: String::new(),
    })
}

fn parse_relay_payload(payload: &str) -> Result<ParsedCode> {
    // 从右侧拆分三次，IPv6 中继地址里的冒号会保留在 host 中。
    let mut parts = payload.rsplitn(4, ':');
    let auth_code = parts
        .next()
        .map(|s| s.trim().to_string())
        .ok_or_else(|| Error::Code("缺少授权码".into()))?;
    let token = parts
        .next()
        .map(|s| s.trim().to_string())
        .ok_or_else(|| Error::Code("缺少中继令牌".into()))?;
    let port_text = parts
        .next()
        .ok_or_else(|| Error::Code("缺少中继端口".into()))?;
    let host = parts
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Code("缺少中继地址".into()))?;
    let port: u16 = port_text
        .trim()
        .parse()
        .map_err(|_| Error::Code("中继端口必须是 1-65535 的数字".into()))?;
    if port == 0 {
        return Err(Error::Code("中继端口必须是 1-65535 的数字".into()));
    }
    if !valid_relay_token(&token) {
        return Err(Error::Code("中继令牌格式无效".into()));
    }
    let host = validate_host(&host)?;
    let auth_code = validate_auth_code(&auth_code)?;
    Ok(ParsedCode {
        host,
        port,
        auth_code,
        relay: true,
        token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_roundtrips_ipv4() {
        let code = encode_code("192.168.1.20", 45678, "ABCD-EFGH").unwrap();
        assert!(code.starts_with(CODE_PREFIX));
        let parsed = decode_code(&code).unwrap();
        assert_eq!(parsed.host, "192.168.1.20");
        assert_eq!(parsed.port, 45678);
        assert_eq!(parsed.auth_code, "ABCDEFGH");
        assert!(!parsed.relay);
        assert!(parsed.token.is_empty());
    }

    #[test]
    fn code_supports_ipv6_and_whitespace() {
        let code = encode_code("::1", 1234, "WXYZ-2345").unwrap();
        let parsed = decode_code(&format!("  {}  ", code)).unwrap();
        assert_eq!(parsed.host, "::1");
        assert_eq!(parsed.port, 1234);
        assert_eq!(parsed.auth_code, "WXYZ2345");
    }

    #[test]
    fn relay_code_roundtrips_and_supports_ipv6() {
        let token = generate_relay_token();
        let code = encode_relay_code("relay.example.com", 7443, &token, "ABCD-EFGH").unwrap();
        assert!(code.starts_with(RELAY_CODE_PREFIX));
        let parsed = decode_code(&code).unwrap();
        assert!(parsed.relay);
        assert_eq!(parsed.host, "relay.example.com");
        assert_eq!(parsed.port, 7443);
        assert_eq!(parsed.token, token);
        assert_eq!(parsed.auth_code, "ABCDEFGH");

        let code = encode_relay_code("2001:db8::1", 7443, &token, "ABCD-EFGH").unwrap();
        let parsed = decode_code(&code).unwrap();
        assert_eq!(parsed.host, "2001:db8::1");
        assert_eq!(parsed.port, 7443);
    }

    #[test]
    fn generate_auth_code_is_well_formed() {
        let a = generate_auth_code();
        let b = generate_auth_code();
        assert_eq!(a.len(), 9);
        assert!(a.contains('-'));
        assert_eq!(normalize_auth_code(&a).len(), AUTH_CODE_LEN);
        assert!(normalize_auth_code(&a)
            .chars()
            .all(|c| ALPHABET.contains(&(c as u8))));
        assert_ne!(a, b);
        assert_ne!(generate_relay_token(), generate_relay_token());
    }

    #[test]
    fn rejects_bad_codes() {
        assert!(decode_code("").is_err());
        assert!(decode_code("not-a-code").is_err());
        assert!(decode_code("NXR1-@@@").is_err());
        assert!(decode_code("127.0.0.1:0:ABCDEFGH").is_err());
        assert!(decode_code("127.0.0.1:abc:ABCDEFGH").is_err());
        assert!(decode_code("127.0.0.1:22:SHORT").is_err());
        assert!(encode_relay_code("", 7443, &generate_relay_token(), "ABCDEFGH").is_err());
        assert!(encode_relay_code("relay", 0, &generate_relay_token(), "ABCDEFGH").is_err());
        assert!(encode_relay_code("relay", 7443, "bad", "ABCDEFGH").is_err());
    }
}
