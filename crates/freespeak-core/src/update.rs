//! In-app updates from GitHub Releases, thumbprint-pinned.
//!
//! The updater never trusts a download on hash or version alone. A Windows
//! installer must carry the FreeSpeak Authenticode certificate (SHA-1
//! thumbprint [`CERT_THUMBPRINT`]). The verify path talks to crypt32 and
//! wintrust through typed FFI so pointer-sized values are never truncated
//! on x64 — the failure mode that made Hearth v0.3.4 report a correctly
//! signed installer as "not Authenticode-signed" when ctypes defaulted
//! `restype`/`argtypes` to 32-bit `c_int`.
//!
//! Auto-install is opt-in (`--apply-update` or the in-app Install button).
//! A check never phones home except to the releases URL. Set
//! `FREESPEAK_NO_UPDATE=1` to disable checks, or `FREESPEAK_RELEASES_URL`
//! to point at a local server (CI).

use std::cell::RefCell;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::identity::DeviceIdentity;
use crate::paths::DataDir;
use crate::vault;

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// SHA-1 thumbprint of `pack/FreeSpeak.cer`. This is not a secret.
pub const CERT_THUMBPRINT: &str = "D6AC40972A5DEE602BBB179C71022EDB7B2536FC";

pub const GITHUB_REPO: &str = "AhmiDarrow/FreeSpeak";
pub const SETUP_ASSET: &str = "FreeSpeakSetup.exe";
pub const SUMS_ASSET: &str = "SHA256SUMS.txt";
pub const USER_AGENT: &str = concat!("FreeSpeak/", env!("CARGO_PKG_VERSION"));
/// Installer and manifest downloads stop at this size.
pub const MAX_UPDATE_BYTES: u64 = 512 * 1024 * 1024;

fn update_too_large(n: u64) -> Result<()> {
    if n > MAX_UPDATE_BYTES {
        Err(Error::storage(format!(
            "update download is {n} bytes; the cap is {MAX_UPDATE_BYTES}"
        )))
    } else {
        Ok(())
    }
}
/// Public release downloads.
pub const RELEASES_PAGE: &str = "https://github.com/AhmiDarrow/FreeSpeak/releases";

pub fn app_version() -> &'static str {
    option_env!("FREESPEAK_VERSION_OVERRIDE").unwrap_or(env!("CARGO_PKG_VERSION"))
}

pub fn updates_disabled() -> bool {
    env_flag("FREESPEAK_NO_UPDATE")
}

/// Optional GitHub token and/or custom releases URL. Environment variables
/// win over values stored (encrypted) in the data directory. Nothing here is
/// compiled into the binary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateSource {
    pub releases_url: Option<String>,
    pub github_token: Option<String>,
}

impl UpdateSource {
    pub fn from_env() -> Self {
        Self {
            releases_url: nonempty_env("FREESPEAK_RELEASES_URL"),
            github_token: nonempty_env("FREESPEAK_GITHUB_TOKEN"),
        }
    }

    /// Env first, then the encrypted local store.
    pub fn resolve(data_dir: Option<&Path>) -> Self {
        let env = Self::from_env();
        let stored = data_dir.and_then(|d| load_stored_source(d).ok()).unwrap_or_default();
        Self {
            releases_url: env.releases_url.or(stored.releases_url),
            github_token: env.github_token.or(stored.github_token),
        }
    }

    pub fn releases_url(&self) -> String {
        match self.releases_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(u) => u.to_string(),
            None => format!("https://api.github.com/repos/{GITHUB_REPO}/releases"),
        }
    }

    pub fn github_token(&self) -> Option<String> {
        self.github_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    }

    pub fn has_token(&self) -> bool {
        self.github_token().is_some()
    }
}

fn nonempty_env(name: &str) -> Option<String> {
    let raw = std::env::var(name).unwrap_or_default();
    let t = raw.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

thread_local! {
    static SOURCE_OVERRIDE: RefCell<Option<UpdateSource>> = const { RefCell::new(None) };
}

fn with_source<R>(src: &UpdateSource, f: impl FnOnce() -> R) -> R {
    SOURCE_OVERRIDE.with(|c| *c.borrow_mut() = Some(src.clone()));
    let r = f();
    SOURCE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    r
}

fn active_source() -> UpdateSource {
    SOURCE_OVERRIDE
        .with(|c| c.borrow().clone())
        .unwrap_or_else(UpdateSource::from_env)
}

pub fn releases_url() -> String {
    active_source().releases_url()
}

pub fn load_stored_source(data_dir: &Path) -> Result<UpdateSource> {
    let dir = DataDir::new(data_dir.to_path_buf());
    let path = dir.update_source();
    if !path.exists() {
        return Ok(UpdateSource::default());
    }
    if !dir.identity().exists() {
        return Ok(UpdateSource::default());
    }
    let ident = fs::read(dir.identity())?;
    let key = vault::key_from_identity_file(&ident)?;
    let plain = vault::open(&key, vault::PURPOSE_UPDATE_SOURCE, &fs::read(&path)?)?;
    Ok(parse_source_text(&String::from_utf8_lossy(&plain)))
}

pub fn save_stored_source(data_dir: &Path, source: &UpdateSource) -> Result<()> {
    let dir = DataDir::new(data_dir.to_path_buf());
    dir.ensure().map_err(|e| Error::storage(format!("data dir: {e}")))?;
    if !dir.identity().exists() {
        // Need a local identity to derive the vault key; mint one if the
        // user has not hosted or joined yet.
        DeviceIdentity::generate(false, "Local".to_string())?.save(&dir.identity())?;
    }
    let ident = fs::read(dir.identity())?;
    let key = vault::key_from_identity_file(&ident)?;
    let blob = vault::seal(&key, vault::PURPOSE_UPDATE_SOURCE, encode_source_text(source).as_bytes())?;
    crate::storage::atomic_write(&dir.update_source(), &blob)
        .map_err(|e| Error::storage(format!("update source: {e}")))
}

pub fn clear_stored_source(data_dir: &Path) -> Result<()> {
    let path = DataDir::new(data_dir.to_path_buf()).update_source();
    if path.exists() {
        fs::remove_file(&path).map_err(|e| Error::storage(format!("update source: {e}")))?;
    }
    Ok(())
}

fn parse_source_text(text: &str) -> UpdateSource {
    let mut src = UpdateSource::default();
    for raw in text.lines() {
        let line = raw.trim();
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        match k.trim() {
            "url" | "releases_url" => src.releases_url = Some(v.to_string()),
            "token" | "github_token" => src.github_token = Some(v.to_string()),
            _ => {}
        }
    }
    src
}

fn encode_source_text(src: &UpdateSource) -> String {
    format!(
        "url={}
token={}
",
        src.releases_url.as_deref().unwrap_or(""),
        src.github_token.as_deref().unwrap_or("")
    )
}

pub fn open_releases_page() -> Result<()> {
    open_url(RELEASES_PAGE)
}

/// One https address and nothing else: no other scheme (file:, ms-settings:, a custom
/// handler), no spaces or control characters that could carry a second argument.
fn is_web_url(url: &str) -> bool {
    url.len() > "https://".len()
        && url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"')
}

/// Opens an https page in the default browser. On Windows through ShellExecuteW, never a
/// command line: `cmd /C start "" url` ran whatever followed an `&` in the address.
pub fn open_url(url: &str) -> Result<()> {
    if !is_web_url(url) {
        let why = "only https pages open";
        return Err(Error::storage(format!("could not open {url}: {why}")));
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let (verb, target) = (wide("open"), wide(url));
        // SAFETY: NUL-terminated wide strings that outlive the call; no window, parameters or
        // directory.
        let r = unsafe {
            ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), target.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
        };
        // Values above 32 mean success.
        if r as isize > 32 {
            Ok(())
        } else {
            let why = format!("ShellExecuteW returned {}", r as isize);
            Err(Error::storage(format!("could not open {url}: {why}")))
        }
    }
    #[cfg(not(windows))]
    {
        let result = if cfg!(target_os = "macos") {
            Command::new("open").arg(url).status()
        } else {
            Command::new("xdg-open").arg(url).status()
        };
        match result {
            Ok(st) if st.success() => Ok(()),
            Ok(st) => Err(Error::storage(format!("could not open {url}: {st}"))),
            Err(e) => Err(Error::storage(format!("could not open {url}: {e}"))),
        }
    }
}

/// Check GitHub (or the configured URL) using env and the encrypted local store.
pub fn check_for_update(data_dir: &Path, current: &str) -> Result<Option<AvailableUpdate>> {
    let src = UpdateSource::resolve(Some(data_dir));
    with_source(&src, || check_for_update_with(default_http_get, current))
}

pub fn apply_update(data_dir: &Path, current: &str) -> Result<Release> {
    let src = UpdateSource::resolve(Some(data_dir));
    with_source(&src, || apply_update_with(default_http_get, current))
}

fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes" | "on"
    )
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub fn parse(text: &str) -> Result<Self> {
        let t = text.trim();
        let mut parts = t.strip_prefix(['v', 'V']).unwrap_or(t).split('.');
        let mut next_part = || {
            parts
                .next()
                .filter(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|part| part.parse().ok())
                .ok_or_else(|| Error::protocol(format!("unrecognized version: {text}")))
        };
        let major = next_part()?;
        let minor = next_part()?;
        let patch = next_part()?;
        if parts.next().is_some() {
            return Err(Error::protocol(format!("unrecognized version: {text}")));
        }
        Ok(Version {
            major,
            minor,
            patch,
        })
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub assets: Vec<Asset>,
    pub manifest: Option<Asset>,
    pub manifest_sig: Option<Asset>,
}

impl Release {
    fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.name.eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Debug)]
