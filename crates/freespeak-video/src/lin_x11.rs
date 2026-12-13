//! Linux on X11: the displays (RandR monitors, grouped by the graphics card's RandR
//! provider), the windows a person would recognise (the window manager's client list), and
//! capturing either. A display is read through MIT-SHM (plain GetImage where the server has
//! no shared memory, as over a remote connection); a window through Composite, so its own
//! picture is sent and never what covers it. The pointer, from XFixes, is drawn in.

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, Drawable, EventMask, ImageFormat, MapState, Window,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use crate::pointer::{draw_pointer, Pointer, COLOR};
use crate::window::{compose, listable, place, WindowFacts};
use crate::{fit, Display, Gpu, Result, VideoError, WindowInfo};

fn xerr(e: impl std::fmt::Display) -> VideoError {
    VideoError(format!("the X server did not answer: {e}"))
}

/// True when this process can reach an X server.
pub fn available() -> bool {
    std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty())
}

fn connect() -> Result<(RustConnection, Window)> {
    let (conn, screen) = x11rb::connect(None).map_err(xerr)?;
    let root = conn.setup().roots.get(screen).map(|s| s.root).ok_or_else(|| xerr("no such screen"))?;
    Ok((conn, root))
}

fn atom(conn: &RustConnection, name: &str) -> Result<Atom> {
    Ok(conn.intern_atom(false, name.as_bytes()).map_err(xerr)?.reply().map_err(xerr)?.atom)
}

fn atom_name(conn: &RustConnection, a: Atom) -> String {
    conn.get_atom_name(a)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| String::from_utf8_lossy(&r.name).into_owned())
        .unwrap_or_default()
}

/// The PCI vendor a RandR provider's driver name points to (0 when it does not say).
fn vendor_of(provider: &str) -> u32 {
    let p = provider.to_ascii_lowercase();
    if p.contains("nvidia") || p.contains("nouveau") {
        0x10de
    } else if p.contains("amd") || p.contains("radeon") || p.contains("ati") {
        0x1002
    } else if p.contains("intel") || p.contains("i915") {
        0x8086
    } else {
        0
    }
}

/// The displays, under the graphics card (RandR provider) that drives each. A server with
/// no providers or monitors (Xvfb, an old server) shows its whole screen as one display.
pub fn list_gpus() -> Result<Vec<Gpu>> {
    let (conn, root) = connect()?;
    let screen = conn.setup().roots.iter().find(|s| s.root == root).cloned();
    let has_randr = conn.extension_information("RANDR").map_err(xerr)?.is_some();
    let monitors = if has_randr {
        conn.randr_get_monitors(root, true).ok().and_then(|c| c.reply().ok()).map(|r| r.monitors).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut gpus: Vec<(Vec<u32>, Gpu)> = Vec::new();
    if has_randr {
        let providers = conn.randr_get_providers(root).ok().and_then(|c| c.reply().ok()).map(|r| r.providers);
        for p in providers.unwrap_or_default() {
            let Some(info) = conn.randr_get_provider_info(p, 0).ok().and_then(|c| c.reply().ok()) else { continue };
            let name = String::from_utf8_lossy(&info.name).into_owned();
            let gpu = Gpu { vendor_id: vendor_of(&name), name, luid: i64::from(p), dedicated_memory_mb: 0, displays: Vec::new() };
            gpus.push((info.outputs, gpu));
        }
    }
    let mut loose = Vec::new();
    for m in monitors {
        let name = atom_name(&conn, m.name);
        let d = Display { name, width: u32::from(m.width), height: u32::from(m.height), x: i32::from(m.x), y: i32::from(m.y) };
        match gpus.iter_mut().find(|(outs, _)| m.outputs.iter().any(|o| outs.contains(o))) {
            Some((_, g)) => g.displays.push(d),
            None => loose.push(d),
        }
    }
    let mut out: Vec<Gpu> = gpus.into_iter().map(|(_, g)| g).collect();
    if out.iter().all(|g| g.displays.is_empty()) && loose.is_empty() {
        if let Some(s) = screen {
            loose.push(Display {
                name: "screen".into(),
                width: u32::from(s.width_in_pixels),
                height: u32::from(s.height_in_pixels),
                x: 0,
                y: 0,
            });
        }
    }
    if !loose.is_empty() {
        match out.first_mut() {
            Some(g) => g.displays.extend(loose),
            // No RandR provider says which card drives them (Xvfb, an older server): the
            // displays are listed under the X display itself, named as people set it (":0").
            None => {
                let name = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()).map_or_else(|| "X display".to_owned(), |d| format!("X display {d}"));
                out.push(Gpu { name, luid: 0, vendor_id: 0, dedicated_memory_mb: 0, displays: loose })
            }
        }
    }
    Ok(out)
}

