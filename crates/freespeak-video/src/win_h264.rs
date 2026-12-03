//! H.264 through Media Foundation: the graphics card's encoder where there
//! is one, Windows' own encoder otherwise, and Windows' decoder for viewing.

use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::OnceLock;

use windows::core::{Interface, GUID};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode,
    ICodecAPI, IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform,
    MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFSampleExtension_CleanPoint,
    MFStartup, MFTEnum2, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_NV12, MFVideoInterlace_Progressive, METransformHaveOutput,
    METransformNeedInput, MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS, MFSTARTUP_FULL, MFT_CATEGORY_VIDEO_DECODER,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO,
    MF_EVENT_FLAG_NO_WAIT, MF_E_NOTACCEPTING, MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
    MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Multithread, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Media::MediaFoundation::{
    IMFDXGIDeviceManager, IMFShutdown, MFCreateDXGIDeviceManager, MFT_MESSAGE_NOTIFY_END_STREAMING, MFT_MESSAGE_SET_D3D_MANAGER,
    MF_SA_D3D11_AWARE,
};

use crate::win::err;
use crate::{Picture, Result, VideoError};

/// One encoded picture, as Annex B H.264.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// Start COM on this thread and Media Foundation once for the process.
fn start() -> Result<()> {
    // SAFETY: initialising COM is always allowed; a thread already initialised
    // another way reports that with a code this deliberately ignores.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    static STARTED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    STARTED
        // SAFETY: MFStartup has no preconditions beyond COM being available.
        .get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|e| e.to_string()))
        .clone()
        .map_err(|e| VideoError(format!("starting Media Foundation: {e}")))
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

fn video_type(subtype: &GUID, width: u32, height: u32, fps: u32) -> Result<IMFMediaType> {
    // SAFETY: creating and filling a media type only touches the new object.
    unsafe {
        let t = MFCreateMediaType().map_err(|e| err("media type", e))?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| err("media type", e))?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype).map_err(|e| err("media type", e))?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height)).map_err(|e| err("media type", e))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1)).map_err(|e| err("media type", e))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1)).map_err(|e| err("media type", e))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|e| err("media type", e))?;
        Ok(t)
    }
}

/// The transforms of a category that produce or take H.264, hardware first.
fn find(category: GUID, as_output: bool, hardware: bool, gpu_luid: Option<i64>) -> Result<Vec<IMFActivate>> {
    let h264 = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
    let (input, output) = if as_output { (None, Some(&h264 as *const _)) } else { (Some(&h264 as *const _), None) };
    let flags = if hardware {
        MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0)
    } else {
        MFT_ENUM_FLAG(MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_ASYNCMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0)
    };
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: the out pointers are valid; the array returned is read and freed below.
    unsafe {
        match (hardware, gpu_luid) {
            (true, Some(luid)) => {
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 1).map_err(|e| err("encoder search", e))?;
                let attrs = attrs.ok_or_else(|| VideoError("encoder search failed".into()))?;
                attrs
                    .SetBlob(&MFT_ENUM_ADAPTER_LUID, &luid.to_le_bytes())
                    .map_err(|e| err("encoder search", e))?;
                MFTEnum2(category, flags, input, output, &attrs, &mut list, &mut count)
            }
            _ => MFTEnumEx(category, flags, input, output, &mut list, &mut count),
        }
        .map_err(|e| err("looking for a video codec", e))?;
    }
    let mut found = Vec::new();
    if !list.is_null() {
        for i in 0..count as usize {
            // SAFETY: the array has `count` initialised entries, each read exactly once.
            if let Some(a) = unsafe { list.add(i).read() } {
                found.push(a);
            }
        }
        // SAFETY: the array itself was allocated by the system for the caller to free.
        unsafe { CoTaskMemFree(Some(list as *const _)) };
    }
    Ok(found)
}