pub struct AvailableUpdate {
    pub release: Release,
    pub package: Asset,
    signed_asset: Option<crate::update_manifest::ManifestAsset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticodeInfo {
    pub status: String,
    pub thumbprint: String,
}

pub type HttpGet = fn(&str) -> Result<Vec<u8>>;

/// Parse GNU coreutils / shasum / GitHub-style SHA256SUMS text.
pub fn parse_sha256sums(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (hash, name) = if let Some(i) = line.find("  ") {
            (&line[..i], line[i + 2..].trim())
        } else if let Some(i) = line.find(" *") {
            (&line[..i], line[i + 2..].trim())
        } else if let Some(i) = line.find('\t') {
            (&line[..i], line[i + 1..].trim())
        } else {
            continue;
        };
        let hash = hash.trim().to_ascii_lowercase();
        if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) && !name.is_empty() {
            out.push((
                hash,
                Path::new(name)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            ));
        }
    }
    out
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let bytes =
        fs::read(path).map_err(|e| Error::storage(format!("read {}: {e}", path.display())))?;
    Ok(hex_lower(&Sha256::digest(bytes)))
}

pub fn verify_sha256(path: &Path, sums_text: &str) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::storage("update file has no name"))?;
    let want = parse_sha256sums(sums_text)
        .into_iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(name))
        .map(|(h, _)| h)
        .ok_or_else(|| Error::crypto(format!("SHA256SUMS.txt does not list {name}")))?;
    let got = sha256_file(path)?;
    if got != want {
        return Err(Error::crypto(format!(
            "SHA256 mismatch for {name}: expected {want}, got {got}"
        )));
    }
    Ok(())
}

pub fn normalize_thumbprint(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Accept a self-signed FreeSpeak installer when the signer thumbprint
/// matches the pin. Windows may report `NotTrusted` because the certificate
/// is not in the system store; that is expected and is not a reason to
/// reject. The production updater never requires store trust. A hash
/// mismatch is always rejected, even if the thumbprint is ours.
pub fn accept_authenticode(info: &AuthenticodeInfo, expected_thumbprint: &str) -> Result<()> {
    if info.status == "HashMismatch" {
        return Err(Error::crypto(
            "Installer signature is not valid (HashMismatch)",
        ));
    }
    // Only two answers from Windows are acceptable: the signature is valid, or
    // it is valid but chains to a certificate this PC does not trust yet (the
    // FreeSpeak certificate is self-issued and pinned below). Any other answer,
    // known or not, means the signature did not check out. The thumbprint alone
    // proves nothing: it is read from the file and the certificate is public.
    if !matches!(info.status.as_str(), "Valid" | "NotTrusted" | "UnknownError:0x800B0109") {
        return Err(Error::crypto(format!(
            "Installer signature is not valid ({})",
            info.status
        )));
    }
    let got = normalize_thumbprint(&info.thumbprint);
    let want = normalize_thumbprint(expected_thumbprint);
    if got.is_empty() {
        return Err(Error::crypto(format!(
            "Installer is not Authenticode-signed ({})",
            info.status
        )));
    }
    if got != want {
        return Err(Error::crypto(
            "Installer publisher certificate does not match the pinned FreeSpeak thumbprint",
        ));
    }
    Ok(())
}

pub fn verify_authenticode(path: &Path, expected_thumbprint: &str) -> Result<AuthenticodeInfo> {
    let info = authenticode_info(path).ok_or_else(|| {
        Error::crypto(format!(
            "could not read Authenticode info from {}",
            path.display()
        ))
    })?;
    accept_authenticode(&info, expected_thumbprint)?;
    Ok(info)
}

/// Windows: WinVerifyTrust + signer thumbprint. Other platforms: None
/// (installers are Windows-only).
pub fn authenticode_info(path: &Path) -> Option<AuthenticodeInfo> {
    #[cfg(windows)]
    {
        windows_authenticode::info(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

pub fn parse_releases_json(body: &str) -> Result<Vec<Release>> {
    use crate::giphy::json::{self, Value};

    let data = json::parse(body).ok_or_else(|| Error::protocol("invalid releases JSON"))?;
    let releases = match &data {
        Value::Arr(releases) => releases.as_slice(),
        Value::Obj(_) if data.get("tag_name").is_some() => std::slice::from_ref(&data),
        _ => return Err(Error::protocol("expected a release or release list")),
    };
    Ok(releases.iter().filter_map(release_from_json).collect())
}

fn release_from_json(release: &crate::giphy::json::Value) -> Option<Release> {
    use crate::giphy::json::Value;

    for flag in ["draft", "prerelease"] {
        if !matches!(release.get(flag), None | Some(Value::Bool(false))) {
            return None;
        }
    }
    let tag = release.get("tag_name")?.as_str()?.to_owned();
    let version = Version::parse(&tag).ok()?;
    let assets: Vec<_> = release
        .get("assets")?
        .as_array()?
        .iter()
        .filter_map(|asset| {
            let name = asset.get("name")?.as_str()?.to_owned();
            let url = asset
                .get("browser_download_url")
                .and_then(Value::as_str)
                .or_else(|| asset.get("url").and_then(Value::as_str))?
                .to_owned();
            Some(Asset { name, url })
        })
        .collect();
    let find = |name: &str| assets.iter().find(|a| a.name.eq_ignore_ascii_case(name)).cloned();
    let manifest = find(crate::update_manifest::MANIFEST_ASSET);
    let manifest_sig = find(crate::update_manifest::MANIFEST_SIG_ASSET);
    Some(Release {
        tag,
        version,
        assets,
        manifest,
        manifest_sig,
    })
}

pub(crate) fn json_string_after(hay: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let i = hay.find(&pat)?;
    let mut rest = hay[i + pat.len()..].trim_start();
    rest = rest.strip_prefix(':')?.trim_start();
    parse_json_string(rest)
}

fn parse_json_string(s: &str) -> Option<String> {
    let s = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let cp = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(cp)?);
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn newer_releases(mut releases: Vec<Release>, current: &str) -> Result<Vec<Release>> {
    let prerelease = current.split_once('-');
    let current = Version::parse(prerelease.map_or(current, |(core, _)| core))?;
    releases.retain(|r| r.version > current || (prerelease.is_some() && r.version == current));
    releases.sort_by(|left, right| right.version.cmp(&left.version));
    Ok(releases)
}

pub fn check_for_update_with(get: HttpGet, current: &str) -> Result<Option<AvailableUpdate>> {
    use crate::update_manifest::{current_arch, current_os, preferred_kind, verify_release_manifest};

    if updates_disabled() {
        return Ok(None);
    }
    let body = get(&releases_url())?;
    let text =
        String::from_utf8(body).map_err(|_| Error::protocol("releases response is not UTF-8"))?;
    let releases = newer_releases(parse_releases_json(&text)?, current)?;
    select_update(releases, current_os(), current_arch(), preferred_kind(),
        ci_flag("FREESPEAK_UPDATE_ALLOW_UNSIGNED"), |release| verify_release_manifest(get, release))
}

fn select_update(
    releases: Vec<Release>,
    os: &str,
    arch: &str,
    kind: &str,
    allow_unsigned_fixture: bool,
    verify: impl Fn(&Release) -> Result<crate::update_manifest::Manifest>,
) -> Result<Option<AvailableUpdate>> {
    let mut first_error = None;
    for release in releases {
        if os == "windows" && (release.asset(SETUP_ASSET).is_none() || release.asset(SUMS_ASSET).is_none()) {
            continue;
        }
        if release.manifest.is_none() && release.manifest_sig.is_none() && allow_unsigned_fixture {
            if let Some(package) = release.asset(SETUP_ASSET).filter(|_| release.asset(SUMS_ASSET).is_some()).cloned() {
                return Ok(Some(AvailableUpdate { release, package, signed_asset: None }));
            }
        }
        if release.manifest.is_none() && release.manifest_sig.is_none() {
            continue;
        }
        let mut manifest = match verify(&release) {
            Ok(manifest) => manifest,
            Err(error) => {
                first_error.get_or_insert(error);
                continue;
            }
        };
        manifest.assets.retain(|asset| release.asset(&asset.name).is_some()
            && (os != "windows" || asset.name.eq_ignore_ascii_case(SETUP_ASSET)));
        let Ok(asset) = crate::update_manifest::pick_asset_with_preference(&manifest, os, arch, kind) else {
            continue;
        };
        let package = release.asset(&asset.name).expect("matched a listed release asset").clone();
        return Ok(Some(AvailableUpdate { release, package, signed_asset: Some(asset.clone()) }));
    }
    first_error.map_or(Ok(None), Err)
}

/// Download for the progress bar: over https, curl writes to a temp file
/// whose size we watch (the total comes from a HEAD request).
pub(crate) fn download_with_progress(get: HttpGet, url: &str) -> Result<Vec<u8>> {
    set_progress("downloading", 0, 0);
    if !url.starts_with("https://") || !std::ptr::fn_addr_eq(get, default_http_get as HttpGet) {
        let b = get(url)?;
        update_too_large(b.len() as u64)?;
        set_progress("downloading", b.len() as u64, b.len() as u64);
        return Ok(b);
    }
    let total = content_length(url).unwrap_or(0);
    if total > MAX_UPDATE_BYTES {
        return update_too_large(total).map(|_| Vec::new());
    }
    set_progress("downloading", 0, total);
    let dir = private_stage_dir()?;
    let tmp = dir.join("download.part");
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = {
        let tmp = tmp.clone();
        let done = done.clone();
        std::thread::spawn(move || {
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                let n = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
                set_progress("downloading", n, total);
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        })
    };
    let res = curl_get_to(url, &tmp);
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = watcher.join();
    let read = res.and_then(|_| fs::read(&tmp).map_err(|e| Error::storage(format!("read download: {e}"))));
    // The folder held only this download; leave nothing behind in temp.
    let _ = fs::remove_dir_all(&dir);
    let b = read?;
    update_too_large(b.len() as u64)?;
    set_progress("downloading", b.len() as u64, b.len().max(total as usize) as u64);
    Ok(b)
}

#[cfg(target_os = "android")]
fn content_length(url: &str) -> Option<u64> {
    let body = android_https("HEAD", url, 8, None, 30).ok()?;
    std::str::from_utf8(&body).ok()?.parse().ok()
}

#[cfg(not(target_os = "android"))]
fn content_length(url: &str) -> Option<u64> {
    let out = run_curl(url, &["-sIL", "--max-time", "30"], Sink::Memory(1024 * 1024)).ok()?;
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<u64>().ok())
                .flatten()
        })
        .next_back()
}

fn auth_headers(url: &str) -> Vec<String> {
    let mut v = Vec::new();
    if is_github_url(url) {
        if let Some(token) = github_token() {
            v.push(format!("Authorization: Bearer {token}"));
            v.push("X-GitHub-Api-Version: 2022-11-28".into());
            if url.contains("/releases/assets/") || url.contains("/releases/download/") {
                v.push("Accept: application/octet-stream".into());
            } else {
                v.push("Accept: application/vnd.github+json".into());
            }
        }
    }
    v
}

/// Android's activity provides HTTPS through the platform trust store.
#[cfg(target_os = "android")]
type AndroidHttps = fn(&str, &str, &[String], u64, Option<&Path>, u32) -> Result<Vec<u8>>;

#[cfg(target_os = "android")]
static ANDROID_HTTPS: std::sync::OnceLock<AndroidHttps> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub fn set_android_https(transport: AndroidHttps) {
    let _ = ANDROID_HTTPS.set(transport);
}

#[cfg(target_os = "android")]
fn android_https(method: &str, url: &str, cap: u64, dest: Option<&Path>, timeout: u32) -> Result<Vec<u8>> {
    let transport = ANDROID_HTTPS.get().ok_or_else(|| Error::storage("Android update transport is unavailable"))?;
    transport(method, url, &auth_headers(url), cap, dest, timeout)
}

/// Where curl's download goes, and the most that may arrive.
#[cfg(any(not(target_os = "android"), test))]
enum Sink<'a> {
    Memory(u64),
    File(&'a Path, u64),
}

/// curl's options for one request. The headers, which can hold the token,
/// go in as a config on curl's standard input and never on its command
/// line, where other programs on the machine could read them.
fn curl_config(headers: &[String]) -> String {
    let mut cfg = String::new();
    for h in headers {
        cfg.push_str(&curl_config_line("header", h));
    }
    cfg
}

#[cfg(any(not(target_os = "android"), test))]
fn curl_args(extra: &[&str], max_file: u64, sink: &Sink) -> Vec<String> {
    let mut args: Vec<String> = extra.iter().map(|a| a.to_string()).collect();
    args.extend(["--max-filesize".into(), max_file.to_string(), "-A".into(), USER_AGENT.into(), "-K".into(), "-".into()]);
    if let Sink::File(dest, _) = sink {
        args.push("-o".into());
        args.push(dest.display().to_string());
    }
    args
}

/// Run curl and stop it as soon as more than the cap has arrived. An older
/// curl only enforces `--max-filesize` when the server states a length, so
/// the cap is also kept here, while the bytes come in, not after.
#[cfg(any(not(target_os = "android"), test))]
fn run_curl(url: &str, extra: &[&str], sink: Sink) -> Result<Vec<u8>> {
    use std::io::{Read, Write};
    let cap = match sink {
        Sink::Memory(c) | Sink::File(_, c) => c,
    };
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut cmd = Command::new(curl);
    cmd.args(curl_args(extra, cap, &sink)).arg(url);
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = hide_console(&mut cmd)
        .spawn()
        .map_err(|e| Error::storage(format!("could not run curl: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(curl_config(&auth_headers(url)).as_bytes());
    }
    let mut stderr = child.stderr.take();
    let err_reader = std::thread::spawn(move || {
        let mut e = Vec::new();
        if let Some(s) = stderr.as_mut() {
            let _ = s.take(64 * 1024).read_to_end(&mut e);
        }
        e
    });
    let mut body = Vec::new();
    let mut over = false;
    match sink {
        Sink::Memory(cap) => {
            if let Some(mut out) = child.stdout.take() {
                let mut buf = [0u8; 64 * 1024];
                loop {
                    match out.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if body.len() as u64 + n as u64 > cap {
                                over = true;
                                let _ = child.kill();
                                break;
                            }
                            body.extend_from_slice(&buf[..n]);
                        }
                    }
                }
            }
        }
        Sink::File(dest, cap) => loop {
            if fs::metadata(dest).map(|m| m.len()).unwrap_or(0) > cap {
                over = true;
                let _ = child.kill();
                break;
            }
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            }
        },
    }
    let status = child.wait().map_err(|e| Error::storage(format!("curl: {e}")))?;
    let err = String::from_utf8_lossy(&err_reader.join().unwrap_or_default()).into_owned();
    if let Sink::File(dest, _) = sink {
        let size = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        if over || size > cap || !status.success() {
            let _ = fs::remove_file(dest);
        }
        if over || size > cap {
            return update_too_large(size.max(cap + 1)).map(|_| Vec::new());
        }
    } else if over {
        return update_too_large(cap + 1).map(|_| Vec::new());
    }
    if !status.success() {
        let hint = if is_github_url(url)
            && github_token().is_none()
            && matches!(http_status_in(&err), Some(401 | 403 | 404))
        {
            " Open the releases page, or configure a token or custom update URL under Settings > About (Advanced) if this feed requires authentication."
        } else {
            ""
        };
        return Err(Error::storage(format!("curl failed ({status}): {err}{hint}")));
    }
    Ok(body)
}

