//! Windows WASAPI Loopback (System Audio) + Microphone Capture (`record.md` Milestone 2).
//!
//! - Zero external crates and zero extra `windows-sys` features.
//! - Uses `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`
//!   so Windows 10/11 Audio Engine natively converts any endpoint format to `48000 Hz, 2ch, s16le`.
//! - Synchronous non-blocking packet draining on the recording event loop: zero background
//!   audio threads and zero thread-join deadlock risk on Stop/Esc.
//! - Strict RAII cleanup: `IAudioClient::Stop()` runs in `Drop` before COM `Release()`.

use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::rec_ui::mix_pcm_i16_stereo;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use super::com::{ComGuard, ComPtr, IUnknownVtbl};

pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u16 = 2;
pub const AUDIO_BITS_PER_SAMPLE: u16 = 16;

const CLSID_MM_DEVICE_ENUMERATOR: GUID =
    GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const IID_IMM_DEVICE_ENUMERATOR: GUID =
    GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
const IID_IAUDIO_CLIENT: GUID =
    GUID::from_u128(0x1cb9ad4c_dbfa_4c32_b178_c2f568a703b2);
const IID_IAUDIO_CAPTURE_CLIENT: GUID =
    GUID::from_u128(0xc8adbd64_e71e_48a0_a4de_185c395cd317);

const E_RENDER: u32 = 0;
const E_CAPTURE: u32 = 1;
const E_CONSOLE: u32 = 0;

const AUDCLNT_SHAREMODE_SHARED: u32 = 0;
const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;
const WAVE_FORMAT_PCM: u16 = 1;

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
struct IMMDeviceEnumeratorVtbl {
    unknown: IUnknownVtbl,
    _enum_audio_endpoints: usize,
    get_default_audio_endpoint:
        unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct IMMDeviceVtbl {
    unknown: IUnknownVtbl,
    activate: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        u32,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32,
}

#[repr(C)]
struct IAudioClientVtbl {
    unknown: IUnknownVtbl,
    initialize: unsafe extern "system" fn(
        *mut c_void,
        u32,
        u32,
        i64,
        i64,
        *const WaveFormatEx,
        *const GUID,
    ) -> i32,
    _get_buffer_size: usize,
    _get_stream_latency: usize,
    _get_current_padding: usize,
    _is_format_supported: usize,
    _get_mix_format: usize,
    _get_device_period: usize,
    start: unsafe extern "system" fn(*mut c_void) -> i32,
    stop: unsafe extern "system" fn(*mut c_void) -> i32,
    _reset: usize,
    _set_event_handle: usize,
    get_service: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct IAudioCaptureClientVtbl {
    unknown: IUnknownVtbl,
    get_buffer: unsafe extern "system" fn(
        *mut c_void,
        *mut *mut u8,
        *mut u32,
        *mut u32,
        *mut u64,
        *mut u64,
    ) -> i32,
    release_buffer: unsafe extern "system" fn(*mut c_void, u32) -> i32,
    get_next_packet_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}

struct WasapiEndpoint {
    capture: ComPtr<IAudioCaptureClientVtbl>,
    client: ComPtr<IAudioClientVtbl>,
    started: bool,
}

impl WasapiEndpoint {
    fn open(loopback: bool) -> Option<Self> {
        let data_flow = if loopback { E_RENDER } else { E_CAPTURE };
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if loopback {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        let wfex = WaveFormatEx {
            w_format_tag: WAVE_FORMAT_PCM,
            n_channels: AUDIO_CHANNELS,
            n_samples_per_sec: AUDIO_SAMPLE_RATE,
            n_avg_bytes_per_sec: AUDIO_SAMPLE_RATE * (AUDIO_CHANNELS as u32) * 2,
            n_block_align: AUDIO_CHANNELS * 2,
            w_bits_per_sample: AUDIO_BITS_PER_SAMPLE,
            cb_size: 0,
        };

        // SAFETY: Standard WASAPI COM initialization; all interfaces owned by RAII `ComPtr`.
        unsafe {
            let mut enum_raw: *mut c_void = ptr::null_mut();
            if CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enum_raw,
            ) < 0
            {
                return None;
            }
            let enumerator = ComPtr::<IMMDeviceEnumeratorVtbl>::from_raw(enum_raw)?;

            let mut dev_raw: *mut c_void = ptr::null_mut();
            if (enumerator.vtbl().get_default_audio_endpoint)(
                enumerator.as_raw(),
                data_flow,
                E_CONSOLE,
                &mut dev_raw,
            ) < 0
            {
                return None;
            }
            let device = ComPtr::<IMMDeviceVtbl>::from_raw(dev_raw)?;

            let mut client_raw: *mut c_void = ptr::null_mut();
            if (device.vtbl().activate)(
                device.as_raw(),
                &IID_IAUDIO_CLIENT,
                CLSCTX_ALL,
                ptr::null_mut(),
                &mut client_raw,
            ) < 0
            {
                return None;
            }
            let client = ComPtr::<IAudioClientVtbl>::from_raw(client_raw)?;

            // 100 ms shared buffer (1_000_000 × 100ns) comfortably bridges 30 FPS (33ms) ticks.
            if (client.vtbl().initialize)(
                client.as_raw(),
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                1_000_000,
                0,
                &wfex,
                ptr::null(),
            ) < 0
            {
                return None;
            }

            let mut cap_raw: *mut c_void = ptr::null_mut();
            if (client.vtbl().get_service)(
                client.as_raw(),
                &IID_IAUDIO_CAPTURE_CLIENT,
                &mut cap_raw,
            ) < 0
            {
                return None;
            }
            let capture = ComPtr::<IAudioCaptureClientVtbl>::from_raw(cap_raw)?;

            if (client.vtbl().start)(client.as_raw()) < 0 {
                return None;
            }

            Some(Self {
                capture,
                client,
                started: true,
            })
        }
    }

