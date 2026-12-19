//! 远程协助协议消息定义。

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};

/// 握手起始魔数。
pub const MAGIC: &[u8; 4] = b"NXR1";
/// 单条加密消息的最大长度（明文 + 认证标签）。
pub const MAX_MESSAGE: usize = 16 * 1024 * 1024;
/// 屏幕帧消息类型。
pub const MSG_FRAME: u8 = 0x01;
/// 剪贴板文本消息类型（UTF-8）。
pub const MSG_CLIPBOARD: u8 = 0x02;
/// 文件开始发送（JSON）。
pub const MSG_FILE_OFFER: u8 = 0x03;
/// 文件数据块（`[0x04][id BE][data]`）。
pub const MSG_FILE_CHUNK: u8 = 0x04;
/// 文件接收回执（JSON）。
pub const MSG_FILE_ACK: u8 = 0x05;
/// 被控端系统音频（PCM 48 kHz / 双声道 / 16 位）。
pub const MSG_AUDIO: u8 = 0x06;
/// 单个音频块上限。
pub const MAX_AUDIO_BYTES: usize = 96 * 1024;

/// 把 PCM 块封装为音频消息。
pub fn encode_audio_message(pcm: &[u8]) -> Result<Vec<u8>> {
    if pcm.is_empty() || pcm.len() > MAX_AUDIO_BYTES {
        return Err(Error::Protocol("音频块大小不合法".into()));
    }
    let mut out = Vec::with_capacity(pcm.len() + 1);
    out.push(MSG_AUDIO);
    out.extend_from_slice(pcm);
    Ok(out)
}

/// 解析音频消息，返回 PCM 数据。
pub fn decode_audio_message(data: &[u8]) -> Result<Vec<u8>> {
    if data.first() != Some(&MSG_AUDIO) || data.len() <= 1 || data.len() - 1 > MAX_AUDIO_BYTES {
        return Err(Error::Protocol("音频数据格式不正确".into()));
    }
    Ok(data[1..].to_vec())
}
/// 剪贴板文本最大字节数。
pub const MAX_CLIPBOARD_BYTES: usize = 256 * 1024;
/// 单个文件最大字节数（4 GiB）。
pub const MAX_FILE_SIZE: u64 = 4 * 1024 * 1024 * 1024;
/// 文件分块大小。
pub const FILE_CHUNK_SIZE: usize = 64 * 1024;
/// 授权认证前缀。
pub const AUTH_PREFIX: &str = "AUTH ";
/// 授权成功响应。
pub const AUTH_OK: &[u8] = b"OK";
/// 授权失败响应前缀。
pub const AUTH_ERR_PREFIX: &str = "ERR ";
/// 被控端正在等待本机用户确认连接。
pub const AUTH_PENDING: &[u8] = b"PENDING";
/// 被控端用户拒绝或确认超时。
pub const AUTH_DENIED_PREFIX: &str = "DENIED ";

/// 鼠标按键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// 控制端发送给被控端的输入事件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputEvent {
    /// 归一化坐标，0..=65535 对应当前共享画面从左到右/从上到下。
    MouseMove {
        x: u16,
        y: u16,
    },
    MouseButton {
        button: MouseButton,
        down: bool,
    },
    Wheel {
        delta: i32,
    },
    Key {
        vk: u16,
        down: bool,
        #[serde(default)]
        extended: bool,
    },
    /// 输入法/直接文本提交：按 UTF-16 码元逐个以 Unicode 方式注入目标应用。
    Text {
        text: String,
    },
}

/// 把 PNG 帧编码为带类型、尺寸头的协议消息。
pub fn encode_frame_message(width: u32, height: u32, png: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(9 + png.len());
    out.push(MSG_FRAME);
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(png);
    out
}

/// 解码后的屏幕帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameMessage {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