/// Why a [`https_get_private`] request failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivateGetError {
    /// The HTTP status, when the server answered with an error.
    pub http_status: Option<u16>,
    pub too_large: bool,
    pub timed_out: bool,
    /// curl's own words, with the URL's query string never included.
    pub detail: String,
}

impl std::fmt::Display for PrivateGetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.too_large {
            write!(f, "the response was larger than allowed")
        } else if self.timed_out {
            write!(f, "the request timed out")
        } else if let Some(s) = self.http_status {
            write!(f, "the server answered HTTP {s}")
        } else {
            write!(f, "{}", self.detail)
        }
    }
}

/// One line of a curl config: `name = "value"`, quoted so a value can hold
/// any character but a line break, which would end the option early.
fn curl_config_line(name: &str, value: &str) -> String {
    let clean: String = value.chars().filter(|c| !c.is_control()).collect();
    let quoted = clean.replace('\\', "\\\\").replace('"', "\\\"");
    format!("{name} = \"{quoted}\"\n")
}

/// The config [`https_get_private`] hands curl on its standard input.
fn private_get_config(url: &str, proxy: Option<&str>) -> String {
    let mut cfg = curl_config_line("url", url);
    // An empty proxy overrides the environment. An empty noproxy list ensures
    // the environment cannot bypass an explicitly selected proxy.
    cfg.push_str(&curl_config_line("proxy", proxy.unwrap_or_default().trim()));
    cfg.push_str(&curl_config_line("noproxy", ""));
    cfg
}

