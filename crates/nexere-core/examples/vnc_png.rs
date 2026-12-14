//! 验证 VNC → PNG 的编码链路（桌面端每帧都走这条路）。
//!
//! 用法：`cargo run -p nexere-ssh-core --example vnc_png -- 127.0.0.1 5906 out.png`

use nexere_core::VncSession;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().collect();
    let host = a.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(5900);
    let out = a.get(3).cloned().unwrap_or_else(|| "frame.png".into());

    let mut s = VncSession::connect(&host, port, "", true).await?;
    println!("已连接 {}×{} name={}", s.width, s.height, s.name);

    let rects = tokio::time::timeout(std::time::Duration::from_secs(10), s.request_update(false))
        .await
        .map_err(|_| "等帧超时")??;
    println!("脏矩形 {} 个", rects.len());

    // 键盘鼠标也要走一遍：真实使用中这两个通道出错是最难发现的
    s.key_event(true, 0xffe1).await?;
    s.key_event(false, 0xffe1).await?;
    s.pointer_event(1, 100, 120).await?;
    s.pointer_event(0, 100, 120).await?;
    println!("键鼠事件已发送");

    let png = s.encode_png()?;
    std::fs::write(&out, &png)?;
    println!("PNG {} 字节 → {out}", png.len());
    s.shutdown().await;
    Ok(())
}
