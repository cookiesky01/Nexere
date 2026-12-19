//! 本地终端：用一个 Windows 伪终端（ConPTY）跑 PowerShell。
//!
//! 这是可选项，不是 SSH 的替代品：连接工具里很多排障动作要在本机做，
//! 以前只能另开一个终端窗口。这里复用终端标签的会话协议
//! （`ssh_connect` 返回的 sessionId 与 `ssh://data/{sid}` 事件），
//! 所以前端 TerminalView 不需要区分本地与远端。

#![cfg(windows)]

use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use tauri::{AppHandle, Emitter, Manager};

use crate::{stash_backlog, AppState};

type Handle = isize;

const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
const STARTF_USESTDHANDLES: u32 = 0x0000_0100;

#[repr(C)]
#[derive(Clone, Copy)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: i32,
}

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    lp_reserved: *mut u16,
    lp_desktop: *mut u16,
    lp_title: *mut u16,
    dw_x: u32,
    dw_y: u32,
    dw_x_size: u32,
    dw_y_size: u32,
    dw_x_count_chars: u32,
    dw_y_count_chars: u32,
    dw_fill_attribute: u32,
    dw_flags: u32,
    w_show_window: u16,
    cb_reserved2: u16,
    lp_reserved2: *mut u8,
    h_std_input: Handle,
    h_std_output: Handle,
    h_std_error: Handle,
}

#[repr(C)]
struct StartupInfoExW {
    startup_info: StartupInfoW,
    lp_attribute_list: *mut c_void,
}

#[repr(C)]
struct ProcessInformation {
    h_process: Handle,
    h_thread: Handle,
    dw_process_id: u32,
    dw_thread_id: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreatePipe(read: *mut Handle, write: *mut Handle, attrs: *const SecurityAttributes, size: u32) -> i32;
    fn CreatePseudoConsole(size: Coord, input: Handle, output: Handle, flags: u32, pc: *mut Handle) -> i32;
    fn ClosePseudoConsole(pc: Handle);
    fn ResizePseudoConsole(pc: Handle, size: Coord) -> i32;
    fn CreateProcessW(
        application: *const u16,
        command_line: *mut u16,
        process_attrs: *const SecurityAttributes,
        thread_attrs: *const SecurityAttributes,
        inherit_handles: i32,
        creation_flags: u32,
        environment: *const c_void,
        current_directory: *const u16,
        startup_info: *const StartupInfoW,
        process_info: *mut ProcessInformation,
    ) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    fn TerminateProcess(handle: Handle, code: u32) -> i32;
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *const c_void,
        size: usize,
        previous: *mut c_void,
        return_size: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
}

/// 一个本机 PowerShell 会话。克隆出来只共享句柄；Drop/close 幂等。
#[derive(Clone)]
pub struct LocalShell {
    input: Arc<Mutex<File>>,
    pc: Arc<AtomicIsize>,
    process: Arc<AtomicIsize>,
    closed: Arc<AtomicBool>,
}

impl LocalShell {
    pub fn write(&self, data: &[u8]) -> Result<(), String> {
        let mut input = self.input.lock().map_err(|_| "本地终端输入锁已损坏".to_string())?;
        input.write_all(data).map_err(|e| format!("写入本地终端失败：{e}"))?;
        input.flush().map_err(|e| format!("刷新本地终端失败：{e}"))
    }

    pub fn resize(&self, cols: u32, rows: u32) {
        let pc = self.pc.load(Ordering::SeqCst);
        if pc == 0 || cols == 0 || rows == 0 {
            return;
        }
        let size = Coord { x: cols.min(400) as i16, y: rows.min(200) as i16 };
        unsafe {
            ResizePseudoConsole(pc, size);
        }
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let process = self.process.swap(0, Ordering::SeqCst);
        unsafe {
            if process != 0 {
                TerminateProcess(process, 1);
                WaitForSingleObject(process, 800);
                CloseHandle(process);
            }
            let pc = self.pc.swap(0, Ordering::SeqCst);
            if pc != 0 {
                ClosePseudoConsole(pc);
            }
        }
    }
}

