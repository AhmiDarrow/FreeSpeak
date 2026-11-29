//! Watching a shared screen: the H.264 stream decoded on its own thread, the newest picture
//! kept ready for the surfaces that show it. Windows decodes through Media Foundation
//! (`freespeak_video`); Linux through the system's GStreamer, loaded at run time by
//! RemedyUI's playback (`MediaHost::video_stream_decoder`), never bundled. The stream is the
//! same everywhere, so a Linux viewer watches a Windows sharer and the other way round.

use remedy_ui::video::Picture;
#[cfg(windows)]
use remedy_ui::video::PixelFormat;

/// The decoder watching a share would use on this machine (its name and whether the graphics
/// card or the processor runs it), or why none can: for Settings → Graphics. It may take a
/// moment (decoders are tried); call it off the UI thread.
pub fn decoder_choice(hardware: bool) -> Result<String, String> {
    #[cfg(windows)]
    {
        let d = freespeak_video::Decoder::with_hardware(1280, 720, hardware)
            .or_else(|_| freespeak_video::Decoder::new(1280, 720))
            .map_err(|e| crate::lang::error(&e))?;
        let on = if d.is_hardware() { crate::lang::t("graphics card") } else { crate::lang::t("processor") };
        Ok(crate::tf!("Media Foundation ({})", on))
    }
    #[cfg(target_os = "linux")]
    {
        use remedy_ui::playback::{platform_host, VideoCodec};
        platform_host().and_then(|h| h.video_stream_decoder_choice(VideoCodec::H264, hardware)).map_err(|e| crate::lang::error(&e))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = hardware;
        Err(crate::lang::t("watching a shared screen is not available on this system yet").to_owned())
    }
}

/// A share being watched.
pub struct ShareViewer {
    #[cfg(windows)]
    inner: freespeak_video::Viewer,
    #[cfg(target_os = "linux")]
    inner: linux::Viewer,
}

impl ShareViewer {
    /// A viewer for a stream announced as `width` by `height`, decoding on the graphics card
    /// when `hardware` is true and it can, and on the processor otherwise.
    pub fn with_hardware(width: u32, height: u32, hardware: bool) -> Result<ShareViewer, String> {
        #[cfg(windows)]
        {
            freespeak_video::Viewer::with_hardware(width, height, hardware).map(|inner| ShareViewer { inner }).map_err(|e| crate::lang::error(&e))
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (width, height);
            linux::Viewer::new(hardware).map(|inner| ShareViewer { inner })
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (width, height, hardware);
            Err(crate::lang::t("watching a shared screen is not available on this system yet").to_owned())
        }
    }

