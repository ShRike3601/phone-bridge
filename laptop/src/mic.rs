//! Phone → PC live microphone input. Streams raw 16-bit signed mono PCM over TLS 1.3 (`POST /mic`)
//! to either:
//!   - any Windows audio output device (including VB-Cable `CABLE Input` so Discord/Zoom/Meet see a real mic), and/or
//!   - an optional WAV recording in `Downloads\Phone Bridge`.
//! Zero extra Rust crates: uses Windows' built-in `winmm.dll` waveOut API.

use std::{
    ffi::c_void,
    fs::File,
    io::{BufWriter, Seek, SeekFrom, Write},
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
};

use axum::{body::Body, extract::Query, http::StatusCode};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static LEVEL: AtomicU32 = AtomicU32::new(0); // 0..100 RMS meter
static MONITOR: AtomicBool = AtomicBool::new(true);
static RECORDING: AtomicBool = AtomicBool::new(false);
static SELECTED_DEV: AtomicI32 = AtomicI32::new(i32::MIN); // i32::MIN = auto (prefer VB-Cable else default -1)

#[derive(Serialize, Clone)]
pub struct AudioDevice {
    pub id: i32,
    pub name: String,
    pub is_virtual_cable: bool,
}

fn recorder() -> &'static Mutex<Option<(BufWriter<File>, u32, String)>> {
    static R: OnceLock<Mutex<Option<(BufWriter<File>, u32, String)>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(None))
}

struct Guard;
impl Guard {
    fn new() -> Self {
        LIVE.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
        LEVEL.store(0, Ordering::Relaxed);
        let _ = stop_recording();
    }
}

pub fn active() -> bool {
    LIVE.load(Ordering::SeqCst) > 0
}

pub fn level() -> u32 {
    LEVEL.load(Ordering::Relaxed)
}

pub fn monitoring() -> bool {
    MONITOR.load(Ordering::Relaxed)
}

pub fn set_monitoring(on: bool) {
    MONITOR.store(on, Ordering::Relaxed);
}

pub fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

pub fn level_json() -> serde_json::Value {
    serde_json::json!({
        "active": active(),
        "level": level(),
        "recording": recording(),
    })
}

pub fn selected_device_from(devices: &[AudioDevice]) -> i32 {
    let cur = SELECTED_DEV.load(Ordering::Relaxed);
    if cur != i32::MIN {
        return cur;
    }
    let picked = devices.iter().find(|d| d.is_virtual_cable).map(|d| d.id).unwrap_or(-1);
    SELECTED_DEV.store(picked, Ordering::Relaxed);
    picked
}

pub fn selected_device() -> i32 {
    let cur = SELECTED_DEV.load(Ordering::Relaxed);
    if cur != i32::MIN {
        return cur;
    }
    selected_device_from(&list_devices())
}

pub fn set_device(id: i32) {
    SELECTED_DEV.store(id, Ordering::Relaxed);
}

pub fn start_recording(rate: u32) -> Result<String, String> {
    let dir = crate::inbox();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = format!("Voice-{}.wav", crate::now());
    let target = crate::free_name(&dir, &name);
    let mut f = File::create(&target).map_err(|e| e.to_string())?;
    write_wav_header(&mut f, rate, 0).map_err(|e| e.to_string())?;
    let shown = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    *recorder().lock().unwrap() = Some((BufWriter::with_capacity(64 * 1024, f), rate, shown.clone()));
    RECORDING.store(true, Ordering::Relaxed);
    Ok(shown)
}

pub fn stop_recording() -> Option<String> {
    RECORDING.store(false, Ordering::Relaxed);
    let (mut f, rate, name) = recorder().lock().unwrap().take()?;
    let total = f.stream_position().unwrap_or(44);
    let data_len = total.saturating_sub(44) as u32;
    let _ = f.seek(SeekFrom::Start(0));
    let _ = write_wav_header(&mut f, rate, data_len);
    let _ = f.flush();
    crate::notify("Voice recording saved", &format!(r"Downloads\Phone Bridge\{name}"));
    Some(name)
}

