//! Signed update manifests for every platform.
//!
//! Windows still pins Authenticode on `FreeSpeakSetup.exe` (see `update.rs`).
//! Linux, macOS, and Android trust an ed25519 signature over
//! `update-manifest.json`. The public key is compiled in (same idea as the
//! Authenticode thumbprint). The private key is a release secret and is
//! never in the repository.
//!
//! The signed payload is the exact UTF-8 body of `update-manifest.json`.
//! `update-manifest.json.sig` is the 64-byte signature as lowercase hex.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use openmls::prelude::tls_codec::{Deserialize, Serialize};
use openmls_basic_credential::SignatureKeyPair;
use openmls_traits::signatures::Signer;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::identity::{self, DeviceIdentity};
use crate::update::{HttpGet, Release};

/// Hex-encoded ed25519 public key that signs official manifests.
/// Overridden only when `FREESPEAK_UPDATE_ALLOW_PUB_OVERRIDE=1`.
pub const UPDATE_PUBKEY_HEX: &str =
    "870fdf034bec8cb034a977d0001650ffd06f33c79a3182572821594c63133380";

pub const MANIFEST_ASSET: &str = "update-manifest.json";
pub const MANIFEST_SIG_ASSET: &str = "update-manifest.json.sig";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestAsset {
    pub os: String,
    pub arch: String,
    pub kind: String,
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub tag: String,
    pub assets: Vec<ManifestAsset>,
}

pub fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "android") {
        "android"
    } else {
        "linux"
    }
}

pub fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else {
        "unknown"
    }
}

/// Official (or CI-overridden) public key bytes.
pub fn official_public_key() -> Result<Vec<u8>> {
    let hex = if crate::update::ci_flag("FREESPEAK_UPDATE_ALLOW_PUB_OVERRIDE") {
        std::env::var("FREESPEAK_UPDATE_PUB_HEX")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| UPDATE_PUBKEY_HEX.to_string())
    } else {
        UPDATE_PUBKEY_HEX.to_string()
    };
    parse_hex(hex.trim())
}

pub fn parse_hex(s: &str) -> Result<Vec<u8>> {
    let s: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if !s.len().is_multiple_of(2) {
        return Err(Error::crypto("hex length must be even"));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| Error::crypto("bad hex")))
        .collect()
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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

