//! Sharing one window: which windows are offered, and how a window that
//! changes size is fitted into the fixed picture a share announced.

/// An open window that can be shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    /// The system's handle of the window. Valid until it closes.
    pub id: u64,
    pub title: String,
    /// The program it belongs to, by its file name without `.exe`.
    pub app: String,
    pub width: u32,
    pub height: u32,
    pub minimized: bool,
}

/// What the system says about a top-level window, for deciding whether to offer it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowFacts {
    pub title: String,
    pub process_id: u32,
    pub visible: bool,
    /// Hidden by the system although marked visible (another virtual desktop,
    /// a suspended app, a shell surface).
    pub cloaked: bool,
    /// A tool window: palettes, floating toolbars, tray pop-ups.
    pub tool: bool,
    /// Owned by another window (a dialog box of a program).
    pub owned: bool,
    /// Asks to be on the taskbar even though it is owned or a tool window.
    pub app_window: bool,
    pub width: u32,
    pub height: u32,
    pub minimized: bool,
}

/// True for a window a person would recognise as a program's window: on
/// screen or minimized, with a title, not a tool or owned window unless it
/// asks for a taskbar button, and not one of FreeSpeak's own.
pub fn listable(w: &WindowFacts, own_process: u32) -> bool {
    if w.process_id == own_process || !w.visible || w.cloaked || w.title.trim().is_empty() {
        return false;
    }
    if (w.tool || w.owned) && !w.app_window {
        return false;
    }
    // A minimized window has no size of its own to judge; anything else
    // smaller than this is a helper surface, not something to share.
    w.minimized || (w.width >= 40 && w.height >= 40)
}

/// Where a window of `sw` by `sh` goes inside a picture of `cw` by `ch`: as
/// large as fits without changing its shape, centred. Returns x, y, width,
/// height. The rest of the picture is black.
pub fn place(sw: u32, sh: u32, cw: u32, ch: u32) -> (u32, u32, u32, u32) {
    if sw == 0 || sh == 0 || cw == 0 || ch == 0 {
        return (0, 0, 0, 0);
    }
    let (sw, sh, cw, ch) = (sw as u64, sh as u64, cw as u64, ch as u64);
    // Scale by the tighter side, in whole pixels, never past the picture.
    let (w, h) = if sw * ch >= sh * cw { (cw, (sh * cw / sw).clamp(1, ch)) } else { ((sw * ch / sh).clamp(1, cw), ch) };
    (((cw - w) / 2) as u32, ((ch - h) / 2) as u32, w as u32, h as u32)
}

/// Draw a window picture (`src`, `sw` by `sh`, four bytes a pixel) into the
/// picture `dst` (`cw` by `ch`), fitted by [`place`], with black around it.
pub fn compose(src: &[u8], sw: u32, sh: u32, dst: &mut Vec<u8>, cw: u32, ch: u32, scratch: &mut Vec<u8>) {
    let (cw_, ch_) = (cw as usize, ch as usize);
    dst.clear();
    if sw == cw && sh == ch && src.len() >= cw_ * ch_ * 4 {
        dst.extend_from_slice(&src[..cw_ * ch_ * 4]);
        return;
    }
    dst.resize(cw_ * ch_ * 4, 0);
    for px in dst.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    let (x, y, w, h) = place(sw, sh, cw, ch);
    if w == 0 || h == 0 || src.len() < (sw * sh * 4) as usize {
        return;
    }
    let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
    let fitted: &[u8] = if (w, h) == (sw as usize, sh as usize) {
        src
    } else {
        crate::scale_bgra(src, sw as usize, sh as usize, scratch, w, h);
        scratch
    };
    for row in 0..h {
        let to = ((y + row) * cw_ + x) * 4;
        dst[to..to + w * 4].copy_from_slice(&fitted[row * w * 4..(row + 1) * w * 4]);
    }
}

/// The windows that can be shared, most recently used first. FreeSpeak's
/// own windows are left out. Empty where sharing a window is not available.
pub fn list_windows() -> Vec<WindowInfo> {
    #[cfg(windows)]
    {
        crate::win_window::list_windows()
    }
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    {
        crate::lin::list_windows()
    }
    #[cfg(not(any(windows, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))))]
    {
        Vec::new()
    }
}

