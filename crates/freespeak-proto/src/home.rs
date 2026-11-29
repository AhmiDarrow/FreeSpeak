//! Home: a space's front page (`docs/design/home.md`). Pages hold sections;
//! a section is a grid of blocks; a block is a widget with typed settings.
//!
//! Everything here is data. The host keeps it (`home/home.fsh`, the
//! readable format below), checks every edit against the widget catalogue,
//! and sends each member the parts their role may see. Drawing it is the UI
//! engine's job.
//!
//! The file format is one object per line, children after their parent:
//!
//! ```text
//! home version=3
//! theme accent=#3b6cff background="" density=normal corners=soft
//! page id=1 title=Home icon=house visible=""
//! section id=10 title="" background="" visible="" columns=12 row_height=48 gap=8
//! block id=100 kind=banner place=0,0,12,3 narrow="" visible=""
//! set title "Welcome to the space"
//! ```

use crate::error::{Error, Result};
use crate::words::{quote, split_words, Word};

pub const MAX_PAGES: usize = 16;
pub const MAX_SECTIONS: usize = 32;
pub const MAX_BLOCKS: usize = 64;
/// The whole Home, as text.
pub const MAX_HOME_BYTES: usize = 1 << 20;
pub const MAX_TITLE: usize = 128;
pub const MAX_VISIBLE_ROLES: usize = 32;
pub const MAX_COLUMNS: u8 = 24;
pub const MAX_ROW: u16 = 1024;
pub const MAX_BLOCK_HEIGHT: u16 = 64;
/// Settings a block may have.
pub const MAX_SETTINGS: usize = 64;
/// Ops in one edit.
pub const MAX_OPS: usize = 256;
/// Custom widget scripts Home may hold, and the size of one.
pub const MAX_SCRIPTS: usize = 32;
pub const MAX_SCRIPT_BYTES: usize = 64 << 10;

// ---- model ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Roomy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Corners {
    Square,
    #[default]
    Soft,
    Round,
}

impl Density {
    fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "compact" => Self::Compact,
            "normal" => Self::Normal,
            "roomy" => Self::Roomy,
            _ => return Err(Error::protocol(format!("unknown density {s:?}"))),
        })
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Normal => "normal",
            Self::Roomy => "roomy",
        }
    }
}

impl Corners {
    fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "square" => Self::Square,
            "soft" => Self::Soft,
            "round" => Self::Round,
            _ => return Err(Error::protocol(format!("unknown corner style {s:?}"))),
        })
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Square => "square",
            Self::Soft => "soft",
            Self::Round => "round",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Theme {
    /// `#rrggbb`, or empty for the skin's own.
    pub accent: String,
    /// A colour (`#rrggbb`), an image (see [`FieldType::Image`]), or empty.
    pub background: String,
    pub density: Density,
    pub corners: Corners,
}

/// Where a block sits on its section's grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub col: u8,
    pub row: u16,
    pub w: u8,
    pub h: u16,
}