/// 解析屏幕帧消息。
pub fn decode_frame_message(data: &[u8]) -> Result<FrameMessage> {
    if data.len() < 9 || data[0] != MSG_FRAME {
        return Err(Error::Protocol("未知的消息类型或数据不完整".into()));
    }
    let width = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);
    let height = u32::from_be_bytes([data[5], data[6], data[7], data[8]]);
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err(Error::Protocol("屏幕帧尺寸无效".into()));
    }
    Ok(FrameMessage {
        width,
        height,
        png: data[9..].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_message_roundtrips() {
        let msg = encode_frame_message(1920, 1080, b"png-bytes");
        assert_eq!(msg[0], MSG_FRAME);
        let frame = decode_frame_message(&msg).unwrap();
        assert_eq!(frame.width, 1920);
        assert_eq!(frame.height, 1080);
        assert_eq!(frame.png, b"png-bytes");
    }

    #[test]
    fn rejects_malformed_frame() {
        assert!(decode_frame_message(b"").is_err());
        assert!(decode_frame_message(&[MSG_FRAME, 0, 0, 0, 0, 0, 0, 0, 0]).is_err());
        assert!(decode_frame_message(&[MSG_FRAME, 0, 0, 0, 1, 0, 0, 0, 1]).is_ok());
        assert!(decode_frame_message(&[0x09, 0, 0, 0, 1, 0, 0, 0, 1]).is_err());
    }

    #[test]
    fn input_event_json_shape() {
        let ev = InputEvent::MouseMove { x: 100, y: 200 };
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains("\"type\":\"mouse_move\""));
        let back: InputEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ev);
        let key: InputEvent =
            serde_json::from_str(r#"{"type":"key","vk":65,"down":true}"#).unwrap();
        assert_eq!(
            key,
            InputEvent::Key {
                vk: 65,
                down: true,
                extended: false
            }
        );
    }
}

/// 发送文件前的元信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOffer {
    pub id: u32,
    /// 允许包含 `文件夹/子文件` 的相对名称，接收端会逐段清洗。
    pub name: String,
    pub size: u64,
    /// 断点续传标识：同一文件（名称、大小、修改时间不变）多次发送时一致。
    /// 旧版接收端会忽略该字段；接收端在支持续传时先回一条 `ready = true` 的回执。
    #[serde(default)]
    pub resume_key: Option<String>,
}

/// 文件接收回执。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAck {
    pub id: u32,
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// 接收端已有半成品时返回的已接收字节数（`ready = true` 时有效）。
    #[serde(default)]
    pub offset: Option<u64>,
    /// `true` 表示这是续传协商回执（文件尚未收完），`false` 表示最终结果。
    #[serde(default)]
    pub ready: bool,
}

/// 把剪贴板文本编码为协议消息。
pub fn encode_clipboard_message(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + text.len());
    out.push(MSG_CLIPBOARD);
    out.extend_from_slice(text.as_bytes());
    out
}

/// 解析剪贴板文本消息。
pub fn decode_clipboard_message(data: &[u8]) -> Result<String> {
    if data.first() != Some(&MSG_CLIPBOARD) {
        return Err(Error::Protocol("剪贴板消息类型无效".into()));
    }
    let body = &data[1..];
    if body.len() > MAX_CLIPBOARD_BYTES {
        return Err(Error::Protocol("剪贴板内容过大".into()));
    }
    String::from_utf8(body.to_vec()).map_err(|_| Error::Protocol("剪贴板文本不是有效 UTF-8".into()))
}

/// 编码文件发送请求。
pub fn encode_file_offer_message(offer: &FileOffer) -> Result<Vec<u8>> {
    let body = serde_json::to_vec(offer)
        .map_err(|e| Error::Protocol(format!("文件信息序列化失败：{e}")))?;
    if body.len() + 1 > MAX_MESSAGE {
        return Err(Error::Protocol("文件信息过大".into()));
    }
    let mut out = Vec::with_capacity(1 + body.len());
    out.push(MSG_FILE_OFFER);
    out.extend_from_slice(&body);
    Ok(out)
}