    /// Drains all currently queued packets (non-blocking) into `out` as interleaved stereo `i16`.
    fn drain_into(&mut self, out: &mut Vec<i16>) {
        out.clear();
        // SAFETY: Always pairs every successful `GetBuffer` with `ReleaseBuffer(frames)`.
        unsafe {
            loop {
                let mut pkt_frames: u32 = 0;
                if (self.capture.vtbl().get_next_packet_size)(
                    self.capture.as_raw(),
                    &mut pkt_frames,
                ) < 0
                    || pkt_frames == 0
                {
                    break;
                }
                let mut data_ptr: *mut u8 = ptr::null_mut();
                let mut num_frames: u32 = 0;
                let mut flags: u32 = 0;
                if (self.capture.vtbl().get_buffer)(
                    self.capture.as_raw(),
                    &mut data_ptr,
                    &mut num_frames,
                    &mut flags,
                    ptr::null_mut(),
                    ptr::null_mut(),
                ) < 0
                {
                    break;
                }
                let sample_count = (num_frames as usize).saturating_mul(AUDIO_CHANNELS as usize);
                if (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || data_ptr.is_null() {
                    out.resize(out.len() + sample_count, 0);
                } else {
                    let old_len = out.len();
                    out.reserve(sample_count);
                    let dst = out.as_mut_ptr().add(old_len).cast::<u8>();
                    ptr::copy_nonoverlapping(
                        data_ptr,
                        dst,
                        sample_count * core::mem::size_of::<i16>(),
                    );
                    out.set_len(old_len + sample_count);
                }
                let _ = (self.capture.vtbl().release_buffer)(self.capture.as_raw(), num_frames);
            }
        }
    }

    /// Discards queued packets while paused so buffers never overflow.
    fn discard_queued(&mut self) {
        // SAFETY: Pairs `GetBuffer` with `ReleaseBuffer`.
        unsafe {
            loop {
                let mut pkt_frames: u32 = 0;
                if (self.capture.vtbl().get_next_packet_size)(
                    self.capture.as_raw(),
                    &mut pkt_frames,
                ) < 0
                    || pkt_frames == 0
                {
                    break;
                }
                let mut data_ptr: *mut u8 = ptr::null_mut();
                let mut num_frames: u32 = 0;
                let mut flags: u32 = 0;
                if (self.capture.vtbl().get_buffer)(
                    self.capture.as_raw(),
                    &mut data_ptr,
                    &mut num_frames,
                    &mut flags,
                    ptr::null_mut(),
                    ptr::null_mut(),
                ) < 0
                {
                    break;
                }
                let _ = (self.capture.vtbl().release_buffer)(self.capture.as_raw(), num_frames);
            }
        }
    }
}

impl Drop for WasapiEndpoint {
    fn drop(&mut self) {
        if self.started {
            // SAFETY: Stops active `IAudioClient` before `ComPtr` releases interfaces.
            unsafe {
                let _ = (self.client.vtbl().stop)(self.client.as_raw());
            }
            self.started = false;
        }
    }
}

/// Optional dual-source WASAPI mixer (System Loopback + Microphone) with RAII cleanup.
pub struct WasapiAudioCapture {
    sys: Option<WasapiEndpoint>,
    mic: Option<WasapiEndpoint>,
    sys_buf: Vec<i16>,
    mic_buf: Vec<i16>,
    _com: ComGuard,
}

impl WasapiAudioCapture {
    /// Opens requested audio endpoints (gracefully ignores missing/disconnected endpoints).
    pub fn open(want_sys: bool, want_mic: bool) -> Option<Self> {
        if !want_sys && !want_mic {
            return None;
        }
        let com = ComGuard::init_sta().ok()?;
        let sys = if want_sys {
            WasapiEndpoint::open(true)
        } else {
            None
        };
        let mic = if want_mic {
            WasapiEndpoint::open(false)
        } else {
            None
        };
        if sys.is_none() && mic.is_none() {
            return None;
        }
        Some(Self {
            sys,
            mic,
            sys_buf: Vec::with_capacity(9600),
            mic_buf: Vec::with_capacity(9600),
            _com: com,
        })
    }

    /// Discards queued audio packets during Pause so resume has zero stale audio lag.
    pub fn discard_all(&mut self) {
        if let Some(ref mut s) = self.sys {
            s.discard_queued();
        }
        if let Some(ref mut m) = self.mic {
            m.discard_queued();
        }
    }

    /// Drains and mixes available System Audio + Microphone samples into `mixed_out`.
    /// Returns the number of stereo frames written (`mixed_out.len() / 2`).
    pub fn drain_mixed(&mut self, mixed_out: &mut Vec<i16>) -> usize {
        mixed_out.clear();
        self.sys_buf.clear();
        self.mic_buf.clear();

        if let Some(ref mut s) = self.sys {
            s.drain_into(&mut self.sys_buf);
        }
        if let Some(ref mut m) = self.mic {
            m.drain_into(&mut self.mic_buf);
        }

        let max_len = self.sys_buf.len().max(self.mic_buf.len());
        if max_len == 0 {
            return 0;
        }

        mixed_out.resize(max_len, 0);
        if !self.sys_buf.is_empty() {
            mix_pcm_i16_stereo(mixed_out, &self.sys_buf);
        }
        if !self.mic_buf.is_empty() {
            mix_pcm_i16_stereo(mixed_out, &self.mic_buf);
        }
        max_len / (AUDIO_CHANNELS as usize)
    }
}

