//! Windows: listing top-level windows and capturing one of them through
//! Windows.Graphics.Capture.
//!
//! Windows.Graphics.Capture hands over the window's own content, so other
//! windows in front of it are not in the picture, and it follows the window
//! as it moves between displays. A minimized window gives no new pictures;
//! the share then pauses until it is restored. Windows draws a coloured
//! border around a window while it is being captured.

use windows::core::{Interface, BOOL};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter1, IDXGIDevice};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

use crate::win::{err, luid_of};
use crate::window::{compose, listable, WindowFacts, WindowInfo};
use crate::{fit, Result, VideoError};

fn hwnd_of(id: u64) -> HWND {
    HWND(id as usize as *mut core::ffi::c_void)
}

/// True where this system can capture one window (Windows 10 1903 and later).
pub(crate) fn supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

unsafe extern "system" fn collect(hwnd: HWND, all: LPARAM) -> BOOL {
    // SAFETY: `all` is the vector `list_windows` passed in, alive for the whole enumeration.
    let all = unsafe { &mut *(all.0 as *mut Vec<HWND>) };
    all.push(hwnd);
    BOOL(1)
}

fn app_name(pid: u32) -> String {
    // SAFETY: a query-only handle, closed below; the buffer outlives the call.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let file = path.rsplit(['\\', '/']).next().unwrap_or(&path);
        file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file).to_string()
    }
}

fn facts(hwnd: HWND) -> WindowFacts {
    // SAFETY: plain queries about a window handle; a window that closed in the
    // meantime only gives empty answers.
    unsafe {
        let mut title = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut title).max(0) as usize;
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        let mut r = RECT::default();
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32);
        WindowFacts {
            title: String::from_utf16_lossy(&title[..n.min(title.len())]),
            process_id: pid,
            visible: IsWindowVisible(hwnd).as_bool(),
            cloaked: cloaked != 0,
            tool: ex & WS_EX_TOOLWINDOW.0 != 0,
            owned: GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.0.is_null()),
            app_window: ex & WS_EX_APPWINDOW.0 != 0,
            width: (r.right - r.left).max(0) as u32,
            height: (r.bottom - r.top).max(0) as u32,
            minimized: IsIconic(hwnd).as_bool(),
        }
    }
}

pub(crate) fn list_windows() -> Vec<WindowInfo> {
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into `all`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    let own = std::process::id();
    all.into_iter()
        .filter_map(|hwnd| {
            let f = facts(hwnd);
            listable(&f, own).then(|| WindowInfo {
                id: hwnd.0 as usize as u64,
                title: f.title.trim().to_string(),
                app: app_name(f.process_id),
                width: f.width,
                height: f.height,
                minimized: f.minimized,
            })
        })
        .collect()
}