/// The status in curl's `--fail` message ("The requested URL returned error: 403").
fn http_status_in(err: &str) -> Option<u16> {
    let at = err.find("returned error:")?;
    err[at + "returned error:".len()..]
        .trim_start()
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// One HTTPS GET for an opt-in network feature, such as GIF search, made
/// with the same curl the updater uses (FreeSpeak ships no TLS stack).
///
/// The URL, and the proxy if there is one, go to curl as a config on its
/// standard input and never on its command line, so an API key in the query
/// string cannot be read by other programs on the machine. Only https is
/// allowed, for redirects too. At most `cap` bytes are accepted (curl is
/// stopped as soon as more arrive), and the whole request ends after
/// `timeout_secs`. No cookies are kept and nothing else is sent.
pub fn https_get_private(
    url: &str,
    proxy: Option<&str>,
    cap: u64,
    timeout_secs: u32,
) -> std::result::Result<Vec<u8>, PrivateGetError> {
    use std::io::{Read, Write};
    let fail = |detail: String| PrivateGetError {
        http_status: None,
        too_large: false,
        timed_out: false,
        detail,
    };
    if !url.starts_with("https://") {
        return Err(fail("only https addresses are allowed".into()));
    }
    if proxy.is_some_and(|p| p.trim().chars().any(char::is_control)) {
        return Err(fail("the configured proxy address is invalid".into()));
    }
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let timeout = timeout_secs.max(1).to_string();
    let connect = timeout_secs.clamp(1, 10).to_string();
    let cap_s = cap.to_string();
    let mut cmd = Command::new(curl);
    cmd.args([
        // As the first argument this prevents curl from loading its config file.
        "-q",
        "-sS",
        "--fail",
        "-L",
        "--max-redirs",
        "3",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        connect.as_str(),
        "--max-time",
        timeout.as_str(),
        "--max-filesize",
        cap_s.as_str(),
        "-A",
        USER_AGENT,
        "-K",
        "-",
    ]);
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = hide_console(&mut cmd)
        .spawn()
        .map_err(|e| fail(format!("could not run curl: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(private_get_config(url, proxy).as_bytes());
    }
    let mut stderr = child.stderr.take();
    let err_reader = std::thread::spawn(move || {
        let mut e = Vec::new();
        if let Some(s) = stderr.as_mut() {
            let _ = s.take(16 * 1024).read_to_end(&mut e);
        }
        e
    });
    let mut body = Vec::new();
    let mut over = false;
    if let Some(mut out) = child.stdout.take() {
        let mut buf = [0u8; 64 * 1024];
        loop {
            match out.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if body.len() as u64 + n as u64 > cap {
                        over = true;
                        let _ = child.kill();
                        break;
                    }
                    body.extend_from_slice(&buf[..n]);
                }
            }
        }
    }
    let status = child.wait().map_err(|e| fail(format!("curl: {e}")))?;
    let err = String::from_utf8_lossy(&err_reader.join().unwrap_or_default()).into_owned();
    // curl names no URL in these messages, but a query string must never
    // reach a log or the screen, so anything that looks like one is cut.
    let detail: String = err
        .lines()
        .map(|l| l.split('?').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    // Exit 63 is curl's own --max-filesize refusal.
    if over || status.code() == Some(63) {
        return Err(PrivateGetError { too_large: true, ..fail(detail) });
    }
    if status.code() == Some(28) {
        return Err(PrivateGetError { timed_out: true, ..fail(detail) });
    }
    if !status.success() {
        return Err(PrivateGetError { http_status: http_status_in(&err), ..fail(detail) });
    }
    Ok(body)
}

fn curl_get_to(url: &str, dest: &Path) -> Result<()> {
    #[cfg(target_os = "android")]
    let result = android_https("GET", url, MAX_UPDATE_BYTES, Some(dest), 600);
    #[cfg(not(target_os = "android"))]
    let result = run_curl(url, &["-fsSL", "--max-time", "600"], Sink::File(dest, MAX_UPDATE_BYTES));
    result.map(|_| ())
}

pub fn default_http_get(url: &str) -> Result<Vec<u8>> {
    if url.starts_with("https://") {
        curl_get(url)
    } else if url.starts_with("http://") {
        http_plain_get(url, 0)
    } else {
        Err(Error::protocol(format!("unsupported update URL: {url}")))
    }
}

fn github_token() -> Option<String> {
    active_source().github_token()
}

/// True only for an https URL whose host is exactly one of GitHub's. The
/// token is sent nowhere else: a look-alike path or a plain-http address
/// must not receive it.
/// True in a build made for the project's own tests (the `ci-hooks` feature,
/// or any debug build). A build made for people to use has no switch that
/// turns off a check, so nothing running beside it can flip one.
pub const CI_HOOKS: bool = cfg!(any(feature = "ci-hooks", debug_assertions));

/// A test switch read from the environment. Always off outside a test build.
pub(crate) fn ci_flag(name: &str) -> bool {
    CI_HOOKS && env_flag(name)
}

/// A new folder for one update, owned by this user and created here.
///
/// The name is random and the folder is created, never reused: if something
/// with that name already exists the attempt fails and another name is tried.
/// On a shared machine that stops another user from preparing the folder (or
/// a link in its place) and swapping the package after it has been checked.
pub(crate) fn private_stage_dir() -> Result<PathBuf> {
    private_temp_dir("freespeak-update")
}

/// A new folder under the temporary directory that only this user can open,
/// named `<prefix>-<random>`. See [`private_stage_dir`].
pub(crate) fn private_temp_dir(prefix: &str) -> Result<PathBuf> {
    private_temp_dir_in(&std::env::temp_dir(), prefix)
}

/// Create staging beside a destination so publishing it can use a rename.
pub(crate) fn private_temp_dir_in(parent: &Path, prefix: &str) -> Result<PathBuf> {
    for _ in 0..8 {
        let tag: String = crate::identity::random_bytes::<8>()?.iter().map(|b| format!("{b:02x}")).collect();
        let dir = parent.join(format!("{prefix}-{tag}"));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => {
                #[cfg(windows)]
                if let Err(err) = crate::storage::create_private_dir(&dir) {
                    let _ = fs::remove_dir(&dir);
                    return Err(Error::storage(format!("update folder permissions: {err}")));
                }
                return Ok(dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::storage(format!("update folder: {e}"))),
        }
    }
    Err(Error::storage("could not create a private update folder"))
}

/// At start: remove this user's update folders older than a day. The
/// installer, APK or AppImage staged there is not needed once it has run.
pub fn remove_stale_stage_dirs() {
    remove_stale_stage_dirs_in(&std::env::temp_dir(), Duration::from_secs(24 * 60 * 60));
}

fn remove_stale_stage_dirs_in(root: &Path, max_age: Duration) {
    let Ok(entries) = fs::read_dir(root) else { return };
    for e in entries.flatten() {
        if !e.file_name().to_string_lossy().starts_with("freespeak-update-") {
            continue;
        }
        // symlink_metadata: a link planted under that name is never followed.
        let Ok(meta) = fs::symlink_metadata(e.path()) else { continue };
        if !meta.is_dir() {
            continue;
        }
        // In a shared temp folder, only our own folders are ours to remove.
        // (Windows gives each user a temp folder of their own.)
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: getuid has no preconditions.
            if meta.uid() != unsafe { libc::getuid() } {
                continue;
            }
        }
        let old = meta.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age >= max_age);
        if old {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// On Windows a release must carry the signed manifest. Test builds may go
/// without, because the release tests serve bare releases.
/// Where the last installer was staged. Tests read it back.
static LAST_STAGED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

pub fn last_staged() -> Option<PathBuf> {
    LAST_STAGED.lock().ok().and_then(|g| g.clone())
}

fn is_github_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    matches!(host, "api.github.com" | "github.com" | "objects.githubusercontent.com")
}

fn curl_get(url: &str) -> Result<Vec<u8>> {
    #[cfg(target_os = "android")]
    return android_https("GET", url, 8 * 1024 * 1024, None, 120);
    #[cfg(not(target_os = "android"))]
    run_curl(url, &["-fsSL", "--max-time", "120"], Sink::Memory(MAX_UPDATE_BYTES))
}

fn http_plain_get(url: &str, hops: u8) -> Result<Vec<u8>> {
    if hops > 5 {
        return Err(Error::protocol("too many HTTP redirects"));
    }
    let (host, port, path) = split_http_url(url)?;
    let mut stream = TcpStream::connect((host.as_str(), port))
        .map_err(|e| Error::storage(format!("connect {host}:{port}: {e}")))?;
    stream.set_read_timeout(Some(Duration::from_secs(60))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {USER_AGENT}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| Error::storage(format!("write request: {e}")))?;
    let (header, mut body) = read_http_headers(&mut stream)?;
    let status = header
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if (300..400).contains(&status) {
        let location = header.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.eq_ignore_ascii_case("location") {
                Some(v.trim().to_string())
            } else {
                None
            }
        });
        if let Some(loc) = location {
            let next = if loc.starts_with("http://") || loc.starts_with("https://") {
                loc
            } else if loc.starts_with('/') {
                format!("http://{host}:{port}{loc}")
            } else {
                loc
            };
            if next.starts_with("https://") {
                return curl_get(&next);
            }
            return http_plain_get(&next, hops + 1);
        }
    }
    if status != 200 {
        return Err(Error::storage(format!("GET {url} returned HTTP {status}")));
    }
    if let Some(cl) = header_content_length(&header) {
        update_too_large(cl)?;
    }
    update_too_large(body.len() as u64)?;
    let mut tmp = [0u8; 8192];
    let limit = MAX_UPDATE_BYTES as usize;
    loop {
        let n = stream
            .read(&mut tmp)
            .map_err(|e| Error::storage(format!("read response from {url}: {e}")))?;
        if n == 0 {
            break;
        }
        if body.len().saturating_add(n) > limit {
            update_too_large(body.len().saturating_add(n) as u64)?;
            return Err(Error::storage("update download exceeds 512 MiB"));
        }
        body.extend_from_slice(&tmp[..n]);
    }
    update_too_large(body.len() as u64)?;
    Ok(body)
}

fn header_content_length(header: &str) -> Option<u64> {
    header.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| v.trim().parse::<u64>().ok())
            .flatten()
    })
}

/// Read through the header terminator. The returned body is whatever arrived
/// in the same packets. A Content-Length above the cap is refused by the caller
/// before this function is asked to keep reading.
fn read_http_headers(stream: &mut TcpStream) -> Result<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_cap = 64 * 1024;
    loop {
        if buf.len() > header_cap {
            return Err(Error::protocol("HTTP headers exceed 64 KiB"));
        }
        let n = stream
            .read(&mut tmp)
            .map_err(|e| Error::storage(format!("read response: {e}")))?;
        if n == 0 {
            return Err(Error::protocol("HTTP response is missing a header terminator"));
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(header_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let header = std::str::from_utf8(&buf[..header_end])
                .map_err(|_| Error::protocol("HTTP headers are not UTF-8"))?
                .to_string();
            let body = buf[header_end + 4..].to_vec();
            return Ok((header, body));
        }
    }
}

fn split_http_url(url: &str) -> Result<(String, u16, String)> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| Error::protocol(format!("not an http URL: {url}")))?;
    let (hostport, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let (host, port) = if let Some((h, p)) = hostport.split_once(':') {
        let port = p
            .parse()
            .map_err(|_| Error::protocol(format!("bad port in {url}")))?;
        (h.to_string(), port)
    } else {
        (hostport.to_string(), 80)
    };
    Ok((host, port, path))
}

pub fn apply_update_with(get: HttpGet, current: &str) -> Result<Release> {
    set_progress("checking", 0, 0);
    let AvailableUpdate { release: rel, package, signed_asset } = check_for_update_with(get, current)?
        .ok_or_else(|| Error::protocol("already on the latest version"))?;
    if !cfg!(windows) {
        if let Some(asset) = &signed_asset {
            crate::update_manifest::apply_manifest_update(get, asset, &package.url)?;
            return Ok(rel);
        }
    }
    let sums = rel.asset(SUMS_ASSET).ok_or_else(|| Error::protocol("SHA256SUMS.txt does not list FreeSpeakSetup.exe"))?;
    let sums = get(&sums.url)?;
    let sums_text =
        String::from_utf8(sums).map_err(|_| Error::protocol("SHA256SUMS.txt is not UTF-8"))?;
    if parse_sha256sums(&sums_text)
        .iter()
        .all(|(_, n)| !n.eq_ignore_ascii_case(SETUP_ASSET))
    {
        return Err(Error::crypto(
            "SHA256SUMS.txt does not list FreeSpeakSetup.exe",
        ));
    }
    let bytes = download_with_progress(get, &package.url)?;
    set_progress("verifying", bytes.len() as u64, bytes.len() as u64);
    if let Some(asset) = &signed_asset {
        let got: String = crate::transfer::sha256_bytes(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if got != asset.sha256 {
            return Err(Error::crypto("the installer does not match the signed manifest"));
        }
    }
    let dir = private_stage_dir()?;
    let setup = dir.join(SETUP_ASSET);
    fs::write(&setup, &bytes).map_err(|e| Error::storage(format!("write setup: {e}")))?;
    if let Ok(mut last) = LAST_STAGED.lock() {
        *last = Some(setup.clone());
    }
    verify_sha256(&setup, &sums_text)?;
    if !ci_flag("FREESPEAK_UPDATE_ALLOW_UNSIGNED") {
        verify_authenticode(&setup, CERT_THUMBPRINT)?;
    }
    run_installer(&setup)?;
    Ok(rel)
}

/// Where an in-app update is, for FreeSpeak's own progress bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateProgress {
    /// "checking", "downloading", "verifying", "installing", or "" when idle.
    pub phase: String,
    pub done: u64,
    /// 0 when the size is not known yet.
    pub total: u64,
}