/// Generate a new update-signing keypair. Writes `update-key.pub` (hex
/// public key) and `update-key.sk` (hex of the serialized signer). Keep
/// the secret out of the repository.
pub fn generate_keypair(dir: &Path) -> Result<(PathBuf, PathBuf, String)> {
    fs::create_dir_all(dir).map_err(|e| Error::storage(format!("update key dir: {e}")))?;
    let id = DeviceIdentity::generate(false, "update-signer")?;
    let pk = to_hex(id.public_key());
    let sk = id
        .signer
        .tls_serialize_detached()
        .map_err(|e| Error::crypto(format!("serialize update key: {e}")))?;
    let pub_path = dir.join("update-key.pub");
    let sk_path = dir.join("update-key.sk");
    let stage = crate::update::private_temp_dir_in(dir, ".freespeak-update-key")?;
    let result = (|| {
        #[cfg(windows)]
        {
            let (protected, _) = crate::storage::win_acl::dacl(&stage)
                .map_err(|e| Error::storage(format!("update key permissions: {e}")))?;
            if !protected {
                return Err(Error::storage("update signing keys require a private folder with ACL support"));
            }
        }
        let staged_pub = stage.join("update-key.pub");
        let staged_sk = stage.join("update-key.sk");
        crate::storage::atomic_write(&staged_pub, format!("{pk}\n").as_bytes())?;
        crate::storage::atomic_write(&staged_sk, format!("{}\n", to_hex(&sk)).as_bytes())?;
        // A link preserves the staged file's permissions and fails if the target exists.
        fs::hard_link(&staged_sk, &sk_path)
            .map_err(|e| Error::storage(format!("could not create {}: {e}", sk_path.display())))?;
        if let Err(e) = fs::hard_link(&staged_pub, &pub_path) {
            let _ = fs::remove_file(&sk_path);
            return Err(Error::storage(format!("could not create {}: {e}", pub_path.display())));
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&stage);
    result?;
    Ok((pub_path, sk_path, pk))
}

pub fn load_signer_hex(sk_hex: &str) -> Result<SignatureKeyPair> {
    let raw = parse_hex(sk_hex)?;
    SignatureKeyPair::tls_deserialize_exact(&raw)
        .map_err(|e| Error::crypto(format!("load update key: {e}")))
}

pub fn sign_bytes(signer: &SignatureKeyPair, payload: &[u8]) -> Result<Vec<u8>> {
    signer
        .sign(payload)
        .map_err(|e| Error::crypto(format!("sign manifest: {e:?}")))
}

pub fn sign_manifest_file(manifest_path: &Path, sk_hex: &str) -> Result<PathBuf> {
    let body = fs::read(manifest_path)
        .map_err(|e| Error::storage(format!("read {}: {e}", manifest_path.display())))?;
    let signer = load_signer_hex(sk_hex)?;
    let sig = sign_bytes(&signer, &body)?;
    let sig_path = manifest_path.with_file_name(MANIFEST_SIG_ASSET);
    fs::write(&sig_path, format!("{}\n", to_hex(&sig)))
        .map_err(|e| Error::storage(format!("write sig: {e}")))?;
    Ok(sig_path)
}

pub fn verify_manifest_bytes(body: &[u8], sig_hex: &str, public_key: &[u8]) -> Result<()> {
    let sig = parse_hex(sig_hex.trim())?;
    identity::verify_ed25519(public_key, body, &sig)
}

pub fn parse_manifest(text: &str) -> Result<Manifest> {
    let name = json_string(text, "name").unwrap_or_else(|| "FreeSpeak".into());
    let version = json_string(text, "version")
        .ok_or_else(|| Error::protocol("manifest is missing version"))?;
    let tag = json_string(text, "tag")
        .ok_or_else(|| Error::protocol("manifest is missing tag"))?;
    let mut assets = Vec::new();
    let Some(arr) = find_assets_array(text) else {
        return Err(Error::protocol("manifest is missing assets"));
    };
    let mut rest = arr;
    while let Some(start) = rest.find('{') {
        let end = rest[start..]
            .find('}')
            .map(|i| start + i + 1)
            .unwrap_or(rest.len());
        let obj = &rest[start..end];
        if let (Some(os), Some(arch), Some(aname), Some(sha)) = (
            json_string(obj, "os"),
            json_string(obj, "arch"),
            json_string(obj, "name"),
            json_string(obj, "sha256"),
        ) {
            let kind = json_string(obj, "kind").unwrap_or_else(|| "package".into());
            let size = json_u64(obj, "size").unwrap_or(0);
            assets.push(ManifestAsset {
                os,
                arch,
                kind,
                name: aname,
                sha256: sha.to_ascii_lowercase(),
                size,
            });
        }
        rest = &rest[end..];
    }
    if assets.is_empty() {
        return Err(Error::protocol("manifest lists no assets"));
    }
    Ok(Manifest {
        name,
        version,
        tag,
        assets,
    })
}

fn find_assets_array(text: &str) -> Option<&str> {
    let i = text.find("\"assets\"")?;
    let after = text[i..].find('[')?;
    let start = i + after + 1;
    let mut depth = 1i32;
    for (k, c) in text[start..].char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..start + k]);
                }
            }
            _ => {}
        }
    }
    None
}

fn json_string(hay: &str, key: &str) -> Option<String> {
    crate::update::json_string_after(hay, key)
}

fn json_u64(hay: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{key}\"");
    let i = hay.find(&pat)?;
    let mut rest = hay[i + pat.len()..].trim_start();
    rest = rest.strip_prefix(':')?.trim_start();
    let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    n.parse().ok()
}

fn os_arch_match(a: &ManifestAsset, os: &str, arch: &str) -> bool {
    if !a.os.eq_ignore_ascii_case(os) {
        return false;
    }
    if a.arch.eq_ignore_ascii_case(arch) {
        return true;
    }
    os.eq_ignore_ascii_case("macos") && a.arch.eq_ignore_ascii_case("universal")
}

