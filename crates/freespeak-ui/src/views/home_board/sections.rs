//! Starter layouts and portable Home section files.
use std::io::Read;
use std::path::Path;

use freespeak_core::home::{widget, Block, FieldType, Home, HomeOp, Page, Place, Section, Theme};
use freespeak_core::{Error, Result};
use remedy_ui::host::FileDialog;

use crate::fs::Fs;
use crate::home;
use crate::lang::t;

const HEADER: &str = "# FreeSpeak section layout 1\n";
const EXTENSION: &str = "fshome";
const MAX_BYTES: usize = 64 * 1024;
type Hub = Option<[u8; 16]>;

#[derive(Clone, Copy)]
pub(super) enum Starter {
    Welcome,
    Event,
    Project,
}

impl Starter {
    pub(super) const ALL: [Self; 3] = [Self::Welcome, Self::Event, Self::Project];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Welcome => t("Community welcome"),
            Self::Event => t("Event lobby"),
            Self::Project => t("Project workspace"),
        }
    }

    fn section(self) -> Section {
        let mut section = Section::new(0);
        section.title = self.name().to_owned();
        let block = |kind: &str, col, row, w, h| Block {
            id: 0,
            kind: kind.to_owned(),
            place: Place { col, row, w, h },
            narrow: None,
            visible_to: Vec::new(),
            config: Vec::new(),
        };
        let mut banner = block("banner", 0, 0, 12, 3);
        banner.config.push(("title".into(), section.title.clone()));
        section.blocks.push(banner);
        section.blocks.extend(match self {
            Self::Welcome => [block("rooms", 0, 3, 7, 5), block("online", 7, 3, 5, 5), block("faq", 0, 8, 12, 4)],
            Self::Event => [block("events", 0, 3, 8, 6), block("countdown", 8, 3, 4, 3), block("online", 8, 6, 4, 3)],
            Self::Project => {
                let mut stats = block("stats", 8, 7, 4, 4);
                stats.config.push(("items".into(), format!("{} | members", t("Members"))));
                [block("feed", 0, 3, 8, 8), block("links", 8, 3, 4, 4), stats]
            }
        });
        section
    }

    pub(super) fn add(self, fs: &Fs, hub: Hub, page: u64) {
        add(fs, hub, page, move |_| Some((self.section(), u32::MAX)));
    }
}

fn new_ops(home: &Home, page: u64, index: u32, mut section: Section) -> Result<Vec<HomeOp>> {
    let max = home.pages.iter().flat_map(|p| {
        std::iter::once(p.id).chain(p.sections.iter().flat_map(|s| {
            std::iter::once(s.id).chain(s.blocks.iter().map(|b| b.id))
        }))
    }).max().unwrap_or_default();
    max.checked_add(section.blocks.len() as u64 + 1)
        .ok_or_else(|| Error::protocol(t("Home is too big")))?;
    section.id = max + 1;
    let blocks = std::mem::take(&mut section.blocks);
    let section_id = section.id;
    let mut ops = vec![HomeOp::AddSection { page, index, section }];
    ops.extend(blocks.into_iter().enumerate().map(|(i, mut block)| {
        block.id = section_id + i as u64 + 1;
        HomeOp::AddBlock { section: section_id, block }
    }));
    Ok(ops)
}

fn add(fs: &Fs, hub: Hub, page: u64, layout: impl FnOnce(&Page) -> Option<(Section, u32)>) {
    fs.act(|m| {
        let ops = home::read(m, |s, state| {
            if s.roster_id != hub || !home::may_edit(s) || state.sending() {
                return None;
            }
            let current = state.home.as_ref()?;
            let page_data = current.pages.iter().find(|p| p.id == page)?;
            let (section, index) = layout(page_data)?;
            Some(new_ops(current, page, index, section))
        }).flatten();
        match ops {
            Some(Ok(ops)) => {
                if let Some(s) = m.session_ref() {
                    home::edit(s, ops);
                }
            }
            Some(Err(e)) => m.error = Some(crate::lang::error(&e)),
            None => {}
        }
    });
}

pub(super) fn duplicate(fs: &Fs, hub: Hub, page: u64, section: u64) {
    add(fs, hub, page, move |p| {
        let index = p.sections.iter().position(|s| s.id == section)?;
        Some((p.sections[index].clone(), index as u32 + 1))
    });
}

/// Only built-in widget layout and scalar display options travel between hubs.
fn portable(section: &Section) -> Section {
    let mut out = section.clone();
    out.id = 2;
    out.visible_to.clear();
    if !out.background.starts_with('#') {
        out.background.clear();
    }
    out.blocks.retain_mut(|b| {
        let Some(kind) = widget(&b.kind).filter(|k| k.id != "built") else { return false };
        b.visible_to.clear();
        b.config.retain(|(name, _)| kind.fields.iter().any(|f| f.key == name &&
            matches!(f.ty, FieldType::Colour | FieldType::Choice(_) | FieldType::Number { .. } | FieldType::Switch)));
        true
    });
    for (i, b) in out.blocks.iter_mut().enumerate() {
        b.id = i as u64 + 3;
    }
    out
}