fn friendly_name(a: &IMFActivate) -> String {
    let mut text = windows::core::PWSTR::null();
    let mut len = 0u32;
    // SAFETY: on success the string is `len` UTF-16 units allocated for the caller.
    unsafe {
        if a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut text, &mut len).is_err() || text.is_null() {
            return "H.264 codec".into();
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(text.0, len as usize));
        CoTaskMemFree(Some(text.0 as *const _));
        name
    }
}

fn sample_from(bytes: &[u8], time: i64, duration: i64) -> Result<IMFSample> {
    sample_with(bytes.len(), time, duration, |out| out.copy_from_slice(bytes))
}

/// A sample of `len` bytes that `fill` writes in place. A new buffer each time: the
/// encoder may still hold the previous sample, so one buffer cannot be reused safely.
fn sample_with(len: usize, time: i64, duration: i64, fill: impl FnOnce(&mut [u8])) -> Result<IMFSample> {
    // SAFETY: the buffer is locked, written within its length, and unlocked before use.
    unsafe {
        let buffer = MFCreateMemoryBuffer(len as u32).map_err(|e| err("video buffer", e))?;
        let mut ptr = std::ptr::null_mut();
        buffer.Lock(&mut ptr, None, None).map_err(|e| err("video buffer", e))?;
        // Zeroed first, so the slice never covers uninitialised memory.
        std::ptr::write_bytes(ptr, 0, len);
        fill(std::slice::from_raw_parts_mut(ptr, len));
        buffer.Unlock().map_err(|e| err("video buffer", e))?;
        buffer.SetCurrentLength(len as u32).map_err(|e| err("video buffer", e))?;
        let sample = MFCreateSample().map_err(|e| err("video sample", e))?;
        sample.AddBuffer(&buffer).map_err(|e| err("video sample", e))?;
        sample.SetSampleTime(time).map_err(|e| err("video sample", e))?;
        sample.SetSampleDuration(duration).map_err(|e| err("video sample", e))?;
        Ok(sample)
    }
}

fn bytes_of(sample: &IMFSample) -> Result<Vec<u8>> {
    // SAFETY: the buffer is locked for the copy and unlocked after it.
    unsafe {
        let buffer: IMFMediaBuffer = sample.ConvertToContiguousBuffer().map_err(|e| err("video output", e))?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        buffer.Lock(&mut ptr, None, Some(&mut len)).map_err(|e| err("video output", e))?;
        let out = std::slice::from_raw_parts(ptr, len as usize).to_vec();
        buffer.Unlock().map_err(|e| err("video output", e))?;
        Ok(out)
    }
}

/// What one call for output produced.
enum Out {
    Sample(IMFSample),
    NeedInput,
    TypeChanged,
}

/// Ask a transform for one output sample.
fn pull(mft: &IMFTransform) -> Result<Out> {
    // SAFETY: the output buffer struct is initialised here and its owned
    // fields are taken back out after the call, whatever it returned.
    unsafe {
        let info = mft.GetOutputStreamInfo(0).map_err(|e| err("video output", e))?;
        let provides = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
        let ours = if provides {
            None
        } else {
            let sample = MFCreateSample().map_err(|e| err("video output", e))?;
            let buffer = MFCreateMemoryBuffer(info.cbSize.max(1)).map_err(|e| err("video output", e))?;
            sample.AddBuffer(&buffer).map_err(|e| err("video output", e))?;
            Some(sample)
        };
        let mut out = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(ours),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0u32;
        let result = mft.ProcessOutput(0, std::slice::from_mut(&mut out), &mut status);
        let sample = ManuallyDrop::take(&mut out.pSample);
        drop(ManuallyDrop::take(&mut out.pEvents));
        match result {
            Ok(()) => sample.map(Out::Sample).ok_or_else(|| VideoError("the codec returned no picture".into())),
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Out::NeedInput),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Out::TypeChanged),
            Err(e) => Err(err("video output", e)),
        }
    }
}

