//! Local GIF / sticker libraries, plus opt-in online search.
//!
//! The default path is local: each user has a library, and a host can curate
//! a pack in the Host Space. Pasting or dragging a GIF file is always local.
//! Online search (GIPHY, with the user's own API key; see [`crate::giphy`])
//! is off by default, lives in Advanced settings, and is labeled as a network
//! contact that leaks the search query and the fetcher's IP unless it goes
//! through a user-configured proxy.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::transfer::{is_gif, FLAG_GIF, FLAG_INLINE, FLAG_STICKER};

pub const GIF_SEARCH_WARNING: &str = "Online GIF search sends your search words and your IP address (or your proxy's, if you use one) to GIPHY, a third-party service. It is off by default. A local library, or pasting and dragging a GIF file, never leaves this device.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GifSearchVia {
    #[default]
    Off,
    Direct,
    Host,
    Proxy,
}

impl GifSearchVia {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "direct" => Self::Direct,
            "host" => Self::Host,
            "proxy" => Self::Proxy,
            _ => Self::Off,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Direct => "direct",
            Self::Host => "host",
            Self::Proxy => "proxy",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifSearchConfig {
    pub enabled: bool,
    pub via: GifSearchVia,
    pub provider: String,
    pub proxy: Option<String>,
}

impl Default for GifSearchConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            via: GifSearchVia::Off,
            provider: "off".into(),
            proxy: None,
        }
    }
}

