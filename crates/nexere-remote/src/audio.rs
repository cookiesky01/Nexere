//! 远程系统音频（仅控制端方向：被控端采集系统输出，控制端播放）。
//! Windows 使用 WASAPI 回环采集 + waveOut 播放；其他平台暂不支持。

use std::sync::atomic::AtomicBool;
#[cfg(windows)]
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// 统一的 PCM 格式：48 kHz、双声道、16 位有符号整数。
pub const SAMPLE_RATE: u32 = 48_000;
#[cfg(windows)]
pub const CHANNELS: u16 = 2;
#[cfg(windows)]
pub const BLOCK_ALIGN: usize = 4;
/// 每块约 20ms 音频。
#[cfg(windows)]
pub const CHUNK_BYTES: usize = 3_840;

/// 启动系统声音采集，允许失败（例如无播放设备）；成功时后台线程循环回调 PCM 块。
pub fn start_capture<F>(stop: Arc<AtomicBool>, on_chunk: F) -> Result<(), String>
where
    F: Fn(Vec<u8>) + Send + 'static,
{
    imp::start_capture(stop, on_chunk)
}

/// 播放对方发来的 PCM 块；缓冲区在后台线程串行写入音频设备。
pub struct AudioPlayer {
    inner: imp::PlayerHandle,
}

impl AudioPlayer {
    pub fn start() -> Result<Self, String> {
        Ok(Self {
            inner: imp::start_player()?,
        })
    }

    pub fn push(&self, pcm: Vec<u8>) {
        self.inner.push(pcm);
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.inner.stop();
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn start_capture<F>(_stop: Arc<AtomicBool>, _on_chunk: F) -> Result<(), String>
    where
        F: Fn(Vec<u8>) + Send + 'static,
    {
        Err("当前平台暂不支持采集系统声音".into())
    }

    pub struct PlayerHandle;

    pub fn start_player() -> Result<PlayerHandle, String> {
        Err("当前平台暂不支持播放远程声音".into())
    }

    impl PlayerHandle {
        pub fn push(&self, _pcm: Vec<u8>) {}
        pub fn stop(&self) {}
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::mem::size_of;
    use std::ptr::null_mut;
    use std::sync::Mutex;
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::{
        waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
        waveOutWrite, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, HWAVEOUT, MIDI_WAVE_OPEN_TYPE, WAVEFORMATEX,
        WAVEHDR, WAVE_MAPPER,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    fn pcm_format() -> WAVEFORMATEX {
        WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: CHANNELS,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * BLOCK_ALIGN as u32,
            nBlockAlign: BLOCK_ALIGN as u16,
            wBitsPerSample: 16,
            cbSize: 0,
        }
    }

    pub fn start_capture<F>(stop: Arc<AtomicBool>, on_chunk: F) -> Result<(), String>
    where
        F: Fn(Vec<u8>) + Send + 'static,
    {
        thread::Builder::new()
            .name("nexere-remote-audio-capture".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED).ok();
                let _ = capture_loop(&stop, &on_chunk);
                CoUninitialize();
            })
            .map(|_| ())
            .map_err(|e| format!("启动音频采集线程失败：{e}"))
    }

