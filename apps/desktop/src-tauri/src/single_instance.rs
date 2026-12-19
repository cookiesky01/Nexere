//! 单实例保护。
//!
//! 同一用户会话里只允许跑一个 Nexere 进程。第二次启动时不再创建新窗口，
//! 而是把已有窗口叫回前台（窗口可能被收进了托盘），然后立刻退出。
//!
//! 不引入 `tauri-plugin-single-instance`：本机离线构建时依赖不可用，
//! 而这件事在 Windows 上用系统命名互斥量 + 命名事件就够了，Unix 上用
//! 本地 socket 兜底。

#[cfg(windows)]
mod platform {
    type Handle = isize;
    type Bool = i32;
    type Dword = u32;
    type Lpcwstr = *const u16;
    type Hwnd = *mut std::ffi::c_void;

    const ERROR_ALREADY_EXISTS: Dword = 183;
    const EVENT_MODIFY_STATE: Dword = 0x0002;
    const INFINITE: Dword = 0xFFFF_FFFF;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const WAIT_OBJECT_0: Dword = 0;

    const MUTEX_NAME: &str = "Local\\Nexere_SingleInstance_Mutex";
    const EVENT_NAME: &str = "Local\\Nexere_SingleInstance_Event";
    const WINDOW_TITLE: &str = "Nexere";

    #[allow(non_snake_case)]
    extern "system" {
        fn CreateMutexW(attrs: *mut std::ffi::c_void, owner: Bool, name: Lpcwstr) -> Handle;
        fn CreateEventW(
            attrs: *mut std::ffi::c_void,
            manual_reset: Bool,
            initial_state: Bool,
            name: Lpcwstr,
        ) -> Handle;
        fn OpenEventW(access: Dword, inherit: Bool, name: Lpcwstr) -> Handle;
        fn SetEvent(event: Handle) -> Bool;
        fn WaitForSingleObject(handle: Handle, millis: Dword) -> Dword;
        fn CloseHandle(handle: Handle) -> Bool;
        fn GetLastError() -> Dword;
        fn FindWindowW(class: Lpcwstr, title: Lpcwstr) -> Hwnd;
        fn IsIconic(hwnd: Hwnd) -> Bool;
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> Bool;
        fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 拿到单实例身份后持有的系统句柄。主进程存活期间一直不释放。
    pub struct Instance {
        mutex: Handle,
        event: Handle,
    }

    impl Drop for Instance {
        fn drop(&mut self) {
            unsafe {
                if self.event != 0 {
                    CloseHandle(self.event);
                }
                if self.mutex != 0 {
                    CloseHandle(self.mutex);
                }
            }
        }
    }

    impl Instance {
        pub fn watch<F: Fn() + Send + 'static>(&self, f: F) {
            let event = self.event;
            if event == 0 {
                return;
            }
            std::thread::spawn(move || loop {
                let r = unsafe { WaitForSingleObject(event, INFINITE) };
                if r != WAIT_OBJECT_0 {
                    break;
                }
                f();
            });
        }
    }

    pub enum Acquire {
        Primary(Instance),
        Secondary,
        Unavailable,
    }

    /// 叫醒已经运行的实例：优先用命名事件，拿不到事件时退化成按标题找窗口。
    fn signal_existing(event_name: &str, title: &str) {
        unsafe {
            let name = wide(event_name);
            let ev = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if ev != 0 {
                SetEvent(ev);
                CloseHandle(ev);
                return;
            }
            let title = wide(title);
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if hwnd.is_null() {
                return;
            }
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }

    pub fn try_acquire(mutex_name: &str, event_name: &str, title: &str) -> Acquire {
        unsafe {
            let name = wide(mutex_name);
            let mutex = CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr());
            if mutex == 0 {
                // 连互斥量都建不起来时不拦启动：宁可多开，也不要打不开。
                return Acquire::Unavailable;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(mutex);
                signal_existing(event_name, title);
                return Acquire::Secondary;
            }
            let ev_name = wide(event_name);
            let event = CreateEventW(std::ptr::null_mut(), 0, 0, ev_name.as_ptr());
            Acquire::Primary(Instance { mutex, event })
        }
    }