/// Prefer the package format this install is already using.
pub fn preferred_kind() -> &'static str {
    if let Ok(kind) = std::env::var("FREESPEAK_UPDATE_KIND") {
        let k = kind.trim().to_ascii_lowercase();
        if !k.is_empty() {
            // Leak-free: only well-known values.
            return match k.as_str() {
                "appimage" => "appimage",
                "deb" => "deb",
                "dmg" => "dmg",
                "app" => "app",
                "apk" => "apk",
                "setup" => "setup",
                _ => preferred_kind_from_env(),
            };
        }
    }
    preferred_kind_from_env()
}

fn preferred_kind_from_env() -> &'static str {
    if cfg!(target_os = "android") {
        return "apk";
    }
    if cfg!(target_os = "macos") {
        return "dmg";
    }
    if cfg!(target_os = "windows") {
        return "setup";
    }
    if std::env::var("APPIMAGE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .is_some()
    {
        return "appimage";
    }
    if let Ok(exe) = std::env::current_exe() {
        let s = exe.to_string_lossy();
        if s.ends_with(".AppImage") || s.contains("/AppImage") {
            return "appimage";
        }
        if s.contains("/usr/bin/") || s.contains("/usr/local/bin/") {
            return "deb";
        }
    }
    "appimage"
}

pub fn pick_asset<'a>(man: &'a Manifest, os: &str, arch: &str) -> Result<&'a ManifestAsset> {
    pick_asset_with_preference(man, os, arch, preferred_kind())
}

pub(crate) fn pick_asset_with_preference<'a>(man: &'a Manifest, os: &str, arch: &str, prefer: &str) -> Result<&'a ManifestAsset> {
    let kind = match os {
        "linux" if prefer == "deb" => "deb",
        "linux" => "appimage",
        "macos" => "dmg",
        "android" => "apk",
        "windows" => "setup",
        _ => return Err(Error::protocol(format!("manifest has no asset for {os}/{arch}"))),
    };
    man.assets.iter().find(|asset| os_arch_match(asset, os, arch) && asset.kind.eq_ignore_ascii_case(kind))
        .ok_or_else(|| Error::protocol(format!("manifest has no {kind} update for {os}/{arch}")))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

