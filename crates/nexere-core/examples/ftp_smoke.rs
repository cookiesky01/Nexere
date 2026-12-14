//! FTP 冒烟测试：连真实服务器跑一遍增删改查传。
//!
//! 用法：`cargo run -p nexere-ssh-core --example ftp_smoke -- 127.0.0.1 2121 user pass`

use nexere_core::FtpClient;
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().collect();
    let host = a.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(21);
    let user = a.get(3).cloned().unwrap_or_else(|| "user".into());
    let pass = a.get(4).cloned().unwrap_or_else(|| "pass".into());

    let c = FtpClient::connect(&host, port, &user, &pass, false)?;
    println!("连接成功，pwd = {}", c.pwd()?);

    for e in c.list("")? {
        println!(
            "  {:<6} {:>10}  {}",
            if e.is_dir { "<DIR>" } else { "file" },
            e.size,
            e.name
        );
    }

    c.mkdir("kt_test").ok();
    std::fs::write("/tmp/up.bin", vec![0x5au8; 300_000])?;
    let n = c.upload(Path::new("/tmp/up.bin"), "/kt_test/up.bin", None)?;
    println!("上传 {n} 字节");

    let n = c.download("/kt_test/up.bin", Path::new("/tmp/down.bin"), None)?;
    println!("下载 {n} 字节");

    let up = std::fs::read("/tmp/up.bin")?;
    let down = std::fs::read("/tmp/down.bin")?;
    println!("内容一致：{}", up == down);

    c.rename("/kt_test/up.bin", "/kt_test/renamed.bin")?;
    println!("改名后列表：");
    for e in c.list("/kt_test")? {
        println!("  {} {}", e.name, e.size);
    }
    c.remove("/kt_test/renamed.bin", false)?;
    c.remove("/kt_test", true)?;
    println!("清理完成");
    c.quit();
    Ok(())
}
