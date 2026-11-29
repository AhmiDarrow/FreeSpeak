//! Linux on Wayland: the desktop's ScreenCast portal (`org.freedesktop.portal.ScreenCast`),
//! the only way a Wayland program may see the screen. The portal shows the desktop's own
//! dialog for picking a screen or a window, then hands over a PipeWire stream of it, with
//! the pointer drawn in where the desktop can do that. The person ends the share there too
//! (the desktop's sharing indicator); the stream then ends.

use std::collections::HashMap;
use std::future::Future;
use std::os::fd::OwnedFd;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use zbus::{OwnedObjectPath, OwnedVariant as OwnedValue, Variant as Value};

use crate::{Result, VideoError};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);
// Start includes the time the user spends in the desktop picker.
const PICKER_TIMEOUT: Duration = Duration::from_secs(120);
const STOP_POLL: Duration = Duration::from_millis(50);

/// Source kinds (`AvailableSourceTypes`) and pointer modes (`AvailableCursorModes`).
const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
const CURSOR_EMBEDDED: u32 = 2;

/// What the person picks in the desktop's dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A screen or a window, whichever they choose.
    Either,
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
            close_session(&conn, &handle).await;
        });
    }
}

async fn connect(stop: &AtomicBool) -> Result<zbus::Connection> {
    let connection = zbus::connection::Builder::session().method_timeout(CALL_TIMEOUT).build();
    wait(connection, "connecting to the portal", CALL_TIMEOUT, stop).await?.map_err(derr)
}

async fn close_session(conn: &zbus::Connection, handle: &OwnedObjectPath) {
    if let Ok(proxy) = zbus::Proxy::new(conn, DEST, handle.as_str(), "org.freedesktop.portal.Session").await {
        let _ = proxy.call_noreply("Close", &()).await;
    }
}

/// Which source types the desktop portal can share, in monitor and window order.
pub fn offered_sources() -> (bool, bool) {
    zbus::block_on(async {
        let stop = AtomicBool::new(false);
        let conn = connect(&stop).await?;
        let p = zbus::Proxy::new(&conn, DEST, PATH, SCREENCAST).await.map_err(derr)?;
        let types: u32 = property(&p, "AvailableSourceTypes", &stop).await?;
        Ok::<_, VideoError>((types & MONITOR != 0, types & WINDOW != 0))
    })
    .unwrap_or((false, false))
}

fn wanted(pick: Pick) -> u32 {
    match pick {
        Pick::Either => MONITOR | WINDOW,
        Pick::Window => WINDOW,
    }
}

async fn property(portal: &zbus::Proxy<'_>, name: &str, stop: &AtomicBool) -> Result<u32> {
    wait(portal.get_property(name), name, CALL_TIMEOUT, stop).await?.map_err(derr)
}

/// A fresh request token (`handle_token`) for this process.
fn token(n: &mut u32) -> String {
    *n += 1;
    format!("freespeak{}_{}", std::process::id(), n)
}

/// Polls the stop flag while a portal call is pending, including the desktop picker.
async fn wait<F: Future>(future: F, method: &str, timeout: Duration, stop: &AtomicBool) -> Result<F::Output> {
    let runtime = zruntime::SharedRuntime::current().map_err(derr)?;
    let deadline = Instant::now() + timeout;
    let mut future = std::pin::pin!(future);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(VideoError(crate::STOPPED_FROM_DESKTOP.into()));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(VideoError(format!("screen sharing timed out waiting for the desktop ({method})")));
        }
        if let Ok(value) = runtime.timeout(remaining.min(STOP_POLL), future.as_mut()).await {
            return Ok(value);
        }
    }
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
    stop: &AtomicBool,
) -> Result<HashMap<String, OwnedValue>>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let sender = conn.unique_name().map(|u| u.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let handle = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    // Listen before asking, so the answer cannot be missed.
    let req = zbus::Proxy::new(conn, DEST, handle.as_str(), "org.freedesktop.portal.Request").await.map_err(derr)?;
    let mut responses = wait(req.receive_signal("Response"), method, CALL_TIMEOUT, stop).await?.map_err(derr)?;
    let result = async {
        let actual: OwnedObjectPath = portal.call(method, args).await.map_err(|e| derr(format!("{method}: {e}")))?;
        if actual.as_str() != handle {
            let actual = zbus::Proxy::new(conn, DEST, actual.as_str(), "org.freedesktop.portal.Request").await.map_err(derr)?;
            let _ = actual.call_noreply("Close", &()).await;
            return Err(derr(format!("{method}: unexpected request handle")));
        }
        std::future::poll_fn(|cx| futures_core::Stream::poll_next(Pin::new(&mut responses), cx))
            .await
            .ok_or_else(|| derr(format!("{method}: no response")))
    };
    let timeout = if method == "Start" { PICKER_TIMEOUT } else { RESPONSE_TIMEOUT };
    let msg = match wait(result, method, timeout, stop).await {
        Ok(result) => result?,
        Err(error) => {
            let _ = req.call_noreply("Close", &()).await;
            return Err(error);
        }
    };
    let (code, results): (u32, HashMap<String, OwnedValue>) = msg.body().deserialize().map_err(derr)?;
    match code {
        0 => Ok(results),
        1 => Err(VideoError("you cancelled choosing what to share".into())),
        _ => Err(VideoError(format!("the desktop refused to share the screen ({method})"))),
    }
}

