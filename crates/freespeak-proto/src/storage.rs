//! Atomic file writes and the on-disk snapshot of OpenMLS MemoryStorage.
//!
//! Format (big-endian):
//!   magic "FSMLS\x01\x00" (8)
//!   count u32
//!   repeated: key_len u32, key, val_len u32, val
//!   crc32 over everything before the crc (u32)
//!
//! Written to a separate temporary file, synced, then renamed over the destination.
//! The snapshot is protocol 1's only; protocol 2 has no MLS state, and the
//! old file is deleted once a space runs on protocol 2.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use crate::crc32::crc32;
use crate::error::{Error, Result};

pub const MLS_MAGIC: [u8; 8] = *b"FSMLS\x01\x00\x00";

/// Create `dir` and its parents. On Unix `dir` is (made) readable by this
/// user only, whatever the umask, so what is kept in it is too. On Windows it
/// gets a protected DACL for this user, SYSTEM and Administrators.
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        // A folder made by an older version keeps its looser mode otherwise.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
    }
    #[cfg(windows)]
    {
        fs::create_dir_all(dir)?;
        win_acl::make_private(dir)
    }
    #[cfg(not(any(unix, windows)))]
    {
        fs::create_dir_all(dir)
    }
}

/// Windows: a folder that only this user, SYSTEM and Administrators can open, whatever the
/// folder it was made in lets others do (a `--data C:\X\...` folder inherits C:\X's
/// "Users may modify").
#[cfg(windows)]
pub mod win_acl {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::core::PWSTR;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_SUCCESS, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
        SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetAce, GetSecurityDescriptorControl, GetSecurityDescriptorDacl, GetTokenInformation, TokenUser,
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const SYSTEM: &str = "S-1-5-18";
    const ADMINISTRATORS: &str = "S-1-5-32-544";

    fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain(Some(0)).collect()
    }

    fn os_err(e: u32) -> io::Error {
        io::Error::from_raw_os_error(e as i32)
    }

    /// The volume keeps no permissions (FAT, some network shares): nothing to tighten.
    fn no_acls(e: &io::Error) -> bool {
        matches!(e.raw_os_error(), Some(1 | 50)) // ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED
    }

    /// SAFETY: `sid` is a valid SID.
    unsafe fn sid_string(sid: PSID) -> io::Result<String> {
        let mut s: PWSTR = null_mut();
        if ConvertSidToStringSidW(sid, &mut s) == 0 {
            return Err(io::Error::last_os_error());
        }
        let len = (0..).take_while(|&i| *s.add(i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, len));
        LocalFree(s.cast());
        Ok(out)
    }

    /// This process's user, as an SID string.
    pub fn current_user_sid() -> io::Result<String> {
        // SAFETY: the token handle is closed once read; the buffer is u64-aligned and large
        // enough for a TOKEN_USER (an SID is at most 68 bytes).
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = [0u64; 64];
            let mut len = 0u32;
            let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), std::mem::size_of_val(&buf) as u32, &mut len);
            let err = io::Error::last_os_error();
            CloseHandle(token);
            if ok == 0 {
                return Err(err);
            }
            sid_string((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid)
        }
    }

    /// Whether `path`'s DACL is protected (inherits nothing) and the SIDs it allows. A
    /// missing DACL lets everyone in, so it reads as allowing Everyone.
    pub fn dacl(path: &Path) -> io::Result<(bool, Vec<String>)> {
        // SAFETY: the descriptor GetNamedSecurityInfoW returns owns the DACL and is freed
        // after the ACEs are read; ACEs are read only within AceCount.
        unsafe {
            let (mut acl, mut sd): (*mut ACL, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
            let e = GetNamedSecurityInfoW(
                wide(path).as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut acl,
                null_mut(),
                &mut sd,
            );
            if e != ERROR_SUCCESS {
                return Err(os_err(e));
            }
            let (mut control, mut rev) = (0u16, 0u32);
            GetSecurityDescriptorControl(sd, &mut control, &mut rev);
            let mut sids = Vec::new();
            if acl.is_null() {
                sids.push("S-1-1-0".to_owned());
            } else {
                for i in 0..u32::from((*acl).AceCount) {
                    let mut ace = null_mut();
                    if GetAce(acl, i, &mut ace) == 0 {
                        continue;
                    }
                    match (*(ace as *const ACE_HEADER)).AceType {
                        // ACCESS_ALLOWED_ACE_TYPE
                        0 => {
                            let a = ace as *const ACCESS_ALLOWED_ACE;
                            sids.push(sid_string(std::ptr::addr_of!((*a).SidStart) as PSID)?);
                        }
                        // ACCESS_DENIED_ACE_TYPE only takes away.
                        1 => {}
                        // Any other kind may let someone in: never counts as private.
                        _ => sids.push("?".to_owned()),
                    }
                }
            }
            LocalFree(sd);
            Ok((control & SE_DACL_PROTECTED != 0, sids))
        }
    }

    /// Replaces `path`'s DACL with the one in `sddl` ("D:P..." protects it from inheriting),
    /// passing inheritable entries on to what is inside.
    pub fn set_dacl(path: &Path, sddl: &str) -> io::Result<()> {
        // SAFETY: the descriptor is freed after the call; the DACL points into it.
        unsafe {
            let mut sd: PSECURITY_DESCRIPTOR = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) == 0 {
                return Err(io::Error::last_os_error());
            }
            let (mut present, mut defaulted, mut acl) = (0, 0, null_mut());
            let r = if GetSecurityDescriptorDacl(sd, &mut present, &mut acl, &mut defaulted) == 0 {
                Err(io::Error::last_os_error())
            } else {
                let protect = if sddl.starts_with("D:P") {
                    PROTECTED_DACL_SECURITY_INFORMATION
                } else {
                    UNPROTECTED_DACL_SECURITY_INFORMATION
                };
                let e = SetNamedSecurityInfoW(
                    wide(path).as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | protect,
                    null_mut(),
                    null_mut(),
                    acl,
                    null(),
                );
                if e == ERROR_SUCCESS {
                    Ok(())
                } else {
                    Err(os_err(e))
                }
            };
            LocalFree(sd);
            r
        }
    }

    /// Gives `dir` a protected DACL for this user, SYSTEM and Administrators, unless it has
    /// one that lets no one else in already (so the tree is walked once, not every start).
    pub fn make_private(dir: &Path) -> io::Result<()> {
        let me = current_user_sid()?;
        let allowed = [me.as_str(), SYSTEM, ADMINISTRATORS];
        let had_dacl = match dacl(dir) {
            Ok((true, sids)) if sids.iter().all(|s| allowed.contains(&s.as_str())) => return Ok(()),
            Ok((_, sids)) => sids != ["S-1-1-0"],
            Err(e) if no_acls(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        match set_dacl(dir, &format!("D:P(A;OICI;FA;;;{me})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")) {
            // A volume with no DACLs at all (FAT) has nothing to tighten.
            Err(e) if no_acls(&e) || !had_dacl => Ok(()),
            r => r,
        }
    }
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let (tmp, mut file) = loop {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let name = format!(".freespeak-{}-{sequence}.tmp", std::process::id());
        if path.file_name().is_some_and(|target| target.eq_ignore_ascii_case(std::ffi::OsStr::new(&name))) {
            continue;
        }
        let tmp = path.with_file_name(name);
        match opts.open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let written = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    sync_parent(path)?;
    Ok(())
}

fn sync_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        #[cfg(unix)]
        {
            let dir = File::open(if parent.as_os_str().is_empty() { Path::new(".") } else { parent })?;
            dir.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            let _ = parent;
        }
    }
    Ok(())
}