    unsafe fn capture_loop<F>(stop: &AtomicBool, on_chunk: &F) -> Result<(), String>
    where
        F: Fn(Vec<u8>),
    {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("无法访问音频设备：{e}"))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(
                windows::Win32::Media::Audio::eRender,
                windows::Win32::Media::Audio::eConsole,
            )
            .map_err(|e| format!("找不到默认播放设备：{e}"))?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("无法打开音频客户端：{e}"))?;
        let format = pcm_format();
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                10_000_000,
                0,
                &format,
                None,
            )
            .map_err(|e| format!("初始化音频回环失败：{e}"))?;
        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| format!("获取音频采集接口失败：{e}"))?;
        client
            .Start()
            .map_err(|e| format!("启动音频采集失败：{e}"))?;
        let mut pending: Vec<u8> = Vec::with_capacity(CHUNK_BYTES * 2);
        while !stop.load(Ordering::Relaxed) {
            let mut packet = match capture.GetNextPacketSize() {
                Ok(size) => size,
                Err(_) => break,
            };
            while packet > 0 {
                let mut data: *mut u8 = null_mut();
                let mut frames: u32 = 0;
                let mut flags: u32 = 0;
                if capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                let bytes = frames as usize * BLOCK_ALIGN;
                if flags & 0x2 != 0 || data.is_null() {
                    pending.resize(pending.len() + bytes, 0);
                } else {
                    pending.extend_from_slice(std::slice::from_raw_parts(data, bytes));
                }
                let _ = capture.ReleaseBuffer(frames);
                while pending.len() >= CHUNK_BYTES {
                    let chunk: Vec<u8> = pending.drain(..CHUNK_BYTES).collect();
                    on_chunk(chunk);
                }
                packet = capture.GetNextPacketSize().unwrap_or(0);
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = client.Stop();
        Ok(())
    }

    pub struct PlayerHandle {
        tx: std::sync::mpsc::Sender<Vec<u8>>,
        stop: Arc<AtomicBool>,
        thread: Mutex<Option<JoinHandle<()>>>,
    }

    pub fn start_player() -> Result<PlayerHandle, String> {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let thread = thread::Builder::new()
            .name("nexere-remote-audio-play".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED).ok();
                play_loop(rx, &stop_thread);
                CoUninitialize();
            })
            .map_err(|e| format!("启动音频播放线程失败：{e}"))?;
        Ok(PlayerHandle {
            tx,
            stop,
            thread: Mutex::new(Some(thread)),
        })
    }

    unsafe fn play_loop(rx: std::sync::mpsc::Receiver<Vec<u8>>, stop: &AtomicBool) {
        let mut handle = HWAVEOUT::default();
        let fmt = pcm_format();
        if waveOutOpen(
            Some(&mut handle),
            WAVE_MAPPER,
            &fmt,
            None,
            None,
            MIDI_WAVE_OPEN_TYPE(0),
        ) != 0
        {
            return;
        }
        while !stop.load(Ordering::Relaxed) {
            let mut data = match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(chunk) => chunk,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            };
            let mut header: WAVEHDR = std::mem::zeroed();
            header.lpData = windows::core::PSTR(data.as_mut_ptr());
            header.dwBufferLength = data.len() as u32;
            let size = size_of::<WAVEHDR>() as u32;
            if waveOutPrepareHeader(handle, &mut header, size) != 0 {
                continue;
            }
            if waveOutWrite(handle, &mut header, size) == 0 {
                let deadline = Instant::now() + Duration::from_millis(400);
                while Instant::now() < deadline && header.dwFlags & 0x1 == 0 {
                    thread::sleep(Duration::from_millis(3));
                }
                let _ = waveOutUnprepareHeader(handle, &mut header, size);
            }
            drop(data);
        }
        let _ = waveOutReset(handle);
        let _ = waveOutClose(handle);
    }

    impl PlayerHandle {
        pub fn push(&self, pcm: Vec<u8>) {
            let _ = self.tx.send(pcm);
        }

        pub fn stop(&self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Ok(mut guard) = self.thread.lock() {
                if let Some(handle) = guard.take() {
                    let _ = handle.join();
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    /// 真实音频设备上的回环冒烟测试：向默认输出设备播放 20 段 440Hz 正弦波，
    /// 确认系统回环采集能收到 PCM。需要可用的音频输出设备，默认忽略。
    #[test]
    #[ignore]
    fn loopback_capture_receives_played_tone() {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        start_capture(stop.clone(), move |pcm| {
            let _ = tx.send(pcm);
        })
        .expect("start capture");
        let player = AudioPlayer::start().expect("start player");
        thread::sleep(Duration::from_millis(150));
        for chunk_index in 0..20u32 {
            let mut pcm = Vec::with_capacity(CHUNK_BYTES);
            for frame in 0..(CHUNK_BYTES / BLOCK_ALIGN) {
                let t = chunk_index * (CHUNK_BYTES as u32 / BLOCK_ALIGN as u32) + frame as u32;
                let sample = ((t as f32 * 440.0 * 2.0 * std::f32::consts::PI / SAMPLE_RATE as f32)
                    .sin()
                    * 12000.0) as i16;
                let bytes = sample.to_le_bytes();
                pcm.extend_from_slice(&bytes);
                pcm.extend_from_slice(&bytes);
            }
            player.push(pcm);
        }
        let got = rx
            .recv_timeout(Duration::from_secs(4))
            .expect("capture produced audio");
        assert!(!got.is_empty());
        stop.store(true, Ordering::Relaxed);
    }
}