/// 解析文件发送请求。
pub fn decode_file_offer_message(data: &[u8]) -> Result<FileOffer> {
    if data.first() != Some(&MSG_FILE_OFFER) {
        return Err(Error::Protocol("文件请求消息类型无效".into()));
    }
    let offer: FileOffer = serde_json::from_slice(&data[1..])
        .map_err(|e| Error::Protocol(format!("文件请求解析失败：{e}")))?;
    if offer.size > MAX_FILE_SIZE {
        return Err(Error::Protocol("文件超过 4 GiB 上限".into()));
    }
    Ok(offer)
}

/// 编码文件数据块。
pub fn encode_file_chunk_message(id: u32, chunk: &[u8]) -> Result<Vec<u8>> {
    if chunk.is_empty() || chunk.len() > FILE_CHUNK_SIZE {
        return Err(Error::Protocol("文件分块大小无效".into()));
    }
    let mut out = Vec::with_capacity(5 + chunk.len());
    out.push(MSG_FILE_CHUNK);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(chunk);
    Ok(out)
}

/// 解析文件数据块，返回文件 id 与数据。
pub fn decode_file_chunk_message(data: &[u8]) -> Result<(u32, &[u8])> {
    if data.len() < 6 || data[0] != MSG_FILE_CHUNK {
        return Err(Error::Protocol("文件数据块不完整".into()));
    }
    if data.len() - 5 > FILE_CHUNK_SIZE {
        return Err(Error::Protocol("文件数据块过大".into()));
    }
    let id = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);
    Ok((id, &data[5..]))
}

/// 编码文件回执。
pub fn encode_file_ack_message(ack: &FileAck) -> Result<Vec<u8>> {
    let body =
        serde_json::to_vec(ack).map_err(|e| Error::Protocol(format!("文件回执序列化失败：{e}")))?;
    if body.len() + 1 > MAX_MESSAGE {
        return Err(Error::Protocol("文件回执过大".into()));
    }
    let mut out = Vec::with_capacity(1 + body.len());
    out.push(MSG_FILE_ACK);
    out.extend_from_slice(&body);
    Ok(out)
}

/// 解析文件回执。
pub fn decode_file_ack_message(data: &[u8]) -> Result<FileAck> {
    if data.first() != Some(&MSG_FILE_ACK) {
        return Err(Error::Protocol("文件回执类型无效".into()));
    }
    serde_json::from_slice(&data[1..])
        .map_err(|e| Error::Protocol(format!("文件回执解析失败：{e}")))
}

/// 是否为文件传输消息（不包含屏幕帧与剪贴板）。
pub fn is_file_message(data: &[u8]) -> bool {
    matches!(
        data.first(),
        Some(&MSG_FILE_OFFER) | Some(&MSG_FILE_CHUNK) | Some(&MSG_FILE_ACK)
    )
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn clipboard_message_roundtrips_and_limits_size() {
        let msg = encode_clipboard_message("你好，clipboard");
        assert_eq!(decode_clipboard_message(&msg).unwrap(), "你好，clipboard");
        let huge = vec![b'a'; MAX_CLIPBOARD_BYTES + 1];
        let mut raw = vec![MSG_CLIPBOARD];
        raw.extend_from_slice(&huge);
        assert!(decode_clipboard_message(&raw).is_err());
    }

    #[test]
    fn file_messages_roundtrip() {
        let offer = FileOffer {
            id: 7,
            name: "folder/a.txt".into(),
            size: 5,
            resume_key: Some("0123456789abcdef".into()),
        };
        assert_eq!(
            decode_file_offer_message(&encode_file_offer_message(&offer).unwrap()).unwrap(),
            offer
        );
        let chunk = encode_file_chunk_message(7, b"hello").unwrap();
        let (id, data) = decode_file_chunk_message(&chunk).unwrap();
        assert_eq!(id, 7);
        assert_eq!(data, b"hello");
        let ack = FileAck {
            id: 7,
            ok: true,
            error: None,
            name: Some("a.txt".into()),
            path: Some("C:/x/a.txt".into()),
            offset: Some(3),
            ready: false,
        };
        assert_eq!(
            decode_file_ack_message(&encode_file_ack_message(&ack).unwrap()).unwrap(),
            ack
        );
        assert!(encode_file_chunk_message(1, &[]).is_err());
    }
}
