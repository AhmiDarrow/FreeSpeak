//! Imports a single picture, FreeSpeak vector sticker, sprite sheet, or three-pose pack.
use super::state::custom_file;
use crate::{lang::t, tf};
use freespeak_core::{
    art, avatar, media, storage::atomic_write, theme_pkg, update_manifest::sha256_bytes,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Custom {
    pub name: String,
    pub habitat: String,
    pub clips: [String; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gait: Option<super::outings::Gait>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub discoveries: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    name: String,
    habitat: String,
    idle: String,
    play: Option<String>,
    sleep: Option<String>,
    backdrop: Option<String>,
    gait: Option<super::outings::Gait>,
    #[serde(default)]
    discoveries: Vec<String>,
}

fn read(file: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    fs::File::open(file)
        .map_err(|e| e.to_string())?
        .take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err(tf!("{} exceeds the {} byte limit", file.display(), limit));
    }
    Ok(data)
}

fn member(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let dir = dir.canonicalize().map_err(|e| e.to_string())?;
    let relative = Path::new(name);
    if !relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(t("Use a relative artwork path inside the pack.").into());
    }
    let path = dir
        .join(relative)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !path.starts_with(dir) || !path.is_file() {
        return Err(t("Artwork must be a file inside the pack folder.").into());
    }
    Ok(path)
}

fn store(root: &Path, data: &[u8]) -> Result<String, String> {
    let id = sha256_bytes(data);
    let path = custom_file(root, &id).ok_or(t("Invalid artwork identifier"))?;
    atomic_write(&path, data).map_err(|e| e.to_string())?;
    Ok(id)
}

fn picture(root: &Path, path: &Path) -> Result<String, String> {
    let mut data = read(path, 8 * 1024 * 1024)?;
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("fsa"))
    {
        let src = std::str::from_utf8(&data).map_err(|e| e.to_string())?;
        let glyph = art::builtin()
            .parse_sticker(src)
            .map_err(|e| e.to_string())?;
        let img = art::render_plain(&glyph, 384, 0);
        data = avatar::encode_png(&img.rgba, img.width, img.height).map_err(|e| e.to_string())?;
    } else {
        media::decode_checked(&data, 2048, 4_194_304).map_err(|e| e.to_string())?;
    }
    store(root, &data)
}

fn sheet(root: &Path, path: &Path) -> Result<[String; 3], String> {
    use image::{
        codecs::gif::{GifEncoder, Repeat},
        Delay, Frame,
    };
    let spec = read(path, 32 * 1024)?;
    let sheet = theme_pkg::parse_sheet(
        "mascot.sheet",
        std::str::from_utf8(&spec).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let data = read(
        &member(path.parent().ok_or(t("Missing sheet folder"))?, &sheet.image)?,
        8 * 1024 * 1024,
    )?;
    let image = media::decode_checked(&data, 4096, 8_388_608).map_err(|e| e.to_string())?;
    let (w, h) = sheet.cell;
    let cols = image.width() / w;
    let rows = image.height() / h;
    let mut clips: [String; 3] = Default::default();
    for (i, pose) in ["idle", "play", "sleep"].iter().enumerate() {
        let Some((_, cells, fps)) = sheet.states.iter().find(|(name, ..)| name == pose) else {
            if i == 0 {
                return Err(t("A mascot sheet needs an idle state.").into());
            }
            clips[i] = clips[0].clone();
            continue;
        };
        if cells.iter().any(|cell| *cell >= rows * cols)
            || u64::from(w) * u64::from(h) * cells.len() as u64 > 16_777_216
        {
            return Err(t("The sheet has an invalid frame or exceeds the frame pixel budget.").into());
        }
        let mut frames = Vec::new();
        {
            let mut enc = GifEncoder::new_with_speed(&mut frames, 5);
            enc.set_repeat(Repeat::Infinite)
                .map_err(|e| e.to_string())?;
            for &cell in cells.iter().take(if *fps == 0.0 { 1 } else { cells.len() }) {
                let rgba = image
                    .crop_imm(cell % cols * w, cell / cols * h, w, h)
                    .to_rgba8();
                let delay = Delay::from_numer_denom_ms((1000.0 / fps.max(0.1)).round() as u32, 1);
                enc.encode_frame(Frame::from_parts(rgba, 0, 0, delay))
                    .map_err(|e| e.to_string())?;
            }
        }
        clips[i] = store(root, &frames)?;
    }
    Ok(clips)
}

pub(super) fn import(root: &Path, path: &Path) -> Result<(String, Custom), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let name: String = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Companion")
        .chars()
        .take(48)
        .collect();
    let mut pet = Custom {
        name,
        habitat: "Your habitat".into(),
        clips: Default::default(),
        backdrop: None,
        gait: None,
        discoveries: Vec::new(),
    };
    pet.clips = match ext.as_str() {
        "nook" => {
            let pack: Pack =
                serde_json::from_slice(&read(path, 16 * 1024)?).map_err(|e| e.to_string())?;
            if pack.name.trim().is_empty()
                || pack.name.chars().count() > 48
                || pack.habitat.chars().count() > 80
            {
                return Err(
                    t("Use a mascot name of 1–48 characters and a habitat of up to 80.").into(),
                );
            }
            pet.name = pack.name;
            pet.habitat = pack.habitat;
            let dir = path.parent().ok_or(t("Missing pack folder"))?;
            if pack.discoveries.len() > 12
                || pack
                    .discoveries
                    .iter()
                    .any(|line| line.trim().is_empty() || line.chars().count() > 160)
            {
                return Err(t("Use up to twelve discoveries of 1-160 characters each.").into());
            }
            pet.discoveries = pack.discoveries;
            pet.gait = pack.gait;
            pet.backdrop = pack
                .backdrop
                .map(|path| picture(root, &member(dir, &path)?))
                .transpose()?;
            let idle = picture(root, &member(dir, &pack.idle)?)?;
            let optional = |file: Option<String>| {
                file.map_or_else(|| Ok(idle.clone()), |f| picture(root, &member(dir, &f)?))
            };
            [idle.clone(), optional(pack.play)?, optional(pack.sleep)?]
        }
        "sheet" => sheet(root, path)?,
        _ => {
            let clip = picture(root, path)?;
            [clip.clone(), clip.clone(), clip]
        }
    };
    let id = sha256_bytes(&serde_json::to_vec(&pet).map_err(|e| e.to_string())?);
    Ok((id, pet))
}