/// The atoms the window list reads.
struct Atoms {
    client_list: Atom,
    net_wm_name: Atom,
    utf8: Atom,
    pid: Atom,
    state: Atom,
    hidden: Atom,
    skip_taskbar: Atom,
    window_type: Atom,
    tool_types: Vec<Atom>,
    transient_for: Atom,
}

impl Atoms {
    fn new(conn: &RustConnection) -> Result<Atoms> {
        let tool_types = [
            "_NET_WM_WINDOW_TYPE_DESKTOP",
            "_NET_WM_WINDOW_TYPE_DOCK",
            "_NET_WM_WINDOW_TYPE_TOOLBAR",
            "_NET_WM_WINDOW_TYPE_MENU",
            "_NET_WM_WINDOW_TYPE_UTILITY",
            "_NET_WM_WINDOW_TYPE_SPLASH",
            "_NET_WM_WINDOW_TYPE_DROPDOWN_MENU",
            "_NET_WM_WINDOW_TYPE_POPUP_MENU",
            "_NET_WM_WINDOW_TYPE_TOOLTIP",
            "_NET_WM_WINDOW_TYPE_NOTIFICATION",
        ]
        .iter()
        .map(|n| atom(conn, n))
        .collect::<Result<Vec<_>>>()?;
        Ok(Atoms {
            client_list: atom(conn, "_NET_CLIENT_LIST_STACKING")?,
            net_wm_name: atom(conn, "_NET_WM_NAME")?,
            utf8: atom(conn, "UTF8_STRING")?,
            pid: atom(conn, "_NET_WM_PID")?,
            state: atom(conn, "_NET_WM_STATE")?,
            hidden: atom(conn, "_NET_WM_STATE_HIDDEN")?,
            skip_taskbar: atom(conn, "_NET_WM_STATE_SKIP_TASKBAR")?,
            window_type: atom(conn, "_NET_WM_WINDOW_TYPE")?,
            tool_types,
            transient_for: AtomEnum::WM_TRANSIENT_FOR.into(),
        })
    }
}

fn prop32(conn: &RustConnection, w: Window, prop: Atom, ty: impl Into<Atom>) -> Vec<u32> {
    conn.get_property(false, w, prop, ty, 0, 4096)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(Iterator::collect))
        .unwrap_or_default()
}

fn prop_text(conn: &RustConnection, w: Window, prop: Atom, ty: impl Into<Atom>) -> Option<String> {
    let r = conn.get_property(false, w, prop, ty, 0, 4096).ok()?.reply().ok()?;
    (!r.value.is_empty()).then(|| String::from_utf8_lossy(&r.value).into_owned())
}

/// The program behind a window: its process name, else its WM_CLASS class.
fn program(conn: &RustConnection, w: Window, pid: u32) -> String {
    let comm = (pid != 0)
        .then(|| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok())
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    comm.or_else(|| {
        let class = prop_text(conn, w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING)?;
        class.split('\0').rfind(|s| !s.is_empty()).map(str::to_string)
    })
    .unwrap_or_default()
}