/// True where this build can share one window.
pub fn window_sharing_supported() -> bool {
    #[cfg(windows)]
    {
        crate::win_window::supported()
    }
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    {
        crate::lin::window_sharing_supported()
    }
    #[cfg(not(any(windows, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal() -> WindowFacts {
        WindowFacts { title: "Notes".into(), process_id: 50, visible: true, width: 800, height: 600, ..Default::default() }
    }

    #[test]
    fn only_ordinary_windows_of_other_programs_are_offered() {
        let own = 7;
        assert!(listable(&normal(), own));
        assert!(!listable(&WindowFacts { process_id: own, ..normal() }, own), "FreeSpeak's own");
        assert!(!listable(&WindowFacts { visible: false, ..normal() }, own), "invisible");
        assert!(!listable(&WindowFacts { cloaked: true, ..normal() }, own), "cloaked");
        assert!(!listable(&WindowFacts { title: "  ".into(), ..normal() }, own), "untitled");
        assert!(!listable(&WindowFacts { tool: true, ..normal() }, own), "tool window");
        assert!(!listable(&WindowFacts { owned: true, ..normal() }, own), "owned dialog");
        assert!(listable(&WindowFacts { tool: true, app_window: true, ..normal() }, own), "asks for a taskbar button");
        assert!(!listable(&WindowFacts { width: 10, height: 600, ..normal() }, own), "a sliver");
        assert!(listable(&WindowFacts { width: 0, height: 0, minimized: true, ..normal() }, own), "minimized is still open");
    }

    #[test]
    fn a_window_keeps_its_shape_inside_the_picture() {
        // Same shape: fills it.
        assert_eq!(place(1280, 720, 1280, 720), (0, 0, 1280, 720));
        assert_eq!(place(640, 360, 1280, 720), (0, 0, 1280, 720));
        // Wider: bars above and below.
        assert_eq!(place(2000, 500, 1000, 500), (0, 125, 1000, 250));
        // Taller: bars left and right.
        assert_eq!(place(500, 1000, 1000, 500), (375, 0, 250, 500));
        // Extremes stay inside and at least a pixel.
        let (x, y, w, h) = place(1, 10_000, 640, 360);
        assert!(w >= 1 && h == 360 && x + w <= 640 && y == 0);
        let (x, y, w, h) = place(10_000, 1, 640, 360);
        assert!(h >= 1 && w == 640 && y + h <= 360 && x == 0);
        assert_eq!(place(0, 10, 640, 360), (0, 0, 0, 0));
        assert_eq!(place(10, 10, 0, 360), (0, 0, 0, 0));
    }

    #[test]
    fn an_exact_fit_keeps_the_captured_bytes() {
        let src = [10, 20, 30, 0, 40, 50, 60, 80];
        let mut dst = vec![255; 80];
        let mut scratch = Vec::new();
        compose(&src, 2, 1, &mut dst, 2, 1, &mut scratch);
        assert_eq!(dst, src);
        assert!(scratch.is_empty());
    }

    #[test]
    fn a_resized_window_is_drawn_centred_on_black() {
        let (sw, sh) = (4u32, 2u32);
        let src: Vec<u8> = std::iter::repeat_n([10u8, 20, 30, 255], (sw * sh) as usize).flatten().collect();
        let (mut dst, mut scratch) = (Vec::new(), Vec::new());
        compose(&src, sw, sh, &mut dst, 8, 8, &mut scratch);
        assert_eq!(dst.len(), 8 * 8 * 4);
        let at = |x: usize, y: usize| [dst[(y * 8 + x) * 4], dst[(y * 8 + x) * 4 + 1], dst[(y * 8 + x) * 4 + 2]];
        // Fitted to 8 by 4, from row 2 to row 5.
        assert_eq!(at(0, 0), [0, 0, 0]);
        assert_eq!(at(0, 2), [10, 20, 30]);
        assert_eq!(at(7, 5), [10, 20, 30]);
        assert_eq!(at(7, 6), [0, 0, 0]);
        // A source that is too short gives a black picture, not a panic.
        compose(&src[..5], sw, sh, &mut dst, 8, 8, &mut scratch);
        assert!(dst.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]));
    }
}
