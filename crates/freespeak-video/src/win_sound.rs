//! Windows: recording what the computer plays, for the sound of a share.
//!
//! WASAPI process loopback (Windows 10 version 2004 and later) records the
//! sound every program plays except one process tree, which is FreeSpeak
//! itself. Voices FreeSpeak plays therefore never go back out with a share.
//! On an older Windows this fails, and the share runs without sound rather
//! than echoing the room's voices back to it.

use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::Duration;

use windows::core::{implement, Interface, Ref, HRESULT};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
    IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
    WAVE_FORMAT_PCM,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{CoInitializeEx, BLOB, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;

use crate::win::err;
use crate::{Result, VideoError};

const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(Mutex<Option<Sender<()>>>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _op: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        if let Some(tx) = self.0.lock().ok().and_then(|mut g| g.take()) {
            // The waiting thread may have given up; then nobody needs to know.
            let _ = tx.send(());
        }
        Ok(())
    }
}

/// Records the computer's sound, without FreeSpeak's own, as 48 kHz mono.
pub struct SoundCapture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: HANDLE,
}

// SAFETY: the audio interfaces are created on a multithreaded apartment and a
// `SoundCapture` is only used from the one thread that owns it at a time.
unsafe impl Send for SoundCapture {}

impl SoundCapture {
    pub fn open() -> Result<Self> {
        // SAFETY: joining the multithreaded apartment on this thread; a thread
        // already in it gets S_FALSE, which is fine.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: std::process::id(),
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        // Never dropped: dropping a PROPVARIANT frees its blob, and this blob
        // is `params` on the stack.
        let prop = std::mem::ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 {
                        blob: BLOB {
                            cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                            pBlobData: &mut params as *mut _ as *mut u8,
                        },
                    },
                }),
            },
        });
        let (tx, rx) = channel();
        let handler: IActivateAudioInterfaceCompletionHandler = Activated(Mutex::new(Some(tx))).into();
        let unsupported = |e: windows::core::Error| {
            err("recording the computer's sound needs Windows 10 version 2004 or newer", e)
        };
        // SAFETY: the blob points at `params`, which outlives the call and the
        // wait below; the handler is reference counted by COM.
        let op = unsafe {
            ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*prop), &handler)
        }
        .map_err(unsupported)?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| VideoError("the system did not open sound recording in time".into()))?;
        let mut hr = HRESULT(0);
        let mut unknown = None;
        // SAFETY: both out pointers are valid; activation has completed.
        unsafe { op.GetActivateResult(&mut hr, &mut unknown) }.map_err(unsupported)?;
        hr.ok().map_err(unsupported)?;
        let client: IAudioClient = unknown
            .ok_or_else(|| VideoError("the system opened no sound recording".into()))?
            .cast()
            .map_err(|e| err("sound recording interface", e))?;
        // Process loopback has no mix format of its own; it converts to the one asked for.
        let block = CHANNELS * 2;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * block as u32,
            nBlockAlign: block,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // 20 ms of buffer, in 100-nanosecond units.
        let buffer = 200_000i64;
        // SAFETY: the format lives through the call.
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                buffer,
                0,
                &format,
                None,
            )
        }
        .map_err(|e| err("starting sound recording", e))?;
        // SAFETY: an unnamed auto-reset event; closed in Drop.
        let event = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| err("sound recording event", e))?;
        let started = (|| {
            // SAFETY: the event is valid; the client was initialized above.
            unsafe { client.SetEventHandle(event) }?;
            // SAFETY: as above.
            let capture: IAudioCaptureClient = unsafe { client.GetService() }?;
            // SAFETY: as above.
            unsafe { client.Start() }?;
            Ok(capture)
        })();
        match started {
            Ok(capture) => Ok(SoundCapture { client, capture, event }),
            Err(e) => {
                // SAFETY: the event was created above and is not used again.
                let _ = unsafe { CloseHandle(event) };
                Err(err("starting sound recording", e))
            }
        }
    }

    /// Wait up to `timeout_ms` for sound and append it to `out` as mono.
    /// Silence the system marks as silence comes out as zeros. When nothing
    /// is playing, the system may deliver nothing at all.
    pub fn read(&mut self, timeout_ms: u32, out: &mut Vec<i16>) -> Result<()> {
        // SAFETY: the event belongs to this capture.
        let woke = unsafe { WaitForSingleObject(self.event, timeout_ms) };
        if woke != WAIT_OBJECT_0 {
            return Ok(());
        }
        loop {
            // SAFETY: plain query on a started client.
            let next = unsafe { self.capture.GetNextPacketSize() }.map_err(|e| err("reading sound", e))?;
            if next == 0 {
                return Ok(());
            }
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
            // SAFETY: the out pointers are valid; the buffer is released below.
            unsafe { self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
                .map_err(|e| err("reading sound", e))?;
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
            if silent {
                out.extend(std::iter::repeat_n(0i16, frames as usize));
            } else {
                // SAFETY: the system hands over `frames` frames of the format set up in `open`.
                let pcm = unsafe { std::slice::from_raw_parts(data as *const i16, frames as usize * CHANNELS as usize) };
                out.extend(pcm.as_chunks::<2>().0.iter().map(|f| ((f[0] as i32 + f[1] as i32) / 2) as i16));
            }
            // SAFETY: releases exactly what GetBuffer handed over.
            unsafe { self.capture.ReleaseBuffer(frames) }.map_err(|e| err("reading sound", e))?;
        }
    }
}

impl Drop for SoundCapture {
    fn drop(&mut self) {
        // SAFETY: stopping a started client and closing the event this capture owns.
        unsafe {
            let _ = self.client.Stop();
            let _ = CloseHandle(self.event);
        }
    }
}