/// The windows that can be shared, most recently used first (the window manager's
/// stacking order, top first), leaving out FreeSpeak's own.
pub fn list_windows() -> Vec<WindowInfo> {
    let Ok((conn, root)) = connect() else { return Vec::new() };
    let Ok(a) = Atoms::new(&conn) else { return Vec::new() };
    let mut clients = prop32(&conn, root, a.client_list, AtomEnum::WINDOW);
    if clients.is_empty() {
        if let Ok(list) = atom(&conn, "_NET_CLIENT_LIST") {
            clients = prop32(&conn, root, list, AtomEnum::WINDOW);
        }
    }
    let own = std::process::id();
    let mut out = Vec::new();
    for &w in clients.iter().rev() {
        let Some(geo) = conn.get_geometry(w).ok().and_then(|c| c.reply().ok()) else { continue };
        let title = prop_text(&conn, w, a.net_wm_name, a.utf8)
            .or_else(|| prop_text(&conn, w, AtomEnum::WM_NAME.into(), AtomEnum::STRING))
            .unwrap_or_default();
        let pid = prop32(&conn, w, a.pid, AtomEnum::CARDINAL).first().copied().unwrap_or(0);
        let state = prop32(&conn, w, a.state, AtomEnum::ATOM);
        let types = prop32(&conn, w, a.window_type, AtomEnum::ATOM);
        let mapped = conn
            .get_window_attributes(w)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| r.map_state == MapState::VIEWABLE);
        let minimized = state.contains(&a.hidden) || !mapped;
        let facts = WindowFacts {
            title: title.clone(),
            process_id: pid,
            visible: true,
            cloaked: state.contains(&a.skip_taskbar),
            tool: types.iter().any(|t| a.tool_types.contains(t)),
            owned: !prop32(&conn, w, a.transient_for, AtomEnum::WINDOW).is_empty(),
            app_window: false,
            width: u32::from(geo.width),
            height: u32::from(geo.height),
            minimized,
        };
        if !listable(&facts, own) {
            continue;
        }
        out.push(WindowInfo {
            id: u64::from(w),
            title,
            app: program(&conn, w, pid),
            width: facts.width,
            height: facts.height,
            minimized,
        });
    }
    out
}

/// True where one window can be shared: an X server with Composite.
pub fn window_sharing_supported() -> bool {
    connect().is_ok_and(|(c, _)| c.extension_information("Composite").ok().flatten().is_some())
}

/// How pixels are read: a shared-memory segment the server writes into, or plain GetImage.
enum Grab {
    Shm { seg: u32, map: memmap2::MmapMut, size: usize },
    Plain,
}

impl Grab {
    fn new(conn: &RustConnection, size: usize) -> Grab {
        let shm_ok = conn
            .extension_information("MIT-SHM")
            .ok()
            .flatten()
            .is_some()
            && conn.shm_query_version().ok().and_then(|c| c.reply().ok()).is_some_and(|v| (v.major_version, v.minor_version) >= (1, 2));
        if !shm_ok || size == 0 {
            return Grab::Plain;
        }
        let Ok(seg) = conn.generate_id() else { return Grab::Plain };
        let Ok(len) = u32::try_from(size) else { return Grab::Plain };
        let reply = conn.shm_create_segment(seg, len, false).ok().and_then(|c| c.reply().ok());
        let Some(reply) = reply else { return Grab::Plain };
        let file = std::fs::File::from(reply.shm_fd);
        // SAFETY: the segment is this process's and the server's alone; the server writes it
        // only while a ShmGetImage this thread waits for is running, never during a read.
        match unsafe { memmap2::MmapOptions::new().len(size).map_mut(&file) } {
            Ok(map) => Grab::Shm { seg, map, size },
            Err(_) => {
                let _ = conn.shm_detach(seg);
                Grab::Plain
            }
        }
    }

    /// Reads the `(x, y, w, h)` rectangle of `d` into `out` (blue-green-red, alpha 255).
    fn read(&mut self, conn: &RustConnection, d: Drawable, (x, y, w, h): (i16, i16, u16, u16), out: &mut Vec<u8>) -> Result<()> {
        let need = usize::from(w) * usize::from(h) * 4;
        match self {
            Grab::Shm { seg, map, size } if need <= *size => {
                conn.shm_get_image(d, x, y, w, h, !0, ImageFormat::Z_PIXMAP.into(), *seg, 0)
                    .map_err(xerr)?
                    .reply()
                    .map_err(xerr)?;
                out.clear();
                out.extend_from_slice(map.get(..need).ok_or_else(|| xerr("short shared memory"))?);
            }
            _ => {
                let r = conn.get_image(ImageFormat::Z_PIXMAP, d, x, y, w, h, !0).map_err(xerr)?.reply().map_err(xerr)?;
                if r.data.len() < need {
                    return Err(VideoError("the X server sends pixels in a format FreeSpeak cannot share (not 32 bits a pixel)".into()));
                }
                out.clear();
                out.extend_from_slice(r.data.get(..need).unwrap_or_default());
            }
        }
        for px in out.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok(())
    }