pub fn encode_map(map: &HashMap<Vec<u8>, Vec<u8>>) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&MLS_MAGIC);
    body.extend_from_slice(&(map.len() as u32).to_be_bytes());
    // Deterministic order is not required for correctness, but helps tests.
    let mut items: Vec<_> = map.iter().collect();
    items.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in items {
        body.extend_from_slice(&(k.len() as u32).to_be_bytes());
        body.extend_from_slice(k);
        body.extend_from_slice(&(v.len() as u32).to_be_bytes());
        body.extend_from_slice(v);
    }
    let crc = crc32(&body);
    body.extend_from_slice(&crc.to_be_bytes());
    body
}

pub fn decode_map(data: &[u8]) -> Result<HashMap<Vec<u8>, Vec<u8>>> {
    if data.len() < 8 + 4 + 4 {
        return Err(Error::storage("mls state too short"));
    }
    let (body, crc_bytes) = data.split_at(data.len() - 4);
    if body[0..8] != MLS_MAGIC {
        return Err(Error::storage("bad mls state magic"));
    }
    let expected = u32::from_be_bytes(crc_bytes.try_into().unwrap());
    if crc32(body) != expected {
        return Err(Error::storage("mls state checksum mismatch"));
    }
    let count = u32::from_be_bytes(body[8..12].try_into().unwrap()) as usize;
    let remaining = body.len().saturating_sub(12);
    if count > remaining / 8 {
        return Err(Error::storage("mls state count exceeds the file"));
    }
    let mut pos = 12;
    let mut map = HashMap::with_capacity(count);
    for _ in 0..count {
        if pos + 4 > body.len() {
            return Err(Error::storage("truncated mls key length"));
        }
        let klen = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        if pos + klen + 4 > body.len() {
            return Err(Error::storage("truncated mls key"));
        }
        let key = body[pos..pos + klen].to_vec();
        pos += klen;
        let vlen = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        if pos + vlen > body.len() {
            return Err(Error::storage("truncated mls value"));
        }
        let val = body[pos..pos + vlen].to_vec();
        pos += vlen;
        map.insert(key, val);
    }
    if pos != body.len() {
        return Err(Error::storage("trailing mls state bytes"));
    }
    Ok(map)
}