/// Blue-green-red-alpha rows to NV12 (BT.709, video range).
/// `out` is `width * height * 3 / 2` bytes.
fn bgra_to_nv12(bgra: &[u8], width: usize, height: usize, out: &mut [u8]) {
    let (luma, chroma) = out.split_at_mut(width * height);
    for y in 0..height {
        let row = &bgra[y * width * 4..(y + 1) * width * 4];
        let dst = &mut luma[y * width..(y + 1) * width];
        for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
            let (b, g, r) = (px[0] as i32, px[1] as i32, px[2] as i32);
            dst[x] = ((47 * r + 157 * g + 16 * b + 128) >> 8) as u8 + 16;
        }
    }
    for y in (0..height).step_by(2) {
        let a = &bgra[y * width * 4..(y + 1) * width * 4];
        let b2 = &bgra[(y + 1).min(height - 1) * width * 4..((y + 1).min(height - 1) + 1) * width * 4];
        let dst = &mut chroma[(y / 2) * width..(y / 2 + 1) * width];
        for x in (0..width).step_by(2) {
            let x1 = (x + 1).min(width - 1);
            let mut sum = [0i32; 3];
            for px in [&a[x * 4..], &a[x1 * 4..], &b2[x * 4..], &b2[x1 * 4..]] {
                sum[0] += px[0] as i32;
                sum[1] += px[1] as i32;
                sum[2] += px[2] as i32;
            }
            let (b, g, r) = (sum[0] / 4, sum[1] / 4, sum[2] / 4);
            dst[x] = (((-26 * r - 87 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            if x + 1 < width {
                dst[x + 1] = (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            }
        }
    }
}

/// An H.264 encoder for one stream.
pub struct Encoder {
    mft: IMFTransform,
    /// What made the transform: shut down with it (see `Drop`).
    activate: IMFActivate,
    events: Option<IMFMediaEventGenerator>,
    control: Option<ICodecAPI>,
    width: usize,
    height: usize,
    frame_ticks: i64,
    time: i64,
    name: String,
    hardware: bool,
    waiting: VecDeque<IMFSample>,
    wants_input: u32,
}

// SAFETY: Media Foundation transforms are free threaded, and an `Encoder` is
// only used from the one thread that owns it at a time.
unsafe impl Send for Encoder {}

impl Encoder {
    /// An encoder for `width` by `height` pictures at `fps`, aiming at `kbps`.
    /// The card with `gpu_luid` is tried first (any card when `None`), then
    /// Windows' own encoder. Width and height must be even.
    pub fn new(gpu_luid: Option<i64>, width: u32, height: u32, fps: u32, kbps: u32) -> Result<Self> {
        Self::pick(&[true, false], gpu_luid, width, height, fps, kbps)
    }

    /// The same, on the processor only. Slower, and it works on every PC.
    pub fn software(width: u32, height: u32, fps: u32, kbps: u32) -> Result<Self> {
        Self::pick(&[false], None, width, height, fps, kbps)
    }

    fn pick(kinds: &[bool], gpu_luid: Option<i64>, width: u32, height: u32, fps: u32, kbps: u32) -> Result<Self> {
        start()?;
        if width < 64 || height < 64 || !width.is_multiple_of(2) || !height.is_multiple_of(2) || width > 8192 || height > 8192 {
            return Err(VideoError(format!("{width}x{height} cannot be encoded (even sizes from 64 to 8192)")));
        }
        let fps = fps.clamp(1, 240);
        let mut last = VideoError("this PC has no H.264 encoder".into());
        for &hardware in kinds {
            for activate in find(MFT_CATEGORY_VIDEO_ENCODER, true, hardware, gpu_luid)? {
                match Self::open(&activate, hardware, width, height, fps, kbps) {
                    Ok(enc) => return Ok(enc),
                    Err(e) => {
                        last = VideoError(format!("{}: {}", friendly_name(&activate), e.0));
                        // SAFETY: the object this activation made, if any, is no longer used.
                        let _ = unsafe { activate.ShutdownObject() };
                    }
                }
            }
        }
        Err(last)
    }

    fn open(activate: &IMFActivate, hardware: bool, width: u32, height: u32, fps: u32, kbps: u32) -> Result<Self> {
        // SAFETY: every call acts on the transform just activated; failures are returned.
        unsafe {
            let mft: IMFTransform = activate.ActivateObject().map_err(|e| err("opening the encoder", e))?;
            let mut events = None;
            if let Ok(attrs) = mft.GetAttributes() {
                if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                    attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).map_err(|e| err("unlocking the encoder", e))?;
                    events = Some(mft.cast::<IMFMediaEventGenerator>().map_err(|e| err("encoder events", e))?);
                }
                // Each picture comes out as soon as it goes in. Not every encoder knows this switch.
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            let out = video_type(&MFVideoFormat_H264, width, height, fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, kbps.clamp(100, 200_000).saturating_mul(1000))
                .map_err(|e| err("encoder bitrate", e))?;
            mft.SetOutputType(0, &out, 0).map_err(|e| err("encoder output format", e))?;
            let input = video_type(&MFVideoFormat_NV12, width, height, fps)?;
            mft.SetInputType(0, &input, 0).map_err(|e| err("encoder input format", e))?;
            // Fine controls, where the encoder has them: no reordering delay, and a
            // picture that stands alone every three seconds so a late viewer catches up.
            let control = mft.cast::<ICodecAPI>().ok();
            if let Some(c) = &control {
                let _ = c.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
                let _ = c.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(fps * 3));
            }
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).map_err(|e| err("starting the encoder", e))?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).map_err(|e| err("starting the encoder", e))?;
            Ok(Encoder {
                mft,
                activate: activate.clone(),
                events,
                control,
                width: width as usize,
                height: height as usize,
                frame_ticks: 10_000_000 / fps as i64,
                time: 0,
                name: friendly_name(activate),
                hardware,
                waiting: VecDeque::new(),
                wants_input: 0,
            })
        }
    }

    /// The encoder's own name, for example the graphics card's.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// True when the graphics card is doing the encoding.
    pub fn is_hardware(&self) -> bool {
        self.hardware
    }

    /// Ask for the next picture to stand alone, for a viewer who just joined.
    /// Returns false when this encoder cannot do that on request.
    pub fn request_keyframe(&mut self) -> bool {
        let Some(c) = &self.control else { return false };
        // SAFETY: setting a value on a live encoder; the variant outlives the call.
        unsafe { c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32)) }.is_ok()
    }

    /// Change the target bitrate while running. Returns false when this
    /// encoder cannot change it on the fly.
    pub fn set_kbps(&mut self, kbps: u32) -> bool {
        let Some(c) = &self.control else { return false };
        let bits = kbps.clamp(100, 200_000).saturating_mul(1000);
        // SAFETY: as above.
        unsafe { c.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bits)) }.is_ok()
    }

    /// Encode one picture (`width * height * 4` bytes, blue-green-red-alpha).
    /// Returns the pictures that are ready, which may lag the input by one.
    pub fn encode(&mut self, bgra: &[u8]) -> Result<Vec<Encoded>> {
        if bgra.len() != self.width * self.height * 4 {
            return Err(VideoError("the picture is not the size the encoder was opened for".into()));
        }
        // Converted straight into the encoder's buffer: no copy in between.
        let (w, h) = (self.width, self.height);
        let sample = sample_with(w * h * 3 / 2, self.time, self.frame_ticks, |out| bgra_to_nv12(bgra, w, h, out))?;
        self.time += self.frame_ticks;
        let mut done = Vec::new();
        if self.events.is_some() {
            self.waiting.push_back(sample);
            // A hardware encoder says when it wants a picture and when one is ready.
            // Wait for it only while a picture is still queued.
            for _ in 0..64 {
                self.feed_async()?;
                if !self.pump(self.waiting.is_empty(), &mut done)? {
                    break;
                }
            }
            if self.waiting.len() > 4 {
                self.waiting.pop_front();
            }
        } else {
            // SAFETY: the sample is alive for the call.
            match unsafe { self.mft.ProcessInput(0, &sample, 0) } {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_NOTACCEPTING => {
                    self.drain(&mut done)?;
                    // SAFETY: as above.
                    unsafe { self.mft.ProcessInput(0, &sample, 0) }.map_err(|e| err("encoding", e))?;
                }
                Err(e) => return Err(err("encoding", e)),
            }
            self.drain(&mut done)?;
        }
        Ok(done)
    }

    fn feed_async(&mut self) -> Result<()> {
        while self.wants_input > 0 {
            let Some(sample) = self.waiting.pop_front() else { break };
            // SAFETY: the sample is alive for the call.
            unsafe { self.mft.ProcessInput(0, &sample, 0) }.map_err(|e| err("encoding", e))?;
            self.wants_input -= 1;
        }
        Ok(())
    }

    /// Handle one encoder event. Returns false when there is nothing more to do now.
    fn pump(&mut self, no_wait: bool, done: &mut Vec<Encoded>) -> Result<bool> {
        let Some(events) = &self.events else { return Ok(false) };
        let flags = if no_wait { MF_EVENT_FLAG_NO_WAIT } else { MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0) };
        // SAFETY: GetEvent returns an owned event or an error.
        let event = match unsafe { events.GetEvent(flags) } {
            Ok(e) => e,
            Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(false),
            Err(e) => return Err(err("encoder events", e)),
        };
        // SAFETY: GetType reads the event.
        let kind = unsafe { event.GetType() }.map_err(|e| err("encoder events", e))?;
        if kind == METransformNeedInput.0 as u32 {
            self.wants_input += 1;
        } else if kind == METransformHaveOutput.0 as u32 {
            if let Out::Sample(s) = pull(&self.mft)? {
                done.push(encoded(&s)?);
            }
        }
        Ok(true)
    }

    fn drain(&mut self, done: &mut Vec<Encoded>) -> Result<()> {
        for _ in 0..64 {
            match pull(&self.mft)? {
                Out::Sample(s) => done.push(encoded(&s)?),
                Out::NeedInput => break,
                Out::TypeChanged => {
                    let t = video_type(&MFVideoFormat_H264, self.width as u32, self.height as u32, (10_000_000 / self.frame_ticks) as u32)?;
                    // SAFETY: the type is alive for the call.
                    unsafe { self.mft.SetOutputType(0, &t, 0) }.map_err(|e| err("encoder output format", e))?;
                }
            }
        }
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: the transform and its activation object are alive until this returns.
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            // An asynchronous (hardware) transform runs threads of its own. It must be shut
            // down before it is released, or they may still be working on what is freed.
            if self.events.is_some() {
                if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                    let _ = s.Shutdown();
                }
            }
            let _ = self.activate.ShutdownObject();
        }
    }
}

