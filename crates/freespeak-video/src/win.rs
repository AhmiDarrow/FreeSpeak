//! Windows: DXGI for the list of graphics cards and displays.

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_CURRENTLY_AVAILABLE, DXGI_ERROR_NOT_FOUND,
};

use crate::{Display, Gpu, Result, VideoError};

pub(crate) fn err(what: &str, e: windows::core::Error) -> VideoError {
    VideoError(format!("{what}: {e}"))
}

/// A NUL-terminated UTF-16 buffer as a string.
pub(crate) fn wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// The system's identifier of a graphics card, as one number.
pub(crate) fn luid_of(desc: &windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1) -> i64 {
    ((desc.AdapterLuid.HighPart as i64) << 32) | desc.AdapterLuid.LowPart as i64
}

/// Every hardware adapter, in the system's order.
pub(crate) fn adapters() -> Result<Vec<IDXGIAdapter1>> {
    // SAFETY: plain COM factory creation; the returned interface is reference counted by `windows`.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(|e| err("graphics factory", e))?;
    let mut out = Vec::new();
    for i in 0.. {
        // SAFETY: EnumAdapters1 only reads the index and returns an owned interface or an error.
        match unsafe { factory.EnumAdapters1(i) } {
            Ok(a) => out.push(a),
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(err("listing graphics cards", e)),
        }
    }
    Ok(out)
}

pub(crate) fn list_gpus() -> Result<Vec<Gpu>> {
    let mut gpus = Vec::new();
    for adapter in adapters()? {
        // SAFETY: GetDesc1 fills a plain struct.
        let desc = unsafe { adapter.GetDesc1() }.map_err(|e| err("graphics card details", e))?;
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let mut displays = Vec::new();
        for i in 0.. {
            // SAFETY: EnumOutputs only reads the index and returns an owned interface or an error.
            let output = match unsafe { adapter.EnumOutputs(i) } {
                Ok(o) => o,
                // Session 0 has adapters, but Windows does not expose their outputs.
                Err(e) if matches!(e.code(), DXGI_ERROR_NOT_FOUND | DXGI_ERROR_NOT_CURRENTLY_AVAILABLE) => break,
                Err(e) => return Err(err("listing displays", e)),
            };
            // SAFETY: GetDesc fills a plain struct.
            let od = unsafe { output.GetDesc() }.map_err(|e| err("display details", e))?;
            let r = od.DesktopCoordinates;
            displays.push(Display {
                name: wide(&od.DeviceName),
                width: (r.right - r.left).max(0) as u32,
                height: (r.bottom - r.top).max(0) as u32,
                x: r.left,
                y: r.top,
            });
        }
        gpus.push(Gpu {
            name: wide(&desc.Description),
            luid: luid_of(&desc),
            vendor_id: desc.VendorId,
            dedicated_memory_mb: (desc.DedicatedVideoMemory / (1024 * 1024)) as u64,
            displays,
        });
    }
    Ok(gpus)
}