impl Place {
    fn parse(s: &str) -> Result<Self> {
        let v: Vec<&str> = s.split(',').collect();
        let n = |i: usize| -> Result<u32> { v.get(i).and_then(|x| x.trim().parse().ok()).ok_or_else(|| Error::protocol(format!("a place is col,row,width,height, not {s:?}"))) };
        if v.len() != 4 {
            return Err(Error::protocol(format!("a place is col,row,width,height, not {s:?}")));
        }
        let (col, row, w, h) = (n(0)?, n(1)?, n(2)?, n(3)?);
        if col > 255 || w > 255 || row > u16::MAX as u32 || h > u16::MAX as u32 {
            return Err(Error::protocol("a place is out of range"));
        }
        Ok(Self { col: col as u8, row: row as u16, w: w as u8, h: h as u16 })
    }
    fn format(&self) -> String {
        format!("{},{},{},{}", self.col, self.row, self.w, self.h)
    }
    fn check(&self, columns: u8) -> Result<()> {
        if self.w == 0 || self.h == 0 || self.col as u16 + self.w as u16 > columns as u16 || self.row > MAX_ROW || self.h > MAX_BLOCK_HEIGHT {
            return Err(Error::protocol("a block does not fit its section's grid"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub id: u64,
    /// A built-in widget ([`WIDGETS`]) or `script:<id>`.
    pub kind: String,
    pub place: Place,
    /// Where it sits on a narrow (phone) screen; `None` stacks it in order.
    pub narrow: Option<Place>,
    /// Roles that see it; empty: everyone.
    pub visible_to: Vec<u32>,
    /// Its settings, by key (missing: the default).
    pub config: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub id: u64,
    pub title: String,
    pub background: String,
    pub visible_to: Vec<u32>,
    pub columns: u8,
    /// Height of one grid row, in the skin's units.
    pub row_height: u16,
    pub gap: u8,
    pub blocks: Vec<Block>,
}

impl Section {
    pub fn new(id: u64) -> Self {
        Self { id, title: String::new(), background: String::new(), visible_to: Vec::new(), columns: 12, row_height: 48, gap: 8, blocks: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: u64,
    pub title: String,
    pub icon: String,
    pub visible_to: Vec<u32>,
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Home {
    /// Bumped on every change.
    pub version: u64,
    pub theme: Theme,
    pub pages: Vec<Page>,
    /// Custom widgets' Lua source, used by `script:<id>` blocks. Members get
    /// the scripts of the blocks they can see, and run them on their device.
    pub scripts: Vec<Script>,
}

/// A custom widget's Lua source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub source: String,
}

fn script_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A script, as an object an op can touch: a hash of its id with the top
/// bit set (block, section and page ids are given small).
pub fn script_object(id: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h | (1 << 63)
}

fn roles_of(s: &str) -> Result<Vec<u32>> {
    let v: Vec<u32> = s
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(|x| x.parse().map_err(|_| Error::protocol(format!("{x:?} is not a role"))))
        .collect::<Result<_>>()?;
    if v.len() > MAX_VISIBLE_ROLES {
        return Err(Error::protocol("too many roles in one list"));
    }
    Ok(v)
}

fn roles_str(v: &[u32]) -> String {
    v.iter().map(|r| r.to_string()).collect::<Vec<_>>().join(",")
}

fn sees(visible_to: &[u32], role: u32) -> bool {
    visible_to.is_empty() || visible_to.contains(&role)
}

fn text_ok(s: &str, max: usize, what: &str) -> Result<()> {
    if s.len() > max {
        return Err(Error::protocol(format!("{what} is too long (at most {max} bytes)")));
    }
    if s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(Error::protocol(format!("{what} has a control character")));
    }
    Ok(())
}

/// Named words of one line, with the line's first bare word.
struct Line {
    verb: String,
    named: Vec<(String, String)>,
    bare: Vec<String>,
}

impl Line {
    fn of(line: &str) -> Result<Self> {
        let mut words = split_words(line)?.into_iter();
        let verb = match words.next() {
            Some(Word { key: None, value }) => value,
            _ => return Err(Error::protocol(format!("a Home line starts with a word: {line:?}"))),
        };
        let (mut named, mut bare) = (Vec::new(), Vec::new());
        for w in words {
            match w.key {
                Some(k) => named.push((k, w.value)),
                None => bare.push(w.value),
            }
        }
        Ok(Self { verb, named, bare })
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.named.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str())
    }
    fn need(&self, k: &str) -> Result<&str> {
        self.get(k).ok_or_else(|| Error::protocol(format!("{} needs {k}=", self.verb)))
    }
    fn num<T: std::str::FromStr>(&self, k: &str) -> Result<T> {
        self.need(k)?.parse().map_err(|_| Error::protocol(format!("{k} must be a number")))
    }
    fn num_or<T: std::str::FromStr>(&self, k: &str, d: T) -> Result<T> {
        match self.get(k) {
            Some(v) => v.parse().map_err(|_| Error::protocol(format!("{k} must be a number"))),
            None => Ok(d),
        }
    }
}

impl Theme {
    fn from_line(l: &Line) -> Result<Self> {
        Ok(Self {
            accent: l.get("accent").unwrap_or("").to_string(),
            background: l.get("background").unwrap_or("").to_string(),
            density: Density::parse(l.get("density").unwrap_or("normal"))?,
            corners: Corners::parse(l.get("corners").unwrap_or("soft"))?,
        })
    }
    fn words(&self) -> String {
        format!(
            "accent={} background={} density={} corners={}",
            quote(&self.accent),
            quote(&self.background),
            self.density.as_str(),
            self.corners.as_str()
        )
    }
    fn check(&self) -> Result<()> {
        check_value(&FieldType::Colour, &self.accent, "the accent")?;
        if !self.background.is_empty() && check_value(&FieldType::Colour, &self.background, "").is_err() {
            check_value(&FieldType::Image, &self.background, "the background")?;
        }
        Ok(())
    }
}

impl Page {
    fn from_line(l: &Line) -> Result<Self> {
        Ok(Self {
            id: l.num("id")?,
            title: l.get("title").unwrap_or("").to_string(),
            icon: l.get("icon").unwrap_or("").to_string(),
            visible_to: roles_of(l.get("visible").unwrap_or(""))?,
            sections: Vec::new(),
        })
    }
    fn words(&self) -> String {
        format!("id={} title={} icon={} visible={}", self.id, quote(&self.title), quote(&self.icon), quote(&roles_str(&self.visible_to)))
    }
}

impl Section {
    fn from_line(l: &Line) -> Result<Self> {
        Ok(Self {
            id: l.num("id")?,
            title: l.get("title").unwrap_or("").to_string(),
            background: l.get("background").unwrap_or("").to_string(),
            visible_to: roles_of(l.get("visible").unwrap_or(""))?,
            columns: l.num_or("columns", 12)?,
            row_height: l.num_or("row_height", 48)?,
            gap: l.num_or("gap", 8)?,
            blocks: Vec::new(),
        })
    }
    fn words(&self) -> String {
        format!(
            "id={} title={} background={} visible={} columns={} row_height={} gap={}",
            self.id,
            quote(&self.title),
            quote(&self.background),
            quote(&roles_str(&self.visible_to)),
            self.columns,
            self.row_height,
            self.gap
        )
    }
}

impl Block {
    fn from_line(l: &Line) -> Result<Self> {
        let narrow = match l.get("narrow").unwrap_or("") {
            "" => None,
            s => Some(Place::parse(s)?),
        };
        let mut config = Vec::new();
        for (k, v) in &l.named {
            if let Some(key) = k.strip_prefix("c.") {
                config.push((key.to_string(), v.clone()));
            }
        }
        Ok(Self {
            id: l.num("id")?,
            kind: l.need("kind")?.to_string(),
            place: Place::parse(l.need("place")?)?,
            narrow,
            visible_to: roles_of(l.get("visible").unwrap_or(""))?,
            config,
        })
    }
    /// The block's own words; with `inline`, its settings too (as `c.key=`).
    fn words(&self, inline: bool) -> String {
        let mut s = format!(
            "id={} kind={} place={} narrow={} visible={}",
            self.id,
            quote(&self.kind),
            self.place.format(),
            quote(&self.narrow.map(|p| p.format()).unwrap_or_default()),
            quote(&roles_str(&self.visible_to))
        );
        if inline {
            for (k, v) in &self.config {
                s.push_str(&format!(" c.{k}={}", quote(v)));
            }
        }
        s
    }
    /// A setting, or its default from the catalogue.
    pub fn setting(&self, key: &str) -> Option<&str> {
        self.config.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).or_else(|| {
            widget(&self.kind).and_then(|w| w.fields.iter().find(|f| f.key == key)).map(|f| f.default)
        })
    }
}

impl Home {
    /// A first Home for a new space: a welcome banner, a note, the rooms and
    /// who is online. Hosts change it from there.
    pub fn starter() -> Self {
        let block = |id: u64, kind: &str, place: Place, config: &[(&str, &str)]| Block {
            id,
            kind: kind.into(),
            place,
            narrow: None,
            visible_to: Vec::new(),
            config: config.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        };
        let mut s = Section::new(10);
        s.blocks = vec![
            block(100, "banner", Place { col: 0, row: 0, w: 12, h: 3 }, &[("title", "Welcome"), ("subtitle", "Glad you are here.")]),
            block(101, "text", Place { col: 0, row: 3, w: 8, h: 4 }, &[("body", "This is the hub's Home. Hosts can change everything on it.")]),
            block(102, "rooms", Place { col: 8, row: 3, w: 4, h: 6 }, &[]),
            block(103, "online", Place { col: 0, row: 7, w: 8, h: 3 }, &[]),
        ];
        Self {
            version: 1,
            theme: Theme::default(),
            pages: vec![Page { id: 1, title: "Home".into(), icon: "house".into(), visible_to: Vec::new(), sections: vec![s] }],
            scripts: Vec::new(),
        }
    }

    pub fn format(&self) -> String {
        let mut out = String::from("# FreeSpeak Home\n");
        out.push_str(&format!("home version={}\n", self.version));
        out.push_str(&format!("theme {}\n", self.theme.words()));
        for p in &self.pages {
            out.push_str(&format!("page {}\n", p.words()));
            for s in &p.sections {
                out.push_str(&format!("section {}\n", s.words()));
                for b in &s.blocks {
                    out.push_str(&format!("block {}\n", b.words(false)));
                    for (k, v) in &b.config {
                        out.push_str(&format!("set {} {}\n", quote(k), quote(v)));
                    }
                }
            }
        }
        for sc in &self.scripts {
            out.push_str(&format!("script id={} name={} source={}\n", quote(&sc.id), quote(&sc.name), quote(&sc.source)));
        }
        out
    }

    /// Read a Home and check it whole (sizes, the grid, every setting).
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > MAX_HOME_BYTES {
            return Err(Error::protocol("Home is too big"));
        }
        let mut home = Self { version: 0, theme: Theme::default(), pages: Vec::new(), scripts: Vec::new() };
        for (n, raw) in text.lines().enumerate() {
            let raw = raw.trim_end_matches('\r');
            if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
                continue;
            }
            let at = |e: Error| Error::protocol(format!("Home line {}: {e}", n + 1));
            let l = Line::of(raw).map_err(at)?;
            match l.verb.as_str() {
                "home" => home.version = l.num("version").map_err(at)?,
                "theme" => home.theme = Theme::from_line(&l).map_err(at)?,
                "page" => home.pages.push(Page::from_line(&l).map_err(at)?),
                "section" => {
                    let s = Section::from_line(&l).map_err(at)?;
                    home.pages.last_mut().ok_or_else(|| at(Error::protocol("a section before any page")))?.sections.push(s);
                }
                "block" => {
                    let b = Block::from_line(&l).map_err(at)?;
                    let page = home.pages.last_mut().ok_or_else(|| at(Error::protocol("a block before any page")))?;
                    page.sections.last_mut().ok_or_else(|| at(Error::protocol("a block before any section")))?.blocks.push(b);
                }
                "script" => home.scripts.push(Script {
                    id: l.need("id").map_err(at)?.to_string(),
                    name: l.get("name").unwrap_or("").to_string(),
                    source: l.need("source").map_err(at)?.to_string(),
                }),
                "set" => {
                    let b = home
                        .pages
                        .last_mut()
                        .and_then(|p| p.sections.last_mut())
                        .and_then(|s| s.blocks.last_mut())
                        .ok_or_else(|| at(Error::protocol("a setting before any block")))?;
                    match l.bare.as_slice() {
                        [k, v] => b.config.push((k.clone(), v.clone())),
                        _ => return Err(at(Error::protocol("a setting is: set <key> <value>"))),
                    }
                }
                other => return Err(at(Error::protocol(format!("unknown Home line {other:?}")))),
            }
        }
        home.check()?;
        Ok(home)
    }

    /// Check everything: limits, unique ids, the grid, every block's settings.
    pub fn check(&self) -> Result<()> {
        self.theme.check()?;
        if self.pages.is_empty() || self.pages.len() > MAX_PAGES {
            return Err(Error::protocol(format!("Home has 1 to {MAX_PAGES} pages")));
        }
        let mut ids = std::collections::HashSet::new();
        let mut unique = |id: u64| if id == 0 || !ids.insert(id) { Err(Error::protocol(format!("id {id} is used twice (or is 0)"))) } else { Ok(()) };
        for p in &self.pages {
            unique(p.id)?;
            text_ok(&p.title, MAX_TITLE, "a page title")?;
            text_ok(&p.icon, 64, "a page icon")?;
            if p.sections.len() > MAX_SECTIONS {
                return Err(Error::protocol(format!("a page has at most {MAX_SECTIONS} sections")));
            }
            for s in &p.sections {
                unique(s.id)?;
                text_ok(&s.title, MAX_TITLE, "a section title")?;
                if !s.background.is_empty() && check_value(&FieldType::Colour, &s.background, "").is_err() {
                    check_value(&FieldType::Image, &s.background, "a section background")?;
                }
                if s.columns == 0 || s.columns > MAX_COLUMNS || s.row_height < 8 || s.row_height > 512 || s.gap > 64 {
                    return Err(Error::protocol("a section's grid is out of range"));
                }
                if s.blocks.len() > MAX_BLOCKS {
                    return Err(Error::protocol(format!("a section has at most {MAX_BLOCKS} blocks")));
                }
                for b in &s.blocks {
                    unique(b.id)?;
                    b.place.check(s.columns)?;
                    if let Some(n) = b.narrow {
                        n.check(s.columns)?;
                    }
                    check_config(&b.kind, &b.config)?;
                    if let Some(id) = b.kind.strip_prefix("script:") {
                        if !self.scripts.iter().any(|sc| sc.id == id) {
                            return Err(Error::protocol(format!("no custom widget {id:?} in Home")));
                        }
                    }
                }
            }
        }
        if self.scripts.len() > MAX_SCRIPTS {
            return Err(Error::protocol(format!("Home holds at most {MAX_SCRIPTS} custom widgets")));
        }
        let mut seen = std::collections::HashSet::new();
        for sc in &self.scripts {
            if !script_id_ok(&sc.id) || !seen.insert(sc.id.as_str()) {
                return Err(Error::protocol(format!("{:?} is not a custom widget name (or is used twice)", sc.id)));
            }
            text_ok(&sc.name, MAX_TITLE, "a custom widget's name")?;
            if sc.source.len() > MAX_SCRIPT_BYTES || sc.source.contains('\0') {
                return Err(Error::protocol("a custom widget is at most 64 KiB of text"));
            }
        }
        if self.format().len() > MAX_HOME_BYTES {
            return Err(Error::protocol("Home is too big"));
        }
        Ok(())
    }

    /// What a member with `role` sees: hidden pages, sections and blocks
    /// left out. `everything`: an editor, who sees it all.
    pub fn for_role(&self, role: u32, everything: bool) -> Self {
        if everything {
            return self.clone();
        }
        let mut h = self.clone();
        h.pages.retain(|p| sees(&p.visible_to, role));
        for p in &mut h.pages {
            p.sections.retain(|s| sees(&s.visible_to, role));
            for s in &mut p.sections {
                s.blocks.retain(|b| sees(&b.visible_to, role));
            }
        }
        // Only the scripts of blocks this member can see.
        let used: std::collections::HashSet<String> = h
            .pages
            .iter()
            .flat_map(|p| &p.sections)
            .flat_map(|s| &s.blocks)
            .filter_map(|b| b.kind.strip_prefix("script:").map(str::to_string))
            .collect();
        h.scripts.retain(|sc| used.contains(&sc.id));
        h
    }

    /// Block `id` if a member with `role` can see it (its page, section and
    /// itself), without copying Home. `everything`: an editor.
    pub fn visible_block(&self, id: u64, role: u32, everything: bool) -> Option<&Block> {
        for p in &self.pages {
            for s in &p.sections {
                if let Some(b) = s.blocks.iter().find(|b| b.id == id) {
                    let seen = everything || (sees(&p.visible_to, role) && sees(&s.visible_to, role) && sees(&b.visible_to, role));
                    return seen.then_some(b);
                }
            }
        }
        None
    }

    /// Every block's id.
    pub fn block_ids(&self) -> Vec<u64> {
        self.pages.iter().flat_map(|p| &p.sections).flat_map(|s| &s.blocks).map(|b| b.id).collect()
    }

    pub fn block(&self, id: u64) -> Option<&Block> {
        self.pages.iter().flat_map(|p| &p.sections).flat_map(|s| &s.blocks).find(|b| b.id == id)
    }

    fn section_mut(&mut self, id: u64) -> Option<&mut Section> {
        self.pages.iter_mut().flat_map(|p| &mut p.sections).find(|s| s.id == id)
    }

    fn take_block(&mut self, id: u64) -> Option<Block> {
        for s in self.pages.iter_mut().flat_map(|p| &mut p.sections) {
            if let Some(i) = s.blocks.iter().position(|b| b.id == id) {
                return Some(s.blocks.remove(i));
            }
        }
        None
    }

    fn take_section(&mut self, id: u64) -> Option<Section> {
        for p in &mut self.pages {
            if let Some(i) = p.sections.iter().position(|s| s.id == id) {
                return Some(p.sections.remove(i));
            }
        }
        None
    }

    /// Apply an edit: every op or none, then a full check. The result has
    /// the next version.
    pub fn apply(&self, ops: &[HomeOp]) -> Result<Home> {
        if ops.is_empty() || ops.len() > MAX_OPS {
            return Err(Error::protocol(format!("an edit has 1 to {MAX_OPS} changes")));
        }
        let mut h = self.clone();
        for op in ops {
            h.apply_one(op)?;
        }
        // The new version first: the size check counts its line too.
        h.version = self.version + 1;
        h.check()?;
        Ok(h)
    }

    fn apply_one(&mut self, op: &HomeOp) -> Result<()> {
        let missing = |what: &str, id: u64| Error::protocol(format!("no {what} {id}"));
        match op {
            HomeOp::SetTheme(t) => self.theme = t.clone(),
            HomeOp::AddPage { index, page } => {
                if !page.sections.is_empty() {
                    return Err(Error::protocol("add a page empty, then its sections"));
                }
                let i = (*index as usize).min(self.pages.len());
                self.pages.insert(i, page.clone());
            }
            HomeOp::SetPage { id, title, icon, visible_to } => {
                let p = self.pages.iter_mut().find(|p| p.id == *id).ok_or_else(|| missing("page", *id))?;
                p.title = title.clone();
                p.icon = icon.clone();
                p.visible_to = visible_to.clone();
            }
            HomeOp::MovePage { id, index } => {
                let i = self.pages.iter().position(|p| p.id == *id).ok_or_else(|| missing("page", *id))?;
                let p = self.pages.remove(i);
                let to = (*index as usize).min(self.pages.len());
                self.pages.insert(to, p);
            }
            HomeOp::RemovePage { id } => {
                let before = self.pages.len();
                self.pages.retain(|p| p.id != *id);
                if self.pages.len() == before {
                    return Err(missing("page", *id));
                }
            }
            HomeOp::AddSection { page, index, section } => {
                if !section.blocks.is_empty() {
                    return Err(Error::protocol("add a section empty, then its blocks"));
                }
                let p = self.pages.iter_mut().find(|p| p.id == *page).ok_or_else(|| missing("page", *page))?;
                let i = (*index as usize).min(p.sections.len());
                p.sections.insert(i, section.clone());
            }
            HomeOp::SetSection { id, title, background, visible_to, columns, row_height, gap } => {
                let s = self.section_mut(*id).ok_or_else(|| missing("section", *id))?;
                s.title = title.clone();
                s.background = background.clone();
                s.visible_to = visible_to.clone();
                s.columns = *columns;
                s.row_height = *row_height;
                s.gap = *gap;
            }
            HomeOp::MoveSection { id, page, index } => {
                if !self.pages.iter().any(|p| p.id == *page) {
                    return Err(missing("page", *page));
                }
                let s = self.take_section(*id).ok_or_else(|| missing("section", *id))?;
                let p = self.pages.iter_mut().find(|p| p.id == *page).expect("checked above");
                let i = (*index as usize).min(p.sections.len());
                p.sections.insert(i, s);
            }
            HomeOp::RemoveSection { id } => {
                self.take_section(*id).ok_or_else(|| missing("section", *id))?;
            }
            HomeOp::AddBlock { section, block } => {
                self.section_mut(*section).ok_or_else(|| missing("section", *section))?.blocks.push(block.clone());
            }
            HomeOp::MoveBlock { id, section, place, narrow } => {
                if self.section_mut(*section).is_none() {
                    return Err(missing("section", *section));
                }
                let mut b = self.take_block(*id).ok_or_else(|| missing("block", *id))?;
                b.place = *place;
                b.narrow = *narrow;
                self.section_mut(*section).expect("checked above").blocks.push(b);
            }
            HomeOp::ConfigureBlock { id, config, visible_to } => {
                let b = self.pages.iter_mut().flat_map(|p| &mut p.sections).flat_map(|s| &mut s.blocks).find(|b| b.id == *id).ok_or_else(|| missing("block", *id))?;
                b.config = config.clone();
                b.visible_to = visible_to.clone();
            }
            HomeOp::RemoveBlock { id } => {
                self.take_block(*id).ok_or_else(|| missing("block", *id))?;
            }
            HomeOp::PutScript(sc) => match self.scripts.iter_mut().find(|x| x.id == sc.id) {
                Some(x) => *x = sc.clone(),
                None => self.scripts.push(sc.clone()),
            },
            HomeOp::RemoveScript { id } => {
                let used = self.pages.iter().flat_map(|p| &p.sections).flat_map(|s| &s.blocks).any(|b| b.kind.strip_prefix("script:") == Some(id.as_str()));
                if used {
                    return Err(Error::protocol("remove the blocks that use this custom widget first"));
                }
                let before = self.scripts.len();
                self.scripts.retain(|x| &x.id != id);
                if self.scripts.len() == before {
                    return Err(Error::protocol(format!("no custom widget {id:?} in Home")));
                }
            }
        }
        Ok(())
    }
}

// ---- edits ----

/// One change to Home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomeOp {
    SetTheme(Theme),
    /// A page with no sections yet, at `index`.
    AddPage { index: u32, page: Page },
    SetPage { id: u64, title: String, icon: String, visible_to: Vec<u32> },
    MovePage { id: u64, index: u32 },
    RemovePage { id: u64 },
    /// A section with no blocks yet.
    AddSection { page: u64, index: u32, section: Section },
    SetSection { id: u64, title: String, background: String, visible_to: Vec<u32>, columns: u8, row_height: u16, gap: u8 },
    MoveSection { id: u64, page: u64, index: u32 },
    RemoveSection { id: u64 },
    AddBlock { section: u64, block: Block },
    MoveBlock { id: u64, section: u64, place: Place, narrow: Option<Place> },
    /// Replace a block's settings and who sees it.
    ConfigureBlock { id: u64, config: Vec<(String, String)>, visible_to: Vec<u32> },
    RemoveBlock { id: u64 },
    /// Add or replace a custom widget's script (needs Add custom widgets).
    PutScript(Script),
    RemoveScript { id: String },
}

