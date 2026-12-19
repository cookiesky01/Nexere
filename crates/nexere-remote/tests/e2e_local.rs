//! 本机端到端回归测试：真实屏幕采集 -> 加密连接 -> 控制端收到 PNG 帧。
//! 需要交互式 Windows 桌面，默认标记为 ignore，手工验收时加 `--ignored` 运行。

#[cfg(windows)]
use nexere_remote::{
    connect, connect_with_options, encode_code, screen_size, start_relay, ConnectOptions,
    RelayConfig, RemoteEvent,
};
use nexere_remote::{connect_host, start_share, Error, ShareConfig, ShareEvent, ShareInfo};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(windows)]
#[test]
#[ignore = "需要交互式 Windows 桌面（真实屏幕采集）"]
fn local_share_and_connect_receives_a_real_frame() {
    let (event_tx, event_rx) = mpsc::channel::<ShareEvent>();
    let mut handle = start_share(
        ShareConfig {
            bind: "127.0.0.1:0".into(),
            advertise_host: Some("127.0.0.1".into()),
            allow_input: false,
            allow_clipboard: false,
            receive_dir: None,
            relay: None,
            max_fps: 2,
            scale_percent: 100,
            max_kbps: 0,
            allow_audio: false,
            require_approval: false,
        },
        move |event| {
            let _ = event_tx.send(event);
        },
    )
    .expect("启动共享失败（缺少交互式桌面？）");
    assert_eq!(handle.info.host, "127.0.0.1");
    let code = encode_code("127.0.0.1", handle.info.port, &handle.info.auth_code).unwrap();

    let (frame_tx, frame_rx) = mpsc::channel::<(u32, u32, Vec<u8>)>();
    let mut controller = connect(&code, move |event| {
        if let RemoteEvent::Frame { width, height, png } = event {
            let _ = frame_tx.send((width, height, png));
        }
    })
    .expect("控制端连接失败");
    let (width, height, png) = frame_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("20 秒内没有收到屏幕帧");
    let expected = screen_size().unwrap();
    assert_eq!((width, height), expected);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.len() > 100, "PNG 帧过小，可能是空画面");
    eprintln!("received frame {width}x{height}, png {} bytes", png.len());
    if let Ok(path) = std::env::var("NEXERE_E2E_FRAME") {
        std::fs::write(&path, &png).unwrap();
        eprintln!("saved frame to {path}");
    }
    let connected = event_rx.recv_timeout(Duration::from_secs(5));
    assert!(matches!(connected, Ok(ShareEvent::Connected { .. })));
    controller.stop();
    handle.shutdown();
}

#[test]
#[ignore = "需要交互式 Windows 桌面（真实屏幕采集）"]
fn wrong_auth_code_is_rejected_and_code_rotates() {
    let latest: Arc<Mutex<Option<ShareInfo>>> = Arc::new(Mutex::new(None));
    let latest_cb = latest.clone();
    let (event_tx, event_rx) = mpsc::channel::<ShareEvent>();
    let mut handle = start_share(
        ShareConfig {
            bind: "127.0.0.1:0".into(),
            advertise_host: Some("127.0.0.1".into()),
            allow_input: false,
            allow_clipboard: false,
            receive_dir: None,
            relay: None,
            max_fps: 1,
            scale_percent: 100,
            max_kbps: 0,
            allow_audio: false,
            require_approval: false,
        },
        move |event| {
            if let ShareEvent::CodeChanged { info } = &event {
                *latest_cb.lock().unwrap() = Some(info.clone());
            }
            let _ = event_tx.send(event);
        },
    )
    .expect("启动共享失败");
    let first_code = handle.info.auth_code.clone();
    let wrong = if first_code == "AAAA-AAAA" {
        "BBBB-BBBB"
    } else {
        "AAAA-AAAA"
    };
    let result = connect_host("127.0.0.1", handle.info.port, wrong, |_| {});
    assert!(matches!(result, Err(Error::Auth)), "错误连接码应被拒绝");
    // 认证失败后静默轮换连接码（不把扫描噪声显示为错误），因此这里等待 CodeChanged。
    let end = std::time::Instant::now() + Duration::from_secs(10);
    let info = loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        match event_rx.recv_timeout(left).expect("未收到新连接码事件") {
            ShareEvent::CodeChanged { info } => break info,
            ShareEvent::Error { message } => eprintln!("optional auth error event: {message}"),
            other => eprintln!("unexpected event: {other:?}"),
        }
    };
    assert_ne!(info.auth_code, first_code);
    let latest = latest.lock().unwrap().clone().unwrap();
    assert_eq!(latest.auth_code, info.auth_code);
    // 旧连接码必须失效。
    let stale = connect_host("127.0.0.1", handle.info.port, &first_code, |_| {});
    assert!(matches!(stale, Err(Error::Auth)));
    handle.shutdown();
}