    fn release(&mut self, conn: &RustConnection) {
        if let Grab::Shm { seg, .. } = self {
            let _ = conn.shm_detach(*seg);
            let _ = conn.flush();
        }
        *self = Grab::Plain;
    }
}

/// The pointer's shape and where its hot spot is, in root coordinates.
fn pointer(conn: &RustConnection, has_xfixes: bool) -> Option<(Pointer, i32, i32)> {
    if !has_xfixes {
        return None;
    }
    let c = conn.xfixes_get_cursor_image().ok()?.reply().ok()?;
    let (w, h) = (usize::from(c.width), usize::from(c.height));
    let mut data = Vec::with_capacity(w * h * 4);
    for argb in c.cursor_image.iter().take(w * h) {
        let [b, g, r, a] = argb.to_le_bytes();
        // XFixes gives premultiplied colour; the drawing blends straight colour.
        let un = |c: u8| if a == 0 { 0 } else { ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 };
        data.extend_from_slice(&[un(b), un(g), un(r), a]);
    }
    let p = Pointer { kind: COLOR, width: w, height: h, pitch: w * 4, data };
    Some((p, i32::from(c.x) - i32::from(c.xhot), i32::from(c.y) - i32::from(c.yhot)))
}

fn has_xfixes(conn: &RustConnection) -> bool {
    conn.extension_information("XFIXES").ok().flatten().is_some()
        && conn.xfixes_query_version(4, 0).ok().and_then(|c| c.reply().ok()).is_some()
}

/// One display, captured whole.
pub struct ScreenCapture {
    conn: RustConnection,
    root: Window,
    rect: (i16, i16, u16, u16),
    grab: Grab,
    xfixes: bool,
    next: Vec<u8>,
    last: Vec<u8>,
    /// The display's RandR name, to find it again when its size or place changes.
    name: String,
    checked: std::time::Instant,
}

/// How often a shared display's size and place are looked up again.
const RECHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// Where a display is on the X screen, as X11 addresses it.
fn display_rect(d: &Display) -> Result<(i16, i16, u16, u16)> {
    let to16 = |v: i32| i16::try_from(v).map_err(|_| VideoError("the display is outside what X11 can address".into()));
    let w = u16::try_from(d.width).map_err(|_| VideoError("the display is too large".into()))?;
    let h = u16::try_from(d.height).map_err(|_| VideoError("the display is too large".into()))?;
    Ok((to16(d.x)?, to16(d.y)?, w, h))
}

impl ScreenCapture {
    /// The display named `display` (its RandR monitor name), or the first one.
    pub fn open(display: Option<&str>) -> Result<Self> {
        let all: Vec<Display> = list_gpus()?.into_iter().flat_map(|g| g.displays).collect();
        let d = match display {
            Some(name) => all.into_iter().find(|d| d.name == name).ok_or_else(|| VideoError(format!("there is no display called {name}")))?,
            None => all.into_iter().next().ok_or_else(|| VideoError("no display was found to share".into()))?,
        };
        let (conn, root) = connect()?;
        let rect = display_rect(&d)?;
        let grab = Grab::new(&conn, usize::from(rect.2) * usize::from(rect.3) * 4);
        let xfixes = has_xfixes(&conn);
        let checked = std::time::Instant::now();
        Ok(ScreenCapture { conn, root, rect, grab, xfixes, next: Vec::new(), last: Vec::new(), name: d.name, checked })
    }

    /// Looks the display up again. True when its size changed: the share then starts over
    /// at the new size (a display that moved is just read from its new place).
    fn resized(&mut self) -> bool {
        self.checked = std::time::Instant::now();
        let Ok(gpus) = list_gpus() else { return false };
        let Some(d) = gpus.into_iter().flat_map(|g| g.displays).find(|d| d.name == self.name) else { return false };
        let Ok(rect) = display_rect(&d) else { return false };
        if rect == self.rect {
            return false;
        }
        let new_size = (rect.2, rect.3) != (self.rect.2, self.rect.3);
        self.rect = rect;
        if new_size {
            self.grab.release(&self.conn);
            self.grab = Grab::new(&self.conn, usize::from(rect.2) * usize::from(rect.3) * 4);
            self.last.clear();
        }
        new_size
    }

    pub fn width(&self) -> u32 {
        u32::from(self.rect.2)
    }

    pub fn height(&self) -> u32 {
        u32::from(self.rect.3)
    }