/// The theme, as an object an op can touch.
pub const THEME_ID: u64 = 0;

impl HomeOp {
    /// The objects this op touches (for merging concurrent edits): its own
    /// id and the container it goes into.
    pub fn touches(&self) -> Vec<u64> {
        match self {
            Self::SetTheme(_) => vec![THEME_ID],
            Self::AddPage { page, .. } => vec![page.id],
            Self::SetPage { id, .. } | Self::RemovePage { id } | Self::RemoveSection { id } | Self::RemoveBlock { id } => vec![*id],
            Self::MovePage { id, .. } => vec![*id],
            Self::AddSection { page, section, .. } => vec![section.id, *page],
            Self::SetSection { id, .. } => vec![*id],
            Self::MoveSection { id, page, .. } => vec![*id, *page],
            Self::AddBlock { section, block } => vec![block.id, *section],
            Self::MoveBlock { id, section, .. } => vec![*id, *section],
            Self::ConfigureBlock { id, .. } => vec![*id],
            Self::PutScript(sc) => vec![script_object(&sc.id)],
            Self::RemoveScript { id } => vec![script_object(id)],
        }
    }

    /// Whether this op adds or changes a custom (script) widget.
    pub fn is_script(&self) -> bool {
        match self {
            Self::AddBlock { block, .. } => block.kind.starts_with("script:"),
            Self::PutScript(_) | Self::RemoveScript { .. } => true,
            _ => false,
        }
    }