fn write_wav_header<W: Write>(f: &mut W, rate: u32, data_len: u32) -> std::io::Result<()> {
    let byte_rate = rate * 2;
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36u32.saturating_add(data_len)).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes()); // PCM
    h[20..22].copy_from_slice(&1u16.to_le_bytes());  // mono
    h[22..24].copy_from_slice(&1u16.to_le_bytes());  // channels
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());  // block align
    h[34..36].copy_from_slice(&16u16.to_le_bytes()); // bits
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_len.to_le_bytes());
    f.write_all(&h)
}

fn compute_level(pcm: &[u8]) -> u32 {
    if pcm.len() < 2 {
        return 0;
    }
    let mut sum: f64 = 0.0;
    let mut n = 0usize;
    for c in pcm.chunks_exact(2) {
        let s = i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0;
        sum += s * s;
        n += 1;
    }
    let rms = (sum / n.max(1) as f64).sqrt();
    ((rms * 280.0).min(100.0)) as u32
}

#[derive(Deserialize)]
pub struct MicQ {
    #[serde(default = "default_rate")]
    pub rate: u32,
}
fn default_rate() -> u32 { 16000 }

/// Phone → PC: continuous raw 16-bit LE mono PCM audio.
pub async fn upload(Query(q): Query<MicQ>, body: Body) -> StatusCode {
    let rate = q.rate.clamp(8000, 48000);
    let _g = Guard::new();
    crate::log("phone microphone started");
    let mut out = WaveOut::open(selected_device(), rate);
    let mut cur_dev = selected_device();
    let mut s = body.into_data_stream();
    while let Some(Ok(chunk)) = s.next().await {
        if chunk.is_empty() {
            continue;
        }
        LEVEL.store(compute_level(&chunk), Ordering::Relaxed);
        if let Some((f, _, _)) = recorder().lock().unwrap().as_mut() {
            let _ = f.write_all(&chunk);
        }
        let want = selected_device();
        if want != cur_dev {
            out = WaveOut::open(want, rate);
            cur_dev = want;
        }
        if MONITOR.load(Ordering::Relaxed) {
            if let Some(w) = out.as_mut() {
                w.write(&chunk);
            }
        }
    }
    drop(out);
    crate::log("phone microphone stopped");
    StatusCode::OK
}

// ---------- Minimal winmm.dll waveOut bindings (zero extra crates) ----------

#[repr(C)]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WaveHdr {
    lp_data: *mut u8,
    dw_buffer_length: u32,
    dw_bytes_recorded: u32,
    dw_user: usize,
    dw_flags: u32,
    dw_loops: u32,
    lp_next: *mut WaveHdr,
    reserved: usize,
}

#[repr(C)]
struct WaveOutCapsW {
    w_mid: u16,
    w_pid: u16,
    v_driver_version: u32,
    sz_pname: [u16; 32],
    dw_formats: u32,
    w_channels: u16,
    w_reserved1: u16,
    dw_support: u32,
}