static PROGRESS: std::sync::Mutex<Option<UpdateProgress>> = std::sync::Mutex::new(None);

fn set_progress(phase: &str, done: u64, total: u64) {
    if let Ok(mut g) = PROGRESS.lock() {
        *g = Some(UpdateProgress {
            phase: phase.into(),
            done,
            total,
        });
    }
}

/// Current in-app update progress.
pub fn update_progress() -> UpdateProgress {
    PROGRESS
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default()
}

static DETACHED_INSTALL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// GUI updates start Setup and return at once, so FreeSpeak can close
/// itself and Setup can replace it (then relaunch it). The CLI keeps
/// waiting for Setup so scripts see its exit code.
pub fn set_detached_install(on: bool) {
    DETACHED_INSTALL.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// Keep console helpers (curl) from flashing a window when FreeSpeak (a
/// GUI app) starts them on Windows.
/// CI on a real PC (`FREESPEAK_CI_QUIET=1`): windows open off-screen, never
/// take focus or the taskbar, and no tray icon or balloon appears, so a
/// test run cannot interrupt whoever is using the machine.
pub fn ci_quiet() -> bool {
    let on = std::env::var("FREESPEAK_CI_QUIET").is_ok_and(|v| v.trim() == "1");
    if on {
        apply_ci_error_mode();
    }
    on
}

/// Suppress WER/critical-error dialogs for this CI process only. Does not
/// change system settings.
fn apply_ci_error_mode() {
    #[cfg(windows)]
    windows_error_mode::apply();
}

#[cfg(windows)]
mod windows_error_mode {
    use std::sync::atomic::{AtomicBool, Ordering};

    const SEM_FAILCRITICALERRORS: u32 = 0x0001;
    const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;
    const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetErrorMode(u_mode: u32) -> u32;
    }

    pub fn apply() {
        static ONCE: AtomicBool = AtomicBool::new(false);
        if ONCE.swap(true, Ordering::SeqCst) {
            return;
        }
        unsafe {
            SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        }
    }
}