    pub fn format(&self) -> String {
        match self {
            Self::SetTheme(t) => format!("set_theme {}", t.words()),
            Self::AddPage { index, page } => format!("add_page index={index} {}", page.words()),
            Self::SetPage { id, title, icon, visible_to } => {
                format!("set_page id={id} title={} icon={} visible={}", quote(title), quote(icon), quote(&roles_str(visible_to)))
            }
            Self::MovePage { id, index } => format!("move_page id={id} index={index}"),
            Self::RemovePage { id } => format!("remove_page id={id}"),
            Self::AddSection { page, index, section } => format!("add_section page={page} index={index} {}", section.words()),
            Self::SetSection { id, title, background, visible_to, columns, row_height, gap } => format!(
                "set_section id={id} title={} background={} visible={} columns={columns} row_height={row_height} gap={gap}",
                quote(title),
                quote(background),
                quote(&roles_str(visible_to))
            ),
            Self::MoveSection { id, page, index } => format!("move_section id={id} page={page} index={index}"),
            Self::RemoveSection { id } => format!("remove_section id={id}"),
            Self::AddBlock { section, block } => format!("add_block section={section} {}", block.words(true)),
            Self::MoveBlock { id, section, place, narrow } => format!(
                "move_block id={id} section={section} place={} narrow={}",
                place.format(),
                quote(&narrow.map(|p| p.format()).unwrap_or_default())
            ),
            Self::ConfigureBlock { id, config, visible_to } => {
                let mut s = format!("configure_block id={id} visible={}", quote(&roles_str(visible_to)));
                for (k, v) in config {
                    s.push_str(&format!(" c.{k}={}", quote(v)));
                }
                s
            }
            Self::RemoveBlock { id } => format!("remove_block id={id}"),
            Self::PutScript(sc) => format!("put_script id={} name={} source={}", quote(&sc.id), quote(&sc.name), quote(&sc.source)),
            Self::RemoveScript { id } => format!("remove_script id={}", quote(id)),
        }
    }