pub fn encode_manifest(man: &Manifest) -> String {
    let mut s = String::new();
    s.push_str("{\n");
    s.push_str(&format!("  \"name\": \"{}\",\n", escape(&man.name)));
    s.push_str(&format!("  \"version\": \"{}\",\n", escape(&man.version)));
    s.push_str(&format!("  \"tag\": \"{}\",\n", escape(&man.tag)));
    s.push_str("  \"assets\": [\n");
    for (i, a) in man.assets.iter().enumerate() {
        s.push_str("    {\n");
        s.push_str(&format!("      \"os\": \"{}\",\n", escape(&a.os)));
        s.push_str(&format!("      \"arch\": \"{}\",\n", escape(&a.arch)));
        s.push_str(&format!("      \"kind\": \"{}\",\n", escape(&a.kind)));
        s.push_str(&format!("      \"name\": \"{}\",\n", escape(&a.name)));
        s.push_str(&format!("      \"sha256\": \"{}\",\n", escape(&a.sha256)));
        s.push_str(&format!("      \"size\": {}\n", a.size));
        s.push_str("    }");
        if i + 1 != man.assets.len() {
            s.push(',');
        }
        s.push('\n');
    }
    s.push_str("  ]\n}\n");
    s
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Verify the detached signature and parse the manifest. Does not install.
pub fn verify_release_manifest(get: crate::update::HttpGet, rel: &Release) -> Result<Manifest> {
    let man_asset = rel
        .manifest
        .as_ref()
        .ok_or_else(|| Error::protocol("release has no update-manifest.json"))?;
    let sig_asset = rel
        .manifest_sig
        .as_ref()
        .ok_or_else(|| Error::protocol("release has no update-manifest.json.sig"))?;
    let body = get(&man_asset.url)?;
    let sig = get(&sig_asset.url)?;
    let sig_text =
        String::from_utf8(sig).map_err(|_| Error::protocol("manifest signature is not UTF-8"))?;
    let pk = official_public_key()?;
    if pk.iter().all(|b| *b == 0) && !crate::update::ci_flag("FREESPEAK_UPDATE_ALLOW_PUB_OVERRIDE") {
        return Err(Error::crypto(
            "update public key is not configured; set FREESPEAK_UPDATE_ALLOW_PUB_OVERRIDE=1 for tests",
        ));
    }
    verify_manifest_bytes(&body, &sig_text, &pk)?;
    let text = String::from_utf8(body).map_err(|_| Error::protocol("manifest is not UTF-8"))?;
    let man = parse_manifest(&text)?;
    verify_manifest_version(&man, &rel.tag)?;
    Ok(man)
}

fn verify_manifest_version(man: &Manifest, release_tag: &str) -> Result<()> {
    use crate::update::Version;

    let release_version = Version::parse(release_tag)?;
    if Version::parse(&man.tag).ok().as_ref() != Some(&release_version)
        || Version::parse(&man.version).ok().as_ref() != Some(&release_version)
    {
        return Err(Error::crypto(format!(
            "manifest version {} / {} does not match release {release_tag}",
            man.version, man.tag
        )));
    }
    Ok(())
}

/// Download, verify, and apply the package for this platform from a
/// already-fetched release. The GitHub URL for each file is looked up by
/// asset name (not stored in the signed document).
pub(crate) fn apply_manifest_update(get: HttpGet, want: &ManifestAsset, url: &str) -> Result<()> {
    let waiting = std::env::var_os("FREESPEAK_UPDATE_ANDROID_OUT");
    if want.os == "android" && waiting.is_some_and(|apk| android_package_ready(Path::new(&apk), &want.sha256)) {
        return Ok(());
    }
    let bytes = crate::update::download_with_progress(get, url)?;
    if want.size > 0 && bytes.len() as u64 != want.size {
        return Err(Error::crypto(format!(
            "{} size mismatch: expected {}, got {}",
            want.name,
            want.size,
            bytes.len()
        )));
    }
    let got = sha256_bytes(&bytes);
    if got != want.sha256 {
        return Err(Error::crypto(format!(
            "SHA256 mismatch for {}: expected {}, got {got}",
            want.name, want.sha256
        )));
    }
    let dir = crate::update::private_stage_dir()?;
    let dest = crate::transfer::contained_join(&dir, &want.name)?;
    fs::write(&dest, &bytes).map_err(|e| Error::storage(format!("write package: {e}")))?;
    install_package(&dest, want)?;
    Ok(())
}

fn install_package(path: &Path, asset: &ManifestAsset) -> Result<()> {
    if env_flag("FREESPEAK_UPDATE_SKIP_OPEN") {
        return Ok(());
    }
    match asset.os.as_str() {
        "windows" => {
            // Windows still uses the Authenticode installer path in update.rs.
            // This is a fallback if a manifest-only Windows asset is applied.
            let status = Command::new(path)
                .args([
                    "/VERYSILENT",
                    "/SUPPRESSMSGBOXES",
                    "/NORESTART",
                    "/CLOSEAPPLICATIONS",
                ])
                .status()
                .map_err(|e| Error::storage(format!("could not start installer: {e}")))?;
            if !status.success() {
                return Err(Error::storage(format!("installer exited with {status}")));
            }
            Ok(())
        }
        "linux" => install_linux(path, asset),
        "macos" => install_macos(path),
        "android" => {
            // The Android UI fires an install intent on this file.
            if let Ok(out) = std::env::var("FREESPEAK_UPDATE_ANDROID_OUT") {
                copy_android_package(path, &PathBuf::from(out), &asset.sha256)?;
            }
            Ok(())
        }
        other => Err(Error::protocol(format!("cannot install os={other}"))),
    }
}

/// The SHA-256 the manifest gave the APK last copied out for the package installer.
static ANDROID_PACKAGE_SHA256: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Copies the checked APK where the package installer is given it, remembering its hash.
fn copy_android_package(path: &Path, dest: &Path, sha256: &str) -> Result<()> {
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::copy(path, dest).map_err(|e| Error::storage(format!("copy apk: {e}")))?;
    *ANDROID_PACKAGE_SHA256.lock().unwrap_or_else(|e| e.into_inner()) = Some(sha256.to_owned());
    Ok(())
}

/// True when the APK the signed manifest names was already downloaded (Android had to be
/// allowed to install it first, or the person said no): it need not be fetched again.
fn android_package_ready(apk: &Path, sha256: &str) -> bool {
    if !crate::update::sha256_file(apk).is_ok_and(|got| got == sha256) {
        return false;
    }
    *ANDROID_PACKAGE_SHA256.lock().unwrap_or_else(|e| e.into_inner()) = Some(sha256.to_owned());
    true
}

/// Checks, just before the package installer is given `apk`, that it is still the APK the
/// signed manifest named: nothing may have replaced it since it was checked.
pub fn check_android_package(apk: &Path) -> Result<()> {
    let want = ANDROID_PACKAGE_SHA256.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // No checked package at all is never a match.
    let want = want.unwrap_or_default();
    let bytes = fs::read(apk).map_err(|e| Error::storage(format!("could not open {}: {e}", apk.display())))?;
    let got = sha256_bytes(&bytes);
    if got != want {
        return Err(Error::crypto(format!("SHA256 mismatch for {}: expected {want}, got {got}", apk.display())));
    }
    Ok(())
}

/// What runs as root to install a checked .deb: it copies the package into a folder only
/// root can write (in sticky /tmp, so no one else can rename it), checks the hash again
/// there and installs that copy, so nothing the user's own processes can touch is installed
/// after the check. `$1` is the package and `$2` its expected SHA-256 (passed as
/// arguments, never pasted into the script).
const DEB_INSTALL_SCRIPT: &str = r#"set -eu
d=$(mktemp -d /tmp/freespeak-update.XXXXXXXX)
trap 'rm -rf "$d"' EXIT
cp -- "$1" "$d/update.deb"
printf '%s  %s\n' "$2" "$d/update.deb" | sha256sum -c --status
dpkg -i "$d/update.deb""#;

fn deb_install_args(path: &Path, sha256: &str) -> Result<Vec<String>> {
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::crypto("invalid sha256 hex"));
    }
    Ok(vec![
        "/bin/sh".into(),
        "-c".into(),
        DEB_INSTALL_SCRIPT.into(),
        "sh".into(),
        path.to_string_lossy().into_owned(),
        sha256.to_ascii_lowercase(),
    ])
}

