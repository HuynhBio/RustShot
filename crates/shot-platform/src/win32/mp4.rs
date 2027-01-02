//! Windows Media Foundation Hardware-Accelerated H.264 MP4 Encoder (`record.md` Milestone 1B).
//!
//! - Zero external crates and zero extra `windows-sys` features: dynamically loads
//!   `mfplat.dll` and `mfreadwrite.dll` via `LoadLibraryA` + `GetProcAddress`.
//! - Enables `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS` for NVENC / QuickSync / AMF H.264 encoding.
//! - Accepts NV12 frames (from GPU or BT.601 integer conversion) and muxes standard `.mp4`.
//! - Strict RAII cleanup: every COM interface, `MFShutdown`, `CoUninitialize`, and `HMODULE`
//!   is released deterministically on Stop, Cancel, or Error.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::rec_ui::{align_even_rect, bgra_to_nv12};
use shot_core::{err, Rect};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

use super::com::{ComGuard, ComPtr, IUnknownVtbl};

const MF_VERSION: u32 = 0x0002_0070;
const MFSTARTUP_NOSOCKET: u32 = 1;
const MF_VIDEO_INTERLACE_PROGRESSIVE: u32 = 2;
const H264_PROFILE_MAIN: u32 = 77;

// Standard Windows Media Foundation GUIDs (from mfapi.h / mfreadwrite.h)
const MF_MT_MAJOR_TYPE: GUID = GUID::from_u128(0x48eba18e_f8c9_4687_bf11_0a74c9f96a8f);
const MF_MT_SUBTYPE: GUID = GUID::from_u128(0xf7e34c9a_42e8_4714_b74b_cb29d72c35e5);
const MF_MT_AVG_BITRATE: GUID = GUID::from_u128(0x20332624_fb0d_4d9e_bd0d_cbf6786c102e);
const MF_MT_INTERLACE_MODE: GUID = GUID::from_u128(0xe2724bb8_e676_4806_b4b2_a8d6efb44ccd);
const MF_MT_FRAME_SIZE: GUID = GUID::from_u128(0x1652c33d_d6b2_4012_b834_72030849a37d);
const MF_MT_FRAME_RATE: GUID = GUID::from_u128(0xc459a2e8_3d2c_4e44_b132_fee5156c7bb0);
const MF_MT_PIXEL_ASPECT_RATIO: GUID = GUID::from_u128(0xc6376a1e_8d0a_4027_be45_6d9a0ad39bb6);
const MF_MT_MPEG2_PROFILE: GUID = GUID::from_u128(0xad76a80b_2d5c_4e0b_b375_64e520137036);
const MF_MT_AUDIO_NUM_CHANNELS: GUID = GUID::from_u128(0x37e48bf5_645e_4c5b_89de_ada9e29b696a);
const MF_MT_AUDIO_SAMPLES_PER_SECOND: GUID =
    GUID::from_u128(0x5faeeae7_0290_4c31_9e8a_c534f68d9dba);
const MF_MT_AUDIO_AVG_BYTES_PER_SECOND: GUID =
    GUID::from_u128(0x1aab75c8_cfef_451c_ab95_ac034b8e1731);
const MF_MT_AUDIO_BLOCK_ALIGNMENT: GUID = GUID::from_u128(0x322de230_9eeb_43bd_ab7a_ff412251541d);
const MF_MT_AUDIO_BITS_PER_SAMPLE: GUID = GUID::from_u128(0xf2deb57f_40fa_4764_aa33_ed4f2d1ff669);

const MF_MEDIA_TYPE_VIDEO: GUID = GUID::from_u128(0x73646976_0000_0010_8000_00aa00389b71);
const MF_MEDIA_TYPE_AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);
const MF_VIDEO_FORMAT_H264: GUID = GUID::from_u128(0x34363248_0000_0010_8000_00aa00389b71);
const MF_VIDEO_FORMAT_NV12: GUID = GUID::from_u128(0x3231564e_0000_0010_8000_00aa00389b71);
const MF_AUDIO_FORMAT_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const MF_AUDIO_FORMAT_AAC: GUID = GUID::from_u128(0x00001610_0000_0010_8000_00aa00389b71);

const MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS: GUID =
    GUID::from_u128(0xa634a91c_822b_41b9_a494_4de4643612b0);
const MF_SINK_WRITER_DISABLE_THROTTLING: GUID =
    GUID::from_u128(0x08b845d8_2b74_4afe_9d53_be16d2d5ae4f);

#[inline]
const fn pack_u64(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

#[repr(C)]
struct IMFAttributesVtbl {
    unknown: IUnknownVtbl,
    _slots_3_to_20: [usize; 18],
    set_uint32: unsafe extern "system" fn(*mut c_void, *const GUID, u32) -> i32,
    set_uint64: unsafe extern "system" fn(*mut c_void, *const GUID, u64) -> i32,
    _set_double: usize,
    set_guid: unsafe extern "system" fn(*mut c_void, *const GUID, *const GUID) -> i32,
    _slots_25_to_32: [usize; 8],
}

#[repr(C)]
struct IMFSinkWriterVtbl {
    unknown: IUnknownVtbl,
    add_stream: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> i32,
    set_input_media_type:
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> i32,
    begin_writing: unsafe extern "system" fn(*mut c_void) -> i32,
    write_sample: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32,
    _slots_7_to_10: [usize; 4],
    finalize: unsafe extern "system" fn(*mut c_void) -> i32,
}

#[repr(C)]
struct IMFSampleVtbl {
    attrs: IMFAttributesVtbl,
    _get_sample_flags: usize,
    _set_sample_flags: usize,
    _get_sample_time: usize,
    set_sample_time: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    _get_sample_duration: usize,
    set_sample_duration: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    _get_buffer_count: usize,
    _get_buffer_by_index: usize,
    _convert_to_contiguous: usize,
    add_buffer: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
}

#[repr(C)]
struct IMFMediaBufferVtbl {
    unknown: IUnknownVtbl,
    lock: unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> i32,
    unlock: unsafe extern "system" fn(*mut c_void) -> i32,
    _get_current_length: usize,
    set_current_length: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}

type MfStartupFn = unsafe extern "system" fn(u32, u32) -> i32;
type MfShutdownFn = unsafe extern "system" fn() -> i32;
type MfCreateAttributesFn = unsafe extern "system" fn(*mut *mut c_void, u32) -> i32;
type MfCreateMediaTypeFn = unsafe extern "system" fn(*mut *mut c_void) -> i32;
type MfCreateMemoryBufferFn = unsafe extern "system" fn(u32, *mut *mut c_void) -> i32;
type MfCreateSampleFn = unsafe extern "system" fn(*mut *mut c_void) -> i32;
type MfCreateSinkWriterFromUrlFn = unsafe extern "system" fn(
    *const u16,
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
) -> i32;

struct MfSessionGuard {
    shutdown: MfShutdownFn,
}

impl Drop for MfSessionGuard {
    fn drop(&mut self) {
        // SAFETY: Matches successful `MFStartup`.
        unsafe {
            let _ = (self.shutdown)();
        }
    }
}

struct DllGuard(HMODULE);

impl Drop for DllGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Valid HMODULE from `LoadLibraryA`.
            unsafe {
                FreeLibrary(self.0);
            }
        }
    }
}

/// RAII Windows Media Foundation H.264 MP4 Sink Writer.
/// Field drop order is strictly: `writer` -> `_mf` -> `_com` -> `_mfreadwrite` -> `_mfplat`.
pub struct MfMp4Writer {
    writer: ComPtr<IMFSinkWriterVtbl>,
    stream_index: u32,
    audio_stream_index: Option<u32>,
    width: u32,
    height: u32,
    frame_duration_100ns: i64,
    frame_count: u64,
    nv12_scratch: Vec<u8>,
    create_buffer: MfCreateMemoryBufferFn,
    create_sample: MfCreateSampleFn,
    finalized: bool,
    _mf: MfSessionGuard,
    _com: ComGuard,
    _mfreadwrite: DllGuard,
    _mfplat: DllGuard,
}