    pub fn parse(line: &str) -> Result<Self> {
        let l = Line::of(line)?;
        let narrow = |l: &Line| -> Result<Option<Place>> {
            match l.get("narrow").unwrap_or("") {
                "" => Ok(None),
                s => Ok(Some(Place::parse(s)?)),
            }
        };
        Ok(match l.verb.as_str() {
            "set_theme" => Self::SetTheme(Theme::from_line(&l)?),
            "add_page" => Self::AddPage { index: l.num_or("index", u32::MAX)?, page: Page::from_line(&l)? },
            "set_page" => Self::SetPage {
                id: l.num("id")?,
                title: l.get("title").unwrap_or("").into(),
                icon: l.get("icon").unwrap_or("").into(),
                visible_to: roles_of(l.get("visible").unwrap_or(""))?,
            },
            "move_page" => Self::MovePage { id: l.num("id")?, index: l.num("index")? },
            "remove_page" => Self::RemovePage { id: l.num("id")? },
            "add_section" => Self::AddSection { page: l.num("page")?, index: l.num_or("index", u32::MAX)?, section: Section::from_line(&l)? },
            "set_section" => {
                let s = Section::from_line(&l)?;
                Self::SetSection { id: s.id, title: s.title, background: s.background, visible_to: s.visible_to, columns: s.columns, row_height: s.row_height, gap: s.gap }
            }
            "move_section" => Self::MoveSection { id: l.num("id")?, page: l.num("page")?, index: l.num_or("index", u32::MAX)? },
            "remove_section" => Self::RemoveSection { id: l.num("id")? },
            "add_block" => Self::AddBlock { section: l.num("section")?, block: Block::from_line(&l)? },
            "move_block" => Self::MoveBlock { id: l.num("id")?, section: l.num("section")?, place: Place::parse(l.need("place")?)?, narrow: narrow(&l)? },
            "configure_block" => Self::ConfigureBlock {
                id: l.num("id")?,
                visible_to: roles_of(l.get("visible").unwrap_or(""))?,
                config: l.named.iter().filter_map(|(k, v)| k.strip_prefix("c.").map(|k| (k.to_string(), v.clone()))).collect(),
            },
            "remove_block" => Self::RemoveBlock { id: l.num("id")? },
            "put_script" => Self::PutScript(Script {
                id: l.need("id")?.to_string(),
                name: l.get("name").unwrap_or("").to_string(),
                source: l.need("source")?.to_string(),
            }),
            "remove_script" => Self::RemoveScript { id: l.need("id")?.to_string() },
            other => return Err(Error::protocol(format!("unknown Home change {other:?}"))),
        })
    }
}