impl GifSearchConfig {
    pub fn from_settings(s: &crate::settings::Settings) -> Self {
        Self {
            enabled: s.gif_search_enabled,
            via: GifSearchVia::parse(&s.gif_search_via),
            provider: s.gif_search_provider.clone(),
            proxy: s.gif_search_proxy.clone(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.enabled && !matches!(self.via, GifSearchVia::Off)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifEntry {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub from_host: bool,
}

#[derive(Clone, Debug)]
pub struct GifLibrary {
    pub user_dir: PathBuf,
    pub host_dir: PathBuf,
}

impl GifLibrary {
    pub fn new(user_dir: PathBuf, host_dir: PathBuf) -> Self {
        Self { user_dir, host_dir }
    }

    pub fn ensure(&self) -> Result<()> {
        fs::create_dir_all(&self.user_dir).map_err(|e| Error::storage(format!("gifs: {e}")))?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<GifEntry>> {
        let mut out = Vec::new();
        collect_dir(&self.host_dir, true, &mut out)?;
        collect_dir(&self.user_dir, false, &mut out)?;
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// Copy a GIF into the user's library. The file must be a real GIF that
    /// decodes within the preview limits; a renamed or broken file is refused.
    pub fn import(&self, src: &Path, _as_sticker: bool) -> Result<GifEntry> {
        self.ensure()?;
        let meta = fs::metadata(src).map_err(|e| Error::storage(format!("gif import: {e}")))?;
        if meta.len() > MAX_IMPORT_BYTES {
            return Err(Error::protocol("that GIF is larger than 8 MiB"));
        }
        let data = fs::read(src).map_err(|e| Error::storage(format!("gif import: {e}")))?;
        verify_gif_bytes(&data)?;
        let raw = src.file_name().and_then(|n| n.to_str()).unwrap_or("picture.gif");
        let mut name: String = raw
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') { c } else { '_' })
            .take(96)
            .collect();
        let name_trimmed = name.trim_matches(|c| c == '.' || c == ' ').to_string();
        name = if name_trimmed.is_empty() { "picture".into() } else { name_trimmed };
        if !name.to_ascii_lowercase().ends_with(".gif") {
            name.push_str(".gif");
        }
        let dest = crate::transfer::contained_join(&self.user_dir, &name)?;
        crate::storage::atomic_write(&dest, &data).map_err(|e| Error::storage(format!("gif import: {e}")))?;
        Ok(GifEntry {
            name,
            path: dest,
            bytes: data.len() as u64,
            from_host: false,
        })
    }

    fn favorites_path(&self) -> PathBuf {
        self.user_dir.join("favorites.txt")
    }

    /// Names the user starred, one per line. Never a path.
    pub fn favorites(&self) -> Vec<String> {
        fs::read_to_string(self.favorites_path())
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|n| plain_name(n))
            .take(MAX_FAVORITES)
            .map(str::to_string)
            .collect()
    }

    pub fn set_favorite(&self, name: &str, on: bool) -> Result<()> {
        if !plain_name(name) {
            return Err(Error::protocol("invalid GIF name"));
        }
        self.ensure()?;
        let mut all = self.favorites();
        all.retain(|n| n != name);
        if on && all.len() < MAX_FAVORITES {
            all.insert(0, name.to_string());
        }
        let mut text = all.join("\n");
        text.push('\n');
        crate::storage::atomic_write(&self.favorites_path(), text.as_bytes())
            .map_err(|e| Error::storage(format!("gif favorites: {e}")))
    }

    /// Delete one GIF from the user's own library. A host pack is never touched.
    pub fn remove(&self, name: &str) -> Result<()> {
        if !plain_name(name) {
            return Err(Error::protocol("invalid GIF name"));
        }
        fs::remove_file(self.user_dir.join(name)).map_err(|e| Error::storage(format!("gif remove: {e}")))?;
        self.set_favorite(name, false)
    }
}

/// Largest GIF the library will import, or search will download to send.
pub const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024;

/// The check every GIF passes before FreeSpeak keeps or sends it: within the
/// size cap, GIF magic, and it decodes within the preview limits. A renamed
/// or broken file is refused.
pub fn verify_gif_bytes(data: &[u8]) -> Result<()> {
    if data.len() as u64 > MAX_IMPORT_BYTES {
        return Err(Error::protocol("that GIF is larger than 8 MiB"));
    }
    if !is_gif(data) || crate::media::decode_gif(data, 64).is_err() {
        return Err(Error::protocol("that file is not a GIF FreeSpeak can read"));
    }
    Ok(())
}
const MAX_FAVORITES: usize = 256;

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name != "."
        && name != ".."
        && !name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
}

fn collect_dir(dir: &Path, from_host: bool, out: &mut Vec<GifEntry>) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for ent in fs::read_dir(dir).map_err(|e| Error::storage(format!("gifs: {e}")))? {
        let ent = ent.map_err(|e| Error::storage(format!("gifs: {e}")))?;
        let p = ent.path();
        if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("gif")) != Some(true)
        {
            continue;
        }
        let meta = ent.metadata().map_err(|e| Error::storage(format!("gifs: {e}")))?;
        if !meta.is_file() {
            continue;
        }
        out.push(GifEntry {
            name: p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("gif")
                .to_string(),
            path: p,
            bytes: meta.len(),
            from_host,
        });
    }
    Ok(())
}

pub const STICKER_FLAGS: u32 = FLAG_GIF | FLAG_INLINE | FLAG_STICKER;

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_gif() -> Vec<u8> {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame, RgbaImage};
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            for shade in [40u8, 200] {
                let img = RgbaImage::from_pixel(4, 4, image::Rgba([shade, 90, 120, 255]));
                enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(100, 1)))
                    .unwrap();
            }
        }
        out
    }

    #[test]
    fn search_stays_off_by_default() {
        let cfg = GifSearchConfig::default();
        assert!(!cfg.is_active());
        assert!(GIF_SEARCH_WARNING.contains("off by default"));
        assert!(GIF_SEARCH_WARNING.contains("IP"));
        let s = crate::settings::Settings::default();
        assert_eq!(GifSearchConfig::from_settings(&s), cfg);
    }

    #[test]
    fn local_library_import_and_list() {
        let root = std::env::temp_dir().join(format!("fs-gif-{}", std::process::id()));
        let user = root.join("user");
        let host = root.join("host");
        let _ = fs::create_dir_all(&user);
        let _ = fs::create_dir_all(&host);
        let gif = tiny_gif();
        let src = root.join("x.gif");
        fs::write(&src, &gif).unwrap();
        let lib = GifLibrary::new(user, host.clone());
        lib.import(&src, true).unwrap();
        fs::write(host.join("pack.gif"), &gif).unwrap();
        let list = lib.list().unwrap();
        assert!(list.iter().any(|e| e.from_host && e.name == "pack.gif"));
        assert!(list.iter().any(|e| !e.from_host && e.name == "x.gif"));

        // A file that only starts like a GIF is refused.
        let mut fake = b"GIF89a".to_vec();
        fake.extend_from_slice(&[0u8; 16]);
        let bad = root.join("fake.gif");
        fs::write(&bad, &fake).unwrap();
        assert!(lib.import(&bad, false).is_err());

        // Favorites hold plain names only, and removing a GIF clears its star.
        lib.set_favorite("x.gif", true).unwrap();
        assert_eq!(lib.favorites(), vec!["x.gif".to_string()]);
        assert!(lib.set_favorite("../x.gif", true).is_err());
        lib.remove("x.gif").unwrap();
        assert!(lib.favorites().is_empty());
        assert!(!lib.list().unwrap().iter().any(|e| e.name == "x.gif"));
        assert!(lib.remove("../pack.gif").is_err());
        let _ = fs::remove_dir_all(root);
    }
}