pub fn write_map(path: &Path, map: &HashMap<Vec<u8>, Vec<u8>>) -> Result<()> {
    atomic_write(path, &encode_map(map))
}

pub fn read_map(path: &Path) -> Result<HashMap<Vec<u8>, Vec<u8>>> {
    let mut f = File::open(path)?;
    let mut data = Vec::new();
    f.read_to_end(&mut data)?;
    decode_map(&data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_folder_is_made_or_tightened() {
        let dir = std::env::temp_dir().join(format!("freespeak-private-{}", std::process::id())).join("data");
        let _ = fs::remove_dir_all(dir.parent().unwrap());
        create_private_dir(&dir).unwrap();
        assert!(dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), 0o700);
            // One an older version made open to others is closed.
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
            create_private_dir(&dir).unwrap();
            assert_eq!(mode(&dir), 0o700);
        }
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    /// A data folder made inside one that lets Users and Authenticated Users modify (C:\X)
    /// keeps them out, and so does what is written in it.
    #[cfg(windows)]
    #[test]
    fn a_windows_private_folder_lets_no_other_user_in() {
        use super::win_acl::{current_user_sid, dacl, set_dacl};
        let parent = std::env::temp_dir().join(format!("freespeak-acl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        fs::create_dir_all(&parent).unwrap();
        let me = current_user_sid().unwrap();
        set_dacl(&parent, &format!("D:P(A;OICI;FA;;;{me})(A;OICI;0x1301bf;;;BU)(A;OICI;0x1301bf;;;AU)")).unwrap();
        let others = ["S-1-5-32-545", "S-1-5-11", "S-1-1-0"];
        let open_to_others = |p: &Path| dacl(p).unwrap().1.iter().any(|s| others.contains(&s.as_str()) || s == "?");
        // What the old code did: the folder inherits the parent's entries.
        let old = parent.join("old");
        fs::create_dir_all(&old).unwrap();
        assert!(open_to_others(&old), "the test parent should pass Users on");
        let dir = parent.join("data");
        create_private_dir(&dir).unwrap();
        let (protected, _) = dacl(&dir).unwrap();
        assert!(protected && !open_to_others(&dir));
        atomic_write(&dir.join("identity.bin"), b"secret").unwrap();
        assert!(!open_to_others(&dir.join("identity.bin")));
        // An existing folder that let others in is tightened, with what is in it.
        fs::write(old.join("invite.txt"), b"x").unwrap();
        assert!(open_to_others(&old.join("invite.txt")));
        create_private_dir(&old).unwrap();
        assert!(!open_to_others(&old) && !open_to_others(&old.join("invite.txt")));
        let _ = fs::remove_dir_all(&parent);
    }

    #[test]
    fn map_roundtrip_and_atomic_write() {
        let mut map = HashMap::new();
        map.insert(b"alpha".to_vec(), b"one".to_vec());
        map.insert(b"beta".to_vec(), vec![0, 1, 2, 255]);
        let encoded = encode_map(&map);
        let decoded = decode_map(&encoded).unwrap();
        assert_eq!(decoded, map);

        let mut path = std::env::temp_dir();
        path.push(format!("freespeak-mls-{}.bin", std::process::id()));
        write_map(&path, &map).unwrap();
        let loaded = read_map(&path).unwrap();
        assert_eq!(loaded, map);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn atomic_write_preserves_an_existing_file_with_the_old_temp_name() {
        let dir = std::env::temp_dir().join(format!("freespeak-atomic-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.txt");
        let sidecar = dir.join("settings.tmp");
        fs::write(&sidecar, b"keep me").unwrap();

        atomic_write(&path, b"first").unwrap();
        atomic_write(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        assert_eq!(fs::read(&sidecar).unwrap(), b"keep me");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_corrupt_checksum() {
        let mut map = HashMap::new();
        map.insert(b"k".to_vec(), b"v".to_vec());
        let mut encoded = encode_map(&map);
        let last = encoded.len() - 1;
        encoded[last] ^= 0x01;
        assert!(decode_map(&encoded).is_err());
    }

    #[test]
    fn decode_map_rejects_huge_count() {
        let mut body = Vec::new();
        body.extend_from_slice(&MLS_MAGIC);
        body.extend_from_slice(&u32::MAX.to_be_bytes());
        let crc = crc32(&body);
        body.extend_from_slice(&crc.to_be_bytes());
        assert!(decode_map(&body).is_err());
    }
}
