//! 串口会话的 IO 层。
//!
//! 参数校验、端口枚举、UTF-8 流式解码都在 `nexere_core::serial`（有单测），
//! 这里只负责：开设备、起读线程、把字节转成事件推给前端、把用户输入写回去。
//!
//! 事件名与 SSH/Telnet 保持一致（`ssh://data/<sid>`、`ssh://exit/<sid>`），
//! 前端拿同一个终端组件就能显示串口，不需要多写一套视图。
//!
//! 读线程用 `std::thread` 而不是 tokio task：`serialport` 的读写是阻塞 API，
//! 且 Windows 上 COM 句柄不适合塞进 async 运行时里；一个串口一条线程，够用且省心。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serialport::{DataBits, FlowControl, Parity, SerialPort, StopBits};
use tauri::{AppHandle, Emitter, Manager, State};

use nexere_core::serial::{SerialPortInfo, SerialSpec, Utf8Stream};

use crate::{next_session_id, stash_backlog};

/// 一条已打开的串口。
///
/// 写句柄与读线程各持一份 `try_clone` 出来的副本 —— `serialport` 允许多个句柄
/// 操作同一设备，读写并发不会互相阻塞。
struct Conn {
    write: StdMutex<Box<dyn SerialPort>>,
    spec: StdMutex<SerialSpec>,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct SerialState {
    conns: StdMutex<HashMap<String, Arc<Conn>>>,
}

fn parity_of(v: &str) -> Parity {
    match v {
        "odd" => Parity::Odd,
        "even" => Parity::Even,
        _ => Parity::None,
    }
}

fn flow_of(v: &str) -> FlowControl {
    match v {
        "software" => FlowControl::Software,
        "hardware" => FlowControl::Hardware,
        _ => FlowControl::None,
    }
}

fn data_bits_of(v: u8) -> DataBits {
    match v {
        5 => DataBits::Five,
        6 => DataBits::Six,
        7 => DataBits::Seven,
        _ => DataBits::Eight,
    }
}

fn stop_bits_of(v: u8) -> StopBits {
    if v == 2 {
        StopBits::Two
    } else {
        StopBits::One
    }
}

fn open_port(spec: &SerialSpec) -> Result<Box<dyn SerialPort>, String> {
    serialport::new(&spec.port, spec.baud)
        .data_bits(data_bits_of(spec.data_bits))
        .stop_bits(stop_bits_of(spec.stop_bits))
        .parity(parity_of(&spec.parity))
        .flow_control(flow_of(&spec.flow))
        // 读超时短一点：读线程靠它周期性检查停止标志，关会话才不会被卡住
        .timeout(Duration::from_millis(60))
        .open()
        .map_err(|e| format!("打开 {} 失败：{e}", spec.port))
}

/// 列出本机串口。容器/无 udev 环境返回空表，前端显示空态即可。
#[tauri::command]
pub async fn serial_list() -> Result<Vec<SerialPortInfo>, String> {
    Ok(nexere_core::serial::list_ports())
}

/// 打开串口并返回 session_id。
#[tauri::command]
pub async fn serial_open(
    app: AppHandle,
    state: State<'_, SerialState>,
    spec: SerialSpec,
) -> Result<String, String> {
    spec.validate()?;
    let port = open_port(&spec)?;
    // 打开瞬间设备可能正吐数据，先把残留冲掉，避免开会话先看到半行旧信息
    let _ = port.clear(serialport::ClearBuffer::Input);

    let reader = port
        .try_clone()
        .map_err(|e| format!("克隆串口句柄失败：{e}"))?;

    let sid = next_session_id();
    let stop = Arc::new(AtomicBool::new(false));

    let conn = Arc::new(Conn {
        write: StdMutex::new(port),
        spec: StdMutex::new(spec.clone()),
        stop: stop.clone(),
    });
    state
        .conns
        .lock()
        .map_err(|_| "串口状态锁已损坏".to_string())?
        .insert(sid.clone(), conn);

    // 订阅前攒的字节：借用 SSH 的 backlog 机制，前端订阅后会取一次
    if let Some(st) = app.try_state::<crate::AppState>() {
        st.backlog.lock().await.insert(sid.clone(), String::new());
    }

    let (app2, sid2) = (app.clone(), sid.clone());
    std::thread::Builder::new()
        .name(format!("nexere-serial-{sid}"))
        .spawn(move || {
            read_loop(reader, app2, sid2, stop);
        })
        .map_err(|e| format!("创建串口读线程失败：{e}"))?;

    Ok(sid)
}

/// 读线程主体：把设备输出切成字符串推给前端。
fn read_loop(mut port: Box<dyn SerialPort>, app: AppHandle, sid: String, stop: Arc<AtomicBool>) {
    let mut decoder = Utf8Stream::new();
    let mut buf = [0u8; 4096];
    let mut exit_reason = String::new();

    while !stop.load(Ordering::Relaxed) {
        match port.read(&mut buf) {
            Ok(0) => {}
            Ok(n) => {
                let text = decoder.push(&buf[..n]);
                if !text.is_empty() {
                    let _ = app.emit(&format!("ssh://data/{sid}"), &text);
                    // 同步写进 backlog：万一前端还没订阅（刚开标签的瞬间），
                    // 这段输出不会丢
                    tauri::async_runtime::block_on(stash_backlog(&app, &sid, &text));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => {
                let tail = decoder.flush();
                if !tail.is_empty() {
                    let _ = app.emit(&format!("ssh://data/{sid}"), &tail);
                }
                let _ = app.emit(
                    &format!("ssh://data/{sid}"),
                    format!("\r\n\x1b[31m串口读取中断：{e}\x1b[0m\r\n"),
                );
                exit_reason = format!("串口读取中断：{e}");
                break;
            }
        }
    }

    let tail = decoder.flush();
    if !tail.is_empty() {
        let _ = app.emit(&format!("ssh://data/{sid}"), &tail);
    }
    if exit_reason.is_empty() {
        exit_reason = if stop.load(Ordering::Relaxed) {
            "串口会话已关闭".into()
        } else {
            "串口读取已结束".into()
        };
    }
    let _ = app.emit(&format!("ssh://exit/{sid}"), &exit_reason);
}

/// 往串口写数据（前端把按键字符原样送来）。
#[tauri::command]
pub async fn serial_write(
    state: State<'_, SerialState>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    let conn = {
        let map = state.conns.lock().map_err(|_| "串口状态锁已损坏")?;
        map.get(&session_id).cloned()
    };
    let Some(conn) = conn else {
        return Err("串口会话不存在".into());
    };
    let mut w = conn.write.lock().map_err(|_| "串口写锁已损坏")?;
    w.write_all(data.as_bytes())
        .and_then(|_| w.flush())
        .map_err(|e| format!("写入串口失败：{e}"))
}

/// 会话中切换参数（改波特率是 console 调试的高频操作）。
///
/// 只允许改速率与数据格式，设备名不允许换 —— 换设备等于换会话，直接重开。
#[tauri::command]
pub async fn serial_config(
    state: State<'_, SerialState>,
    session_id: String,
    spec: SerialSpec,
) -> Result<(), String> {
    spec.validate()?;
    let conn = {
        let map = state.conns.lock().map_err(|_| "串口状态锁已损坏")?;
        map.get(&session_id).cloned()
    };
    let Some(conn) = conn else {
        return Err("串口会话不存在".into());
    };

    let mut w = conn.write.lock().map_err(|_| "串口写锁已损坏")?;
    // 顺序有讲究：波特率最后设，避免中途以新速率跑在旧格式上
    w.set_data_bits(data_bits_of(spec.data_bits))
        .map_err(to_s)?;
    w.set_stop_bits(stop_bits_of(spec.stop_bits))
        .map_err(to_s)?;
    w.set_parity(parity_of(&spec.parity)).map_err(to_s)?;
    w.set_flow_control(flow_of(&spec.flow)).map_err(to_s)?;
    w.set_baud_rate(spec.baud).map_err(to_s)?;
    drop(w);

    if let Ok(mut cur) = conn.spec.lock() {
        cur.baud = spec.baud;
        cur.data_bits = spec.data_bits;
        cur.stop_bits = spec.stop_bits;
        cur.parity = spec.parity;
        cur.flow = spec.flow;
    }
    Ok(())
}

fn to_s<E: std::fmt::Display>(e: E) -> String {
    format!("切换串口参数失败：{e}")
}

/// 关闭会话。先置停止标志，读线程会在下一个超时周期退出。
#[tauri::command]
pub async fn serial_close(state: State<'_, SerialState>, session_id: String) -> Result<(), String> {
    let conn = {
        let mut map = state.conns.lock().map_err(|_| "串口状态锁已损坏")?;
        map.remove(&session_id)
    };
    if let Some(conn) = conn {
        conn.stop.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// 一次性停掉所有串口会话（锁库时用）。
///
/// 只置停止标志、不 join 线程：读线程本来就靠 60ms 读超时轮询这个标志，
/// 在这里等它退出会让锁库卡上好几秒。
pub fn close_all(state: &SerialState) {
    let drained: Vec<Arc<Conn>> = match state.conns.lock() {
        Ok(mut map) => map.drain().map(|(_, c)| c).collect(),
        Err(_) => return,
    };
    for c in drained {
        c.stop.store(true, Ordering::Relaxed);
    }
}

/// 当前会话的参数，供前端在标签上显示 `COM3 · 115200 8N1`。
#[tauri::command]
pub async fn serial_info(
    state: State<'_, SerialState>,
    session_id: String,
) -> Result<String, String> {
    let conn = {
        let map = state.conns.lock().map_err(|_| "串口状态锁已损坏")?;
        map.get(&session_id).cloned()
    };
    let Some(conn) = conn else {
        return Err("串口会话不存在".into());
    };
    Ok(conn
        .spec
        .lock()
        .map(|s| s.summary())
        .unwrap_or_else(|_| String::new()))
}