impl MfMp4Writer {
    /// Creates a new hardware-accelerated H.264 `.mp4` writer (with optional 48kHz AAC audio).
    pub fn new(output_path: &str, region: Rect, fps: u32, enable_audio: bool) -> Result<Self, i32> {
        let even = align_even_rect(region).ok_or(err::ERR_INVALID_ARG)?;
        let w = even.w;
        let h = even.h;
        let safe_fps = fps.clamp(1, 60);

        // SAFETY: Dynamically loads `mfplat.dll` and `mfreadwrite.dll`; all handles and COM
        // interfaces are owned by RAII guards so any early return cleans up completely.
        unsafe {
            let mfplat_raw = LoadLibraryA(c"mfplat.dll".as_ptr().cast());
            if mfplat_raw.is_null() {
                return Err(err::ERR_LIBRARY_LOAD);
            }
            let mfplat = DllGuard(mfplat_raw);

            let mfrw_raw = LoadLibraryA(c"mfreadwrite.dll".as_ptr().cast());
            if mfrw_raw.is_null() {
                return Err(err::ERR_LIBRARY_LOAD);
            }
            let mfreadwrite = DllGuard(mfrw_raw);

            let mf_startup: MfStartupFn = core::mem::transmute(
                GetProcAddress(mfplat.0, c"MFStartup".as_ptr().cast()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let mf_shutdown: MfShutdownFn = core::mem::transmute(
                GetProcAddress(mfplat.0, c"MFShutdown".as_ptr().cast()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let create_attrs: MfCreateAttributesFn = core::mem::transmute(
                GetProcAddress(mfplat.0, c"MFCreateAttributes".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let create_media_type: MfCreateMediaTypeFn = core::mem::transmute(
                GetProcAddress(mfplat.0, c"MFCreateMediaType".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let create_buffer: MfCreateMemoryBufferFn = core::mem::transmute(
                GetProcAddress(mfplat.0, c"MFCreateMemoryBuffer".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let create_sample: MfCreateSampleFn = core::mem::transmute(
                GetProcAddress(mfplat.0, c"MFCreateSample".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let create_sink_writer: MfCreateSinkWriterFromUrlFn = core::mem::transmute(
                GetProcAddress(mfreadwrite.0, c"MFCreateSinkWriterFromURL".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );

            let com = ComGuard::init_sta()?;
            let hr = mf_startup(MF_VERSION, MFSTARTUP_NOSOCKET);
            if hr < 0 {
                return Err(hr);
            }
            let mf = MfSessionGuard {
                shutdown: mf_shutdown,
            };

            let mut attrs_raw: *mut c_void = ptr::null_mut();
            let hr = create_attrs(&mut attrs_raw, 2);
            if hr < 0 {
                return Err(hr);
            }
            let attrs =
                ComPtr::<IMFAttributesVtbl>::from_raw(attrs_raw).ok_or(err::ERR_ENCODE_FAILED)?;
            let _ = (attrs.vtbl().set_uint32)(
                attrs.as_raw(),
                &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
                1,
            );
            let _ = (attrs.vtbl().set_uint32)(
                attrs.as_raw(),
                &MF_SINK_WRITER_DISABLE_THROTTLING,
                1,
            );

            let mut wide_path: Vec<u16> = output_path.encode_utf16().collect();
            wide_path.push(0);

            let mut writer_raw: *mut c_void = ptr::null_mut();
            let hr = create_sink_writer(
                wide_path.as_ptr(),
                ptr::null_mut(),
                attrs.as_raw(),
                &mut writer_raw,
            );
            if hr < 0 {
                return Err(hr);
            }
            let writer = ComPtr::<IMFSinkWriterVtbl>::from_raw(writer_raw)
                .ok_or(err::ERR_ENCODE_FAILED)?;

            // Output media type: H.264 Main Profile, bitrate scaled by pixels & fps (2..16 Mbps).
            let mut out_mt_raw: *mut c_void = ptr::null_mut();
            let hr = create_media_type(&mut out_mt_raw);
            if hr < 0 {
                return Err(hr);
            }
            let out_mt =
                ComPtr::<IMFAttributesVtbl>::from_raw(out_mt_raw).ok_or(err::ERR_ENCODE_FAILED)?;
            let bitrate = (((w as u64) * (h as u64) * (safe_fps as u64)) / 10)
                .clamp(1_500_000, 16_000_000) as u32;
            let frame_size = pack_u64(w, h);
            let frame_rate = pack_u64(safe_fps, 1);
            let par = pack_u64(1, 1);

            for hr in [
                (out_mt.vtbl().set_guid)(out_mt.as_raw(), &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO),
                (out_mt.vtbl().set_guid)(out_mt.as_raw(), &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_H264),
                (out_mt.vtbl().set_uint32)(out_mt.as_raw(), &MF_MT_AVG_BITRATE, bitrate),
                (out_mt.vtbl().set_uint32)(
                    out_mt.as_raw(),
                    &MF_MT_INTERLACE_MODE,
                    MF_VIDEO_INTERLACE_PROGRESSIVE,
                ),
                (out_mt.vtbl().set_uint64)(out_mt.as_raw(), &MF_MT_FRAME_SIZE, frame_size),
                (out_mt.vtbl().set_uint64)(out_mt.as_raw(), &MF_MT_FRAME_RATE, frame_rate),
                (out_mt.vtbl().set_uint64)(out_mt.as_raw(), &MF_MT_PIXEL_ASPECT_RATIO, par),
                (out_mt.vtbl().set_uint32)(
                    out_mt.as_raw(),
                    &MF_MT_MPEG2_PROFILE,
                    H264_PROFILE_MAIN,
                ),
            ] {
                if hr < 0 {
                    return Err(hr);
                }
            }

            let mut stream_index: u32 = 0;
            let hr = (writer.vtbl().add_stream)(writer.as_raw(), out_mt.as_raw(), &mut stream_index);
            if hr < 0 {
                return Err(hr);
            }

            // Input media type: NV12 (native hardware H.264 MFT input format).
            let mut in_mt_raw: *mut c_void = ptr::null_mut();
            let hr = create_media_type(&mut in_mt_raw);
            if hr < 0 {
                return Err(hr);
            }
            let in_mt =
                ComPtr::<IMFAttributesVtbl>::from_raw(in_mt_raw).ok_or(err::ERR_ENCODE_FAILED)?;
            for hr in [
                (in_mt.vtbl().set_guid)(in_mt.as_raw(), &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO),
                (in_mt.vtbl().set_guid)(in_mt.as_raw(), &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_NV12),
                (in_mt.vtbl().set_uint32)(
                    in_mt.as_raw(),
                    &MF_MT_INTERLACE_MODE,
                    MF_VIDEO_INTERLACE_PROGRESSIVE,
                ),
                (in_mt.vtbl().set_uint64)(in_mt.as_raw(), &MF_MT_FRAME_SIZE, frame_size),
                (in_mt.vtbl().set_uint64)(in_mt.as_raw(), &MF_MT_FRAME_RATE, frame_rate),
                (in_mt.vtbl().set_uint64)(in_mt.as_raw(), &MF_MT_PIXEL_ASPECT_RATIO, par),
            ] {
                if hr < 0 {
                    return Err(hr);
                }
            }

            let hr = (writer.vtbl().set_input_media_type)(
                writer.as_raw(),
                stream_index,
                in_mt.as_raw(),
                ptr::null_mut(),
            );
            if hr < 0 {
                return Err(hr);
            }

            // Optional AAC audio stream (48 kHz, stereo, 16-bit PCM input -> 128 kbps AAC output).
            let mut audio_stream_index: Option<u32> = None;
            if enable_audio {
                let mut a_out_raw: *mut c_void = ptr::null_mut();
                if create_media_type(&mut a_out_raw) >= 0 {
                    if let Some(a_out) = ComPtr::<IMFAttributesVtbl>::from_raw(a_out_raw) {
                        let mut a_in_raw: *mut c_void = ptr::null_mut();
                        if create_media_type(&mut a_in_raw) >= 0 {
                            if let Some(a_in) = ComPtr::<IMFAttributesVtbl>::from_raw(a_in_raw) {
                                let out_ok = (a_out.vtbl().set_guid)(
                                    a_out.as_raw(),
                                    &MF_MT_MAJOR_TYPE,
                                    &MF_MEDIA_TYPE_AUDIO,
                                ) >= 0
                                    && (a_out.vtbl().set_guid)(
                                        a_out.as_raw(),
                                        &MF_MT_SUBTYPE,
                                        &MF_AUDIO_FORMAT_AAC,
                                    ) >= 0
                                    && (a_out.vtbl().set_uint32)(
                                        a_out.as_raw(),
                                        &MF_MT_AUDIO_BITS_PER_SAMPLE,
                                        16,
                                    ) >= 0
                                    && (a_out.vtbl().set_uint32)(
                                        a_out.as_raw(),
                                        &MF_MT_AUDIO_SAMPLES_PER_SECOND,
                                        48_000,
                                    ) >= 0
                                    && (a_out.vtbl().set_uint32)(
                                        a_out.as_raw(),
                                        &MF_MT_AUDIO_NUM_CHANNELS,
                                        2,
                                    ) >= 0
                                    && (a_out.vtbl().set_uint32)(
                                        a_out.as_raw(),
                                        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                                        16_000, // 128 kbps
                                    ) >= 0;

                                let in_ok = (a_in.vtbl().set_guid)(
                                    a_in.as_raw(),
                                    &MF_MT_MAJOR_TYPE,
                                    &MF_MEDIA_TYPE_AUDIO,
                                ) >= 0
                                    && (a_in.vtbl().set_guid)(
                                        a_in.as_raw(),
                                        &MF_MT_SUBTYPE,
                                        &MF_AUDIO_FORMAT_PCM,
                                    ) >= 0
                                    && (a_in.vtbl().set_uint32)(
                                        a_in.as_raw(),
                                        &MF_MT_AUDIO_BITS_PER_SAMPLE,
                                        16,
                                    ) >= 0
                                    && (a_in.vtbl().set_uint32)(
                                        a_in.as_raw(),
                                        &MF_MT_AUDIO_SAMPLES_PER_SECOND,
                                        48_000,
                                    ) >= 0
                                    && (a_in.vtbl().set_uint32)(
                                        a_in.as_raw(),
                                        &MF_MT_AUDIO_NUM_CHANNELS,
                                        2,
                                    ) >= 0
                                    && (a_in.vtbl().set_uint32)(
                                        a_in.as_raw(),
                                        &MF_MT_AUDIO_BLOCK_ALIGNMENT,
                                        4,
                                    ) >= 0
                                    && (a_in.vtbl().set_uint32)(
                                        a_in.as_raw(),
                                        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                                        192_000,
                                    ) >= 0;

                                if out_ok && in_ok {
                                    let mut a_idx: u32 = 0;
                                    if (writer.vtbl().add_stream)(
                                        writer.as_raw(),
                                        a_out.as_raw(),
                                        &mut a_idx,
                                    ) >= 0
                                        && (writer.vtbl().set_input_media_type)(
                                            writer.as_raw(),
                                            a_idx,
                                            a_in.as_raw(),
                                            ptr::null_mut(),
                                        ) >= 0
                                    {
                                        audio_stream_index = Some(a_idx);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let hr = (writer.vtbl().begin_writing)(writer.as_raw());
            if hr < 0 {
                return Err(hr);
            }

            let nv12_bytes = (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(3))
                .map(|n| n / 2)
                .ok_or(err::ERR_ALLOC_FAILED)?;

            Ok(Self {
                writer,
                stream_index,
                audio_stream_index,
                width: w,
                height: h,
                frame_duration_100ns: 10_000_000i64 / (safe_fps as i64),
                frame_count: 0,
                nv12_scratch: vec![0u8; nv12_bytes],
                create_buffer,
                create_sample,
                finalized: false,
                _mf: mf,
                _com: com,
                _mfreadwrite: mfreadwrite,
                _mfplat: mfplat,
            })
        }
    }

    #[inline]
    pub const fn frame_count(&self) -> u64 {
        self.frame_count
    }

    #[inline]
    pub const fn has_audio_stream(&self) -> bool {
        self.audio_stream_index.is_some()
    }

    /// Submits stereo 16-bit 48 kHz PCM audio samples with synchronized 100ns timestamp to AAC stream.
    pub fn push_audio_pcm_i16(&mut self, samples: &[i16], timestamp_100ns: i64) -> Result<(), i32> {
        let Some(a_idx) = self.audio_stream_index else {
            return Ok(());
        };
        let stereo_frames = samples.len() / 2;
        if stereo_frames == 0 {
            return Ok(());
        }
        let byte_len_usize = stereo_frames
            .checked_mul(4)
            .ok_or(err::ERR_INVALID_ARG)?;
        let byte_len = u32::try_from(byte_len_usize).map_err(|_| err::ERR_INVALID_ARG)?;
        let duration_100ns = ((stereo_frames as i64).saturating_mul(10_000_000)) / 48_000;

        // SAFETY: Allocates MF buffer + sample, copies PCM bytes, submits to `IMFSinkWriter`,
        // and drops both COM objects immediately via `ComPtr`.
        unsafe {
            let mut buf_raw: *mut c_void = ptr::null_mut();
            let hr = (self.create_buffer)(byte_len, &mut buf_raw);
            if hr < 0 {
                return Err(hr);
            }
            let buf = ComPtr::<IMFMediaBufferVtbl>::from_raw(buf_raw)
                .ok_or(err::ERR_ENCODE_FAILED)?;

            let mut dst: *mut u8 = ptr::null_mut();
            let hr = (buf.vtbl().lock)(buf.as_raw(), &mut dst, ptr::null_mut(), ptr::null_mut());
            if hr < 0 {
                return Err(hr);
            }
            ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), dst, byte_len as usize);
            let _ = (buf.vtbl().unlock)(buf.as_raw());
            let hr = (buf.vtbl().set_current_length)(buf.as_raw(), byte_len);
            if hr < 0 {
                return Err(hr);
            }

            let mut sample_raw: *mut c_void = ptr::null_mut();
            let hr = (self.create_sample)(&mut sample_raw);
            if hr < 0 {
                return Err(hr);
            }
            let sample =
                ComPtr::<IMFSampleVtbl>::from_raw(sample_raw).ok_or(err::ERR_ENCODE_FAILED)?;

            let hr = (sample.vtbl().add_buffer)(sample.as_raw(), buf.as_raw());
            if hr < 0 {
                return Err(hr);
            }
            let hr = (sample.vtbl().set_sample_time)(sample.as_raw(), timestamp_100ns);
            if hr < 0 {
                return Err(hr);
            }
            let hr = (sample.vtbl().set_sample_duration)(sample.as_raw(), duration_100ns);
            if hr < 0 {
                return Err(hr);
            }

            let hr = (self.writer.vtbl().write_sample)(self.writer.as_raw(), a_idx, sample.as_raw());
            if hr < 0 {
                return Err(hr);
            }
        }
        Ok(())
    }

    /// Converts BGRA8888 (`width × height`) to NV12 and writes one hardware-encoded H.264 sample.
    pub fn push_frame_bgra(&mut self, pixels: &[u32], timestamp_100ns: i64) -> Result<(), i32> {
        let w = self.width as usize;
        let h = self.height as usize;
        if pixels.len() < w * h {
            return Err(err::ERR_INVALID_ARG);
        }

        bgra_to_nv12(pixels, w, h, &mut self.nv12_scratch);
        let byte_len = self.nv12_scratch.len() as u32;

        // SAFETY: Allocates MF buffer + sample, copies NV12 bytes, submits to `IMFSinkWriter`,
        // and drops both COM objects via `ComPtr` immediately after `WriteSample`.
        unsafe {
            let mut buf_raw: *mut c_void = ptr::null_mut();
            let hr = (self.create_buffer)(byte_len, &mut buf_raw);
            if hr < 0 {
                return Err(hr);
            }
            let buf = ComPtr::<IMFMediaBufferVtbl>::from_raw(buf_raw)
                .ok_or(err::ERR_ENCODE_FAILED)?;

            let mut dst: *mut u8 = ptr::null_mut();
            let hr = (buf.vtbl().lock)(buf.as_raw(), &mut dst, ptr::null_mut(), ptr::null_mut());
            if hr < 0 {
                return Err(hr);
            }
            ptr::copy_nonoverlapping(self.nv12_scratch.as_ptr(), dst, byte_len as usize);
            let _ = (buf.vtbl().unlock)(buf.as_raw());
            let hr = (buf.vtbl().set_current_length)(buf.as_raw(), byte_len);
            if hr < 0 {
                return Err(hr);
            }

            let mut sample_raw: *mut c_void = ptr::null_mut();
            let hr = (self.create_sample)(&mut sample_raw);
            if hr < 0 {
                return Err(hr);
            }
            let sample =
                ComPtr::<IMFSampleVtbl>::from_raw(sample_raw).ok_or(err::ERR_ENCODE_FAILED)?;

            let hr = (sample.vtbl().add_buffer)(sample.as_raw(), buf.as_raw());
            if hr < 0 {
                return Err(hr);
            }
            let hr = (sample.vtbl().set_sample_time)(sample.as_raw(), timestamp_100ns);
            if hr < 0 {
                return Err(hr);
            }
            let hr =
                (sample.vtbl().set_sample_duration)(sample.as_raw(), self.frame_duration_100ns);
            if hr < 0 {
                return Err(hr);
            }

            let hr = (self.writer.vtbl().write_sample)(
                self.writer.as_raw(),
                self.stream_index,
                sample.as_raw(),
            );
            if hr < 0 {
                return Err(hr);
            }
        }

        self.frame_count = self.frame_count.saturating_add(1);
        Ok(())
    }

    /// Finalizes the MP4 container (writes `moov` atom) and releases all Media Foundation resources.
    pub fn finish(mut self) -> Result<(), i32> {
        if !self.finalized {
            self.finalized = true;
            // SAFETY: Valid `IMFSinkWriter` in writing state.
            let hr = unsafe { (self.writer.vtbl().finalize)(self.writer.as_raw()) };
            if hr < 0 {
                return Err(hr);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mf_mp4_encodes_valid_h264_mp4_with_moov_atom() {
        let mut path = std::env::temp_dir();
        path.push("rustshot_mf_unit_test.mp4");
        let path_str = path.to_string_lossy().into_owned();
        let _ = std::fs::remove_file(&path);

        // Pass ODD dimensions (65×49) to verify even-dimension alignment (64×48) end-to-end.
        let region = Rect::new(0, 0, 65, 49);
        let mut writer = MfMp4Writer::new(&path_str, region, 30, false).expect("MF MP4 init failed");
        let frame = vec![0xFFEA_580Cu32; 64 * 48];
        for i in 0..5i64 {
            writer
                .push_frame_bgra(&frame, i * (10_000_000 / 30))
                .expect("MF WriteSample failed");
        }
        writer.finish().expect("MF Finalize failed");

        let data = std::fs::read(&path).expect("output mp4 missing");
        let _ = std::fs::remove_file(&path);
        assert!(data.len() > 256, "MP4 output too small: {} bytes", data.len());
        assert!(
            data.windows(4).any(|w| w == b"ftyp"),
            "MP4 missing ftyp box"
        );
        assert!(
            data.windows(4).any(|w| w == b"moov"),
            "MP4 missing moov atom"
        );
    }

    #[test]
    fn mf_mp4_encodes_video_plus_aac_audio_with_moov_atom() {
        let mut path = std::env::temp_dir();
        path.push("rustshot_mf_av_unit_test.mp4");
        let path_str = path.to_string_lossy().into_owned();
        let _ = std::fs::remove_file(&path);

        let region = Rect::new(0, 0, 64, 48);
        let mut writer = MfMp4Writer::new(&path_str, region, 30, true).expect("MF AV init failed");
        assert!(writer.has_audio_stream(), "AAC audio stream was not attached");

        let frame = vec![0xFF28_2C34u32; 64 * 48];
        // 1600 stereo frames = 33.33 ms at 48 kHz (matches 30 FPS video frame duration).
        let pcm = vec![0i16; 1600 * 2];
        for i in 0..5i64 {
            let pts = i * (10_000_000 / 30);
            writer.push_frame_bgra(&frame, pts).expect("MF video sample failed");
            writer.push_audio_pcm_i16(&pcm, pts).expect("MF audio sample failed");
        }
        writer.finish().expect("MF AV Finalize failed");

        let data = std::fs::read(&path).expect("output av mp4 missing");
        let _ = std::fs::remove_file(&path);
        assert!(data.len() > 512, "AV MP4 output too small: {} bytes", data.len());
        assert!(data.windows(4).any(|w| w == b"ftyp"));
        assert!(data.windows(4).any(|w| w == b"moov"));
    }
}