pub fn hide_console(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

static RELAUNCH_AFTER_INSTALL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Ask Setup to start FreeSpeak again after a silent update (the GUI sets
/// this; the CLI and CI do not, so no window opens on a test machine). The
/// relaunch passes `--wait-instance`, so the new window waits for the old
/// one to close instead of handing off to it, plus the original arguments
/// recorded by [`set_relaunch_from_current_process`].
pub fn set_relaunch_after_install(on: bool) {
    RELAUNCH_AFTER_INSTALL.store(on, std::sync::atomic::Ordering::SeqCst);
}

static RELAUNCH_ARGS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Arguments Setup should pass to the relaunched process, not including
/// the program name or `--wait-instance` (Setup adds that itself).
pub fn set_relaunch_args(args: Vec<String>) {
    if let Ok(mut guard) = RELAUNCH_ARGS.lock() {
        *guard = args;
    }
}

/// Record this process's arguments so a silent update relaunches the same
/// way. `--wait-instance` is dropped (Setup adds it). When `--data` is
/// missing, `data_dir` is added so the new process does not depend on
/// `FREESPEAK_DATA` being inherited through Setup.
pub fn set_relaunch_from_current_process(data_dir: &Path) {
    set_relaunch_args(preserve_relaunch_args(
        std::env::args().skip(1),
        data_dir,
    ));
}

fn preserve_relaunch_args<I, S>(args: I, data_dir: &Path) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Vec::new();
    let mut saw_data = false;
    let mut iter = args.into_iter();
    while let Some(raw) = iter.next() {
        let a = raw.as_ref();
        if a == "--wait-instance" {
            continue;
        }
        if a == "--data" {
            let Some(v) = iter.next() else {
                continue;
            };
            let v = v.as_ref();
            if v.is_empty() || v.contains('\n') || v.contains('\r') {
                continue;
            }
            saw_data = true;
            out.push("--data".to_string());
            out.push(v.to_string());
            continue;
        }
        if let Some(rest) = a.strip_prefix("--data=") {
            if rest.is_empty() || rest.contains('\n') || rest.contains('\r') {
                continue;
            }
            saw_data = true;
            out.push("--data".to_string());
            out.push(rest.to_string());
            continue;
        }
        if a.is_empty() || a.contains('\n') || a.contains('\r') {
            continue;
        }
        out.push(a.to_string());
    }
    if !saw_data {
        let shown = data_dir.display().to_string();
        if !shown.is_empty() && !shown.contains('\n') && !shown.contains('\r') {
            out.push("--data".to_string());
            out.push(shown);
        }
    }
    out
}

/// One argument per line, UTF-8 with a BOM so Inno Setup reads Unicode paths.
fn write_relaunch_file(args: &[String]) -> Option<std::path::PathBuf> {
    if args.is_empty() || args.iter().any(|a| a.contains('\n') || a.contains('\r')) {
        return None;
    }
    // A new private folder: a guessable name in the shared temp folder could
    // be prepared by someone else, and Setup runs what the file says.
    let path = private_stage_dir().ok()?.join("relaunch.txt");
    let mut body = String::from("\u{feff}");
    for a in args {
        body.push_str(a);
        body.push('\n');
    }
    fs::write(&path, body.as_bytes()).ok()?;
    Some(path)
}

fn installer_args() -> Vec<String> {
    let mut v = vec![
        "/VERYSILENT".to_string(),
        "/SUPPRESSMSGBOXES".to_string(),
        "/NORESTART".to_string(),
        "/CLOSEAPPLICATIONS".to_string(),
    ];
    if RELAUNCH_AFTER_INSTALL.load(std::sync::atomic::Ordering::SeqCst) {
        v.push("/RELAUNCH=1".to_string());
        let args = RELAUNCH_ARGS
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if let Some(path) = write_relaunch_file(&args) {
            // Rust quotes this for CreateProcess, so a space in the temp
            // path stays one Inno parameter.
            v.push(format!("/RELAUNCHFILE={}", path.display()));
        }
    }
    v
}

fn run_installer(setup: &Path) -> Result<()> {
    if env_flag("FREESPEAK_UPDATE_SKIP_OPEN") {
        return Ok(());
    }
    if !cfg!(windows) {
        return Ok(());
    }
    set_progress("installing", 0, 0);
    if DETACHED_INSTALL.load(std::sync::atomic::Ordering::SeqCst) {
        Command::new(setup)
            .args(installer_args())
            .spawn()
            .map_err(|e| Error::storage(format!("could not start installer: {e}")))?;
        return Ok(());
    }
    let status = Command::new(setup)
        .args(installer_args())
        .status()
        .map_err(|e| Error::storage(format!("could not start installer: {e}")))?;
    if !status.success() {
        return Err(Error::storage(format!("installer exited with {status}")));
    }
    Ok(())
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(windows)]
mod windows_authenticode {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    use super::AuthenticodeInfo;

    const CERT_QUERY_OBJECT_FILE: u32 = 1;
    const CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED: u32 = 0x0000_0400;
    const CERT_QUERY_FORMAT_FLAG_BINARY: u32 = 0x0000_0002;
    const CMSG_SIGNER_INFO_PARAM: u32 = 6;
    const CERT_HASH_PROP_ID: u32 = 3;
    const CERT_FIND_SUBJECT_CERT: u32 = 0x000B_0000;
    const X509_ASN_ENCODING: u32 = 0x0000_0001;
    const PKCS_7_ASN_ENCODING: u32 = 0x0001_0000;
    const ENCODING: u32 = X509_ASN_ENCODING | PKCS_7_ASN_ENCODING;

    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_NONE: u32 = 0;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const WTD_REVOCATION_CHECK_NONE: u32 = 0x10;
    const WTD_CACHE_ONLY_URL_RETRIEVAL: u32 = 0x1000;

    const TRUST_E_NOSIGNATURE: u32 = 0x800B_0100;
    const TRUST_E_BAD_DIGEST: u32 = 0x8009_6010;
    const TRUST_E_SUBJECT_NOT_TRUSTED: u32 = 0x800B_0004;
    const CERT_E_UNTRUSTEDROOT: u32 = 0x800B_0109;
    const CERT_E_CHAINING: u32 = 0x800B_010A;
    const CERT_E_EXPIRED: u32 = 0x800B_0101;
    const CERT_E_CRITICAL: u32 = 0x800B_010C;
    const CERT_E_WRONG_USAGE: u32 = 0x800B_0110;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // WINTRUST_ACTION_GENERIC_VERIFY_V2
    const WINTRUST_ACTION_GENERIC_VERIFY_V2: Guid = Guid {
        data1: 0x00AA_C56B,
        data2: 0xCD44,
        data3: 0x11D0,
        data4: [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE],
    };

    #[repr(C)]
    struct CryptIntegerBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[repr(C)]
    struct CryptAlgorithmIdentifier {
        psz_obj_id: *mut i8,
        parameters: CryptIntegerBlob,
    }

    #[repr(C)]
    struct CryptAttributes {
        c_attr: u32,
        rg_attr: *mut c_void,
    }

    #[repr(C)]
    struct CmsgSignerInfo {
        dw_version: u32,
        issuer: CryptIntegerBlob,
        serial_number: CryptIntegerBlob,
        hash_algorithm: CryptAlgorithmIdentifier,
        hash_encryption_algorithm: CryptAlgorithmIdentifier,
        encrypted_hash: CryptIntegerBlob,
        auth_attrs: CryptAttributes,
        unauth_attrs: CryptAttributes,
    }

    /// Leading fields of CERT_INFO, enough for CERT_FIND_SUBJECT_CERT.
    #[repr(C)]
    struct CertInfoFind {
        dw_version: u32,
        serial_number: CryptIntegerBlob,
        signature_algorithm: CryptAlgorithmIdentifier,
        issuer: CryptIntegerBlob,
    }

    #[repr(C)]
    struct WinTrustFileInfo {
        cb_struct: u32,
        pcwsz_file_path: *const u16,
        h_file: *mut c_void,
        pg_known_subject: *mut c_void,
    }

    /// Layout matches the Windows SDK WINTRUST_DATA on x86 and x64
    /// (`#[repr(C)]` supplies the same pointer-alignment padding MSVC uses).
    #[repr(C)]
    struct WinTrustData {
        cb_struct: u32,
        p_policy_callback_data: *mut c_void,
        p_sip_client_data: *mut c_void,
        dw_ui_choice: u32,
        fdw_revocation_checks: u32,
        dw_union_choice: u32,
        p_file: *mut WinTrustFileInfo,
        dw_state_action: u32,
        h_wvt_state_data: *mut c_void,
        pwsz_url_reference: *const u16,
        dw_prov_flags: u32,
        dw_ui_context: u32,
        p_signature_settings: *mut c_void,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptQueryObject(
            dw_object_type: u32,
            pv_object: *const c_void,
            dw_expected_content_type_flags: u32,
            dw_expected_format_type_flags: u32,
            dw_flags: u32,
            pdw_msg_and_cert_encoding_type: *mut u32,
            pdw_content_type: *mut u32,
            pdw_format_type: *mut u32,
            ph_cert_store: *mut *mut c_void,
            ph_msg: *mut *mut c_void,
            ppv_context: *mut *mut c_void,
        ) -> i32;
        fn CryptMsgGetParam(
            h_crypt_msg: *mut c_void,
            dw_param_type: u32,
            dw_index: u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
        fn CryptMsgClose(h_crypt_msg: *mut c_void) -> i32;
        fn CertFindCertificateInStore(
            h_cert_store: *mut c_void,
            dw_cert_encoding_type: u32,
            dw_find_flags: u32,
            dw_find_type: u32,
            pv_find_para: *const c_void,
            p_prev_cert_context: *mut c_void,
        ) -> *mut c_void;
        fn CertGetCertificateContextProperty(
            p_cert_context: *const c_void,
            dw_prop_id: u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
        fn CertFreeCertificateContext(p_cert_context: *const c_void) -> i32;
        fn CertCloseStore(h_cert_store: *mut c_void, dw_flags: u32) -> i32;
    }

    #[link(name = "wintrust")]
    extern "system" {
        fn WinVerifyTrust(
            hwnd: *mut c_void,
            pg_action_id: *const Guid,
            p_wvt_data: *mut c_void,
        ) -> i32;
    }

    fn wide_path(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn trust_status(hresult: i32) -> String {
        let code = hresult as u32;
        if code == 0 {
            return "Valid".into();
        }
        if code == TRUST_E_NOSIGNATURE {
            return "NotSigned".into();
        }
        if code == TRUST_E_BAD_DIGEST {
            return "HashMismatch".into();
        }
        if matches!(
            code,
            TRUST_E_SUBJECT_NOT_TRUSTED
                | CERT_E_UNTRUSTEDROOT
                | CERT_E_CHAINING
                | CERT_E_EXPIRED
                | CERT_E_CRITICAL
                | CERT_E_WRONG_USAGE
        ) {
            return "NotTrusted".into();
        }
        format!("UnknownError:0x{code:08X}")
    }

    fn signer_thumbprint(path: &Path) -> Result<String, ()> {
        let wide = wide_path(path);
        let mut encoding = 0u32;
        let mut content_type = 0u32;
        let mut format_type = 0u32;
        let mut store: *mut c_void = ptr::null_mut();
        let mut msg: *mut c_void = ptr::null_mut();
        let ok = unsafe {
            CryptQueryObject(
                CERT_QUERY_OBJECT_FILE,
                wide.as_ptr() as *const c_void,
                CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
                CERT_QUERY_FORMAT_FLAG_BINARY,
                0,
                &mut encoding,
                &mut content_type,
                &mut format_type,
                &mut store,
                &mut msg,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(());
        }
        let result = (|| {
            let mut needed = 0u32;
            let size_ok = unsafe {
                CryptMsgGetParam(msg, CMSG_SIGNER_INFO_PARAM, 0, ptr::null_mut(), &mut needed)
            };
            if size_ok == 0 || needed == 0 {
                return Err(());
            }
            let mut buf = vec![0u8; needed as usize];
            let data_ok = unsafe {
                CryptMsgGetParam(
                    msg,
                    CMSG_SIGNER_INFO_PARAM,
                    0,
                    buf.as_mut_ptr() as *mut c_void,
                    &mut needed,
                )
            };
            if data_ok == 0 {
                return Err(());
            }
            if (needed as usize) < std::mem::size_of::<CmsgSignerInfo>() {
                return Err(());
            }
            let info = unsafe { ptr::read_unaligned(buf.as_ptr() as *const CmsgSignerInfo) };
            let find = CertInfoFind {
                dw_version: 0,
                serial_number: info.serial_number,
                signature_algorithm: CryptAlgorithmIdentifier {
                    psz_obj_id: ptr::null_mut(),
                    parameters: CryptIntegerBlob {
                        cb_data: 0,
                        pb_data: ptr::null_mut(),
                    },
                },
                issuer: info.issuer,
            };
            let ctx = unsafe {
                CertFindCertificateInStore(
                    store,
                    ENCODING,
                    0,
                    CERT_FIND_SUBJECT_CERT,
                    &find as *const CertInfoFind as *const c_void,
                    ptr::null_mut(),
                )
            };
            if ctx.is_null() {
                return Err(());
            }
            let thumb = (|| {
                let mut size = 0u32;
                let size_ok = unsafe {
                    CertGetCertificateContextProperty(
                        ctx,
                        CERT_HASH_PROP_ID,
                        ptr::null_mut(),
                        &mut size,
                    )
                };
                if size_ok == 0 || size == 0 {
                    return Err(());
                }
                let mut digest = vec![0u8; size as usize];
                let data_ok = unsafe {
                    CertGetCertificateContextProperty(
                        ctx,
                        CERT_HASH_PROP_ID,
                        digest.as_mut_ptr() as *mut c_void,
                        &mut size,
                    )
                };
                if data_ok == 0 {
                    return Err(());
                }
                Ok(digest[..size as usize]
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<String>())
            })();
            unsafe {
                CertFreeCertificateContext(ctx);
            }
            thumb
        })();
        unsafe {
            if !msg.is_null() {
                CryptMsgClose(msg);
            }
            if !store.is_null() {
                CertCloseStore(store, 0);
            }
        }
        result
    }

    fn win_verify_trust(path: &Path) -> i32 {
        let wide = wide_path(path);
        let mut file_info = WinTrustFileInfo {
            cb_struct: std::mem::size_of::<WinTrustFileInfo>() as u32,
            pcwsz_file_path: wide.as_ptr(),
            h_file: ptr::null_mut(),
            pg_known_subject: ptr::null_mut(),
        };
        let mut data = WinTrustData {
            cb_struct: std::mem::size_of::<WinTrustData>() as u32,
            p_policy_callback_data: ptr::null_mut(),
            p_sip_client_data: ptr::null_mut(),
            dw_ui_choice: WTD_UI_NONE,
            fdw_revocation_checks: WTD_REVOKE_NONE,
            dw_union_choice: WTD_CHOICE_FILE,
            p_file: &mut file_info,
            dw_state_action: WTD_STATEACTION_VERIFY,
            h_wvt_state_data: ptr::null_mut(),
            pwsz_url_reference: ptr::null(),
            dw_prov_flags: WTD_REVOCATION_CHECK_NONE | WTD_CACHE_ONLY_URL_RETRIEVAL,
            dw_ui_context: 0,
            p_signature_settings: ptr::null_mut(),
        };
        let policy = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let result = unsafe {
            WinVerifyTrust(
                ptr::null_mut(),
                &policy,
                &mut data as *mut WinTrustData as *mut c_void,
            )
        };
        data.dw_state_action = WTD_STATEACTION_CLOSE;
        unsafe {
            WinVerifyTrust(
                ptr::null_mut(),
                &policy,
                &mut data as *mut WinTrustData as *mut c_void,
            );
        }
        result
    }

    pub fn info(path: &Path) -> Option<AuthenticodeInfo> {
        if !path.is_file() {
            return None;
        }
        let status = trust_status(win_verify_trust(path));
        let thumbprint = signer_thumbprint(path).unwrap_or_default();
        Some(AuthenticodeInfo { status, thumbprint })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_addresses_are_opened() {
        assert!(is_web_url(RELEASES_PAGE) && is_web_url(crate::giphy::DEVELOPERS_URL));
        assert!(is_web_url("https://example.com/?a=1&b=2"));
        for bad in [
            "http://example.com/",
            "file:///C:/Windows/System32/calc.exe",
            "ms-settings:privacy",
            "freespeak-invite:abc",
            "https://example.com/ & calc",
            "https://example.com/\"&calc",
            "https://example.com/\n",
            "https://",
        ] {
            assert!(!is_web_url(bad), "{bad}");
            // Refused before anything is started.
            assert!(open_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn relaunch_args_keep_data_and_drop_wait_instance() {
        let dir = Path::new(r"C:\ci\freespeak-data");
        let args = preserve_relaunch_args(
            ["--wait-instance", "--minimized", "--data", r"D:\room", "--e2e-marker"],
            dir,
        );
        assert_eq!(
            args,
            vec![
                "--minimized".to_string(),
                "--data".to_string(),
                r"D:\room".to_string(),
                "--e2e-marker".to_string(),
            ]
        );
        let injected = preserve_relaunch_args(["gui", "--minimized"], dir);
        assert_eq!(
            injected,
            vec![
                "gui".to_string(),
                "--minimized".to_string(),
                "--data".to_string(),
                r"C:\ci\freespeak-data".to_string(),
            ]
        );
        let equals = preserve_relaunch_args(["--data=E:\\keep"], dir);
        assert_eq!(
            equals,
            vec!["--data".to_string(), r"E:\keep".to_string()]
        );
        let path = write_relaunch_file(&injected).expect("relaunch file");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with('\u{feff}'));
        assert!(text.contains("--minimized\n"));
        assert!(text.contains("--data\n"));
        assert!(text.contains("C:\\ci\\freespeak-data\n"));
        // In a fresh private folder of its own, not a guessable name in temp.
        let folder = path.parent().unwrap();
        assert!(folder.file_name().unwrap().to_string_lossy().starts_with("freespeak-update-"));
        assert_ne!(folder, std::env::temp_dir());
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn only_old_update_folders_are_removed_at_start() {
        let root = private_temp_dir("fs-stale-test").unwrap();
        for name in ["freespeak-update-old", "other-folder"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        fs::write(root.join("freespeak-update-old").join("FreeSpeakSetup.exe"), b"x").unwrap();
        fs::write(root.join("freespeak-update-file"), b"not a folder").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        // A day old is not old yet.
        remove_stale_stage_dirs_in(&root, Duration::from_secs(24 * 60 * 60));
        assert!(root.join("freespeak-update-old").is_dir());
        remove_stale_stage_dirs_in(&root, Duration::ZERO);
        assert!(!root.join("freespeak-update-old").exists());
        assert!(root.join("other-folder").is_dir());
        assert!(root.join("freespeak-update-file").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn version_order() {
        assert!(Version::parse("0.1.1").unwrap() > Version::parse("v0.1.0").unwrap());
        assert!(Version::parse("0.2.0").unwrap() > Version::parse("0.1.9").unwrap());
        assert_eq!(
            Version::parse("0.1.0").unwrap(),
            Version::parse("v0.1.0").unwrap()
        );
    }

    #[test]
    fn sums_and_hash() {
        let dir = std::env::temp_dir().join(format!("fs-sums-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("FreeSpeakSetup.exe");
        fs::write(&path, b"hello").unwrap();
        let hash = sha256_file(&path).unwrap();
        assert_eq!(hash.len(), 64);
        let text = format!("{hash}  FreeSpeakSetup.exe\n");
        verify_sha256(&path, &text).unwrap();
        let bad = format!("{}  FreeSpeakSetup.exe\n", "ab".repeat(32));
        assert!(verify_sha256(&path, &bad).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn authenticode_policy() {
        let cert = CERT_THUMBPRINT;
        let pretty = "D6:AC:40:97:2A:5D:EE:60:2B:BB:17:9C:71:02:2E:DB:7B:25:36:FC";
        for status in ["NotSigned", "UnknownError", "UnknownError:0x80096004", "UnknownError:0x80090006", ""] {
            assert!(
                accept_authenticode(
                    &AuthenticodeInfo {
                        status: status.into(),
                        thumbprint: cert.into(),
                    },
                    cert,
                )
                .is_err(),
                "{status} must be refused even with our thumbprint"
            );
        }
        for status in ["Valid", "NotTrusted", "UnknownError:0x800B0109"] {
            accept_authenticode(
                &AuthenticodeInfo {
                    status: status.into(),
                    thumbprint: cert.into(),
                },
                cert,
            )
            .unwrap();
        }
        accept_authenticode(
            &AuthenticodeInfo {
                status: "NotTrusted".into(),
                thumbprint: pretty.into(),
            },
            cert,
        )
        .unwrap();
        assert!(accept_authenticode(
            &AuthenticodeInfo {
                status: "HashMismatch".into(),
                thumbprint: cert.into(),
            },
            cert,
        )
        .is_err());
        assert!(accept_authenticode(
            &AuthenticodeInfo {
                status: "NotTrusted".into(),
                thumbprint: String::new(),
            },
            cert,
        )
        .unwrap_err()
        .to_string()
        .contains("not Authenticode-signed"));
        assert!(accept_authenticode(
            &AuthenticodeInfo {
                status: "NotTrusted".into(),
                thumbprint: "A".repeat(40),
            },
            cert,
        )
        .is_err());
    }

    #[test]
    fn thumbprint_matches_checked_in_cer() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pack/FreeSpeak.cer.fingerprints");
        let text = fs::read_to_string(&p).expect("fingerprints file");
        assert!(text.contains("D6:AC:40:97:2A:5D:EE:60:2B:BB:17:9C:71:02:2E:DB:7B:25:36:FC"));
        assert_eq!(
            normalize_thumbprint("D6:AC:40:97:2A:5D:EE:60:2B:BB:17:9C:71:02:2E:DB:7B:25:36:FC"),
            CERT_THUMBPRINT
        );
    }

    #[test]
    fn parse_github_releases_and_pick_newer() {
        let body = r#"[
          {"tag_name":"v0.1.0","assets":[
            {"name":"FreeSpeakSetup.exe","browser_download_url":"http://127.0.0.1/old.exe"},
            {"name":"SHA256SUMS.txt","browser_download_url":"http://127.0.0.1/old.sums"}
          ]},
          {"tag_name":"v0.1.1","assets":[
            {"name":"SHA256SUMS.txt","browser_download_url":"http://127.0.0.1/new.sums"},
            {"name":"FreeSpeakSetup.exe","browser_download_url":"http://127.0.0.1/new.exe"}
          ]}
        ]"#;
        let list = parse_releases_json(body).unwrap();
        assert_eq!(list.len(), 2);
        let newer = newer_releases(list.clone(), "0.1.0").unwrap().remove(0);
        assert_eq!(newer.tag, "v0.1.1");
        assert_eq!(newer.asset(SETUP_ASSET).unwrap().url, "http://127.0.0.1/new.exe");
        assert!(newer_releases(list, "0.1.1").unwrap().is_empty());
    }

    #[test]
    fn only_published_stable_releases_are_offered() {
        let mut body = Vec::new();
        for (tag, flags) in [
            ("v0.4.1", r#""draft":false,"prerelease":false,"#),
            ("v0.5.0", r#""draft":true,"#),
            ("v0.6.0", r#""prerelease":true,"#),
            ("v0.7.0-rc.1", ""),
            ("v0.8.0.1", ""),
        ] {
            body.push(format!(
                r#"{{"tag_name":"{tag}",{flags}"assets":[
                    {{"name":"FreeSpeakSetup.exe","url":"https://example.com/setup"}},
                    {{"name":"SHA256SUMS.txt","url":"https://example.com/sums",
                      "uploader":{{"draft":true,"prerelease":true}}}}
                ]}}"#
            ));
        }
        let releases = parse_releases_json(&format!("[{}]", body.join(","))).unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].tag, "v0.4.1");
        assert!(!newer_releases(releases.clone(), "0.4.0").unwrap().is_empty());
        assert!(!newer_releases(releases.clone(), "0.4.1-beta.1").unwrap().is_empty());
        assert!(newer_releases(releases, "0.4.1").unwrap().is_empty());
    }

    #[test]
    fn update_requires_an_uploaded_package_for_the_installed_target() {
        use crate::update_manifest::{Manifest, ManifestAsset};

        let cases = [
            ("windows", "x86_64", "setup", "x86_64", SETUP_ASSET),
            ("linux", "x86_64", "appimage", "x86_64", "FreeSpeak-x86_64.AppImage"),
            ("linux", "x86_64", "deb", "x86_64", "freespeak_0.4.2_amd64.deb"),
            ("macos", "aarch64", "dmg", "universal", "FreeSpeak-universal.dmg"),
            ("android", "aarch64", "apk", "aarch64", "FreeSpeak.apk"),
        ];
        for (os, arch, kind, package_arch, filename) in cases {
            let feed = format!(r#"[
                {{"tag_name":"v0.4.2","assets":[
                    {{"name":"{filename}","url":"https://example.com/{filename}"}},
                    {{"name":"SHA256SUMS.txt","url":"https://example.com/sums"}},
                    {{"name":"update-manifest.json","url":"https://example.com/manifest"}},
                    {{"name":"update-manifest.json.sig","url":"https://example.com/sig"}}]}},
                {{"tag_name":"v0.4.3","assets":[
                    {{"name":"FreeSpeakSetup.exe","url":"https://example.com/setup"}},
                    {{"name":"SHA256SUMS.txt","url":"https://example.com/sums"}},
                    {{"name":"update-manifest.json","url":"https://example.com/manifest"}},
                    {{"name":"update-manifest.json.sig","url":"https://example.com/sig"}}]}}
            ]"#);
            let releases = newer_releases(parse_releases_json(&feed).unwrap(), "0.4.1").unwrap();
            let verify = |release: &Release| Ok(Manifest {
                name: "FreeSpeak".into(),
                tag: release.tag.clone(),
                version: release.tag[1..].into(),
                assets: vec![ManifestAsset {
                    os: os.into(),
                    arch: if release.tag == "v0.4.3" { "x86" } else { package_arch }.into(),
                    kind: kind.into(),
                    name: filename.into(),
                    sha256: "00".repeat(32),
                    size: 1,
                }],
            });
            let offer = select_update(releases.clone(), os, arch, kind, false, verify).unwrap().unwrap();
            assert_eq!(offer.release.tag, "v0.4.2", "{os} {arch} {kind}");
            assert_eq!(offer.package.name, filename);
            assert!(select_update(vec![releases[0].clone()], os, arch, kind, false, verify).unwrap().is_none());

            let mut missing_file = releases[1].clone();
            missing_file.assets.retain(|asset| asset.name != filename);
            assert!(select_update(vec![missing_file], os, arch, kind, false, verify).unwrap().is_none());
            let mut unsigned = releases[1].clone();
            unsigned.manifest = None;
            unsigned.manifest_sig = None;
            assert!(select_update(vec![unsigned], os, arch, kind, false, |_| unreachable!()).unwrap().is_none());

            if os == "linux" {
                let other_format = if kind == "deb" { "appimage" } else { "deb" };
                assert!(select_update(releases, os, arch, other_format, false, verify).unwrap().is_none());
            }
        }
    }

    #[test]
    fn parse_release_asset_past_uploader_object() {
        let pad = "x".repeat(2400);
        let body = format!(
            r#"[{{"tag_name":"v0.2.0","assets":[
              {{"url":"https://api.github.com/repos/Example/App/releases/assets/1",
                "name":"FreeSpeakSetup.exe",
                "uploader":{{"login":"someone","url":"https://api.github.com/users/someone","pad":"{pad}"}},
                "browser_download_url":"https://example.com/releases/download/v0.2.0/FreeSpeakSetup.exe"}},
              {{"url":"https://api.github.com/repos/Example/App/releases/assets/2",
                "name":"SHA256SUMS.txt",
                "uploader":{{"login":"someone","url":"https://api.github.com/users/someone","pad":"{pad}"}},
                "browser_download_url":"https://example.com/releases/download/v0.2.0/SHA256SUMS.txt"}},
              {{"url":"https://api.github.com/repos/Example/App/releases/assets/3",
                "name":"update-manifest.json",
                "uploader":{{"login":"someone","url":"https://api.github.com/users/someone","pad":"{pad}"}},
                "browser_download_url":"https://example.com/releases/download/v0.2.0/update-manifest.json"}}
            ]}}]"#
        );
        let list = parse_releases_json(&body).unwrap();
        assert_eq!(list.len(), 1);
        let rel = &list[0];
        assert_eq!(
            rel.asset(SETUP_ASSET).unwrap().url,
            "https://example.com/releases/download/v0.2.0/FreeSpeakSetup.exe"
        );
        assert_eq!(
            rel.asset(SUMS_ASSET).unwrap().url,
            "https://example.com/releases/download/v0.2.0/SHA256SUMS.txt"
        );
        assert_eq!(
            rel.manifest.as_ref().map(|a| a.url.as_str()),
            Some("https://example.com/releases/download/v0.2.0/update-manifest.json")
        );
        assert!(rel
            .assets
            .iter()
            .all(|a| !a.url.contains("/users/someone")));
    }

    fn set_env(key: &str, val: &str) {
        // std::env::set_var is unsafe on recent rustc (not thread-safe).
        #[allow(unused_unsafe)]
        unsafe {
            std::env::set_var(key, val);
        }
    }

    fn unset_env(key: &str) {
        #[allow(unused_unsafe)]
        unsafe {
            std::env::remove_var(key);
        }
    }

    fn stub_get(url: &str) -> Result<Vec<u8>> {
        let payload = b"setup-bytes";
        let hash = hex_lower(&Sha256::digest(payload));
        if url.contains("/releases") {
            Ok(br#"[
              {"tag_name":"v0.1.1","assets":[
                {"name":"FreeSpeakSetup.exe","browser_download_url":"http://127.0.0.1/FreeSpeakSetup.exe"},
                {"name":"SHA256SUMS.txt","browser_download_url":"http://127.0.0.1/SHA256SUMS.txt"}
              ]}
            ]"#.to_vec())
        } else if url.contains("SHA256SUMS") {
            Ok(format!("{hash}  FreeSpeakSetup.exe\n").into_bytes())
        } else if url.contains("FreeSpeakSetup.exe") {
            Ok(payload.to_vec())
        } else {
            Err(Error::storage(format!("unexpected url {url}")))
        }
    }

    #[test]
    fn check_and_apply_skip_open() {
        set_env("FREESPEAK_RELEASES_URL", "http://127.0.0.1/releases");
        set_env("FREESPEAK_UPDATE_SKIP_OPEN", "1");
        set_env("FREESPEAK_UPDATE_ALLOW_UNSIGNED", "1");
        unset_env("FREESPEAK_NO_UPDATE");
        let rel = check_for_update_with(stub_get, "0.1.0").unwrap().unwrap();
        assert_eq!(rel.release.tag, "v0.1.1");
        let applied = apply_update_with(stub_get, "0.1.0").unwrap();
        assert_eq!(applied.tag, "v0.1.1");
        let setup = last_staged().expect("an installer was staged");
        assert_eq!(fs::read(&setup).unwrap(), b"setup-bytes");
        // Staged in a folder made for this update, not a shared fixed one.
        let folder = setup.parent().unwrap().file_name().unwrap().to_string_lossy().to_string();
        assert!(folder.starts_with("freespeak-update-") && folder.len() > "freespeak-update-".len());
        assert_ne!(private_stage_dir().unwrap(), private_stage_dir().unwrap());
        unset_env("FREESPEAK_RELEASES_URL");
        unset_env("FREESPEAK_UPDATE_SKIP_OPEN");
        unset_env("FREESPEAK_UPDATE_ALLOW_UNSIGNED");
    }

    #[test]
    fn http_plain_get_reads_body() {
        use std::io::Write as _;
        use std::net::TcpListener;
        use std::thread;
        let mut last = None;
        for _ in 0..5 {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let h = thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let body = b"hello-update";
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(hdr.as_bytes());
                let _ = s.write_all(body);
                let _ = s.shutdown(std::net::Shutdown::Write);
                let _ = s.read(&mut [0u8; 16]);
            });
            thread::sleep(std::time::Duration::from_millis(50));
            match http_plain_get(&format!("http://{addr}/releases"), 0) {
                Ok(got) => {
                    let _ = h.join();
                    assert_eq!(got, b"hello-update");
                    return;
                }
                Err(e) => {
                    let _ = h.join();
                    last = Some(e);
                }
            }
        }
        panic!("http_plain_get failed after retries: {last:?}");
    }

    #[test]
    fn http_plain_get_rejects_huge_content_length() {
        use std::io::Write as _;
        use std::net::TcpListener;
        use std::thread;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let h = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let hdr = "HTTP/1.1 200 OK\r\nContent-Length: 600000000\r\nConnection: close\r\n\r\n";
            let _ = s.write_all(hdr.as_bytes());
            let _ = s.read(&mut [0u8; 16]);
        });
        let err = http_plain_get(&format!("http://{addr}/big"), 0);
        assert!(err.is_err(), "{err:?}");
        let _ = h.join();
    }

    #[test]
    fn stored_source_roundtrip_and_env_wins() {
        let root = std::env::temp_dir().join(format!(
            "freespeak-update-src-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&root);
        let src = UpdateSource {
            releases_url: Some("http://127.0.0.1:9/releases".into()),
            github_token: Some("ghp_test_token".into()),
        };
        save_stored_source(&root, &src).unwrap();
        let loaded = load_stored_source(&root).unwrap();
        assert_eq!(loaded, src);
        // Env still wins over the store.
        let prev_url = std::env::var("FREESPEAK_RELEASES_URL").ok();
        let prev_tok = std::env::var("FREESPEAK_GITHUB_TOKEN").ok();
        std::env::set_var("FREESPEAK_RELEASES_URL", "http://127.0.0.1:8/env");
        std::env::set_var("FREESPEAK_GITHUB_TOKEN", "envtok");
        let resolved = UpdateSource::resolve(Some(&root));
        assert_eq!(resolved.releases_url.as_deref(), Some("http://127.0.0.1:8/env"));
        assert_eq!(resolved.github_token.as_deref(), Some("envtok"));
        match prev_url {
            Some(v) => std::env::set_var("FREESPEAK_RELEASES_URL", v),
            None => std::env::remove_var("FREESPEAK_RELEASES_URL"),
        }
        match prev_tok {
            Some(v) => std::env::set_var("FREESPEAK_GITHUB_TOKEN", v),
            None => std::env::remove_var("FREESPEAK_GITHUB_TOKEN"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_download_without_a_stated_length_is_stopped_at_the_cap() {
        // A server that never says how long the body is and does not stop.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let _ = s.read(&mut req);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            let chunk = [b'x'; 16 * 1024];
            for _ in 0..1024 {
                if s.write_all(&chunk).is_err() {
                    return true; // curl hung up early
                }
            }
            false
        });
        let url = format!("http://{addr}/big");
        let got = run_curl(&url, &["-fsSL", "--max-time", "30"], Sink::Memory(64 * 1024));
        assert!(got.is_err(), "more than the cap was accepted");
        assert!(server.join().unwrap(), "curl read all 16 MiB before stopping");

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let _ = s.read(&mut req);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nsmall body");
        });
        let ok = run_curl(&format!("http://{addr}/small"), &["-fsSL", "--max-time", "30"], Sink::Memory(64 * 1024));
        assert_eq!(ok.unwrap(), b"small body");
        let _ = server.join();
    }

    #[test]
    fn the_token_never_goes_on_curls_command_line() {
        let headers = vec!["Authorization: Bearer ghp_secret\"x\\y".to_string(), "X: a\nb".to_string()];
        let cfg = curl_config(&headers);
        assert_eq!(cfg, "header = \"Authorization: Bearer ghp_secret\\\"x\\\\y\"\nheader = \"X: ab\"\n");
        for sink in [Sink::Memory(10), Sink::File(Path::new("out.bin"), 10)] {
            let args = curl_args(&["-fsSL"], 10, &sink);
            assert!(args.iter().all(|a| !a.contains("ghp_") && !a.contains("Authorization")));
            assert!(args.windows(2).any(|w| w[0] == "-K" && w[1] == "-"), "headers are not read from stdin");
        }
    }

    #[test]
    fn a_private_get_keeps_its_url_off_the_command_line() {
        let cfg = private_get_config("https://api.example/x?api_key=k\"1\n", Some(" http://proxy:8080 "));
        assert_eq!(
            cfg,
            "url = \"https://api.example/x?api_key=k\\\"1\"\nproxy = \"http://proxy:8080\"\nnoproxy = \"\"\n"
        );
        let direct = "url = \"https://a/b\"\nproxy = \"\"\nnoproxy = \"\"\n";
        assert_eq!(private_get_config("https://a/b", None), direct);
        assert_eq!(private_get_config("https://a/b", Some("  ")), direct);
    }

    #[test]
    fn the_token_goes_only_to_github_over_https() {
        for ok in [
            "https://api.github.com/repos/a/b/releases",
            "https://github.com/a/b/releases/download/v1/x",
            "https://objects.githubusercontent.com/x",
        ] {
            assert!(is_github_url(ok), "{ok}");
        }
        for bad in [
            "http://api.github.com/repos/a/b/releases",
            "https://evil.example/x/://api.github.com/releases/assets/1",
            "https://api.github.com.evil.example/",
            "https://evil.example/?u=https://github.com/",
            "https://api.github.com@evil.example/",
        ] {
            assert!(!is_github_url(bad), "{bad}");
        }
    }


}