fn encode(section: &Section) -> String {
    let home = Home {
        version: 1,
        theme: Theme::default(),
        pages: vec![Page { id: 1, title: String::new(), icon: String::new(), visible_to: Vec::new(), sections: vec![portable(section)] }],
        scripts: Vec::new(),
    };
    format!("{HEADER}{}", home.format())
}

fn decode(text: &str) -> Result<Section> {
    let content = text.replace("\r\n", "\n");
    let Some(body) = content.strip_prefix(HEADER) else {
        return Err(Error::protocol(t("This file is not a FreeSpeak section layout.")));
    };
    let home = Home::parse(body)?;
    if home.pages.len() != 1 || home.pages[0].sections.len() != 1 || !home.scripts.is_empty() {
        return Err(Error::protocol(t("This file is not a FreeSpeak section layout.")));
    }
    Ok(portable(&home.pages[0].sections[0]))
}

fn read(path: &Path) -> Result<Section> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::protocol(t("This file is not a FreeSpeak section layout.")));
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| Error::protocol(t("This file is not a FreeSpeak section layout.")))?;
    decode(text)
}

fn filters() -> Vec<(String, Vec<String>)> {
    vec![(t("Section layout").to_owned(), vec![EXTENSION.to_owned()])]
}

pub(super) fn import(fs: &Fs, hub: Hub, page: u64) {
    crate::views::chat::open_file(fs, t("Import section layout"), filters(), move |f, path| match read(&path) {
        Ok(section) => add(f, hub, page, |_| Some((section, u32::MAX))),
        Err(e) => f.act(|m| m.error = Some(crate::lang::error(&e))),
    });
}

pub(super) fn export(fs: &Fs, hub: Hub, page: u64, section: u64) {
    let data = fs.with(|m| home::read(m, |s, state| {
        if s.roster_id != hub || !home::may_edit(s) {
            return None;
        }
        let page = state.home.as_ref()?.pages.iter().find(|p| p.id == page)?;
        page.sections.iter().find(|s| s.id == section).map(encode)
    }).flatten());
    let Some(data) = data else { return };
    let mut dialog = FileDialog::default();
    dialog.title = t("Export section layout").to_owned();
    dialog.file_name = Some(format!("section.{EXTENSION}"));
    dialog.save = true;
    dialog.filters = filters();
    crate::views::path_prompt::ask_path(fs, dialog, move |f, path| f.act(|m| {
        match freespeak_core::storage::atomic_write(&path, data.as_bytes()) {
            Ok(()) => m.status = Some(crate::tf!("Exported {}", path.display())),
            Err(e) => m.error = Some(crate::lang::error(&e)),
        }
    }), |_| {});
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_layouts_append_as_one_edit_with_fresh_ids() {
        let home = Home::starter();
        for preset in Starter::ALL {
            let page = home.pages[0].id;
            let next = home.apply(&new_ops(&home, page, u32::MAX, preset.section()).unwrap()).unwrap();
            assert_eq!(next.pages[0].sections[0], home.pages[0].sections[0]);
            assert_eq!(next.pages[0].sections[1].blocks.len(), 4);
        }
    }

    #[test]
    fn imported_layouts_cannot_install_widgets_or_keep_external_links() {
        let mut home = Home::starter();
        let block = &mut home.pages[0].sections[0].blocks[0];
        block.config.push(("buttons".into(), "Example | https://example.test".into()));
        let file = format!("{HEADER}{}", home.format());
        let layout = decode(&file).unwrap();
        assert!(!layout.blocks[0].config.iter().any(|(key, _)| key == "buttons"));
        home.scripts.push(freespeak_core::home::Script {
            id: "example".into(),
            name: "Example".into(),
            source: "return {}".into(),
        });
        assert!(decode(&format!("{HEADER}{}", home.format())).is_err());
    }

    #[test]
    fn portable_layouts_keep_geometry_and_drop_hub_content_and_actions() {
        let mut section = Starter::Welcome.section();
        section.visible_to = vec![42];
        section.background = "https://example.test/image.png".into();
        section.blocks[0].narrow = Some(Place { col: 0, row: 0, w: 12, h: 2 });
        section.blocks[0].config.extend([
            ("buttons".into(), "Private | room:42".into()),
            ("colour".into(), "#001122".into()),
        ]);
        let mut script_block = section.blocks[0].clone();
        script_block.kind = "script:private".into();
        section.blocks.push(script_block);
        let file = encode(&section);
        assert!(!file.contains("Private") && !file.contains("room:42") && !file.contains("example.test"));
        let imported = decode(&file.replace("\n", "\r\n")).unwrap();
        assert_eq!(imported.blocks.len(), 4);
        assert_eq!(imported.blocks[0].narrow, section.blocks[0].narrow);
        assert_eq!(imported.blocks[0].setting("colour"), Some("#001122"));
        assert!(imported.visible_to.is_empty() && imported.background.is_empty());
        assert!(decode(&Home::starter().format()).is_err());
    }
}