fn install_linux(path: &Path, asset: &ManifestAsset) -> Result<()> {
    if asset.kind == "deb" || path.extension().and_then(|s| s.to_str()) == Some("deb") {
        let args = deb_install_args(path, &asset.sha256)?;
        let status = Command::new("pkexec")
            .args(&args)
            .status()
            .or_else(|_| Command::new("sudo").args(&args).status())
            .map_err(|e| Error::storage(format!("could not run dpkg: {e}")))?;
        if !status.success() {
            return Err(Error::storage(format!("dpkg exited with {status}")));
        }
        return Ok(());
    }
    // AppImage or raw binary: replace the running image when possible.
    let target = if let Ok(appimage) = std::env::var("APPIMAGE") {
        let t = PathBuf::from(appimage);
        if t.exists() {
            Some(t)
        } else {
            None
        }
    } else {
        None
    };
    let target = match target {
        Some(t) => t,
        None => std::env::current_exe()
            .map_err(|e| Error::storage(format!("current exe: {e}")))?,
    };
    replace_appimage(path, &target)
}

fn replace_appimage(path: &Path, target: &Path) -> Result<()> {
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let stage = crate::update::private_temp_dir_in(parent, "freespeak-update")?;
    let tmp = stage.join("image");
    let result = (|| {
        fs::copy(path, &tmp).map_err(|e| Error::storage(format!("copy update: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
                .map_err(|e| Error::storage(format!("chmod update: {e}")))?;
        }
        fs::OpenOptions::new().write(true).open(&tmp).and_then(|file| file.sync_all()).map_err(|e| Error::storage(format!("copy update: {e}")))?;
        fs::rename(&tmp, target).map_err(|e| Error::storage(format!("replace binary: {e}")))
    })();
    let _ = fs::remove_dir_all(&stage);
    result
}

fn install_macos(path: &Path) -> Result<()> {
    let dest = macos_app_dest()?;
    let mount = crate::update::private_temp_dir("freespeak-update-mount")?;
    let attach = Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount)
        .arg(path)
        .status();
    let result = match attach {
        Ok(st) if st.success() => {
            let result = copy_macos_app(&mount, &dest);
            let _ = Command::new("hdiutil").arg("detach").arg(&mount).arg("-quiet").status();
            result
        }
        Ok(st) => Err(Error::storage(format!("hdiutil attach exited {st}"))),
        Err(e) => Err(Error::storage(format!("hdiutil: {e}"))),
    };
    let _ = fs::remove_dir(&mount);
    result
}

fn copy_macos_app(mount: &Path, dest: &Path) -> Result<()> {
    let app = mount.join("FreeSpeak.app");
    if !app.is_dir() {
        return Err(Error::storage("DMG has no .app"));
    }
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| Error::storage(format!("app dest: {e}")))?;
    let stage = crate::update::private_temp_dir_in(parent, "freespeak-update")?;
    let staged = stage.join("new.app");
    let old = stage.join("previous.app");
    let result = (|| {
        let status = Command::new("cp").arg("-R").arg(&app).arg(&staged).status()
            .map_err(|e| Error::storage(format!("copy app: {e}")))?;
        if !status.success() {
            return Err(Error::storage(format!("copy app exited {status}")));
        }
        swap_app(&staged, dest, &old)
    })();
    // A failed rollback leaves the previous app here for recovery.
    if result.is_ok() || !old.exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

/// Keep the prior app in the installer's private stage until the new one is in place.
fn swap_app(staged: &Path, dest: &Path, old: &Path) -> Result<()> {
    let replace = |e: std::io::Error| Error::storage(format!("replace app: {e}"));
    if !dest.exists() {
        return fs::rename(staged, dest).map_err(replace);
    }
    fs::rename(dest, old).map_err(replace)?;
    if let Err(e) = fs::rename(staged, dest) {
        let _ = fs::rename(old, dest);
        return Err(replace(e));
    }
    Ok(())
}

fn macos_app_dest() -> Result<PathBuf> {
    if let Some(over) = std::env::var_os("FREESPEAK_UPDATE_MACOS_DEST").filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(over));
    }
    let exe = std::env::current_exe().map_err(|e| Error::storage(format!("current exe: {e}")))?;
    macos_bundle_for_executable(&exe)
        .map(Path::to_path_buf)
        .ok_or_else(|| Error::storage("open FreeSpeak from its installed .app to update it"))
}

