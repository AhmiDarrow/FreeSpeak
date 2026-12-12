//! The sound card, through cpal (WASAPI on Windows, ALSA on Linux, CoreAudio
//! on macOS). Built only with the `devices` feature.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::traits::Observer as _;

use super::*;

/// Live streams, kept so they are not dropped (which would stop the device).
pub(super) struct CpalHold {
    pub(super) _in: Option<cpal::Stream>,
    pub(super) _out: Option<cpal::Stream>,
}

pub(super) fn open_cpal(
    input_name: Option<&str>,
    output_name: Option<&str>,
    capture_prod: HeapProd<Sample>,
    playback_cons: HeapCons<Sample>,
    lost: &Arc<AtomicBool>,
) -> Result<CpalHold> {
    let host = cpal::default_host();
    let in_dev = pick_device(&host, input_name, true)?;
    let out_dev = pick_device(&host, output_name, false)?;

    let in_stream = build_input(&in_dev, capture_prod, lost)?;
    let out_stream = build_output(&out_dev, playback_cons, lost)?;
    in_stream.play().map_err(|e| Error::protocol(format!("audio input play: {e}")))?;
    out_stream
        .play()
        .map_err(|e| Error::protocol(format!("audio output play: {e}")))?;
    Ok(CpalHold {
        _in: Some(in_stream),
        _out: Some(out_stream),
    })
}

pub(super) fn pick_device(host: &cpal::Host, name: Option<&str>, input: bool) -> Result<cpal::Device> {
    if let Some(want) = name {
        let want_l = super::undecorated(want).to_ascii_lowercase();
        // The device of exactly that name first; then one whose name contains it, so a
        // saved "Speakers" never picks "Speakers (USB Audio)" listed before it.
        let mut partial = None;
        for d in host
            .devices()
            .map_err(|e| Error::protocol(format!("audio devices: {e}")))?
        {
            let can = if input { d.default_input_config().is_ok() } else { d.default_output_config().is_ok() };
            if !can {
                continue;
            }
            if let Ok(desc) = d.description() {
                let name = desc.name().to_ascii_lowercase();
                if name == want_l {
                    return Ok(d);
                }
                if partial.is_none() && name.contains(&want_l) {
                    partial = Some(d);
                }
            }
        }
        if let Some(d) = partial {
            return Ok(d);
        }
        return Err(Error::protocol(format!("no audio device matching {want:?}")));
    }
    let dev = if input {
        host.default_input_device()
    } else {
        host.default_output_device()
    };
    dev.ok_or_else(|| Error::protocol("no default audio device"))
}

