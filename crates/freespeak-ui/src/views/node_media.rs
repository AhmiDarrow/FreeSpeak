//! Import a compact copy, then let the person inspect it before applying it.
use std::{io::Read, path::PathBuf, rc::Rc};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use freespeak_core::{Error, Result};
use freespeak_core::host_settings::{MAX_NODE_MEDIA_BYTES, MAX_NODE_MEDIA_ENCODED};
use remedy_ui::{widgets as w, Window};
use crate::{fs::Fs, lang::t};

pub(super) fn choose_label(image: bool) -> &'static str {
    if image { t("Choose background image") } else { t("Choose WAV chime") }
}

fn prepare(path: PathBuf, image: bool) -> Result<String> {
    let file = std::fs::File::open(path).map_err(|e| Error::storage(e.to_string()))?;
    let mut source = Vec::new();
    const LIMIT: usize = 16 * 1024 * 1024;
    file.take(LIMIT as u64 + 1).read_to_end(&mut source).map_err(|e| Error::storage(e.to_string()))?;
    if source.len() > LIMIT { return Err(Error::storage("node media exceeds 16 MiB")); }
    let bytes = if image {
        let photo = freespeak_core::media::decode_checked(&source, 8192, 24_000_000)?;
        let mut bytes = Vec::new();
        for width in [640, 480, 320, 192, 128] {
            bytes.clear();
            let small = photo.thumbnail(width, width).to_rgb8();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 74)
                .encode_image(&small).map_err(|e| Error::storage(e.to_string()))?;
            if bytes.len() <= MAX_NODE_MEDIA_BYTES { break; }
        }
        bytes
    } else {
        let samples = freespeak_core::theme_pkg::decode_wav(&source)?;
        samples.chunks(6).map(|group| {
            let mean = group.iter().map(|v| i32::from(*v)).sum::<i32>() / group.len() as i32;
            (mean >> 8) as i8 as u8
        }).collect()
    };
    if bytes.is_empty() || bytes.len() > MAX_NODE_MEDIA_BYTES { return Err(Error::storage("invalid node media size")); }
    Ok(STANDARD.encode(bytes))
}

pub(super) type Apply = Rc<dyn Fn(&Fs, String)>;

pub(super) fn choose(fs: &Fs, image: bool, shared: bool, apply: Apply) {
    let title = choose_label(image);
    let extensions: &[&str] = if image { &["png", "jpg", "jpeg", "webp"] } else { &["wav"] };
    let mut dialog = remedy_ui::host::FileDialog::default();
    dialog.title = title.into();
    dialog.filters = vec![(title.into(), extensions.iter().map(|s| s.to_string()).collect())];
    super::path_prompt::ask_path(fs, dialog, move |fs, file| {
        let f = fs.clone();
        if let Some(app) = fs.app() {
            app.background(move || prepare(file, image), move |result| match result {
                Ok(data) => preview(&f, image, data, shared, Some(apply)),
                Err(e) => f.act(|m| m.error = Some(crate::lang::error(&e))),
            });
        }
    }, |_| {});
}

pub(super) fn preview(fs: &Fs, image: bool, data: String, shared: bool, apply: Option<Apply>) {
    let Some(ui) = fs.app().and_then(|a| a.windows().first().and_then(Window::ui)) else { return };
    let title = if image { t("Preview background") } else { t("Preview chime") };
    let mut body = w::column(&ui).gap(12.0).padding(remedy_ui::core::Insets::all(16.0))
        .child(w::heading(&ui, 2, title));
    if image {
        let Some(bytes) = image_bytes(&data).filter(|b| valid_image(b)) else {
            fs.act(|m| m.error = Some(crate::lang::error(&Error::storage("invalid background image"))));
            return;
        };
        body = body.child(remedy_ui::image::image(&ui, remedy_ui::image::Source::Bytes(bytes.into()), title,
            remedy_ui::image::Fit::Contain).width(280.0).height(160.0));
    } else {
        let (f, sound) = (fs.clone(), data.clone());
        body = body.child(w::button(&ui, t("Play"), move || f.with(|m| crate::sounds::preview_file(&m.settings, &sound, 100))));
    }
    let modal: Rc<std::cell::RefCell<Option<w::Modal>>> = Rc::default();
    if let Some(apply) = apply {
        let (f, modal) = (fs.clone(), modal.clone());
        let label = if shared { t("Share with everyone in this hub") } else { t("Use on this device") };
        body = body.child(w::button(&ui, label, move || {
            if let Some(m) = modal.borrow_mut().take() { m.close(); }
            apply(&f, data.clone());
        }));
    }
    let close = modal.clone();
    body = body.child(w::button(&ui, t("Close"), move || {
        if let Some(m) = close.borrow_mut().take() { m.close(); }
    }));
    *modal.borrow_mut() = Some(w::modal(&ui, title, body, true));
}

fn image_bytes(data: &str) -> Option<Vec<u8>> {
    if data.len() > MAX_NODE_MEDIA_ENCODED { return None; }
    STANDARD.decode(data).ok()
}

fn valid_image(bytes: &[u8]) -> bool {
    // Imports are single-frame JPEGs. Keep the preview decoder on that same format.
    bytes.starts_with(&[0xff, 0xd8]) && freespeak_core::media::decode_checked(bytes, 640, 640 * 640).is_ok()
}

pub(super) fn backdrop(encoded: &str) -> Option<remedy_ui::paint::Image> {
    let bytes = image_bytes(encoded)?;
    if !bytes.starts_with(&[0xff, 0xd8]) { return None; }
    let mut pixels = freespeak_core::media::decode_checked(&bytes, 640, 640 * 640).ok()?.to_rgba8();
    for pixel in pixels.pixels_mut() {
        for channel in &mut pixel.0[..3] { *channel = (u16::from(*channel) * 40 / 255) as u8; }
        pixel.0[3] = 40;
    }
    Some(remedy_ui::paint::Image::new(pixels.width(), pixels.height(), pixels.into_raw().into()))
}