    pub fn last(&self) -> &[u8] {
        &self.last
    }

    /// Reads the display. True when the picture differs from the last one.
    pub fn frame(&mut self) -> Result<bool> {
        // A new resolution or a turned monitor: the caller sees the new size and starts over.
        if self.checked.elapsed() >= RECHECK_EVERY && self.resized() {
            return Ok(false);
        }
        let (x, y, w, h) = self.rect;
        if let Err(e) = self.grab.read(&self.conn, self.root, (x, y, w, h), &mut self.next) {
            // A display made smaller since the last look no longer holds the old rectangle.
            return if self.resized() { Ok(false) } else { Err(e) };
        }
        let (x, y, w, h) = self.rect;
        if let Some((p, px, py)) = pointer(&self.conn, self.xfixes) {
            draw_pointer(&mut self.next, usize::from(w), usize::from(h), &p, px - i32::from(x), py - i32::from(y));
        }
        let fresh = self.next != self.last;
        std::mem::swap(&mut self.next, &mut self.last);
        Ok(fresh)
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.grab.release(&self.conn);
    }
}

/// One window, fitted into the picture size it had when the share started.
pub struct WindowCapture {
    conn: RustConnection,
    root: Window,
    win: Window,
    pixmap: Option<u32>,
    size: (u16, u16),
    picture: (u32, u32),
    grab: Grab,
    xfixes: bool,
    paused: bool,
    hidden_atoms: Option<(Atom, Atom)>,
    raw: Vec<u8>,
    scratch: Vec<u8>,
    next: Vec<u8>,
    last: Vec<u8>,
}