/// Ops as text, one per line (the wire form of an edit).
pub fn format_ops(ops: &[HomeOp]) -> String {
    ops.iter().map(|o| o.format() + "\n").collect()
}

pub fn parse_ops(text: &str) -> Result<Vec<HomeOp>> {
    let ops: Vec<HomeOp> = text.lines().filter(|l| !l.trim().is_empty()).map(HomeOp::parse).collect::<Result<_>>()?;
    if ops.len() > MAX_OPS {
        return Err(Error::protocol(format!("an edit has at most {MAX_OPS} changes")));
    }
    Ok(ops)
}

// ---- the widget catalogue ----

/// What a setting holds, so the editor shows the right control and the host
/// can check the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    Text { max: usize },
    /// The chat markdown, plus headings and lists.
    RichText { max: usize },
    Number { min: i64, max: i64 },
    /// `yes` or `no`.
    Switch,
    Choice(&'static [&'static str]),
    /// `#rrggbb`, or empty.
    Colour,
    /// `https://…`, or `asset:<id>` for an image the host keeps; or empty.
    Image,
    Room,
    Role,
    /// Seconds since 1970, or empty.
    Time,
    /// One item per line, its parts split by ` | ` (`parts` of them).
    Lines { max: usize, parts: &'static [&'static str] },
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub ty: FieldType,
    pub default: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct WidgetKind {
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// It shows live data (posts, votes, presence, bot values).
    pub live: bool,
    pub fields: &'static [Field],
}

const fn f(key: &'static str, label: &'static str, ty: FieldType, default: &'static str) -> Field {
    Field { key, label, ty, default }
}

const YES_NO: FieldType = FieldType::Switch;
const LINK_PARTS: &[&str] = &["label", "target"];

pub const WIDGETS: &[WidgetKind] = &[
    WidgetKind {
        id: "banner",
        title: "Banner",
        about: "A picture or colour with a title, a line under it and buttons.",
        live: false,
        fields: &[
            f("title", "Title", FieldType::Text { max: 128 }, ""),
            f("subtitle", "Subtitle", FieldType::Text { max: 256 }, ""),
            f("image", "Picture", FieldType::Image, ""),
            f("colour", "Colour", FieldType::Colour, ""),
            f("buttons", "Buttons (label | room:, page: or https:)", FieldType::Lines { max: 4, parts: LINK_PARTS }, ""),
        ],
    },
    WidgetKind {
        id: "text",
        title: "Text",
        about: "Text with headings, lists and links.",
        live: false,
        fields: &[f("body", "Text", FieldType::RichText { max: 16 << 10 }, "")],
    },
    WidgetKind {
        id: "feed",
        title: "Feed",
        about: "Posts such as updates and patch notes; members react and comment.",
        live: true,
        fields: &[
            f("title", "Title", FieldType::Text { max: 128 }, "Updates"),
            f("reactions", "Reactions", YES_NO, "yes"),
            f("comments", "Comments", YES_NO, "yes"),
            f("show", "Posts shown", FieldType::Number { min: 1, max: 50 }, "10"),
        ],
    },
    WidgetKind {
        id: "links",
        title: "Links",
        about: "Buttons or cards to web pages, nodes or other Home pages.",
        live: false,
        fields: &[
            f("items", "Links (label | room:, page: or https:)", FieldType::Lines { max: 32, parts: LINK_PARTS }, ""),
            f("style", "Style", FieldType::Choice(&["buttons", "cards", "list"]), "buttons"),
        ],
    },
    WidgetKind {
        id: "rooms",
        title: "Nodes",
        about: "The node directory, with who is in voice and what is unread.",
        live: true,
        fields: &[
            f("rooms", "Nodes (empty: all)", FieldType::Lines { max: 64, parts: &["room"] }, ""),
            f("voice", "Show who is in voice", YES_NO, "yes"),
            f("unread", "Show unread counts", YES_NO, "yes"),
        ],
    },
    WidgetKind {
        id: "online",
        title: "Online",
        about: "Who is online, by role.",
        live: true,
        fields: &[f("by_role", "Group by role", YES_NO, "yes"), f("max", "Most shown", FieldType::Number { min: 1, max: 500 }, "50")],
    },
    WidgetKind {
        id: "events",
        title: "Events",
        about: "Upcoming events with times, RSVPs and reminders.",
        live: true,
        fields: &[f("title", "Title", FieldType::Text { max: 128 }, "Events"), f("rsvp", "RSVPs", YES_NO, "yes"), f("show", "Events shown", FieldType::Number { min: 1, max: 50 }, "5")],
    },
    WidgetKind {
        id: "poll",
        title: "Poll",
        about: "A question with choices.",
        live: true,
        fields: &[
            f("question", "Question", FieldType::Text { max: 256 }, ""),
            f("choices", "Choices", FieldType::Lines { max: 10, parts: &["choice"] }, ""),
            f("multiple", "More than one choice", YES_NO, "no"),
            f("results", "Show results", FieldType::Choice(&["always", "after_vote", "after_close"]), "after_vote"),
            f("closes", "Closes", FieldType::Time, ""),
        ],
    },
    WidgetKind {
        id: "countdown",
        title: "Countdown",
        about: "Counts down to a time, such as a launch or a match.",
        live: false,
        fields: &[f("title", "Title", FieldType::Text { max: 128 }, ""), f("until", "Until", FieldType::Time, ""), f("done", "When it is time", FieldType::Text { max: 128 }, "It is time!")],
    },
    WidgetKind {
        id: "gallery",
        title: "Gallery",
        about: "Pictures with captions.",
        live: false,
        fields: &[f("images", "Pictures (picture | caption)", FieldType::Lines { max: 50, parts: &["image", "caption"] }, "")],
    },
    WidgetKind {
        id: "faq",
        title: "Questions",
        about: "Questions and answers that fold open.",
        live: false,
        fields: &[f("items", "Questions (question | answer)", FieldType::Lines { max: 50, parts: &["question", "answer"] }, "")],
    },
    WidgetKind {
        id: "stats",
        title: "Numbers",
        about: "Numbers with labels: the member count, or values a bot sets.",
        live: true,
        fields: &[f("items", "Numbers (label | members, online or data:<key>)", FieldType::Lines { max: 12, parts: &["label", "value"] }, "")],
    },
    WidgetKind {
        id: "built",
        title: "Built widget",
        about: "A widget made without code: an outline of text, pictures, bars and buttons filled with values.",
        live: true,
        fields: &[f("outline", "Outline", FieldType::RichText { max: 16 << 10 }, "")],
    },
    WidgetKind {
        id: "feed-bot",
        title: "Bot data",
        about: "Values and lists a bot publishes, such as server status or a leaderboard.",
        live: true,
        fields: &[f("key", "Data key", FieldType::Text { max: 64 }, ""), f("style", "Style", FieldType::Choice(&["list", "table", "values"]), "values")],
    },
];