#[link(name = "winmm")]
extern "system" {
    fn waveOutGetNumDevs() -> u32;
    fn waveOutGetDevCapsW(u_device_id: usize, pwoc: *mut WaveOutCapsW, cbwoc: u32) -> u32;
    fn waveOutOpen(phwo: *mut *mut c_void, u_device_id: u32, pwfx: *const WaveFormatEx, dw_callback: usize, dw_instance: usize, fdw_open: u32) -> u32;
    fn waveOutPrepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutWrite(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutUnprepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutReset(hwo: *mut c_void) -> u32;
    fn waveOutClose(hwo: *mut c_void) -> u32;
}

const WHDR_DONE: u32 = 1;

pub fn list_devices() -> Vec<AudioDevice> {
    let mut out = vec![AudioDevice {
        id: -1,
        name: "Default Windows output".into(),
        is_virtual_cable: false,
    }];
    unsafe {
        let count = waveOutGetNumDevs();
        for i in 0..count {
            let mut caps: WaveOutCapsW = std::mem::zeroed();
            if waveOutGetDevCapsW(i as usize, &mut caps, std::mem::size_of::<WaveOutCapsW>() as u32) == 0 {
                let end = caps.sz_pname.iter().position(|&c| c == 0).unwrap_or(32);
                let name = String::from_utf16_lossy(&caps.sz_pname[..end]);
                let low = name.to_lowercase();
                let is_vb = low.contains("cable input") || low.contains("vb-audio") || low.contains("virtual audio");
                out.push(AudioDevice { id: i as i32, name, is_virtual_cable: is_vb });
            }
        }
    }
    out
}

pub fn has_virtual_cable() -> bool {
    list_devices().iter().any(|d| d.is_virtual_cable)
}

struct WaveOut {
    hwo: *mut c_void,
    pending: Vec<(Box<WaveHdr>, Vec<u8>)>,
}

// SAFETY: `hwo` is used strictly from the single async task / owner owning this `WaveOut`.
unsafe impl Send for WaveOut {}

impl WaveOut {
    fn open(dev_id: i32, rate: u32) -> Option<Self> {
        let fmt = WaveFormatEx {
            w_format_tag: 1, // PCM
            n_channels: 1,
            n_samples_per_sec: rate,
            n_avg_bytes_per_sec: rate * 2,
            n_block_align: 2,
            w_bits_per_sample: 16,
            cb_size: 0,
        };
        let mut hwo: *mut c_void = std::ptr::null_mut();
        let dev = if dev_id < 0 { u32::MAX } else { dev_id as u32 };
        let r = unsafe { waveOutOpen(&mut hwo, dev, &fmt, 0, 0, 0) };
        if r == 0 && !hwo.is_null() {
            Some(Self { hwo, pending: Vec::new() })
        } else {
            None
        }
    }

    fn reclaim(&mut self) {
        let hwo = self.hwo;
        self.pending.retain_mut(|(hdr, _)| unsafe {
            if (hdr.dw_flags & WHDR_DONE) != 0 {
                waveOutUnprepareHeader(hwo, hdr.as_mut(), std::mem::size_of::<WaveHdr>() as u32);
                false
            } else {
                true
            }
        });
    }

    fn write(&mut self, data: &[u8]) {
        self.reclaim();
        if self.pending.len() > 24 {
            return; // drop late audio instead of building latency
        }
        let mut buf = data.to_vec();
        let mut hdr = Box::new(WaveHdr {
            lp_data: buf.as_mut_ptr(),
            dw_buffer_length: buf.len() as u32,
            dw_bytes_recorded: 0,
            dw_user: 0,
            dw_flags: 0,
            dw_loops: 0,
            lp_next: std::ptr::null_mut(),
            reserved: 0,
        });
        unsafe {
            let sz = std::mem::size_of::<WaveHdr>() as u32;
            if waveOutPrepareHeader(self.hwo, hdr.as_mut(), sz) == 0 {
                let _ = waveOutWrite(self.hwo, hdr.as_mut(), sz);
                self.pending.push((hdr, buf));
            }
        }
    }
}

impl Drop for WaveOut {
    fn drop(&mut self) {
        unsafe {
            waveOutReset(self.hwo);
            let sz = std::mem::size_of::<WaveHdr>() as u32;
            for (mut hdr, _) in self.pending.drain(..) {
                waveOutUnprepareHeader(self.hwo, hdr.as_mut(), sz);
            }
            waveOutClose(self.hwo);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rms_level_silence_and_tone() {
        assert_eq!(super::compute_level(&[0; 320]), 0);
        let mut loud = Vec::with_capacity(64);
        for _ in 0..32 {
            loud.extend_from_slice(&16000i16.to_le_bytes());
        }
        assert!(super::compute_level(&loud) > 50);
    }
}
