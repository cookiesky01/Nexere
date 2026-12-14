//! 抓一帧 VNC 画面存成 PPM，用于人工验收和排查花屏。
//!
//! 用法：`cargo run -p nexere-ssh-core --example vnc_shot -- 127.0.0.1 5901 <密码> out.ppm`

use nexere_core::VncSession;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let host = args.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5900);
    let pass = args.get(3).cloned().unwrap_or_default();
    let out = args.get(4).cloned().unwrap_or_else(|| "vnc.ppm".into());

    let mut s = VncSession::connect(&host, port, &pass, true).await?;
    println!("已连接：{} ({}×{})", s.name, s.width, s.height);

    // 只要一帧全屏。增量帧在画面无变化时服务端不会回包，会一直挂住，所以这里不加。
    let d1 = tokio::time::timeout(std::time::Duration::from_secs(10), s.request_update(false))
        .await
        .map_err(|_| "等帧超时")??;
    println!("首帧：{} 个矩形", d1.len());

    // dump 成 PPM（P6），不依赖任何图像库
    let mut buf = format!("P6\n{} {}\n255\n", s.width, s.height).into_bytes();
    for px in s.fb.chunks(4) {
        buf.extend_from_slice(&px[..3]);
    }
    std::fs::write(&out, buf)?;

    // 统计非黑像素比例，纯黑画面通常意味着没解出东西
    let total = s.fb.len() / 4;
    let nonblack =
        s.fb.chunks(4)
            .filter(|p| p[0] > 8 || p[1] > 8 || p[2] > 8)
            .count();
    println!(
        "非黑像素 {}/{} ({:.1}%)，已写入 {out}",
        nonblack,
        total,
        nonblack as f64 / total as f64 * 100.0
    );

    s.close().await;
    Ok(())
}