fn encoded(sample: &IMFSample) -> Result<Encoded> {
    // SAFETY: reading an attribute of a live sample.
    let keyframe = unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) }.unwrap_or(0) != 0;
    Ok(Encoded { keyframe, data: bytes_of(sample)? })
}

/// A Direct3D 11 device on the default graphics card, shared with Media
/// Foundation, for decoding there.
fn gpu_manager() -> Result<(IMFDXGIDeviceManager, ID3D11Device)> {
    // SAFETY: the out pointers are valid for each call, and every object
    // used is the one just created.
    unsafe {
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
        .map_err(|e| err("opening the graphics card for decoding", e))?;
        let device: ID3D11Device = device.ok_or_else(|| VideoError("the graphics card did not open".into()))?;
        // The decoder and the copy back to memory use the device from
        // different threads.
        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        let mut token = 0u32;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager).map_err(|e| err("sharing the graphics card", e))?;
        let manager = manager.ok_or_else(|| VideoError("the graphics card could not be shared".into()))?;
        manager.ResetDevice(&device, token).map_err(|e| err("sharing the graphics card", e))?;
        Ok((manager, device))
    }
}

/// An H.264 decoder for one stream.
pub struct Decoder {
    mft: IMFTransform,
    /// What made the transform: shut down with it (see `Drop`).
    activate: IMFActivate,
    /// The graphics card the decoder works on, when it does. Kept alive as
    /// long as the transform that uses it.
    gpu: Option<(IMFDXGIDeviceManager, ID3D11Device)>,
    width: usize,
    height: usize,
    /// Width of one row in the decoder's own buffer.
    stride: usize,
    time: i64,
}

