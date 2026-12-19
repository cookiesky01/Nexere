//! 自建中继服务端：在公网服务器上运行 `nexere-relay --bind 0.0.0.0:7443`，
//! 再把该地址填入 Nexere 远程协助的「中继地址」即可让两端通过中继连接。
//! 中继只按随机令牌配对并转发加密字节流，不解析桌面画面或输入。

use nexere_remote::start_relay;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut bind = "0.0.0.0:7443".to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" | "-b" => {
                if let Some(value) = args.get(i + 1) {
                    bind = value.clone();
                    i += 2;
                } else {
                    eprintln!("--bind 需要一个地址参数，例如 0.0.0.0:7443");
                    std::process::exit(2);
                }
            }
            "--help" | "-h" => {
                println!("用法：nexere-relay [--bind 0.0.0.0:7443]");
                return;
            }
            other => {
                if other.contains(':') && !other.starts_with('-') {
                    bind = other.to_string();
                    i += 1;
                } else {
                    eprintln!("未知参数：{other}");
                    std::process::exit(2);
                }
            }
        }
    }
    let server = match start_relay(&bind) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("启动中继失败：{error}");
            std::process::exit(1);
        }
    };
    println!(
        "Nexere 中继已启动，监听 {}（按 Ctrl+C 结束）",
        server.local_addr()
    );
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}