impl WindowCapture {
    /// The window `id` (from [`list_windows`]); the picture is its size scaled to `max_height`.
    pub fn open(id: u64, max_height: u32) -> Result<Self> {
        let (conn, root) = connect()?;
        let win = Window::try_from(id).map_err(|_| VideoError("that window has closed".into()))?;
        if conn.extension_information("Composite").map_err(xerr)?.is_none() {
            return Err(VideoError(remedy_ui_media_playback::deps::x_extension("Composite", "sharing one window").to_string()));
        }
        conn.composite_query_version(0, 4).map_err(xerr)?.reply().map_err(xerr)?;
        let geo = conn
            .get_geometry(win)
            .map_err(xerr)?
            .reply()
            .map_err(|_| VideoError("that window has closed".into()))?;
        conn.composite_redirect_window(win, Redirect::AUTOMATIC).map_err(xerr)?;
        let events = EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE;
        conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().event_mask(events)).map_err(xerr)?;
        let picture = fit(u32::from(geo.width), u32::from(geo.height), max_height);
        let hidden_atoms = match (atom(&conn, "_NET_WM_STATE"), atom(&conn, "_NET_WM_STATE_HIDDEN")) {
            (Ok(s), Ok(h)) => Some((s, h)),
            _ => None,
        };
        let grab = Grab::new(&conn, usize::from(geo.width) * usize::from(geo.height) * 4);
        let xfixes = has_xfixes(&conn);
        let mut c = WindowCapture {
            conn,
            root,
            win,
            pixmap: None,
            size: (geo.width, geo.height),
            picture,
            grab,
            xfixes,
            paused: false,
            hidden_atoms,
            raw: Vec::new(),
            scratch: Vec::new(),
            next: Vec::new(),
            last: Vec::new(),
        };
        c.paused = c.minimized();
        c.name_pixmap()?;
        Ok(c)
    }

    pub fn width(&self) -> u32 {
        self.picture.0
    }

    pub fn height(&self) -> u32 {
        self.picture.1
    }

    pub fn last(&self) -> &[u8] {
        &self.last
    }

    /// True while the window is minimized; the last picture stands.
    pub fn paused(&self) -> bool {
        self.paused
    }

    fn minimized(&self) -> bool {
        let mapped = self
            .conn
            .get_window_attributes(self.win)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| r.map_state == MapState::VIEWABLE);
        let hidden = self
            .hidden_atoms
            .is_some_and(|(state, hidden)| prop32(&self.conn, self.win, state, AtomEnum::ATOM).contains(&hidden));
        !mapped || hidden
    }

    /// A new name for the window's off-screen picture, after it was mapped or resized.
    fn name_pixmap(&mut self) -> Result<()> {
        if let Some(p) = self.pixmap.take() {
            let _ = self.conn.free_pixmap(p);
        }
        if self.paused {
            return Ok(());
        }
        let p = self.conn.generate_id().map_err(xerr)?;
        self.conn.composite_name_window_pixmap(self.win, p).map_err(xerr)?;
        // A round trip, so a pixmap the server refused shows up here and not on first use.
        self.conn.get_input_focus().map_err(xerr)?.reply().map_err(xerr)?;
        self.pixmap = Some(p);
        let need = usize::from(self.size.0) * usize::from(self.size.1) * 4;
        if matches!(self.grab, Grab::Shm { size, .. } if size < need) {
            self.grab.release(&self.conn);
            self.grab = Grab::new(&self.conn, need);
        }
        Ok(())
    }

    /// Reads the window. True when the picture changed. A closed window is an error.
    pub fn frame(&mut self) -> Result<bool> {
        let (mut renamed, mut restate) = (false, false);
        while let Some(ev) = self.conn.poll_for_event().map_err(xerr)? {
            match ev {
                Event::DestroyNotify(e) if e.window == self.win => {
                    return Err(VideoError("the shared window was closed".into()));
                }
                Event::ConfigureNotify(e) if e.window == self.win => {
                    if (e.width, e.height) != self.size {
                        self.size = (e.width, e.height);
                        renamed = true;
                    }
                }
                Event::UnmapNotify(e) if e.window == self.win => renamed = true,
                Event::MapNotify(e) if e.window == self.win => renamed = true,
                // Only the window's state (minimized or not) matters here; apps
                // change their title and other properties on almost every key.
                Event::PropertyNotify(e) if e.window == self.win && self.hidden_atoms.is_some_and(|(state, _)| e.atom == state) => restate = true,
                _ => {}
            }
        }
        if renamed {
            self.paused = self.minimized();
            self.name_pixmap()?;
        } else if restate {
            let paused = self.minimized();
            if paused != self.paused {
                self.paused = paused;
                self.name_pixmap()?;
            }
        }
        let Some(pixmap) = self.pixmap.filter(|_| !self.paused) else { return Ok(false) };
        let (w, h) = self.size;
        if w == 0 || h == 0 {
            return Ok(false);
        }
        if let Err(e) = self.grab.read(&self.conn, pixmap, (0, 0, w, h), &mut self.raw) {
            // A window that went away between events reports itself here.
            if self.conn.get_geometry(self.win).ok().and_then(|c| c.reply().ok()).is_none() {
                return Err(VideoError("the shared window was closed".into()));
            }
            return Err(e);
        }
        let (cw, ch) = self.picture;
        compose(&self.raw, u32::from(w), u32::from(h), &mut self.next, cw, ch, &mut self.scratch);
        if let Some((p, px, py)) = pointer(&self.conn, self.xfixes) {
            let origin = self
                .conn
                .translate_coordinates(self.win, self.root, 0, 0)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| (i32::from(r.dst_x), i32::from(r.dst_y)));
            if let Some((ox, oy)) = origin {
                let (x, y, fw, fh) = place(u32::from(w), u32::from(h), cw, ch);
                // Where the pointer is on the window, scaled as the window is; drawing cuts
                // off whatever falls outside the picture.
                let scale = |v: i32, to: u32, from: u16| (i64::from(v) * i64::from(to) / i64::from(from.max(1))) as i32;
                let (lx, ly) = (px - ox, py - oy);
                let inside = (-(p.width as i32)..i32::from(w)).contains(&lx) && (-(p.height as i32)..i32::from(h)).contains(&ly);
                if inside {
                    let dx = scale(lx, fw, w) + x as i32;
                    let dy = scale(ly, fh, h) + y as i32;
                    draw_pointer(&mut self.next, cw as usize, ch as usize, &p, dx, dy);
                }
            }
        }
        let fresh = self.next != self.last;
        std::mem::swap(&mut self.next, &mut self.last);
        Ok(fresh)
    }
}

impl Drop for WindowCapture {
    fn drop(&mut self) {
        if let Some(p) = self.pixmap.take() {
            let _ = self.conn.free_pixmap(p);
        }
        let _ = self.conn.composite_unredirect_window(self.win, Redirect::AUTOMATIC);
        self.grab.release(&self.conn);
    }
}