/// Opens a session: the desktop asks the person what to share (`pick`), with the pointer
/// drawn into the picture where the desktop offers that.
pub fn open(pick: Pick, stop: &AtomicBool) -> Result<Session> {
    zbus::block_on(async move {
        let conn = connect(stop).await?;
        let portal = zbus::Proxy::new(&conn, DEST, PATH, SCREENCAST).await.map_err(derr)?;
        let types = property(&portal, "AvailableSourceTypes", stop).await?;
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
        let cursors = property(&portal, "AvailableCursorModes", stop).await.unwrap_or(0);
        let mut n = 0;
        let session_token = token(&mut n);
        let t = token(&mut n);
        let mut o: HashMap<&str, Value<'_>> = HashMap::new();
        o.insert("handle_token", Value::from(t.as_str()));
        o.insert("session_handle_token", Value::from(session_token.as_str()));
        let created = request(&conn, &portal, "CreateSession", &t, &(o,), stop).await?;
        let session: String = created
            .get("session_handle")
            .and_then(|v| String::try_from(v.clone()).ok())
            .ok_or_else(|| derr("no session"))?;
        let session = OwnedObjectPath::try_from(session).map_err(derr)?;
        let result = start(&conn, &portal, &session, &mut n, (types, cursors), stop).await;
        match result {
            Ok((node, fd)) => Ok(Session { conn, handle: session, fd, node }),
            Err(error) => {
                close_session(&conn, &session).await;
                Err(error)
            }
        }
    })
}

async fn start(
    conn: &zbus::Connection,
    portal: &zbus::Proxy<'_>,
    session: &OwnedObjectPath,
    n: &mut u32,
    (types, cursors): (u32, u32),
    stop: &AtomicBool,
) -> Result<(u32, OwnedFd)> {
    let t = token(n);
    let mut o: HashMap<&str, Value<'_>> = HashMap::new();
    o.insert("handle_token", Value::from(t.as_str()));
    o.insert("types", Value::from(types));
    o.insert("multiple", Value::from(false));
    if cursors & CURSOR_EMBEDDED != 0 {
        o.insert("cursor_mode", Value::from(CURSOR_EMBEDDED));
    }
    request(conn, portal, "SelectSources", &t, &(session, o), stop).await?;
    let t = token(n);
    let mut o: HashMap<&str, Value<'_>> = HashMap::new();
    o.insert("handle_token", Value::from(t.as_str()));
    let started = request(conn, portal, "Start", &t, &(session, "", o), stop).await?;
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> = started
        .get("streams")
        .and_then(|v| Vec::try_from(v.clone()).ok())
        .ok_or_else(|| VideoError("the desktop granted nothing to share".into()))?;
    let (node, _props) =
        streams.into_iter().next().ok_or_else(|| VideoError("the desktop granted nothing to share".into()))?;
    let opts: HashMap<&str, Value<'_>> = HashMap::new();
    let args = (session, opts);
    let fd: zbus::OwnedFd = wait(portal.call("OpenPipeWireRemote", &args), "OpenPipeWireRemote", CALL_TIMEOUT, stop)
        .await?
        .map_err(derr)?;
    Ok((node, fd.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_portal_that_never_responds_times_out() {
        let stop = AtomicBool::new(false);
        let error = zbus::block_on(wait(std::future::pending::<()>(), "Start", Duration::from_millis(30), &stop))
            .unwrap_err();
        assert!(error.0.contains("timed out"));
    }

    #[test]
    fn stop_interrupts_a_pending_picker() {
        let stop = AtomicBool::new(false);
        let result = zbus::block_on(wait(
            std::future::poll_fn(|_| {
                stop.store(true, Ordering::Relaxed);
                std::task::Poll::<()>::Pending
            }),
            "Start",
            PICKER_TIMEOUT,
            &stop,
        ));
        assert_eq!(result.unwrap_err().0, crate::STOPPED_FROM_DESKTOP);
    }
}
