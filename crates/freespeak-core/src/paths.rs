use std::path::{Path, PathBuf};

/// User-facing default data directory (GUI). Never uses a username as a label.
pub fn default_data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("FREESPEAK_DATA") {
        let v = v.trim();
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        if !base.is_empty() {
            return PathBuf::from(base).join("FreeSpeak");
        }
    }
    if cfg!(target_os = "macos") {
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home).join("Library/Application Support/FreeSpeak");
            }
        }
    }
    if cfg!(target_os = "android") {
        // android_main sets FREESPEAK_DATA to the app's internal files dir.
        // This is a last-resort path if it did not.
        return PathBuf::from("/data/data/app.freespeak.FreeSpeak/files");
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("freespeak");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".local/share/freespeak");
        }
    }
    PathBuf::from("freespeak-data")
}


#[derive(Clone, Debug)]
pub struct DataDir {
    pub root: PathBuf,
}

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        crate::storage::create_private_dir(&self.root)
    }

    pub fn identity(&self) -> PathBuf {
        self.root.join("identity.bin")
    }
    /// This device's box key for the hub (owner-only; in backups).
    pub fn box_key(&self) -> PathBuf {
        self.root.join("box-key.bin")
    }
    /// This device's room keys for the hub (protocol 3), sealed with the vault key.
    pub fn room_keys(&self) -> PathBuf {
        self.root.join("room-keys.bin")
    }
    /// What this device opened in each room, for search, each record sealed with the vault key.
    pub fn local_search(&self) -> PathBuf {
        self.root.join("local-search")
    }
    /// The host's copy of its members' box keys.
    pub fn box_keys(&self) -> PathBuf {
        self.root.join("box-keys.bin")
    }
    pub fn mls_state(&self) -> PathBuf {
        self.root.join("mls-state.bin")
    }
    pub fn group_id(&self) -> PathBuf {
        self.root.join("group-id.bin")
    }
    pub fn messages(&self) -> PathBuf {
        self.root.join("messages.log")
    }
    /// Home's live data: posts, comments, reactions, votes, published values.
    pub fn home_data(&self) -> PathBuf {
        self.root.join("home").join("data")
    }
    /// The space's Home ([`crate::home`]), in its readable form.
    pub fn home_file(&self) -> PathBuf {
        self.root.join("home").join("home.fsh")
    }
    /// The host's per-room message store ([`crate::chatstore`]).
    /// The sealed files of nodes with history (the host's).
    pub fn kept_files(&self) -> PathBuf {
        self.root.join("room-files")
    }
    pub fn chat_store(&self) -> PathBuf {
        self.root.join("rooms")
    }
    pub fn invites(&self) -> PathBuf {
        self.root.join("invites.bin")
    }
    pub fn admitted(&self) -> PathBuf {
        self.root.join("admitted.bin")
    }
    /// The host's recent group changes, for members who missed them.
    pub fn commits(&self) -> PathBuf {
        self.root.join("commits.bin")
    }
    pub fn host_info(&self) -> PathBuf {
        self.root.join("host-info.bin")
    }
    pub fn host_space(&self) -> PathBuf {
        self.root.join("host-space")
    }
    pub fn invite_file(&self) -> PathBuf {
        self.root.join("invite.txt")
    }
    pub fn node_kind(&self) -> PathBuf {
        self.root.join("node-kind")
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.txt")
    }
    pub fn avatars(&self) -> PathBuf {
        self.root.join("avatars")
    }
    pub fn avatar_file(&self, fingerprint: &str) -> PathBuf {
        self.avatars().join(crate::avatar::cache_file_name(fingerprint))
    }
    pub fn display_names(&self) -> PathBuf {
        self.root.join("display-names.txt")
    }
    pub fn inbound(&self) -> PathBuf {
        self.root.join("inbound")
    }
    pub fn transfers(&self) -> PathBuf {
        self.root.join("transfers")
    }
    pub fn skins(&self) -> PathBuf {
        self.root.join("skins")
    }
    /// The person's own backdrop effects (`.rfx` files, Settings → Appearance → Backdrop).
    pub fn backdrops(&self) -> PathBuf {
        self.root.join("backdrops")
    }
    pub fn gifs(&self) -> PathBuf {
        self.root.join("gifs")
    }
    pub fn host_gifs(&self) -> PathBuf {
        self.host_space().join("gifs")
    }
    /// The theme package a host serves its members (docs/design/themes.md §7).
    pub fn host_themes(&self) -> PathBuf {
        self.host_space().join("themes")
    }
    /// The person's own themes (folders and `.fstheme` files), and `downloaded/<hash>/` for
    /// those spaces sent.
    pub fn themes(&self) -> PathBuf {
        self.root.join("themes")
    }
    pub fn game_files(&self) -> PathBuf {
        self.host_space().join("game")
    }
    pub fn host_settings(&self) -> PathBuf {
        self.root.join("host-settings.txt")
    }
    pub(crate) fn host_room_id_reservation(&self) -> PathBuf {
        self.host_space().join("last-room-id")
    }
    pub fn roster(&self) -> PathBuf {
        self.root.join("roster.bin")
    }
    pub fn spaces(&self) -> PathBuf {
        self.root.join("spaces")
    }
    pub fn friends(&self) -> PathBuf {
        self.root.join("friends")
    }
    pub fn bot_audit(&self) -> PathBuf {
        self.root.join("bot-audit.log")
    }
    /// Host bots: one settings file each, with its script and saved values.
    pub fn host_bots(&self) -> PathBuf {
        self.root.join("host-bots")
    }

    /// Fingerprints of people on this device who opted in to bot DMs.
    pub fn bot_dm_allow(&self) -> PathBuf {
        self.root.join("bot-dm-allow.txt")
    }

}

impl AsRef<Path> for DataDir {
    fn as_ref(&self) -> &Path {
        &self.root
    }
}