pub fn widget(kind: &str) -> Option<&'static WidgetKind> {
    WIDGETS.iter().find(|w| w.id == kind)
}

/// Most bytes of one setting of a custom widget.
pub const MAX_SCRIPT_SETTING: usize = 4096;

fn link_ok(target: &str) -> bool {
    let num = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    target.strip_prefix("room:").is_some_and(num)
        || target.strip_prefix("page:").is_some_and(num)
        || (target.starts_with("https://") && target.len() > 8 && !target.chars().any(char::is_whitespace))
}

/// Check one value against its type.
pub fn check_value(ty: &FieldType, v: &str, what: &str) -> Result<()> {
    let wrong = || Error::protocol(format!("{what}: {v:?} is not allowed here"));
    match ty {
        FieldType::Text { max } => {
            if v.contains('\n') {
                return Err(Error::protocol(format!("{what} is one line")));
            }
            text_ok(v, *max, what)
        }
        FieldType::RichText { max } => text_ok(v, *max, what),
        FieldType::Number { min, max } => match v.parse::<i64>() {
            Ok(n) if n >= *min && n <= *max => Ok(()),
            _ => Err(Error::protocol(format!("{what} is a number from {min} to {max}"))),
        },
        FieldType::Switch => matches!(v, "yes" | "no").then_some(()).ok_or_else(wrong),
        FieldType::Choice(list) => list.contains(&v).then_some(()).ok_or_else(wrong),
        FieldType::Colour => {
            let ok = v.is_empty() || (v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit()));
            ok.then_some(()).ok_or_else(wrong)
        }
        FieldType::Image => {
            let asset = v.strip_prefix("asset:").is_some_and(|h| !h.is_empty() && h.len() <= 64 && h.chars().all(|c| c.is_ascii_hexdigit()));
            let web = v.starts_with("https://") && v.len() <= 1024 && !v.chars().any(char::is_whitespace);
            (v.is_empty() || asset || web).then_some(()).ok_or_else(wrong)
        }
        FieldType::Room | FieldType::Role => v.parse::<u32>().map(|_| ()).map_err(|_| wrong()),
        FieldType::Time => (v.is_empty() || v.parse::<u64>().is_ok()).then_some(()).ok_or_else(wrong),
        FieldType::Lines { max, parts } => {
            let lines: Vec<&str> = v.lines().filter(|l| !l.trim().is_empty()).collect();
            if lines.len() > *max {
                return Err(Error::protocol(format!("{what} has at most {max} lines")));
            }
            for line in lines {
                let got: Vec<&str> = line.split('|').map(str::trim).collect();
                if got.len() != parts.len() {
                    return Err(Error::protocol(format!("{what}: each line is {}", parts.join(" | "))));
                }
                for (part, name) in got.iter().zip(parts.iter()) {
                    text_ok(part, 1024, what)?;
                    match *name {
                        "target" if !link_ok(part) => return Err(Error::protocol(format!("{what}: {part:?} is not room:<id>, page:<id> or an https:// link"))),
                        "room" if part.parse::<u32>().is_err() => return Err(wrong()),
                        "image" => check_value(&FieldType::Image, part, what)?,
                        _ => {}
                    }
                }
            }
            Ok(())
        }
    }
}

