//! Nexere 远程协助：被控端屏幕共享 + 远端输入注入，以及控制端连接。
//!
//! 传输走 TCP 直连或自建中继，握手使用 X25519 临时密钥协商与 AES-256-GCM 加密；
//! 连接码打包地址、端口和一次性授权码，每次会话后轮换。

mod audio;
mod capture;
mod client;
mod clipboard;
mod code;
mod crypto;
mod error;
mod files;
mod input;
mod protocol;
mod relay;
mod server;
mod transfer;

pub use audio::{AudioPlayer, SAMPLE_RATE};
pub use capture::{capture_screen, encode_png, screen_size, RawFrame};
pub use client::{
    connect, connect_host, connect_host_with_options, connect_with_options, ConnectOptions,
    Controller, RemoteEvent,
};
pub use clipboard::{clipboard_lock, ClipboardState};
pub use code::{
    decode_code, encode_code, encode_relay_code, generate_auth_code, generate_relay_token,
    normalize_auth_code, ParsedCode, AUTH_CODE_LEN, CODE_PREFIX, RELAY_CODE_PREFIX,
    RELAY_TOKEN_BYTES,
};
pub use error::{Error, Result};
pub use files::receive_dir;
pub use input::inject_input;
pub use protocol::{
    decode_frame_message, encode_frame_message, FrameMessage, InputEvent, MouseButton,
    AUTH_ERR_PREFIX, AUTH_OK, AUTH_PREFIX, FILE_CHUNK_SIZE, MAGIC, MAX_CLIPBOARD_BYTES,
    MAX_FILE_SIZE, MAX_MESSAGE, MSG_CLIPBOARD, MSG_FILE_ACK, MSG_FILE_CHUNK, MSG_FILE_OFFER,
    MSG_FRAME,
};
pub use relay::{start_relay, RelayConfig, RelayServer};
pub use server::{detect_lan_ip, start_share, ShareConfig, ShareEvent, ShareHandle, ShareInfo};
pub use transfer::{TransferDirection, TransferUpdate};