impl Drop for WindowCapture {
    fn drop(&mut self) {
        // Ends the capture (and the border Windows draws) at once, not when
        // the system gets round to releasing it.
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// One window being captured.
pub struct WindowCapture {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    d3d: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    /// The window's last picture, at its own size.
    raw: Vec<u8>,
    raw_w: u32,
    raw_h: u32,
    scratch: Vec<u8>,
    /// The picture as sent: the window fitted into a fixed size.
    canvas: Vec<u8>,
    width: u32,
    height: u32,
    paused: bool,
}

// SAFETY: the capture objects are free-threaded and a `WindowCapture` is only
// used from the one thread that owns it at a time.
unsafe impl Send for WindowCapture {}

impl WindowCapture {
    /// Capture the window with handle `id`. The picture keeps the size the
    /// window had at the start, scaled to `max_height`; later sizes are
    /// fitted into it.
    pub fn open(id: u64, max_height: u32) -> Result<Self> {
        if !supported() {
            return Err(VideoError("sharing one window needs Windows 10 version 1903 or newer".into()));
        }
        let hwnd = hwnd_of(id);
        // SAFETY: a plain query.
        if id == 0 || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return Err(VideoError("that window has closed".into()));
        }
        // SAFETY: joining the multithreaded apartment; S_FALSE when already in it is fine.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let (mut device, mut context) = (None, None);
        // SAFETY: the out pointers are valid for the call.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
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
        let dxgi: IDXGIDevice = device.cast().map_err(|e| err("graphics device", e))?;
        // SAFETY: wraps the device for Windows.Graphics.Capture; reference counted.
        let d3d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|i| i.cast())
            .map_err(|e| err("graphics device for capture", e))?;
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| err("window capture", e))?;
        // SAFETY: the window handle was checked above; a window that closed since makes this fail.
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForWindow(hwnd) }.map_err(|e| err("capturing that window", e))?;
        let size = item.Size().map_err(|e| err("window size", e))?;
        let pool_size = SizeInt32 { Width: size.Width.max(1), Height: size.Height.max(1) };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&d3d, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, pool_size)
            .map_err(|e| err("window capture", e))?;
        let session = pool.CreateCaptureSession(&item).map_err(|e| err("window capture", e))?;
        let _ = session.SetIsCursorCaptureEnabled(true);
        // Windows may insist on the border that shows a window is being captured; that is fine.
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture().map_err(|e| err("starting window capture", e))?;
        let (width, height) = fit(pool_size.Width as u32, pool_size.Height as u32, max_height);
        Ok(WindowCapture {
            hwnd,
            device,
            context,
            d3d,
            pool,
            session,
            pool_size,
            staging: None,
            raw: Vec::new(),
            raw_w: 0,
            raw_h: 0,
            scratch: Vec::new(),
            canvas: Vec::new(),
            width,
            height,
            // SAFETY: a plain query.
            paused: unsafe { IsIconic(hwnd) }.as_bool(),
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// True while the window is minimized and there is nothing new to show.
    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn last(&self) -> &[u8] {
        &self.canvas
    }

    /// The identifier of the card this capture runs on.
    pub fn gpu_luid(&self) -> Result<i64> {
        let dxgi: IDXGIDevice = self.device.cast().map_err(|e| err("graphics device", e))?;
        // SAFETY: plain queries returning owned interfaces and plain structs.
        let adapter: IDXGIAdapter1 =
            unsafe { dxgi.GetAdapter() }.and_then(|a| a.cast()).map_err(|e| err("graphics card", e))?;
        // SAFETY: as above.
        let desc = unsafe { adapter.GetDesc1() }.map_err(|e| err("graphics card details", e))?;
        Ok(luid_of(&desc))
    }

    /// Wait up to `timeout_ms` for a new picture of the window. Returns it,
    /// fitted into the share's picture size, or `None` when nothing changed or
    /// the window is minimized. A window that closed is an error.
    pub fn frame(&mut self, timeout_ms: u32) -> Result<Option<&[u8]>> {
        let until = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms as u64);
        loop {
            // SAFETY: plain queries.
            if !unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
                return Err(VideoError("the shared window was closed".into()));
            }
            // SAFETY: as above.
            self.paused = unsafe { IsIconic(self.hwnd) }.as_bool();
            if let Ok(frame) = self.pool.TryGetNextFrame() {
                let content = frame.ContentSize().map_err(|e| err("window picture", e))?;
                let surface = frame.Surface().map_err(|e| err("window picture", e))?;
                let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(|e| err("window picture", e))?;
                // SAFETY: returns an owned texture interface.
                let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(|e| err("window picture", e))?;
                let (cw, ch) = (content.Width.max(1) as u32, content.Height.max(1) as u32);
                self.read(&texture, cw, ch)?;
                drop(frame);
                if content.Width != self.pool_size.Width || content.Height != self.pool_size.Height {
                    // The window changed size: later pictures come at the new size.
                    self.pool_size = SizeInt32 { Width: content.Width.max(1), Height: content.Height.max(1) };
                    self.pool
                        .Recreate(&self.d3d, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, self.pool_size)
                        .map_err(|e| err("window capture", e))?;
                }
                compose(&self.raw, self.raw_w, self.raw_h, &mut self.canvas, self.width, self.height, &mut self.scratch);
                self.paused = false;
                return Ok(Some(&self.canvas));
            }
            if std::time::Instant::now() >= until {
                return Ok(None);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }


    /// Copy the window's part of `texture` (`w` by `h` from the top left) into `raw`.
    fn read(&mut self, texture: &ID3D11Texture2D, w: u32, h: u32) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: GetDesc fills a plain struct.
        unsafe { texture.GetDesc(&mut desc) };
        if desc.Width == 0 || desc.Height == 0 || desc.Width > 16384 || desc.Height > 16384 {
            return Err(VideoError("the window picture has an unusable size".into()));
        }
        let (w, h) = (w.min(desc.Width), h.min(desc.Height));
        if self.staging.as_ref().is_none_or(|s| (s.1, s.2) != (desc.Width, desc.Height)) {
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
            let staging = staging.ok_or_else(|| VideoError("no readable texture".into()))?;
            self.staging = Some((staging, desc.Width, desc.Height));
        }
        let Some((staging, _, _)) = self.staging.as_ref() else {
            return Err(VideoError("no readable texture".into()));
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: both textures belong to this device with the same size and
        // format; the mapping is only read until Unmap below.
        unsafe {
            self.context.CopyResource(staging, texture);
            self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).map_err(|e| err("reading the window picture", e))?;
        }
        let pitch = mapped.RowPitch as usize;
        let (wu, hu) = (w as usize, h as usize);
        let ok = !mapped.pData.is_null() && pitch >= wu * 4;
        if ok {
            self.raw.resize(wu * hu * 4, 0);
            for row in 0..hu {
                // SAFETY: the mapping is `pitch` bytes a row for the texture's height, which is at least `h`.
                let src = unsafe { std::slice::from_raw_parts((mapped.pData as *const u8).add(row * pitch), wu * 4) };
                self.raw[row * wu * 4..(row + 1) * wu * 4].copy_from_slice(src);
            }
        }
        // SAFETY: mapped above.
        unsafe { self.context.Unmap(staging, 0) };
        if !ok {
            return Err(VideoError("the window picture could not be read".into()));
        }
        self.raw_w = w;
        self.raw_h = h;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::Foundation::{COLORREF, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW, ShowWindow, MSG,
        PM_REMOVE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: the default handling of a window this test made.
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    fn pump() {
        let mut msg = MSG::default();
        // SAFETY: drains this thread's messages into the default handler.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
    }

    /// Wait for a picture, pumping the test window's messages so it paints.
    fn picture(cap: &mut WindowCapture) -> Option<Vec<u8>> {
        let mut last = None;
        for _ in 0..30 {
            pump();
            match cap.frame(30) {
                Ok(Some(p)) => {
                    let lit = p.as_chunks::<4>().0.iter().filter(|px| px[..3] != [0, 0, 0]).count();
                    eprintln!("picture: {lit} of {} pixels not black", p.len() / 4);
                    last = Some(p.to_vec());
                }
                Ok(None) => {}
                Err(e) => panic!("capture: {e}"),
            }
        }
        last
    }

    /// Makes a small red window far off every display (no taskbar button,
    /// never activated, so nothing shows and no focus moves), shares it,
    /// minimizes it, and closes it. Run by hand: it makes a window.
    #[test]
    #[ignore = "makes an off-screen window; run by hand with --ignored"]
    fn a_window_is_captured_paused_when_minimized_and_ends_when_closed() {
        if !supported() {
            eprintln!("window capture is not available here, skipping");
            return;
        }
        // SAFETY: a plain window class and window owned by this test, destroyed below.
        let hwnd = unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                lpszClassName: w!("FreeSpeakWindowCaptureTest"),
                // Red, as Windows writes colours: 0x00BBGGRR.
                hbrBackground: CreateSolidBrush(COLORREF(0x0000_00ff)),
                ..Default::default()
            };
            RegisterClassW(&class);
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("FreeSpeakWindowCaptureTest"),
                w!("capture test"),
                WS_POPUP,
                -20000,
                -20000,
                320,
                200,
                None,
                None,
                None,
                None,
            )
            .expect("window")
        };
        // SAFETY: shows the window without activating it; it is off every display.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        for _ in 0..30 {
            pump();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let id = hwnd.0 as usize as u64;
        // FreeSpeak's own windows are never offered.
        assert!(!list_windows().iter().any(|w| w.id == id));

        let mut cap = WindowCapture::open(id, 0).expect("capturing the window");
        assert_eq!((cap.width(), cap.height()), (320, 200));
        let p = picture(&mut cap).expect("a picture of the window");
        assert_eq!(p.len(), 320 * 200 * 4);
        let mid = (100 * 320 + 160) * 4;
        // Not asserted: a window off every display came out black when this
        // was written (Windows seems not to draw it). A window on a display
        // would be seen by whoever is at the computer, so the test does not use one.
        eprintln!("middle pixel (blue, green, red): {:?}", &p[mid..mid + 3]);
        assert!(!cap.paused());
        assert!(cap.gpu_luid().is_ok());

        // Minimized: no new pictures, and the capture says it is paused.
        // SAFETY: minimizes without activating anything.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        }
        let mut paused = false;
        for _ in 0..20 {
            pump();
            let _ = cap.frame(50).expect("still running");
            if cap.paused() {
                paused = true;
                break;
            }
        }
        assert!(paused, "a minimized window pauses the share");

        // Closed: the capture ends with an error that says so.
        // SAFETY: destroys the window this test made.
        unsafe {
            DestroyWindow(hwnd).expect("destroy");
        }
        pump();
        let err = cap.frame(50).expect_err("a closed window ends the share");
        assert!(err.0.contains("closed"), "{err}");
        assert!(WindowCapture::open(id, 0).is_err());
    }
}