fn macos_bundle_for_executable(exe: &Path) -> Option<&Path> {
    let bin = exe.parent()?;
    if !bin.ends_with("Contents/MacOS") {
        return None;
    }
    let bundle = bin.parent()?.parent()?;
    bundle.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("app")).then_some(bundle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_updates_follow_the_running_bundle() {
        for root in ["/Applications", "/Users/Test/Applications", "/Users/Test/Apps With Spaces"] {
            let bundle = Path::new(root).join("FreeSpeak.app");
            let executable = bundle.join("Contents").join("MacOS").join("freespeak");
            assert_eq!(macos_bundle_for_executable(&executable), Some(bundle.as_path()));
        }
        assert!(macos_bundle_for_executable(Path::new("/usr/local/bin/freespeak")).is_none());
        assert!(macos_bundle_for_executable(Path::new("/tmp/FreeSpeak/Contents/MacOS/freespeak")).is_none());
    }

    #[test]
    fn a_deb_is_checked_again_as_root_and_its_path_is_never_script() {
        let sha = "ab".repeat(32);
        let args = deb_install_args(Path::new("/tmp/x/$(reboot); FreeSpeak.deb"), &sha).unwrap();
        assert_eq!(args[..4], ["/bin/sh", "-c", DEB_INSTALL_SCRIPT, "sh"]);
        assert_eq!(args[4], "/tmp/x/$(reboot); FreeSpeak.deb");
        assert_eq!(args[5], sha);
        assert!(DEB_INSTALL_SCRIPT.contains("sha256sum -c") && DEB_INSTALL_SCRIPT.contains("dpkg -i \"$d/update.deb\""));
        // A hash that is not plain hex never reaches the root shell.
        assert!(deb_install_args(Path::new("/tmp/p.deb"), "x; rm -rf /").is_err());
        assert!(deb_install_args(Path::new("/tmp/p.deb"), &"g".repeat(64)).is_err());
    }

    #[test]
    fn an_android_package_swapped_after_the_check_is_refused() {
        let dir = std::env::temp_dir().join(format!("fs-apk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let staged = dir.join("staged.apk");
        let out = dir.join("updates").join("update.apk");
        fs::write(&staged, b"the real apk").unwrap();
        copy_android_package(&staged, &out, &sha256_bytes(b"the real apk")).unwrap();
        check_android_package(&out).unwrap();
        assert!(android_package_ready(&out, &sha256_bytes(b"the real apk")), "not fetched again");
        assert!(!android_package_ready(&out, &sha256_bytes(b"a newer apk")));
        fs::write(&out, b"another app").unwrap();
        assert!(!android_package_ready(&out, &sha256_bytes(b"the real apk")));
        assert!(check_android_package(&out).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_old_app_stays_until_the_new_one_is_in_place() {
        let dir = crate::update::private_temp_dir("fs-swap-test").unwrap();
        let dest = dir.join("FreeSpeak.app");
        let unrelated = dest.with_extension("app.old");
        let stage = crate::update::private_temp_dir_in(&dir, "fs-app-test").unwrap();
        let staged = stage.join("new.app");
        let old = stage.join("previous.app");
        fs::create_dir_all(&unrelated).unwrap();
        fs::write(unrelated.join("notes"), "keep").unwrap();
        fs::create_dir_all(dest.join("Contents")).unwrap();
        fs::write(dest.join("Contents/v"), "old").unwrap();
        // Nothing staged: the swap fails and the old app is still there.
        assert!(swap_app(&staged, &dest, &old).is_err());
        assert_eq!(fs::read_to_string(dest.join("Contents/v")).unwrap(), "old");
        fs::create_dir_all(staged.join("Contents")).unwrap();
        fs::write(staged.join("Contents/v"), "new").unwrap();
        swap_app(&staged, &dest, &old).unwrap();
        assert_eq!(fs::read_to_string(dest.join("Contents/v")).unwrap(), "new");
        assert!(!staged.exists());
        assert_eq!(fs::read_to_string(old.join("Contents/v")).unwrap(), "old");
        assert_eq!(fs::read_to_string(unrelated.join("notes")).unwrap(), "keep");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replacing_an_appimage_leaves_an_unrelated_sibling_alone() {
        let dir = crate::update::private_temp_dir("fs-appimage-test").unwrap();
        let source = dir.join("download.AppImage");
        let target = dir.join("FreeSpeak.AppImage");
        let sibling = dir.join("FreeSpeak.new");
        fs::write(&source, "new").unwrap();
        fs::write(&target, "old").unwrap();
        fs::write(&sibling, "keep").unwrap();

        assert!(replace_appimage(&dir.join("missing.AppImage"), &target).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);

        replace_appimage(&source, &target).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(fs::read_to_string(&sibling).unwrap(), "keep");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn both_manifest_version_fields_must_match_the_release() {
        let signed_payload = r#"{
            "name":"FreeSpeak","version":"0.4.1","tag":"v0.4.1",
            "assets":[{"os":"linux","arch":"x86_64","name":"FreeSpeak.AppImage","sha256":"00"}]
        }"#;
        let mut manifest = parse_manifest(signed_payload).unwrap();
        assert!(verify_manifest_version(&manifest, "v0.4.1").is_ok());

        manifest.tag = "v0.4.0".into();
        assert!(verify_manifest_version(&manifest, "v0.4.1").is_err());

        manifest.tag = "v0.4.1".into();
        manifest.version = "0.4.0".into();
        assert!(verify_manifest_version(&manifest, "v0.4.1").is_err());

        let no_tag = signed_payload.replace(r#""tag":"v0.4.1","#, "");
        assert!(parse_manifest(&no_tag).is_err());
    }

    #[test]
    fn keygen_protects_the_secret_and_keeps_existing_keys() {
        let dir = crate::update::private_temp_dir("fs-keygen-test").unwrap();
        let pub_path = dir.join("update-key.pub");
        let sk_path = dir.join("update-key.sk");

        fs::write(&pub_path, "existing public key").unwrap();
        assert!(generate_keypair(&dir).is_err());
        assert_eq!(fs::read_to_string(&pub_path).unwrap(), "existing public key");
        assert!(!sk_path.exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_file(&pub_path).unwrap();

        generate_keypair(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&sk_path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        #[cfg(windows)]
        {
            let (_, sids) = crate::storage::win_acl::dacl(&sk_path).unwrap();
            let me = crate::storage::win_acl::current_user_sid().unwrap();
            assert!(sids.contains(&me));
            assert!(sids.iter().all(|sid| [me.as_str(), "S-1-5-18", "S-1-5-32-544"].contains(&sid.as_str())));
        }
        let original_pub = fs::read(&pub_path).unwrap();
        let original_sk = fs::read(&sk_path).unwrap();
        assert!(generate_keypair(&dir).is_err());
        assert_eq!(fs::read(&pub_path).unwrap(), original_pub);
        assert_eq!(fs::read(&sk_path).unwrap(), original_sk);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sign_and_verify_roundtrip() {
        let dir = std::env::temp_dir().join(format!("fs-upd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (_, sk_path, pk_hex) = generate_keypair(&dir).unwrap();
        let sk = fs::read_to_string(&sk_path).unwrap();
        let man = Manifest {
            name: "FreeSpeak".into(),
            version: "0.2.0".into(),
            tag: "v0.2.0".into(),
            assets: vec![ManifestAsset {
                os: "linux".into(),
                arch: "x86_64".into(),
                kind: "appimage".into(),
                name: "FreeSpeak-x86_64.AppImage".into(),
                sha256: "ab".repeat(32),
                size: 12,
            }],
        };
        let body = encode_manifest(&man);
        let parsed = parse_manifest(&body).unwrap();
        assert_eq!(parsed.version, "0.2.0");
        assert_eq!(parsed.assets[0].name, "FreeSpeak-x86_64.AppImage");
        let path = dir.join(MANIFEST_ASSET);
        fs::write(&path, &body).unwrap();
        sign_manifest_file(&path, &sk).unwrap();
        let sig = fs::read_to_string(dir.join(MANIFEST_SIG_ASSET)).unwrap();
        let pk = parse_hex(&pk_hex).unwrap();
        verify_manifest_bytes(body.as_bytes(), &sig, &pk).unwrap();
        let bad = sig.clone();
        // flip a hex nibble
        let mut chars: Vec<char> = bad.chars().collect();
        chars[0] = if chars[0] == '0' { '1' } else { '0' };
        let bad: String = chars.into_iter().collect();
        assert!(verify_manifest_bytes(body.as_bytes(), &bad, &pk).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pick_macos_universal() {
        let man = Manifest {
            name: "FreeSpeak".into(),
            version: "0.2.0".into(),
            tag: "v0.2.0".into(),
            assets: vec![ManifestAsset {
                os: "macos".into(),
                arch: "universal".into(),
                kind: "dmg".into(),
                name: "FreeSpeak-universal.dmg".into(),
                sha256: "cd".repeat(32),
                size: 1,
            }],
        };
        let a = pick_asset(&man, "macos", "aarch64").unwrap();
        assert_eq!(a.name, "FreeSpeak-universal.dmg");
    }

    #[test]
    fn pick_linux_prefers_appimage() {
        let man = Manifest {
            name: "FreeSpeak".into(),
            version: "0.2.0".into(),
            tag: "v0.2.0".into(),
            assets: vec![
                ManifestAsset {
                    os: "linux".into(),
                    arch: "x86_64".into(),
                    kind: "deb".into(),
                    name: "freespeak_0.2.0_amd64.deb".into(),
                    sha256: "aa".into(),
                    size: 1,
                },
                ManifestAsset {
                    os: "linux".into(),
                    arch: "x86_64".into(),
                    kind: "appimage".into(),
                    name: "FreeSpeak-x86_64.AppImage".into(),
                    sha256: "bb".into(),
                    size: 1,
                },
            ],
        };
        assert_eq!(pick_asset_with_preference(&man, "linux", "x86_64", "appimage").unwrap().kind, "appimage");
        assert_eq!(pick_asset_with_preference(&man, "linux", "x86_64", "deb").unwrap().kind, "deb");
        for missing in ["appimage", "deb"] {
            let mut partial = man.clone();
            partial.assets.retain(|asset| asset.kind != missing);
            assert!(pick_asset_with_preference(&partial, "linux", "x86_64", missing).is_err());
        }
    }

}