    /// True while the graphics card decodes.
    pub fn is_hardware(&self) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.inner.is_hardware()
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            false
        }
    }

    /// Hands over one encoded picture. False when the decoder is too far behind or has
    /// stopped: the picture is dropped, and the caller asks the sharer for a stand-alone one.
    pub fn push(&self, data: Vec<u8>) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.inner.push(data)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = data;
            false
        }
    }

    /// The newest decoded picture since the last call, or the decoder's error (in words).
    pub fn latest(&self) -> Option<Result<Picture, String>> {
        #[cfg(windows)]
        {
            self.inner.latest().map(|r| {
                r.map(|p| Picture::packed(p.width, p.height, PixelFormat::Rgba, std::sync::Arc::<[u8]>::from(p.rgba))).map_err(|e| crate::lang::error(&e))
            })
        }
        #[cfg(target_os = "linux")]
        {
            self.inner.latest()
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            None
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
    use std::sync::Arc;
    use std::time::Duration;

    use remedy_ui::playback::{platform_host, MediaError, VideoCodec, VideoStreamDecoder};
    use remedy_ui::video::Picture;

    /// Encoded pictures waiting for the decoder before new ones are refused (as on Windows).
    const BACKLOG: usize = 16;
    /// How long the decoding thread waits for the next piece before looking for pictures.
    const LOOK: Duration = Duration::from_millis(4);

    /// The decoding thread and what it hands back.
    pub struct Viewer {
        tx: SyncSender<Vec<u8>>,
        rx: Receiver<Result<Picture, String>>,
        on_gpu: Arc<AtomicBool>,
        /// The decoder was replaced: the next `push` says no, so the owner asks the sharer
        /// for a stand-alone picture to start the new one from.
        want_key: Arc<AtomicBool>,
    }

    impl Viewer {
        pub fn new(hardware: bool) -> Result<Viewer, String> {
            let (tx, work) = sync_channel::<Vec<u8>>(BACKLOG);
            let (out, rx) = sync_channel::<Result<Picture, String>>(2);
            let on_gpu = Arc::new(AtomicBool::new(false));
            let flag = on_gpu.clone();
            let want_key = Arc::new(AtomicBool::new(false));
            let key = want_key.clone();
            std::thread::Builder::new()
                .name("fs-screen-view".into())
                .spawn(move || decode_loop(hardware, flag, key, work, out))
                .map_err(|e| format!("starting the viewer thread: {e}"))?;
            Ok(Viewer { tx, rx, on_gpu, want_key })
        }

        pub fn is_hardware(&self) -> bool {
            self.on_gpu.load(Ordering::Relaxed)
        }

        pub fn push(&self, data: Vec<u8>) -> bool {
            let sent = self.tx.try_send(data).is_ok();
            sent && !self.want_key.swap(false, Ordering::Relaxed)
        }

        pub fn latest(&self) -> Option<Result<Picture, String>> {
            let mut newest = None;
            loop {
                match self.rx.try_recv() {
                    Ok(Err(e)) => return Some(Err(e)),
                    Ok(p) => newest = Some(p),
                    Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => return newest,
                }
            }
        }
    }

    /// Why no decoder could be had, as people read it.
    fn words(e: &MediaError) -> String {
        match e {
            MediaError::Unsupported(why) => crate::tf!("This computer cannot show shared screens yet: {}", why),
            other => crate::lang::error(other),
        }
    }

    fn open(hardware: bool) -> Result<Box<dyn VideoStreamDecoder>, MediaError> {
        platform_host()?.video_stream_decoder(VideoCodec::H264, hardware)
    }

    fn decode_loop(hardware: bool, on_gpu: Arc<AtomicBool>, want_key: Arc<AtomicBool>, work: Receiver<Vec<u8>>, out: SyncSender<Result<Picture, String>>) {
        let mut dec = match open(hardware).or_else(|e| if hardware { open(false) } else { Err(e) }) {
            Ok(d) => d,
            Err(e) => {
                // The owner reads the error with `latest`; if it is gone, nobody needs it.
                let _ = out.send(Err(words(&e)));
                return;
            }
        };
        on_gpu.store(dec.is_hardware(), Ordering::Relaxed);
        // A decoder that fails once the stream flows (a graphics card's driver that is
        // installed but cannot run here) is replaced by the next kind down, the processor's last;
        // the engine remembers it so no later viewer tries it. The new decoder starts from the
        // stand-alone picture the owner asks for when `push` next says no. Only when none is
        // left does the owner hear the error.
        let replace = |dec: &mut Box<dyn VideoStreamDecoder>, e: MediaError| -> Result<(), String> {
            let failed = dec.name().to_owned();
            match open(hardware) {
                Ok(next) if next.name() != failed => {
                    on_gpu.store(next.is_hardware(), Ordering::Relaxed);
                    *dec = next;
                    want_key.store(true, Ordering::Relaxed);
                    Ok(())
                }
                _ => Err(crate::lang::error(&e)),
            }
        };
        loop {
            let pushed = match work.recv_timeout(LOOK) {
                Ok(data) => dec.push(&data),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(()),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            };
            let got = pushed.and_then(|()| dec.next());
            let send = match got {
                Ok(Some(p)) => out.try_send(Ok(p)),
                Ok(None) => continue,
                Err(e) => match replace(&mut dec, e) {
                    Ok(()) => continue,
                    Err(words) => out.try_send(Err(words)),
                },
            };
            // A full queue means the owner has newer pictures than it can show; dropping one is right.
            if let Err(std::sync::mpsc::TrySendError::Disconnected(_)) = send {
                return;
            }
        }
    }
}