impl Drop for LocalShell {
    fn drop(&mut self) {
        // 只有最后一个克隆真正释放时才关底层句柄（Arc 计数判断）
        if Arc::strong_count(&self.closed) == 1 {
            self.close();
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 打开一个本地 PowerShell 伪终端；输出走 `ssh://data/{sid}`，结束走 `ssh://exit/{sid}`。
pub fn open<R: tauri::Runtime>(app: &AppHandle<R>, sid: &str, cols: u16, rows: u16) -> Result<LocalShell, String> {
    let mut out_read: Handle = 0;
    let mut out_write: Handle = 0;
    let mut in_read: Handle = 0;
    let mut in_write: Handle = 0;
    unsafe {
        if CreatePipe(&mut out_read, &mut out_write, std::ptr::null(), 0) == 0 {
            return Err("创建本地终端输出管道失败".into());
        }
        if CreatePipe(&mut in_read, &mut in_write, std::ptr::null(), 0) == 0 {
            CloseHandle(out_read);
            CloseHandle(out_write);
            return Err("创建本地终端输入管道失败".into());
        }
    }

    let size = Coord { x: cols.max(20) as i16, y: rows.max(5) as i16 };
    let mut pc: Handle = 0;
    let ok = unsafe { CreatePseudoConsole(size, in_read, out_write, 0, &mut pc) };
    // ConPTY 侧句柄要保留到子进程创建完成；提前关闭会让部分 Windows 版本立即 EOF
    if ok != 0 || pc == 0 {
        unsafe {
            CloseHandle(out_read);
            CloseHandle(in_write);
        }
        return Err("创建本地伪终端失败（需要 Windows 10 1809 及以上）".into());
    }

    // STARTUPINFOEX + PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
    let mut attr_size: usize = 0;
    unsafe {
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut attr_size);
    }
    let mut attr_buf = vec![0u8; attr_size.max(1)];
    let attr_ok = unsafe {
        InitializeProcThreadAttributeList(attr_buf.as_mut_ptr() as *mut c_void, 1, 0, &mut attr_size) != 0
    };
    if !attr_ok {
        cleanup_pc(pc, out_read, in_write);
        return Err("初始化本地终端进程属性失败".into());
    }
    let update_ok = unsafe {
        UpdateProcThreadAttribute(
            attr_buf.as_mut_ptr() as *mut c_void,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            pc as *const c_void,
            std::mem::size_of::<Handle>(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) != 0
    };
    if !update_ok {
        unsafe { DeleteProcThreadAttributeList(attr_buf.as_mut_ptr() as *mut c_void) };
        cleanup_pc(pc, out_read, in_write);
        return Err("绑定本地伪终端到进程失败".into());
    }

    let mut si: StartupInfoExW = unsafe { std::mem::zeroed() };
    si.startup_info.cb = std::mem::size_of::<StartupInfoExW>() as u32;
    // 保持句柄为空，但加上 USESTDHANDLES，避免子进程继承本进程的控制台句柄（ConPTY 会接管）
    si.startup_info.dw_flags = STARTF_USESTDHANDLES;
    si.lp_attribute_list = attr_buf.as_mut_ptr() as *mut c_void;
    let mut cmd = wide("powershell.exe -NoLogo");
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
    let created = unsafe {
        CreateProcessW(
            std::ptr::null(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            std::ptr::null(),
            std::ptr::null(),
            &si.startup_info as *const StartupInfoW,
            &mut pi,
        )
    };
    unsafe {
        DeleteProcThreadAttributeList(attr_buf.as_mut_ptr() as *mut c_void);
    }
    if created == 0 {
        cleanup_pc(pc, out_read, in_write);
        return Err("启动本地 PowerShell 失败".into());
    }
    unsafe {
        CloseHandle(pi.h_thread);
        CloseHandle(in_read);
        CloseHandle(out_write);
    }

    let input_file = unsafe { File::from_raw_handle(in_write as RawHandle) };
    let mut output_file = unsafe { File::from_raw_handle(out_read as RawHandle) };

    let shell = LocalShell {
        input: Arc::new(Mutex::new(input_file)),
        pc: Arc::new(AtomicIsize::new(pc)),
        process: Arc::new(AtomicIsize::new(pi.h_process)),
        closed: Arc::new(AtomicBool::new(false)),
    };

    let app_handle = app.clone();
    let sid_owned = sid.to_string();
    thread::Builder::new()
        .name("nexere-local-shell".into())
        .spawn(move || {
            let mut buf = [0u8; 8192];
            let mut exit_reason = "本地终端已退出".to_string();
            loop {
                match output_file.read(&mut buf) {
                    Ok(0) => {
                        break;
                    }
                    Err(e) => {
                        exit_reason = format!("本地终端读取失败：{e}");
                        break;
                    }
                    Ok(n) => {
                        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                        // 和 ssh_connect 一样先攒 backlog：前端拿到 sessionId 后才会 listen
                        tauri::async_runtime::block_on(stash_backlog(&app_handle, &sid_owned, &text));
                        let _ = app_handle.emit(&format!("ssh://data/{sid_owned}"), &text);
                    }
                }
            }
            if let Some(st) = app_handle.try_state::<AppState>() {
                if let Ok(mut map) = st.local_shells.try_lock() {
                    map.remove(&sid_owned);
                }
            }
            if exit_reason.is_empty() {
                exit_reason = "本地终端已结束".into();
            }
            let _ = app_handle.emit(&format!("ssh://exit/{sid_owned}"), &exit_reason);
        })
        .map_err(|e| format!("启动本地终端读取线程失败：{e}"))?;

    Ok(shell)
}

fn cleanup_pc(pc: Handle, out_read: Handle, in_write: Handle) {
    unsafe {
        CloseHandle(out_read);
        CloseHandle(in_write);
        if pc != 0 {
            ClosePseudoConsole(pc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use tauri::Listener;

    #[test]
    fn wide_string_is_nul_terminated() {
        let w = wide("ab");
        assert_eq!(w, vec![97, 98, 0]);
    }

    /// 真正拉起一次 ConPTY PowerShell：写入命令并等待输出经 `ssh://data/{sid}` 回来。
    #[test]
    fn local_shell_runs_powershell_and_emits_output() {
        let app = tauri::test::mock_builder()
            .manage(AppState::default())
            .build(tauri::generate_context!())
            .expect("mock app");
        let handle = app.handle().clone();
        let received = Arc::new(Mutex::new(String::new()));
        let sink = received.clone();
        handle.listen("ssh://data/__test_local__", move |e| {
            sink.lock().unwrap().push_str(e.payload());
        });
        let shell = open(&handle, "__test_local__", 80, 24).expect("conpty");
        shell
            .write(b"Write-Output NEXERE_LOCAL_OK\r\n")
            .expect("write");
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if received.lock().unwrap().contains("NEXERE_LOCAL_OK") {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let out = received.lock().unwrap().clone();
        shell.close();
        assert!(out.contains("NEXERE_LOCAL_OK"), "output: {out}");
    }
}