// SAFETY: as for `Encoder`.
unsafe impl Send for Decoder {}

impl Decoder {
    /// A decoder for a stream announced as `width` by `height`, on the processor.
    pub fn new(width: u32, height: u32) -> Result<Self> {
        Self::with_hardware(width, height, false)
    }

    /// True when pictures are decoded on the graphics card.
    pub fn is_hardware(&self) -> bool {
        self.gpu.is_some()
    }

    /// A decoder that uses the graphics card (DXVA through Direct3D 11) when
    /// `hardware` is asked for and the card and decoder allow it, and the
    /// processor otherwise. Pictures come back the same either way.
    pub fn with_hardware(width: u32, height: u32, hardware: bool) -> Result<Self> {
        start()?;
        // Colour is kept for each 2x2 block, so a real stream is even in both.
        if width < 16 || height < 16 || width > 8192 || height > 8192 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(VideoError(format!("{width}x{height} cannot be decoded")));
        }
        let mut last = VideoError("this PC has no H.264 decoder".into());
        let manager = if hardware { gpu_manager().ok() } else { None };
        for activate in find(MFT_CATEGORY_VIDEO_DECODER, false, false, None)? {
            let mut on_gpu = false;
            // SAFETY: every call acts on the transform just activated.
            let opened = unsafe {
                activate.ActivateObject::<IMFTransform>().map_err(|e| err("opening the decoder", e)).and_then(|mft| {
                    if let Ok(attrs) = mft.GetAttributes() {
                        if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                            return Err(VideoError("needs events".into()));
                        }
                        let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
                        // Hand the decoder the graphics card when it can use one.
                        // A refusal leaves it decoding on the processor.
                        if let Some((mgr, _)) = &manager {
                            if attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0 {
                                on_gpu = mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize).is_ok();
                            }
                        }
                    }
                    let input = MFCreateMediaType().map_err(|e| err("media type", e))?;
                    input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| err("media type", e))?;
                    input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(|e| err("media type", e))?;
                    input.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height)).map_err(|e| err("media type", e))?;
                    mft.SetInputType(0, &input, 0).map_err(|e| err("decoder input format", e))?;
                    Ok(mft)
                })
            };
            match opened {
                Ok(mft) => {
                    let gpu = if on_gpu { manager.clone() } else { None };
                    let mut dec = Decoder {
                        mft,
                        activate: activate.clone(),
                        gpu,
                        width: width as usize,
                        height: height as usize,
                        stride: width as usize,
                        time: 0,
                    };
                    dec.choose_output()?;
                    // SAFETY: the transform is configured.
                    unsafe {
                        dec.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).map_err(|e| err("starting the decoder", e))?;
                        dec.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).map_err(|e| err("starting the decoder", e))?;
                    }
                    return Ok(dec);
                }
                Err(e) => {
                    last = e;
                    // SAFETY: the object this activation made, if any, is no longer used.
                    let _ = unsafe { activate.ShutdownObject() };
                }
            }
        }
        Err(last)
    }

    /// Pick NV12 from what the decoder offers, and note its row width.
    /// On the graphics card the picture is copied back to memory when its
    /// buffer is locked, in the same NV12 layout.
    fn choose_output(&mut self) -> Result<()> {
        for i in 0..64 {
            // SAFETY: asking a live transform for a format it offers.
            let Ok(t) = (unsafe { self.mft.GetOutputAvailableType(0, i) }) else { break };
            // SAFETY: reading attributes of the offered type, then selecting it.
            unsafe {
                if t.GetGUID(&MF_MT_SUBTYPE).map(|g| g == MFVideoFormat_NV12).unwrap_or(false) {
                    self.mft.SetOutputType(0, &t, 0).map_err(|e| err("decoder output format", e))?;
                    if let Ok(size) = t.GetUINT64(&MF_MT_FRAME_SIZE) {
                        self.stride = ((size >> 32) as usize).max(self.width);
                    }
                    return Ok(());
                }
            }
        }
        Err(VideoError("the decoder offers no usable picture format".into()))
    }

    /// Decode one encoded picture. Returns the pictures that are ready.
    pub fn decode(&mut self, data: &[u8]) -> Result<Vec<Picture>> {
        if data.is_empty() || data.len() > 16 * 1024 * 1024 {
            return Err(VideoError("the encoded picture has an unusable size".into()));
        }
        let sample = sample_from(data, self.time, 1)?;
        self.time += 1;
        let mut done = Vec::new();
        // SAFETY: the sample is alive for the call.
        match unsafe { self.mft.ProcessInput(0, &sample, 0) } {
            Ok(()) => {}
            Err(e) if e.code() == MF_E_NOTACCEPTING => {
                self.drain(&mut done)?;
                // SAFETY: as above.
                unsafe { self.mft.ProcessInput(0, &sample, 0) }.map_err(|e| err("decoding", e))?;
            }
            Err(e) => return Err(err("decoding", e)),
        }
        self.drain(&mut done)?;
        Ok(done)
    }

    fn drain(&mut self, done: &mut Vec<Picture>) -> Result<()> {
        for _ in 0..64 {
            match pull(&self.mft)? {
                Out::Sample(s) => done.push(self.picture(&bytes_of(&s)?)?),
                Out::NeedInput => break,
                Out::TypeChanged => self.choose_output()?,
            }
        }
        Ok(())
    }

    /// NV12 from the decoder to RGBA, cropped to the announced size.
    fn picture(&self, nv12: &[u8]) -> Result<Picture> {
        let (w, h, stride) = (self.width, self.height, self.stride);
        // The decoder pads the height to whole blocks: rows = len / stride * 2 / 3.
        let rows = nv12.len() * 2 / (stride * 3);
        if rows < h || stride < w || nv12.len() < stride * rows * 3 / 2 {
            return Err(VideoError("the decoded picture is smaller than the stream said".into()));
        }
        let (luma, chroma) = nv12.split_at(stride * rows);
        // Every row of colour the picture uses must be there. With an odd
        // row count the check above rounds down, and the last row read past
        // the end: a sharer whose stream disagreed with its announced size
        // could stop its viewers' decoding.
        if chroma.len() < h.div_ceil(2) * stride {
            return Err(VideoError("the decoded picture is smaller than the stream said".into()));
        }
        // Made shared here, on the decoding thread, so handing it to the screen copies nothing.
        let mut shared: std::sync::Arc<[u8]> = std::iter::repeat_n(255u8, w * h * 4).collect();
        let rgba = std::sync::Arc::get_mut(&mut shared).expect("just made");
        for y in 0..h {
            let lrow = &luma[y * stride..y * stride + w];
            let crow = &chroma[(y / 2) * stride..(y / 2) * stride + stride.min(w + 1)];
            let out = &mut rgba[y * w * 4..(y + 1) * w * 4];
            for x in 0..w {
                let c = (lrow[x] as i32 - 16) * 298;
                let u = crow[(x & !1).min(crow.len() - 1)] as i32 - 128;
                let v = crow[((x & !1) + 1).min(crow.len() - 1)] as i32 - 128;
                out[x * 4] = ((c + 459 * v + 128) >> 8).clamp(0, 255) as u8;
                out[x * 4 + 1] = ((c - 55 * u - 136 * v + 128) >> 8).clamp(0, 255) as u8;
                out[x * 4 + 2] = ((c + 541 * u + 128) >> 8).clamp(0, 255) as u8;
            }
        }
        Ok(Picture { width: w as u32, height: h as u32, rgba: shared })
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: the transform, its activation object and the graphics card it was given are
        // alive until this returns (`gpu` is dropped after it).
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            // Take the graphics card back before the device it was given is released.
            if self.gpu.is_some() {
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
            }
            let _ = self.activate.ShutdownObject();
        }
    }
}
