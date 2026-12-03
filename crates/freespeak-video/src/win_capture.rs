//! Windows screen capture through DXGI desktop duplication.
//!
//! The graphics card hands over each new desktop frame as a texture. The
//! frame is copied to a readable texture on the same card and then into
//! plain memory, where the encoder takes it.

use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_NOT_FOUND,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_SHAPE_INFO,
};

use crate::pointer::{draw_pointer, Pointer};

use crate::win::{adapters, err, luid_of, wide};
use crate::{Result, VideoError};

/// A display being captured.
pub struct Capture {
    adapter: IDXGIAdapter1,
    output: IDXGIOutput1,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// The screen's duplication; none while the system has taken the screen away (an output
    /// has one at a time, so the old one is released before a new one is asked for).
    duplication: Option<IDXGIOutputDuplication>,
    staging: Option<ID3D11Texture2D>,
    width: u32,
    height: u32,
    /// The last frame, top row first, four bytes a pixel: blue, green, red, alpha.
    bgra: Vec<u8>,
    /// The mouse pointer's shape, once the system has delivered one.
    pointer: Option<Pointer>,
    /// Where the pointer's top-left corner is, while it is on this display.
    pointer_at: Option<(i32, i32)>,
    draw_pointer: bool,
    /// Since when the system has refused to let the screen be captured.
    lost_since: Option<std::time::Instant>,
}

/// How long capture keeps trying after the system takes the screen away
/// (a full-screen game starting, a resolution change, the lock screen)
/// before it gives up and says so.
const LOST_FOR_GOOD: std::time::Duration = std::time::Duration::from_secs(30);

// SAFETY: the Direct3D device is created without the single-threaded flag, and
// a `Capture` is only ever used from the one thread that owns it at a time.
unsafe impl Send for Capture {}

fn duplicate(output: &IDXGIOutput1, device: &ID3D11Device) -> Result<IDXGIOutputDuplication> {
    // SAFETY: both interfaces are alive; the call returns an owned interface or an error.
    unsafe { output.DuplicateOutput(device) }.map_err(|e| {
        err(
            "starting screen capture (another program may hold the screen, or the display is on a different graphics card)",
            e,
        )
    })
}

