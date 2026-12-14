//! RDP 远程音频：`rdpsnd` 静态通道接收 PCM，写进本机默认输出设备。
//!
//! 分层：
//! - `ironrdp-rdpsnd` 负责音频通道的报文与格式协商，客户端只需实现
//!   [`RdpsndClientHandler`]：声明自己支持什么格式、收到数据后往哪送；
//! - 播放交给 `cpal`（Windows WASAPI / Linux ALSA / macOS CoreAudio），
//!   这里固定声明 48 kHz、双声道、16 bit 有符号 PCM —— Windows 的 RDP 服务端
//!   一定支持这一档，声明得越少，服务端越好选；
//! - 播放放在独立线程：`cpal::Stream` 在部分平台上不是 `Send`，跨线程持有会出问题；
//!   主线程只往 channel 塞字节，真正的队列与设备都在音频线程里。
//!
//! 没有音频设备时（服务器、容器、静音的台式机）`start()` 返回错误，调用方据此提示
//! 一次并继续 —— 画面和键鼠不该因为没声卡就不能用。

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use ironrdp::rdpsnd::client::RdpsndClientHandler;
use ironrdp::rdpsnd::pdu::{AudioFormat, AudioFormatFlags, PitchPdu, VolumePdu, WaveFormat};

/// 我们主动声明的音频格式：48 kHz / 双声道 / 16 bit。
const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;

/// 队列上限（样本数）。约 2 秒，再长就丢最旧的 ——
/// 网络抖动后若放任堆积，声音会越来越"晚"，比丢帧更难受。
const MAX_QUEUED_SAMPLES: usize = (SAMPLE_RATE as usize) * (CHANNELS as usize) * 2;

/// 播放端句柄。持有它就能往音频线程塞数据；drop 后线程自然结束。
pub struct Output {
    tx: Sender<Vec<u8>>,
}

impl Output {
    pub fn push(&self, pcm: Vec<u8>) {
        let _ = self.tx.send(pcm);
    }
}

/// 构造我们要声明的格式描述。
fn pcm_format() -> AudioFormat {
    AudioFormat {
        format: WaveFormat::PCM,
        n_channels: CHANNELS,
        n_samples_per_sec: SAMPLE_RATE,
        n_avg_bytes_per_sec: SAMPLE_RATE * CHANNELS as u32 * 2,
        n_block_align: CHANNELS * 2,
        bits_per_sample: 16,
        data: None,
    }
}

/// 打开默认输出设备，起一个音频线程。
///
/// 失败原因会以字符串返回，调用方转成一行提示。常见原因：无声卡、被独占、
/// Linux 上没有 ALSA 设备（容器里很常见）。
pub fn start() -> Result<Output, String> {
    let (tx, rx) = channel::<Vec<u8>>();
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();

    let queue: Arc<Mutex<VecDeque<i16>>> = Arc::new(Mutex::new(VecDeque::new()));
    let thread_queue = queue.clone();

    std::thread::Builder::new()
        .name("nexere-audio".into())
        .spawn(move || {
            use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                let _ = ready_tx.send(Err("没有可用的音频输出设备".into()));
                return;
            };

            let config = cpal::StreamConfig {
                channels: CHANNELS,
                sample_rate: cpal::SampleRate(SAMPLE_RATE),
                buffer_size: cpal::BufferSize::Default,
            };

            let cb_queue = thread_queue.clone();
            let stream = device.build_output_stream(
                &config,
                move |out: &mut [i16], _| {
                    // 设备要多少给多少，队列空就补静音，绝不阻塞回调。
                    let Ok(mut q) = cb_queue.lock() else {
                        out.fill(0);
                        return;
                    };
                    for slot in out.iter_mut() {
                        *slot = q.pop_front().unwrap_or(0);
                    }
                },
                |err| eprintln!("[nexere-audio] 输出流错误：{err}"),
                None,
            );

            let stream = match stream {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("打开音频设备失败：{e}")));
                    return;
                }
            };

            if let Err(e) = stream.play() {
                let _ = ready_tx.send(Err(format!("启动音频输出失败：{e}")));
                return;
            }

            // 到这里设备就绪，通知调用方；若对方已放弃（recv 断开）也无妨。
            let _ = ready_tx.send(Ok(()));

            // stream 必须活得和这个循环一样久：提前 drop 会立刻静音。
            while let Ok(bytes) = rx.recv() {
                let Ok(mut q) = thread_queue.lock() else {
                    continue;
                };
                // 一次只认完整的 2 字节样本：奇数字节（不该出现）直接丢掉尾巴，
                // 避免把半截 PCM 当成一个样本塞进队列。
                for c in bytes.chunks(2) {
                    if let [lo, hi] = c {
                        q.push_back(i16::from_le_bytes([*lo, *hi]));
                    }
                }
                while q.len() > MAX_QUEUED_SAMPLES {
                    q.pop_front();
                }
            }

            drop(stream);
        })
        .map_err(|e| format!("创建音频线程失败：{e}"))?;

    match ready_rx.recv_timeout(std::time::Duration::from_secs(3)) {
        Ok(Ok(())) => Ok(Output { tx }),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("音频设备初始化超时".into()),
    }
}

/// `rdpsnd` 通道的客户端处理器：把收到的 PCM 交给 `Output`。
pub struct AudioBackend {
    out: Output,
    formats: Vec<AudioFormat>,
}

impl AudioBackend {
    pub fn new(out: Output) -> Self {
        Self {
            out,
            formats: vec![pcm_format()],
        }
    }
}

impl std::fmt::Debug for AudioBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioBackend")
            .field("formats", &self.formats.len())
            .finish()
    }
}

impl RdpsndClientHandler for AudioBackend {
    fn get_flags(&self) -> AudioFormatFlags {
        // 不宣称支持低延迟/音量回调，服务端按最保守的路径发数据。
        AudioFormatFlags::empty()
    }

    fn get_formats(&self) -> &[AudioFormat] {
        &self.formats
    }

    fn wave(&mut self, _format_no: usize, _ts: u32, data: Cow<'_, [u8]>) {
        if !data.is_empty() {
            self.out.push(data.into_owned());
        }
    }

    fn set_volume(&mut self, _volume: VolumePdu) {}

    fn set_pitch(&mut self, _pitch: PitchPdu) {}

    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 声明的格式符合_pcm_约定() {
        let f = pcm_format();
        assert_eq!(f.format, WaveFormat::PCM);
        assert_eq!(f.bits_per_sample, 16);
        assert_eq!(f.n_block_align, CHANNELS * 2);
        // 平均字节率必须与采样率、声道、位深自洽，否则服务端会拒
        assert_eq!(
            f.n_avg_bytes_per_sec,
            f.n_samples_per_sec * f.n_channels as u32 * (f.bits_per_sample as u32 / 8)
        );
    }

    #[test]
    fn 队列上限能容纳约两秒() {
        let per_sec = SAMPLE_RATE as usize * CHANNELS as usize;
        assert_eq!(MAX_QUEUED_SAMPLES, per_sec * 2);
    }
}