/// Check a block's settings against its kind's schema. A custom widget's
/// settings are checked on the devices that run it; here only their size.
pub fn check_config(kind: &str, config: &[(String, String)]) -> Result<()> {
    if config.len() > MAX_SETTINGS {
        return Err(Error::protocol(format!("a block has at most {MAX_SETTINGS} settings")));
    }
    let mut seen = std::collections::HashSet::new();
    for (k, _) in config {
        if k.is_empty() || k.len() > 64 || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') || !seen.insert(k.as_str()) {
            return Err(Error::protocol(format!("{k:?} is not a setting name (or is given twice)")));
        }
    }
    if let Some(id) = kind.strip_prefix("script:") {
        if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(Error::protocol(format!("{kind:?} is not a custom widget")));
        }
        for (k, v) in config {
            text_ok(v, MAX_SCRIPT_SETTING, k)?;
        }
        return Ok(());
    }
    let w = widget(kind).ok_or_else(|| Error::protocol(format!("no widget called {kind:?}")))?;
    for (k, v) in config {
        let field = w.fields.iter().find(|f| f.key == k).ok_or_else(|| Error::protocol(format!("{} has no setting {k:?}", w.title)))?;
        check_value(&field.ty, v, field.label)?;
        // A built widget's outline is checked when it is saved.
        if kind == "built" && k == "outline" && !v.trim().is_empty() {
            crate::widget::Built::parse(v)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starter_home_reads_back_as_written() {
        let h = Home::starter();
        h.check().unwrap();
        let text = h.format();
        assert_eq!(Home::parse(&text).unwrap(), h, "{text}");
    }

    #[test]
    fn edits_apply_whole_or_not_at_all_and_read_back() {
        let h = Home::starter();
        let ops = vec![
            HomeOp::SetTheme(Theme { accent: "#3b6cff".into(), ..Theme::default() }),
            HomeOp::AddPage { index: 1, page: Page { id: 2, title: "Rules".into(), icon: "".into(), visible_to: vec![], sections: vec![] } },
            HomeOp::AddSection { page: 2, index: 0, section: Section::new(20) },
            HomeOp::AddBlock {
                section: 20,
                block: Block {
                    id: 200,
                    kind: "faq".into(),
                    place: Place { col: 0, row: 0, w: 12, h: 6 },
                    narrow: None,
                    visible_to: vec![],
                    config: vec![("items".into(), "Can I stream? | Yes, credit us.\nIs it free? | Yes".into())],
                },
            },
            HomeOp::MoveBlock { id: 103, section: 20, place: Place { col: 0, row: 6, w: 6, h: 2 }, narrow: None },
            HomeOp::ConfigureBlock { id: 100, config: vec![("title".into(), "Patch 1.2 is out \"today\"".into())], visible_to: vec![4] },
        ];
        let wire = format_ops(&ops);
        assert_eq!(parse_ops(&wire).unwrap(), ops, "{wire}");
        let next = h.apply(&ops).unwrap();
        assert_eq!(next.version, h.version + 1);
        assert_eq!(next.pages.len(), 2);
        assert_eq!(next.block(100).unwrap().setting("title"), Some("Patch 1.2 is out \"today\""));
        assert_eq!(next.block(200).unwrap().setting("items").unwrap().lines().count(), 2);
        assert_eq!(Home::parse(&next.format()).unwrap(), next);

        // One bad op and nothing changes.
        let bad = vec![HomeOp::RemoveBlock { id: 101 }, HomeOp::ConfigureBlock { id: 102, config: vec![("voice".into(), "maybe".into())], visible_to: vec![] }];
        assert!(h.apply(&bad).is_err());
        assert!(h.block(101).is_some());
    }

    #[test]
    fn settings_are_checked_against_the_catalogue() {
        assert!(check_config("banner", &[("title".into(), "Hi".into())]).is_ok());
        assert!(check_config("banner", &[("titel".into(), "Hi".into())]).is_err(), "unknown setting");
        assert!(check_config("banner", &[("title".into(), "two\nlines".into())]).is_err());
        assert!(check_config("links", &[("items".into(), "Wiki | https://example.com\nLobby | room:1".into())]).is_ok());
        assert!(check_config("links", &[("items".into(), "Evil | javascript:alert(1)".into())]).is_err(), "only room:, page: and https:");
        assert!(check_config("links", &[("items".into(), "Plain | http://example.com".into())]).is_err());
        assert!(check_config("poll", &[("results".into(), "sometimes".into())]).is_err());
        assert!(check_config("feed", &[("show".into(), "500".into())]).is_err());
        assert!(check_config("banner", &[("colour".into(), "red".into())]).is_err());
        assert!(check_config("nope", &[]).is_err(), "unknown kind");
        assert!(check_config("script:status", &[("anything".into(), "goes".into())]).is_ok());
        assert!(check_config("script:../x", &[]).is_err());
        for w in WIDGETS {
            for f in w.fields {
                if !f.default.is_empty() {
                    check_value(&f.ty, f.default, f.label).unwrap_or_else(|e| panic!("{}.{}: {e}", w.id, f.key));
                }
            }
        }
    }

    #[test]
    fn the_grid_and_ids_hold() {
        let h = Home::starter();
        let off_grid = vec![HomeOp::MoveBlock { id: 100, section: 10, place: Place { col: 6, row: 0, w: 12, h: 3 }, narrow: None }];
        assert!(h.apply(&off_grid).is_err());
        let dup = vec![HomeOp::AddBlock { section: 10, block: Block { id: 101, kind: "text".into(), place: Place { col: 0, row: 9, w: 1, h: 1 }, narrow: None, visible_to: vec![], config: vec![] } }];
        assert!(h.apply(&dup).is_err(), "id 101 is taken");
        assert!(h.apply(&[HomeOp::RemovePage { id: 1 }]).is_err(), "Home keeps a page");
        assert!(Home::parse("home version=1\npage id=1 title=x\nblock id=2 kind=text place=0,0,1,1\n").is_err(), "a block outside a section");
    }

    #[test]
    fn members_see_only_what_their_role_may() {
        let mut h = Home::starter();
        h.pages[0].sections[0].blocks[1].visible_to = vec![2];
        h.pages.push(Page { id: 5, title: "Staff".into(), icon: "".into(), visible_to: vec![2, 3], sections: vec![] });
        let member = h.for_role(4, false);
        assert_eq!(member.pages.len(), 1);
        assert!(member.block(101).is_none());
        let admin = h.for_role(2, false);
        assert_eq!(admin.pages.len(), 2);
        assert!(admin.block(101).is_some());
        assert_eq!(h.for_role(4, true), h, "an editor sees all");
    }

    #[test]
    fn custom_widgets_live_in_home_and_reach_only_who_sees_them() {
        let h = Home::starter();
        let script = Script { id: "status".into(), name: "Server status".into(), source: "return {\n  view = function(ctx) return ui.text{\"hi\"} end,\n}".into() };
        let block = Block { id: 900, kind: "script:status".into(), place: Place { col: 0, row: 20, w: 6, h: 2 }, narrow: None, visible_to: vec![2], config: vec![] };
        assert!(h.apply(&[HomeOp::AddBlock { section: 10, block: block.clone() }]).is_err(), "no such script yet");
        let ops = vec![HomeOp::PutScript(script.clone()), HomeOp::AddBlock { section: 10, block }];
        assert!(ops.iter().all(HomeOp::is_script));
        assert_eq!(parse_ops(&format_ops(&ops)).unwrap(), ops);
        let next = h.apply(&ops).unwrap();
        assert_eq!(Home::parse(&next.format()).unwrap(), next, "multi-line source reads back");
        assert_eq!(next.for_role(2, false).scripts, vec![script], "admins see the block, and get its script");
        assert!(next.for_role(4, false).scripts.is_empty(), "members do not see the block, nor get its script");
        assert!(next.apply(&[HomeOp::RemoveScript { id: "status".into() }]).is_err(), "still used");
        // A built widget's outline is checked on saving.
        let built = |outline: &str| check_config("built", &[("outline".into(), outline.into())]);
        assert!(built("column\n  text \"{data:x}\"").is_ok());
        assert!(built("column\n  sparkle").is_err());
    }

    #[test]
    fn ops_say_what_they_touch() {
        let op = HomeOp::MoveBlock { id: 7, section: 3, place: Place { col: 0, row: 0, w: 1, h: 1 }, narrow: None };
        assert_eq!(op.touches(), vec![7, 3]);
        assert_eq!(HomeOp::SetTheme(Theme::default()).touches(), vec![THEME_ID]);
        let script = HomeOp::AddBlock { section: 1, block: Block { id: 9, kind: "script:x".into(), place: Place { col: 0, row: 0, w: 1, h: 1 }, narrow: None, visible_to: vec![], config: vec![] } };
        assert!(script.is_script());
    }
}