#[cfg(windows)]
#[test]
#[ignore = "需要交互式 Windows 桌面（会短暂移动鼠标并恢复）"]
fn remote_input_moves_the_real_cursor() {
    use nexere_remote::InputEvent;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetSystemMetrics, SetCursorPos, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };

    let (frame_tx, frame_rx) = mpsc::channel();
    let mut handle = start_share(
        ShareConfig {
            bind: "127.0.0.1:0".into(),
            advertise_host: Some("127.0.0.1".into()),
            allow_input: true,
            allow_clipboard: false,
            receive_dir: None,
            relay: None,
            max_fps: 2,
            scale_percent: 100,
            max_kbps: 0,
            allow_audio: false,
            require_approval: false,
        },
        move |_| {},
    )
    .expect("启动共享失败");
    let code = encode_code("127.0.0.1", handle.info.port, &handle.info.auth_code).unwrap();
    let (event_tx, event_rx) = mpsc::channel::<RemoteEvent>();
    let controller = connect(&code, move |event| {
        if let RemoteEvent::Frame { width, height, png } = &event {
            let _ = frame_tx.send((*width, *height, png.clone()));
        }
        let _ = event_tx.send(event);
    })
    .expect("连接失败");
    frame_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("没有收到画面");

    let mut original = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut original);
    }
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) } as f64;
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) } as f64;
    let expected_x = left as f64 + width * 32767.0 / 65535.0;
    let expected_y = top as f64 + height * 32767.0 / 65535.0;
    // 桌面可能同时有人在操作鼠标，这里对每次移动做短重试并略微放宽容差。
    let mut corner_ok = false;
    let mut corner = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    for _ in 0..6 {
        controller
            .send_input(&InputEvent::MouseMove { x: 1000, y: 1000 })
            .unwrap();
        std::thread::sleep(Duration::from_millis(140));
        unsafe {
            GetCursorPos(&mut corner);
        }
        if (corner.x - left).abs() <= 60 && (corner.y - top).abs() <= 60 {
            corner_ok = true;
            break;
        }
    }
    let mut center_ok = false;
    let mut center = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    for _ in 0..6 {
        controller
            .send_input(&InputEvent::MouseMove { x: 32767, y: 32767 })
            .unwrap();
        std::thread::sleep(Duration::from_millis(140));
        unsafe {
            GetCursorPos(&mut center);
        }
        if (center.x as f64 - expected_x).abs() <= 25.0
            && (center.y as f64 - expected_y).abs() <= 25.0
        {
            center_ok = true;
            break;
        }
    }
    unsafe {
        SetCursorPos(original.x, original.y);
    }
    eprintln!(
        "cursor: original=({}, {}) corner=({}, {}) center=({}, {}) expected=({:.1},{:.1})",
        original.x, original.y, corner.x, corner.y, center.x, center.y, expected_x, expected_y
    );
    assert!(
        corner_ok,
        "第一次鼠标注入未生效: ({}, {})",
        corner.x, corner.y
    );
    assert!(
        center_ok,
        "中心注入未生效: ({}, {}) expected {:.1},{:.1}",
        center.x, center.y, expected_x, expected_y
    );
    // 输入线程不应该回报错误。
    while let Ok(event) = event_rx.recv_timeout(Duration::from_millis(200)) {
        if let RemoteEvent::Error { message } = event {
            panic!("收到输入相关错误：{message}");
        }
    }
    drop(controller);
    handle.shutdown();
}

#[cfg(windows)]
fn wait_file_done<T, F>(
    rx: &mpsc::Receiver<T>,
    deadline: Duration,
    mut pick: F,
) -> (String, String, Option<String>)
where
    F: FnMut(&T) -> Option<(String, String, Option<String>, bool, Option<String>)>,
{
    let end = std::time::Instant::now() + deadline;
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero(), "等待文件传输完成超时");
        let event = rx.recv_timeout(left).expect("等待文件传输事件超时");
        if let Some((name, direction, path, done, error)) = pick(&event) {
            if done && direction == "receive" {
                return (name, direction, path);
            }
            assert!(error.is_none(), "文件传输失败：{error:?}");
        }
    }
}