/// A stream error callback that logs and, when the stream cannot go on, sets `lost`
/// so the voice engine opens the device again.
fn on_error(what: &'static str, lost: &Arc<AtomicBool>) -> impl FnMut(cpal::Error) + Send + 'static {
    let lost = lost.clone();
    move |e: cpal::Error| {
        eprintln!("freespeak {what} stream error: {e}");
        // A glitch, a followed default-device change or a refused priority leave the stream running.
        if !matches!(e.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied) {
            lost.store(true, Ordering::Relaxed);
        }
    }
}

pub(super) fn build_input(
    device: &cpal::Device,
    mut prod: HeapProd<Sample>,
    lost: &Arc<AtomicBool>,
) -> Result<cpal::Stream> {
    let supported = device
        .default_input_config()
        .map_err(|e| Error::protocol(format!("input config: {e}")))?;
    let sample_format = supported.sample_format();
    // Shared-mode capture on Windows takes only the device's own channel count (cpal
    // converts formats for playback, not for capture), so a stereo microphone refused
    // mono and voice fell back to silence. Ask for mono 48 kHz only where the device
    // lists it; otherwise take its own layout and downmix and resample here.
    let ranges: Vec<cpal::SupportedStreamConfigRange> = device.supported_input_configs().map(Iterator::collect).unwrap_or_default();
    let mut cfg = input_config(&supported, &ranges);
    let rate = cfg.sample_rate;
    let chans = cfg.channels;
    let err_fn = on_error("input", lost);

    let stream = match sample_format {
        cpal::SampleFormat::I16 => {
            let mut rs = LinearResampler::new(rate, 48_000);
            device
            .build_input_stream(
                cfg,
                move |data: &[i16], _| push_capture_i16(&mut prod, data, chans, rate, &mut rs),
                err_fn,
                None,
            )
            .map_err(|e| Error::protocol(format!("build input: {e}")))?
        }
        cpal::SampleFormat::F32 => {
            let mut rs = LinearResampler::new(rate, 48_000);
            device
            .build_input_stream(
                cfg,
                move |data: &[f32], _| push_capture_f32(&mut prod, data, chans, rate, &mut rs),
                err_fn,
                None,
            )
            .map_err(|e| Error::protocol(format!("build input: {e}")))?
        }
        other => {
            // Try again with the device default if our preferred layout was for
            // a different format; still only I16/F32 are handled.
            let _ = other;
            cfg = supported.config();
            let rate = cfg.sample_rate;
            let chans = cfg.channels;
            let mut rs = LinearResampler::new(rate, 48_000);
            return device
                .build_input_stream(
                    cfg,
                    move |data: &[f32], _| push_capture_f32(&mut prod, data, chans, rate, &mut rs),
                    err_fn,
                    None,
                )
                .map_err(|e| Error::protocol(format!("build input ({other}): {e}")));
        }
    };
    Ok(stream)
}

pub(super) fn build_output(
    device: &cpal::Device,
    mut cons: HeapCons<Sample>,
    lost: &Arc<AtomicBool>,
) -> Result<cpal::Stream> {
    let supported = device
        .default_output_config()
        .map_err(|e| Error::protocol(format!("output config: {e}")))?;
    let sample_format = supported.sample_format();
    let cfg = preferred_config(&supported);
    let rate = cfg.sample_rate;
    let chans = cfg.channels;
    let err_fn = on_error("output", lost);

    let stream = match sample_format {
        cpal::SampleFormat::I16 => {
            let mut rs = LinearResampler::new(48_000, rate);
            device
            .build_output_stream(
                cfg,
                move |data: &mut [i16], _| pull_playback_i16(&mut cons, data, chans, rate, &mut rs),
                err_fn,
                None,
            )
            .map_err(|e| Error::protocol(format!("build output: {e}")))?
        }
        cpal::SampleFormat::F32 => {
            let mut rs = LinearResampler::new(48_000, rate);
            device
            .build_output_stream(
                cfg,
                move |data: &mut [f32], _| pull_playback_f32(&mut cons, data, chans, rate, &mut rs),
                err_fn,
                None,
            )
            .map_err(|e| Error::protocol(format!("build output: {e}")))?
        }
        other => {
            return Err(Error::protocol(format!(
                "unsupported output sample format {other}"
            )));
        }
    };
    Ok(stream)
}

/// The capture layout: mono 48 kHz in 20 ms buffers where `ranges` (what the device
/// lists) has it, else the device's own channels and rate, and its own buffer size unless
/// 20 ms fits the sizes it takes.
pub(super) fn input_config(supported: &cpal::SupportedStreamConfig, ranges: &[cpal::SupportedStreamConfigRange]) -> cpal::StreamConfig {
    let mono48 = ranges.iter().any(|r| {
        r.channels() == 1 && r.sample_format() == supported.sample_format() && (r.min_sample_rate()..=r.max_sample_rate()).contains(&48_000)
    });
    if mono48 {
        return preferred_config(supported);
    }
    let mut cfg = supported.config();
    let frames = (cfg.sample_rate / 50).max(1);
    cfg.buffer_size = match supported.buffer_size() {
        cpal::SupportedBufferSize::Range { min, max } if (*min..=*max).contains(&frames) => cpal::BufferSize::Fixed(frames),
        _ => cpal::BufferSize::Default,
    };
    cfg
}

pub(super) fn preferred_config(supported: &cpal::SupportedStreamConfig) -> cpal::StreamConfig {
    let mut cfg = supported.config();
    // Ask for 48 kHz mono 20 ms. The device may resample (WASAPI does).
    cfg.channels = 1;
    cfg.sample_rate = 48_000;
    cfg.buffer_size = cpal::BufferSize::Fixed(960);
    cfg
}

/// Allocation-free: only stack buffers, then `push_slice` into the pre-allocated
/// ring. Multi-channel input is downmixed; non-48 kHz input is linearly
/// resampled in chunks.
pub(super) fn push_capture_i16(
    prod: &mut HeapProd<Sample>,
    data: &[i16],
    chans: u16,
    rate: u32,
    rs: &mut LinearResampler,
) {
    let chans = chans.max(1) as usize;
    let mut mono = [0i16; 2048];
    let mut offset = 0;
    while offset < data.len() {
        let frames_here = ((data.len() - offset) / chans).min(2048);
        for i in 0..frames_here {
            if chans == 1 {
                mono[i] = data[offset + i];
            } else {
                let mut acc = 0i32;
                for c in 0..chans {
                    acc += i32::from(data[offset + i * chans + c]);
                }
                mono[i] = (acc / chans as i32) as i16;
            }
        }
        offset += frames_here * chans;
        write_rate(prod, &mono[..frames_here], rate, rs);
    }
}

pub(super) fn push_capture_f32(
    prod: &mut HeapProd<Sample>,
    data: &[f32],
    chans: u16,
    rate: u32,
    rs: &mut LinearResampler,
) {
    let chans = chans.max(1) as usize;
    let mut mono = [0i16; 2048];
    let mut offset = 0;
    while offset < data.len() {
        let frames_here = ((data.len() - offset) / chans).min(2048);
        for i in 0..frames_here {
            let mut acc = 0.0f32;
            if chans == 1 {
                acc = data[offset + i];
            } else {
                for c in 0..chans {
                    acc += data[offset + i * chans + c];
                }
                acc /= chans as f32;
            }
            mono[i] = (acc.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        }
        offset += frames_here * chans;
        write_rate(prod, &mono[..frames_here], rate, rs);
    }
}

pub(super) fn write_rate(prod: &mut HeapProd<Sample>, mono: &[i16], rate: u32, rs: &mut LinearResampler) {
    if rate == 48_000 || rate == 0 {
        let _ = prod.push_slice(mono);
        return;
    }
    let mut out = [0i16; 4096];
    let n = rs.process(mono, &mut out);
    if n > 0 {
        let _ = prod.push_slice(&out[..n]);
    }
}

pub(super) fn pull_playback_i16(
    cons: &mut HeapCons<Sample>,
    data: &mut [i16],
    chans: u16,
    rate: u32,
    rs: &mut LinearResampler,
) {
    let chans = chans.max(1) as usize;
    let frames = data.len() / chans;
    let need = if rate == 48_000 || rate == 0 {
        frames
    } else {
        ((frames as u64 * 48_000) / u64::from(rate.max(1))) as usize + 2
    };
    let mut src_buf = [0i16; 4096];
    let want = need.min(src_buf.len());
    let got = cons.pop_slice(&mut src_buf[..want]);
    let mut mono = [0i16; 4096];
    let produced = if rate == 48_000 || rate == 0 {
        mono[..got].copy_from_slice(&src_buf[..got]);
        got
    } else {
        rs.process(&src_buf[..got], &mut mono)
    };
    // Remainder stays 0 (silence) — no stale samples.
    for (i, frame) in data.chunks_mut(chans).enumerate() {
        let s = if i < produced { mono[i] } else { 0 };
        for slot in frame.iter_mut() {
            *slot = s;
        }
    }
}

pub(super) fn pull_playback_f32(
    cons: &mut HeapCons<Sample>,
    data: &mut [f32],
    chans: u16,
    rate: u32,
    rs: &mut LinearResampler,
) {
    let chans = chans.max(1) as usize;
    let frames = data.len() / chans;
    let need = if rate == 48_000 || rate == 0 {
        frames
    } else {
        ((frames as u64 * 48_000) / u64::from(rate.max(1))) as usize + 2
    };
    let mut src_buf = [0i16; 4096];
    let want = need.min(src_buf.len());
    let got = cons.pop_slice(&mut src_buf[..want]);
    let mut mono = [0i16; 4096];
    let produced = if rate == 48_000 || rate == 0 {
        mono[..got].copy_from_slice(&src_buf[..got]);
        got
    } else {
        rs.process(&src_buf[..got], &mut mono)
    };
    let scale = 1.0 / i16::MAX as f32;
    for (i, frame) in data.chunks_mut(chans).enumerate() {
        let s = if i < produced { mono[i] as f32 * scale } else { 0.0 };
        for slot in frame.iter_mut() {
            *slot = s;
        }
    }
}


/// Every device, with the defaults marked.
pub(super) fn list() -> Result<Vec<DeviceInfo>> {
    super::list_cpal()
}

/// See [`super::play_clip`].
pub(super) fn play_clip(output_name: Option<&str>, pcm: &[Sample]) -> Result<()> {
    let host = cpal::default_host();
    let device = pick_device(&host, output_name, false)?;
    let ring = HeapRb::<Sample>::new(pcm.len().clamp(1, RING_CAPACITY));
    let (mut prod, cons) = ring.split();
    let mut at = prod.push_slice(pcm);
    let lost = Arc::new(AtomicBool::new(false));
    let stream = build_output(&device, cons, &lost)?;
    stream.play().map_err(|e| Error::protocol(format!("audio output play: {e}")))?;
    // A clip longer than the ring is fed as it plays, not cut at the ring's length.
    while at < pcm.len() && !lost.load(Ordering::Relaxed) {
        let written = prod.push_slice(&pcm[at..]);
        at += written;
        if written == 0 {
            thread::sleep(Duration::from_millis(20));
        }
    }
    // What is still in the ring, plus room for the device's buffer to drain.
    thread::sleep(Duration::from_millis(prod.occupied_len() as u64 * 1000 / 48_000 + 120));
    Ok(())
}

pub(super) fn play_loop(output_name: Option<&str>, pcm: &[Sample], stop: &AtomicBool) -> Result<()> {
    let device = pick_device(&cpal::default_host(), output_name, false)?;
    let (mut producer, consumer) = HeapRb::<Sample>::new(RING_CAPACITY / 4).split();
    let lost = Arc::new(AtomicBool::new(false));
    let stream = build_output(&device, consumer, &lost)?;
    let mut at = producer.push_slice(pcm) % pcm.len();
    stream.play().map_err(|e| Error::protocol(format!("audio output play: {e}")))?;
    while !stop.load(Ordering::Relaxed) && !lost.load(Ordering::Relaxed) {
        let written = producer.push_slice(&pcm[at..]);
        at = (at + written) % pcm.len();
        if written == 0 {
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}
