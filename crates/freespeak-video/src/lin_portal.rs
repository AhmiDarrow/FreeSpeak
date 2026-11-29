//! Linux on Wayland: the desktop's ScreenCast portal (`org.freedesktop.portal.ScreenCast`),
//! the only way a Wayland program may see the screen. The portal shows the desktop's own
//! dialog for picking a screen or a window, then hands over a PipeWire stream of it, with
//! the pointer drawn in where the desktop can do that. The person ends the share there too
//! (the desktop's sharing indicator); the stream then ends.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::pin::Pin;

use zbus::{OwnedObjectPath, OwnedVariant as OwnedValue, Variant as Value};

use crate::{Result, VideoError};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";

/// Source kinds (`AvailableSourceTypes`) and pointer modes (`AvailableCursorModes`).
const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
const CURSOR_EMBEDDED: u32 = 2;

/// What the person picks in the desktop's dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A screen or a window, whichever they choose.
    Either,
    Screen,
    Window,
}

/// True when this process runs in a Wayland session, where only the portal may capture.
pub fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t.eq_ignore_ascii_case("wayland"))
}

/// The desktop's screen-sharing portal is missing or would not answer (`e`): what to install.
fn derr(e: impl std::fmt::Display) -> VideoError {
    VideoError(remedy_ui_media_playback::deps::pipewire_portal(&format!("it did not answer ({e})")).to_string())
}

/// An open portal session and the PipeWire stream it granted. Dropping it closes the
/// session, which ends the stream and the desktop's sharing indicator.
pub struct Session {
    conn: zbus::Connection,
    handle: OwnedObjectPath,
    /// The PipeWire connection the portal opened for this session.
    pub fd: OwnedFd,
    /// The stream's PipeWire node.
    pub node: u32,
}

impl Drop for Session {
    fn drop(&mut self) {
        let (conn, handle) = (self.conn.clone(), self.handle.clone());
        let _ = zbus::block_on(async move {
            let s = zbus::Proxy::new(&conn, DEST, handle.as_str(), "org.freedesktop.portal.Session").await?;
            s.call::<_, _, ()>("Close", &()).await
        });
    }
}

/// True when the desktop has a ScreenCast portal that can share `pick`.
pub fn available(pick: Pick) -> bool {
    zbus::block_on(async {
        let conn = zbus::Connection::session().await?;
        let p = zbus::Proxy::new(&conn, DEST, PATH, SCREENCAST).await?;
        let types: u32 = p.get_property("AvailableSourceTypes").await?;
        Ok::<_, zbus::Error>(types & wanted(pick) != 0)
    })
    .unwrap_or(false)
}

fn wanted(pick: Pick) -> u32 {
    match pick {
        Pick::Either => MONITOR | WINDOW,
        Pick::Screen => MONITOR,
        Pick::Window => WINDOW,
    }
}

/// A fresh request token (`handle_token`) for this process.
fn token(n: &mut u32) -> String {
    *n += 1;
    format!("freespeak{}_{}", std::process::id(), n)
}

/// Calls `method` with `args` (whose options carry `token`) on the ScreenCast portal and
/// waits for its answer, the request's `Response` signal. Cancelling in the desktop's dialog
/// is an error that says so.
async fn request<B>(
    conn: &zbus::Connection,
    portal: &zbus::Proxy<'_>,
    method: &str,
    token: &str,
    args: &B,
) -> Result<HashMap<String, OwnedValue>>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let sender = conn.unique_name().map(|u| u.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let handle = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    // Listen before asking, so the answer cannot be missed.
    let req = zbus::Proxy::new(conn, DEST, handle.as_str(), "org.freedesktop.portal.Request").await.map_err(derr)?;
    let mut responses = req.receive_signal("Response").await.map_err(derr)?;
    let _: OwnedObjectPath = portal.call(method, args).await.map_err(derr)?;
    let msg = std::future::poll_fn(|cx| futures_core::Stream::poll_next(Pin::new(&mut responses), cx))
        .await
        .ok_or_else(|| derr("no answer"))?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = msg.body().deserialize().map_err(derr)?;
    match code {
        0 => Ok(results),
        1 => Err(VideoError("you cancelled choosing what to share".into())),
        _ => Err(VideoError(format!("the desktop refused to share the screen ({method})"))),
    }
}

/// Opens a session: the desktop asks the person what to share (`pick`), with the pointer
/// drawn into the picture where the desktop offers that.
pub fn open(pick: Pick) -> Result<Session> {
    zbus::block_on(async move {
        let conn = zbus::Connection::session().await.map_err(derr)?;
        let portal = zbus::Proxy::new(&conn, DEST, PATH, SCREENCAST).await.map_err(derr)?;
        let types: u32 = portal.get_property("AvailableSourceTypes").await.map_err(derr)?;
        let types = types & wanted(pick);
        if types == 0 {
            // The portal answers but offers nothing to share: its desktop backend lacks screen
            // sharing (a backend without ScreenCast, such as the GTK one alone).
            let why = match pick {
                Pick::Window => "it cannot share a single window on this desktop",
                _ => "it offers no screen sharing on this desktop",
            };
            return Err(VideoError(remedy_ui_media_playback::deps::pipewire_portal(why).to_string()));
        }
        let cursors: u32 = portal.get_property("AvailableCursorModes").await.unwrap_or(0);
        let mut n = 0;
        let session_token = token(&mut n);
        let t = token(&mut n);
        let mut o: HashMap<&str, Value<'_>> = HashMap::new();
        o.insert("handle_token", Value::from(t.as_str()));
        o.insert("session_handle_token", Value::from(session_token.as_str()));
        let created = request(&conn, &portal, "CreateSession", &t, &(o,)).await?;
        let session: String = created
            .get("session_handle")
            .and_then(|v| String::try_from(v.clone()).ok())
            .ok_or_else(|| derr("no session"))?;
        let session = OwnedObjectPath::try_from(session).map_err(derr)?;
        let t = token(&mut n);
        let mut o: HashMap<&str, Value<'_>> = HashMap::new();
        o.insert("handle_token", Value::from(t.as_str()));
        o.insert("types", Value::from(types));
        o.insert("multiple", Value::from(false));
        if cursors & CURSOR_EMBEDDED != 0 {
            o.insert("cursor_mode", Value::from(CURSOR_EMBEDDED));
        }
        request(&conn, &portal, "SelectSources", &t, &(&session, o)).await?;
        let t = token(&mut n);
        let mut o: HashMap<&str, Value<'_>> = HashMap::new();
        o.insert("handle_token", Value::from(t.as_str()));
        let started = request(&conn, &portal, "Start", &t, &(&session, "", o)).await?;
        let streams: Vec<(u32, HashMap<String, OwnedValue>)> = started
            .get("streams")
            .and_then(|v| Vec::try_from(v.clone()).ok())
            .ok_or_else(|| VideoError("the desktop granted nothing to share".into()))?;
        let (node, _props) =
            streams.into_iter().next().ok_or_else(|| VideoError("the desktop granted nothing to share".into()))?;
        let opts: HashMap<&str, Value<'_>> = HashMap::new();
        let fd: zbus::OwnedFd = portal.call("OpenPipeWireRemote", &(&session, opts)).await.map_err(derr)?;
        Ok(Session { conn, handle: session, fd: fd.into(), node })
    })
}