#[cfg(windows)]
#[test]
#[ignore = "需要交互式 Windows 桌面（真实屏幕采集 + 本机回环文件传输）"]
fn file_transfer_works_in_both_directions() {
    let base = std::env::temp_dir().join(format!("nexere-remote-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let src_dir = base.join("src");
    let share_dir = base.join("share-received");
    let client_dir = base.join("client-received");
    std::fs::create_dir_all(src_dir.join("资料/子目录")).unwrap();
    std::fs::create_dir_all(&share_dir).unwrap();
    std::fs::create_dir_all(&client_dir).unwrap();
    let from_client = src_dir.join("hello 世界.txt");
    std::fs::write(&from_client, b"hello from controller\n").unwrap();
    let nested = src_dir.join("资料/子目录/深层.txt");
    std::fs::write(&nested, "嵌套文件夹内容".as_bytes()).unwrap();
    let from_share = src_dir.join("back.bin");
    let payload: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&from_share, &payload).unwrap();

    let (share_tx, share_rx) = mpsc::channel::<ShareEvent>();
    let mut handle = start_share(
        ShareConfig {
            bind: "127.0.0.1:0".into(),
            advertise_host: Some("127.0.0.1".into()),
            allow_input: false,
            allow_clipboard: false,
            receive_dir: Some(share_dir.clone()),
            relay: None,
            max_fps: 1,
            scale_percent: 100,
            max_kbps: 0,
            allow_audio: false,
            require_approval: false,
        },
        move |event| {
            let _ = share_tx.send(event);
        },
    )
    .expect("启动共享失败");
    let code = encode_code("127.0.0.1", handle.info.port, &handle.info.auth_code).unwrap();

    let (client_tx, client_rx) = mpsc::channel::<RemoteEvent>();
    let controller = connect_with_options(
        &code,
        ConnectOptions {
            clipboard_sync: false,
            play_audio: false,
            receive_dir: Some(client_dir.clone()),
        },
        move |event| {
            let _ = client_tx.send(event);
        },
    )
    .expect("控制端连接失败");
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        match share_rx.recv_timeout(left) {
            Ok(ShareEvent::Connected { .. }) => break,
            Ok(_) => continue,
            Err(_) => panic!("没有收到被控端连接事件"),
        }
    }

    // 控制端 -> 被控端：普通文件。
    controller
        .send_files(vec![from_client.to_string_lossy().into_owned()])
        .unwrap();
    let (name, direction, path) = wait_file_done(&share_rx, Duration::from_secs(30), |event| {
        if let ShareEvent::File {
            name,
            direction,
            path,
            done,
            error,
            ..
        } = event
        {
            Some((
                name.clone(),
                direction.clone(),
                path.clone(),
                *done,
                error.clone(),
            ))
        } else {
            None
        }
    });
    assert_eq!(name, "hello 世界.txt");
    assert_eq!(direction, "receive");
    let received = path.expect("缺少保存路径");
    assert_eq!(
        std::fs::read_to_string(received).unwrap(),
        "hello from controller\n"
    );

    // 控制端 -> 被控端：文件夹（保持相对路径）。
    controller
        .send_files(vec![src_dir.join("资料").to_string_lossy().into_owned()])
        .unwrap();
    let (name, direction, path) = wait_file_done(&share_rx, Duration::from_secs(30), |event| {
        if let ShareEvent::File {
            name,
            direction,
            path,
            done,
            error,
            ..
        } = event
        {
            Some((
                name.clone(),
                direction.clone(),
                path.clone(),
                *done,
                error.clone(),
            ))
        } else {
            None
        }
    });
    assert_eq!(name, "资料/子目录/深层.txt");
    assert_eq!(direction, "receive");
    let received = path.expect("缺少保存路径");
    assert_eq!(
        std::fs::read_to_string(&received).unwrap(),
        "嵌套文件夹内容"
    );
    assert!(
        received.replace('\\', "/").contains("资料/子目录/深层.txt"),
        "文件夹结构未保留：{received}"
    );

    // 被控端 -> 控制端：二进制文件。
    handle
        .send_files(vec![from_share.to_string_lossy().into_owned()])
        .unwrap();
    let (name, direction, path) = wait_file_done(&client_rx, Duration::from_secs(30), |event| {
        if let RemoteEvent::File {
            name,
            direction,
            path,
            done,
            error,
            ..
        } = event
        {
            Some((
                name.clone(),
                direction.clone(),
                path.clone(),
                *done,
                error.clone(),
            ))
        } else {
            None
        }
    });
    assert_eq!(name, "back.bin");
    assert_eq!(direction, "receive");
    let received = path.expect("缺少保存路径");
    assert_eq!(std::fs::read(received).unwrap(), payload);
    eprintln!("file transfer round trip OK");

    drop(controller);
    handle.shutdown();
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(windows)]
fn wait_clipboard_text(want: &str, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        {
            let _guard = nexere_remote::clipboard_lock();
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                if clipboard.get_text().map(|t| t == want).unwrap_or(false) {
                    return true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    false
}

#[cfg(windows)]
#[test]
#[ignore = "需要交互式 Windows 桌面（会临时修改剪贴板并恢复）"]
fn clipboard_text_sync_works_both_ways() {
    let (original, from_share, from_client) = {
        let _guard = nexere_remote::clipboard_lock();
        let mut local = arboard::Clipboard::new().expect("打开本机剪贴板失败");
        let original = local.get_text().ok();
        let from_share = format!("nexere-e2e-share-clip-{}", std::process::id());
        let from_client = format!("nexere-e2e-client-clip-{}", std::process::id());
        local.set_text(from_share.clone()).unwrap();
        (original, from_share, from_client)
    };

    let (share_tx, share_rx) = mpsc::channel::<ShareEvent>();
    let mut handle = start_share(
        ShareConfig {
            bind: "127.0.0.1:0".into(),
            advertise_host: Some("127.0.0.1".into()),
            allow_input: false,
            allow_clipboard: true,
            receive_dir: None,
            relay: None,
            max_fps: 1,
            scale_percent: 100,
            max_kbps: 0,
            allow_audio: false,
            require_approval: false,
        },
        move |event| {
            let _ = share_tx.send(event);
        },
    )
    .expect("启动共享失败");
    let code = encode_code("127.0.0.1", handle.info.port, &handle.info.auth_code).unwrap();
    let controller = connect_with_options(
        &code,
        ConnectOptions {
            clipboard_sync: true,
            play_audio: false,
            receive_dir: None,
        },
        |_| {},
    )
    .expect("控制端连接失败");
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        match share_rx.recv_timeout(left) {
            Ok(ShareEvent::Connected { .. }) => break,
            Ok(_) => continue,
            Err(_) => panic!("没有收到被控端连接事件"),
        }
    }

    let share_to_client = wait_clipboard_text(&from_share, Duration::from_secs(12));
    {
        let _guard = nexere_remote::clipboard_lock();
        let mut remote = arboard::Clipboard::new().expect("打开剪贴板失败");
        remote.set_text(from_client.clone()).unwrap();
    }
    let client_to_share = wait_clipboard_text(&from_client, Duration::from_secs(12));

    if let Some(text) = &original {
        let _guard = nexere_remote::clipboard_lock();
        if let Ok(mut local) = arboard::Clipboard::new() {
            let _ = local.set_text(text.clone());
        }
        if let Ok(mut remote) = arboard::Clipboard::new() {
            let _ = remote.set_text(text.clone());
        }
    }
    drop(controller);
    handle.shutdown();
    assert!(share_to_client, "被控端剪贴板没有同步到控制端");
    assert!(client_to_share, "控制端剪贴板没有同步到被控端");
    eprintln!("clipboard text sync round trip OK");
}

#[cfg(windows)]
#[test]
#[ignore = "需要交互式 Windows 桌面（真实屏幕采集 + 本机回环自建中继）"]
fn relay_share_and_connect_receives_a_real_frame() {
    let relay = start_relay("127.0.0.1:0").expect("启动中继失败");
    let relay_port = relay.local_addr().port();
    let (event_tx, event_rx) = mpsc::channel::<ShareEvent>();
    let mut handle = start_share(
        ShareConfig {
            bind: "127.0.0.1:0".into(),
            advertise_host: None,
            allow_input: false,
            allow_clipboard: false,
            receive_dir: None,
            relay: Some(RelayConfig {
                host: "127.0.0.1".into(),
                port: relay_port,
            }),
            max_fps: 1,
            scale_percent: 100,
            max_kbps: 0,
            allow_audio: false,
            require_approval: false,
        },
        move |event| {
            let _ = event_tx.send(event);
        },
    )
    .expect("启动中继共享失败");
    assert!(handle.info.relay);
    assert_eq!(handle.info.relay_host.as_deref(), Some("127.0.0.1"));
    assert_eq!(handle.info.relay_port, Some(relay_port));
    assert!(handle.info.code_string.starts_with("NXR2-"));
    let code = handle.info.code_string.clone();
    // 共享线程注册到中继后再加入；真实界面里用户复制连接码也需要一点时间。
    std::thread::sleep(Duration::from_millis(300));

    let (frame_tx, frame_rx) = mpsc::channel::<(u32, u32, Vec<u8>)>();
    let mut controller = connect(&code, move |event| {
        if let RemoteEvent::Frame { width, height, png } = event {
            let _ = frame_tx.send((width, height, png));
        }
    })
    .expect("通过中继连接失败");
    let end = std::time::Instant::now() + Duration::from_secs(15);
    let (width, height, png) = frame_rx
        .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
        .expect("通过中继未收到画面帧");
    assert!(width > 0 && height > 0);
    assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
    let mut connected = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline && !connected {
        if let Ok(ShareEvent::Connected { .. }) = event_rx.recv_timeout(Duration::from_millis(100))
        {
            connected = true;
        }
    }
    assert!(connected, "被控端应收到中继连接事件");
    controller.stop();
    handle.shutdown();
    drop(relay);
    eprintln!("relay frame {width}x{height} png={} bytes", png.len());
}

#[cfg(windows)]
#[test]
#[ignore = "需要交互式 Windows 桌面（真实屏幕采集）"]
fn approval_gate_allows_then_denies_and_scales_frame() {
    let (event_tx, event_rx) = mpsc::channel::<ShareEvent>();
    let mut handle = start_share(
        ShareConfig {
            bind: "127.0.0.1:0".into(),
            advertise_host: Some("127.0.0.1".into()),
            allow_input: false,
            allow_clipboard: false,
            receive_dir: None,
            relay: None,
            max_fps: 2,
            scale_percent: 50,
            max_kbps: 0,
            allow_audio: false,
            require_approval: true,
        },
        move |event| {
            let _ = event_tx.send(event);
        },
    )
    .expect("启动共享失败");
    let expected = screen_size().unwrap();
    let first_code = encode_code("127.0.0.1", handle.info.port, &handle.info.auth_code).unwrap();

    let (frame_tx, frame_rx) = mpsc::channel::<(u32, u32)>();
    let frame_tx2 = frame_tx.clone();
    let first_code_for_thread = first_code.clone();
    let join = std::thread::spawn(move || {
        connect(&first_code_for_thread, move |event| {
            if let RemoteEvent::Frame { width, height, .. } = event {
                let _ = frame_tx2.send((width, height));
            }
        })
    });
    let request = event_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("未收到连接确认请求");
    assert!(matches!(request, ShareEvent::ApprovalRequest { .. }));
    assert!(handle.respond_approval(true), "允许应答发送失败");
    let mut controller = join.join().unwrap().expect("允许后应连接成功");
    let (width, height) = frame_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("允许后没有收到画面帧");
    assert!(
        width < expected.0 && height < expected.1,
        "50% 画质应缩小帧尺寸：{width}x{height} vs {expected:?}"
    );
    controller.stop();
    drop(frame_tx);

    // 会话结束后连接码会轮换，等待新码再发起一次被拒绝的连接。
    let mut second_code = String::new();
    for _ in 0..50 {
        second_code = handle.current_info().code_string.clone();
        if second_code != first_code {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_ne!(second_code, first_code, "连接码应自动轮换");
    while event_rx.try_recv().is_ok() {}
    let join = std::thread::spawn(move || connect(&second_code, |_| {}));
    let request = event_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("未收到第二次确认请求");
    assert!(matches!(request, ShareEvent::ApprovalRequest { .. }));
    assert!(handle.respond_approval(false), "拒绝应答发送失败");
    let denied = join.join().unwrap();
    let message = denied.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(message.contains("拒绝"), "拒绝后应返回明确错误：{message}");
    handle.shutdown();
}