    pub fn default_names() -> (&'static str, &'static str, &'static str) {
        (MUTEX_NAME, EVENT_NAME, WINDOW_TITLE)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn wide_string_is_nul_terminated() {
            let w = wide("Nexere");
            assert_eq!(w.last(), Some(&0));
            assert_eq!(&w[..6], &"Nexere".encode_utf16().collect::<Vec<_>>()[..]);
        }

        #[test]
        fn second_acquire_signals_first_instance() {
            let uniq = format!(
                "{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let mutex = format!("Local\\Nexere_Test_Mutex_{uniq}");
            let event = format!("Local\\Nexere_Test_Event_{uniq}");
            let first = match try_acquire(&mutex, &event, "NexereTestWindow") {
                Acquire::Primary(i) => i,
                _ => panic!("first acquire should be primary"),
            };
            let (tx, rx) = std::sync::mpsc::channel();
            first.watch(move || {
                let _ = tx.send(());
            });
            match try_acquire(&mutex, &event, "NexereTestWindow") {
                Acquire::Secondary => {}
                _ => panic!("second acquire should be secondary"),
            }
            rx.recv_timeout(std::time::Duration::from_secs(3))
                .expect("first instance should be signalled");
        }
    }
}

#[cfg(unix)]
mod platform {
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};

    pub struct Instance {
        listener: UnixListener,
        path: PathBuf,
    }

    impl Drop for Instance {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    impl Instance {
        pub fn watch<F: Fn() + Send + 'static>(&self, f: F) {
            let listener = match self.listener.try_clone() {
                Ok(l) => l,
                Err(_) => return,
            };
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    match stream {
                        Ok(mut s) => {
                            let mut buf = [0u8; 16];
                            let _ = s.read(&mut buf);
                            f();
                        }
                        Err(_) => break,
                    }
                }
            });
        }
    }

    pub enum Acquire {
        Primary(Instance),
        Secondary,
        Unavailable,
    }

    fn default_socket_path() -> PathBuf {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "user".to_string());
        let user: String = user
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        dir.join(format!("nexere-{user}.sock"))
    }

    pub fn try_acquire(path: &Path) -> Acquire {
        if let Ok(mut stream) = UnixStream::connect(path) {
            let _ = stream.write_all(b"show\n");
            return Acquire::Secondary;
        }
        // 上一次异常退出可能留下死 socket，先清掉。
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        match UnixListener::bind(path) {
            Ok(listener) => Acquire::Primary(Instance {
                listener,
                path: path.to_path_buf(),
            }),
            Err(_) => Acquire::Unavailable,
        }
    }

    pub fn default_path() -> PathBuf {
        default_socket_path()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn second_acquire_signals_first_instance() {
            let uniq = format!(
                "nexere-test-{}-{}.sock",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let path = std::env::temp_dir().join(uniq);
            let first = match try_acquire(&path) {
                Acquire::Primary(i) => i,
                _ => panic!("first acquire should be primary"),
            };
            let (tx, rx) = std::sync::mpsc::channel();
            first.watch(move || {
                let _ = tx.send(());
            });
            match try_acquire(&path) {
                Acquire::Secondary => {}
                _ => panic!("second acquire should be secondary"),
            }
            rx.recv_timeout(std::time::Duration::from_secs(3))
                .expect("first instance should be signalled");
        }
    }
}

#[cfg(not(any(windows, unix)))]
mod platform {
    pub struct Instance;
    impl Instance {
        pub fn watch<F: Fn() + Send + 'static>(&self, _f: F) {}
    }
    pub enum Acquire {
        Unavailable,
    }
    pub fn try_acquire() -> Acquire {
        Acquire::Unavailable
    }
}

use std::sync::OnceLock;

static INSTANCE: OnceLock<platform::Instance> = OnceLock::new();

/// 尝试成为唯一实例。返回 `false` 说明已有实例在跑，并且已经通知它显示窗口。
pub fn acquire() -> bool {
    #[cfg(windows)]
    {
        let (mutex, event, title) = platform::default_names();
        match platform::try_acquire(mutex, event, title) {
            platform::Acquire::Primary(i) => {
                let _ = INSTANCE.set(i);
                true
            }
            platform::Acquire::Secondary => false,
            platform::Acquire::Unavailable => true,
        }
    }
    #[cfg(unix)]
    {
        match platform::try_acquire(&platform::default_path()) {
            platform::Acquire::Primary(i) => {
                let _ = INSTANCE.set(i);
                true
            }
            platform::Acquire::Secondary => false,
            platform::Acquire::Unavailable => true,
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = platform::try_acquire();
        true
    }
}

/// 监听来自后续启动实例的通知，收到后执行 `f`（把主窗口叫回前台）。
pub fn watch<F: Fn() + Send + 'static>(f: F) {
    if let Some(instance) = INSTANCE.get() {
        instance.watch(f);
    }
}