impl Capture {
    /// Capture `display` (its system name) on the card with `gpu_luid`.
    /// `None` picks the first card that has a display, and its first display.
    pub fn open(gpu_luid: Option<i64>, display: Option<&str>) -> Result<Self> {
        for adapter in adapters()? {
            // SAFETY: GetDesc1 fills a plain struct.
            let desc = unsafe { adapter.GetDesc1() }.map_err(|e| err("graphics card details", e))?;
            if gpu_luid.is_some_and(|want| want != luid_of(&desc)) {
                continue;
            }
            for i in 0.. {
                // SAFETY: EnumOutputs only reads the index.
                let output = match unsafe { adapter.EnumOutputs(i) } {
                    Ok(o) => o,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(e) => return Err(err("listing displays", e)),
                };
                // SAFETY: GetDesc fills a plain struct.
                let od = unsafe { output.GetDesc() }.map_err(|e| err("display details", e))?;
                if display.is_some_and(|want| want != wide(&od.DeviceName)) {
                    continue;
                }
                let output: IDXGIOutput1 = output.cast().map_err(|e| err("display interface", e))?;
                let (mut device, mut context) = (None, None);
                // SAFETY: the out pointers are valid for the call, and the adapter is alive.
                unsafe {
                    D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                }
                .map_err(|e| err("opening the graphics card", e))?;
                let (Some(device), Some(context)) = (device, context) else {
                    return Err(VideoError("the graphics card did not open".into()));
                };
                let duplication = duplicate(&output, &device)?;
                // SAFETY: GetDesc returns a plain struct.
                let dd = unsafe { duplication.GetDesc() };
                return Ok(Capture {
                    adapter,
                    output,
                    device,
                    context,
                    duplication: Some(duplication),
                    staging: None,
                    width: dd.ModeDesc.Width,
                    height: dd.ModeDesc.Height,
                    bgra: Vec::new(),
                    pointer: None,
                    pointer_at: None,
                    draw_pointer: true,
                    lost_since: None,
                });
            }
        }
        Err(VideoError("no display matches that choice".into()))
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Whether the mouse pointer is drawn into the picture. On by default.
    pub fn set_draw_pointer(&mut self, on: bool) {
        self.draw_pointer = on;
    }

    /// The last picture `frame` returned, or nothing before the first.
    pub fn last(&self) -> &[u8] {
        &self.bgra
    }

    /// For tests: act as if the system had taken the screen away, as `frame` does when it is told
    /// so, and say whether capture is still waiting to start again.
    #[cfg(test)]
    pub(crate) fn lose_screen_for_test(&mut self) -> bool {
        let _ = self.recover(10);
        self.lost_since.is_some()
    }

    /// For tests: whether capture is waiting for the system to give the screen back.
    #[cfg(test)]
    pub(crate) fn is_lost(&self) -> bool {
        self.lost_since.is_some()
    }

    /// The identifier of the card this capture runs on.
    pub fn gpu_luid(&self) -> Result<i64> {
        // SAFETY: GetDesc1 fills a plain struct.
        let desc = unsafe { self.adapter.GetDesc1() }.map_err(|e| err("graphics card details", e))?;
        Ok(luid_of(&desc))
    }

    /// Wait up to `timeout_ms` for the screen to change. Returns the new
    /// picture, or `None` when nothing changed in that time.
    pub fn frame(&mut self, timeout_ms: u32) -> Result<Option<&[u8]>> {
        if self.lost_since.is_some() {
            return self.recover(timeout_ms);
        }
        let Some(duplication) = self.duplication.clone() else { return self.recover(timeout_ms) };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: both out pointers are valid for the call.
        match unsafe { duplication.AcquireNextFrame(timeout_ms, &mut info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => return self.recover(timeout_ms),
            Err(e) => return Err(err("waiting for a screen frame", e)),
        }
        let first = self.bgra.is_empty();
        let shape = self.read_pointer(&duplication, &info);
        // The picture is new when the desktop changed, or when the pointer moved and is drawn.
        let pointer_moved = info.LastMouseUpdateTime != 0 && self.draw_pointer;
        // Just started again (`recover` drops `staging`): read it, the size may have changed.
        let changed = info.LastPresentTime != 0 || pointer_moved || first || self.staging.is_none();
        // Nothing new: no read back from the card, and `last` keeps the picture returned
        // before, pointer and all (a share sends it again for a keyframe or a still screen).
        let copied = if changed { self.copy_out(resource) } else { Ok(()) };
        // SAFETY: a frame was acquired above and must be released whatever happened to it.
        let released = unsafe { duplication.ReleaseFrame() };
        // The screen can be taken away between getting a frame and giving it
        // back. That frame is gone; capture starts again like any other loss.
        if released.as_ref().is_err_and(|e| e.code() == DXGI_ERROR_ACCESS_LOST) {
            return self.recover(timeout_ms);
        }
        copied?;
        released.map_err(|e| err("releasing a screen frame", e))?;
        shape?;
        if !changed {
            return Ok(None);
        }
        if let (true, Some(p), Some((x, y))) = (self.draw_pointer, &self.pointer, self.pointer_at) {
            draw_pointer(&mut self.bgra, self.width as usize, self.height as usize, p, x, y);
        }
        Ok(Some(&self.bgra))
    }

    /// The system took the screen away: a resolution change, the lock screen,
    /// a full-screen game. Try to start capture again. While that does not
    /// work there is simply no new picture, and the caller keeps asking;
    /// after `LOST_FOR_GOOD` it is an error, so a share can say why it stopped.
    fn recover(&mut self, wait_ms: u32) -> Result<Option<&[u8]>> {
        self.staging = None;
        // The output has one duplication at a time: the old one goes before a new one is asked
        // for, or the system refuses the new one for as long as the old one lives.
        self.duplication = None;
        match duplicate(&self.output, &self.device) {
            Ok(again) => {
                self.duplication = Some(again);
                self.lost_since = None;
            }
            Err(why) => {
                let since = *self.lost_since.get_or_insert_with(std::time::Instant::now);
                if since.elapsed() >= LOST_FOR_GOOD {
                    return Err(VideoError(format!(
                        "the screen could not be captured for {} seconds: {}",
                        LOST_FOR_GOOD.as_secs(),
                        why.0
                    )));
                }
                // Not a busy loop while the screen is away.
                std::thread::sleep(std::time::Duration::from_millis(wait_ms.clamp(1, 100) as u64));
            }
        }
        Ok(None)
    }

    /// Take the pointer's place and, when it changed, its shape from an acquired frame.
    fn read_pointer(&mut self, duplication: &IDXGIOutputDuplication, info: &DXGI_OUTDUPL_FRAME_INFO) -> Result<()> {
        if info.LastMouseUpdateTime != 0 {
            let at = info.PointerPosition;
            self.pointer_at = at.Visible.as_bool().then_some((at.Position.x, at.Position.y));
        }
        let size = info.PointerShapeBufferSize;
        if size == 0 || size > 16 * 1024 * 1024 {
            return Ok(());
        }
        let mut data = vec![0u8; size as usize];
        let mut needed = 0u32;
        let mut shape = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
        // SAFETY: the buffer is `size` bytes as the frame asked for; the out pointers are valid.
        unsafe { duplication.GetFramePointerShape(size, data.as_mut_ptr() as *mut _, &mut needed, &mut shape) }
            .map_err(|e| err("reading the mouse pointer", e))?;
        self.pointer = Some(Pointer {
            kind: shape.Type,
            width: shape.Width as usize,
            height: shape.Height as usize,
            pitch: shape.Pitch as usize,
            data,
        });
        Ok(())
    }

    fn copy_out(&mut self, resource: Option<IDXGIResource>) -> Result<()> {
        let resource = resource.ok_or_else(|| VideoError("the screen frame was empty".into()))?;
        let texture: ID3D11Texture2D = resource.cast().map_err(|e| err("screen frame texture", e))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: GetDesc fills a plain struct.
        unsafe { texture.GetDesc(&mut desc) };
        if desc.Width == 0 || desc.Height == 0 || desc.Width > 16384 || desc.Height > 16384 {
            return Err(VideoError("the screen frame has an unusable size".into()));
        }
        if self.staging.is_none() || desc.Width != self.width || desc.Height != self.height {
            let want = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging = None;
            // SAFETY: the description and out pointer are valid for the call.
            unsafe { self.device.CreateTexture2D(&want, None, Some(&mut staging)) }
                .map_err(|e| err("making a readable texture", e))?;
            self.staging = staging;
            self.width = desc.Width;
            self.height = desc.Height;
        }
        let staging = self.staging.as_ref().ok_or_else(|| VideoError("no readable texture".into()))?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: both textures belong to this device and have the same size and format;
        // the mapped pointer is only used until Unmap below.
        unsafe {
            self.context.CopyResource(staging, &texture);
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| err("reading the screen frame", e))?;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let pitch = mapped.RowPitch as usize;
        let ok = !mapped.pData.is_null() && pitch >= w * 4;
        if ok {
            self.bgra.resize(w * h * 4, 0);
            for row in 0..h {
                // SAFETY: the mapping is `pitch * h` bytes; each row read stays inside it.
                let src = unsafe { std::slice::from_raw_parts((mapped.pData as *const u8).add(row * pitch), w * 4) };
                self.bgra[row * w * 4..(row + 1) * w * 4].copy_from_slice(src);
            }
        }
        // SAFETY: the texture was mapped above.
        unsafe { self.context.Unmap(staging, 0) };
        if !ok {
            return Err(VideoError("the screen frame could not be read".into()));
        }
        Ok(())
    }
}
