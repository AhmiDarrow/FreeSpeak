//! Packaged RemedyLua widgets and the Home editor's searchable catalogue.
use super::{
    board_of, element_el, home, next_id, on_session, place_of, readable_widget_ink, section_of, Fs,
    OnPress,
};
use crate::lang::{t, translate};
use crate::tf;
use freespeak_core::home::{Block, Home, HomeOp, Script, MAX_SCRIPTS};
use freespeak_core::roles::PERM_ADD_WIDGETS;
use freespeak_core::widget::{Element, Size};
use freespeak_core::widgets::{ScriptWidget, WidgetContext, WidgetLimits};
use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::board::Registry;
use remedy_ui::core::{Color, Insets};
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::{untrack, Signal};
use remedy_ui::style::{Gradient, GradientStop, StylePatch};
use remedy_ui::{show, widgets as w, El, Ui};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Community,
    Streaming,
    Roleplay,
    Utility,
}

impl Category {
    const ALL: [Self; 4] = [
        Self::Community,
        Self::Streaming,
        Self::Roleplay,
        Self::Utility,
    ];

    fn icon(self) -> w::Icon {
        match self {
            Self::Community => w::Icon::Users,
            Self::Streaming => w::Icon::Monitor,
            Self::Roleplay => w::Icon::Note,
            Self::Utility => w::Icon::Settings,
        }
    }

    fn hue(self, ui: &Ui) -> Color {
        let colour = match self {
            Self::Community => Color::rgb8(69, 195, 159),
            Self::Streaming => Color::rgb8(252, 122, 117),
            Self::Roleplay => Color::rgb8(175, 145, 251),
            Self::Utility => Color::rgb8(245, 190, 91),
        };
        ui.theme().colors.accent.mix_oklab(colour, 0.78)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Community => t("Community"),
            Self::Streaming => t("Streaming"),
            Self::Roleplay => t("Roleplay"),
            Self::Utility => t("Utility"),
        }
    }
}

struct Preset {
    id: &'static str,
    name: &'static str,
    summary: &'static str,
    category: Category,
    source: &'static str,
}
impl Preset {
    fn icon(&self) -> w::Icon {
        match self.id.strip_prefix("freespeak-").unwrap_or(self.id) {
            "bulletin" => w::Icon::Pin,
            "schedule" | "stream-schedule" | "world-clock" | "tabletop-session" => w::Icon::Clock,
            "presence" | "party-roster" | "look-for-group" => w::Icon::Users,
            "stream-status" => w::Icon::AudioLines,
            "quick-links" => w::Icon::Link,
            "supporter-goal" | "spotlight" => w::Icon::Star,
            "voice-stage" => w::Icon::Mic,
            "character-card" => w::Icon::Note,
            "community-rules" | "stream-checklist" => w::Icon::ListTask,
            "start-here" => w::Icon::Home,
            "help-desk" | "service-health" => w::Icon::Info,
            "release-notes" => w::Icon::File,
            "clip-showcase" => w::Icon::Play,
            "creator-handoff" => w::Icon::ArrowRight,
            "moderation-resources" | "table-agreement" => w::Icon::Lock,
            "quest-board" => w::Icon::ListBullet,
            "scene-board" => w::Icon::Theater,
            "session-recap" => w::Icon::Quote,
            "loot-log" => w::Icon::Folder,
            "initiative-order" => w::Icon::ListNumber,
            "campaign-milestones" => w::Icon::Check,
            _ => self.category.icon(),
        }
    }
}

macro_rules! starter {
    ($id:literal, $name:literal, $summary:literal, $category:ident) => {
        Preset {
            id: concat!("freespeak-", $id),
            name: $name,
            summary: $summary,
            category: Category::$category,
            source: include_str!(concat!("../../../assets/widgets/", $id, ".lua")),
        }
    };
}

const PRESETS: &[Preset] = &[
    starter!(
        "bulletin",
        "Bulletin",
        "Pin an announcement, with a shortcut to the conversation.",
        Community
    ),
    starter!(
        "stream-status",
        "Stream status",
        "Show a live status and send viewers to your stream.",
        Streaming
    ),
    starter!(
        "tabletop-session",
        "Tabletop session",
        "Put your next session time, campaign notes, and room in one place.",
        Roleplay
    ),
    starter!(
        "start-here",
        "Start here",
        "Give new arrivals a short path from welcome to conversation.",
        Community
    ),
    starter!(
        "voice-stage",
        "Voice stage",
        "Feature the room, host, and topic for a live voice session.",
        Community
    ),
    starter!(
        "supporter-goal",
        "Supporter goal",
        "Display progress toward a configurable creator goal.",
        Streaming
    ),
    starter!(
        "character-card",
        "Character card",
        "Introduce a character, their current status, and where to find them.",
        Roleplay
    ),
    starter!(
        "service-health",
        "Service health",
        "Show named service states, optionally from bot-published data.",
        Utility
    ),
    starter!(
        "schedule",
        "Upcoming event",
        "Show the next event with its start time and room.",
        Community
    ),
    starter!(
        "presence",
        "Hub presence",
        "Show how many people are online in your hub.",
        Community
    ),
    starter!(
        "community-rules",
        "Community rules",
        "Put the expectations people need in a short, readable list.",
        Community
    ),
    starter!(
        "help-desk",
        "Help desk",
        "Route members to the right support room with clear guidance.",
        Community
    ),
    starter!(
        "moderation-resources",
        "Moderation resources",
        "Keep help, guidelines, and public reporting links together.",
        Community
    ),
    starter!(
        "release-notes",
        "Release notes",
        "Highlight changes and link to the full release notes.",
        Utility
    ),
    starter!(
        "quick-links",
        "Quick links",
        "Keep important nodes, pages, and safe web links within reach.",
        Utility
    ),
    starter!(
        "spotlight",
        "Spotlight",
        "Feature a resource, project, or creator worth visiting.",
        Utility
    ),
    starter!(
        "clip-showcase",
        "Clip showcase",
        "Collect highlights with descriptive links to the clips.",
        Streaming
    ),
    starter!(
        "stream-checklist",
        "Stream checklist",
        "Track the practical steps to get a broadcast ready.",
        Streaming
    ),
    starter!(
        "stream-schedule",
        "Stream schedule",
        "Show two upcoming streams and a channel link.",
        Streaming
    ),
    starter!(
        "creator-handoff",
        "Creator handoff",
        "Give your audience a clear introduction to the next creator.",
        Streaming
    ),
    starter!(
        "party-roster",
        "Party roster",
        "Keep character names and roles visible between sessions.",
        Roleplay
    ),
    starter!(
        "quest-board",
        "Quest board",
        "Show active quests and their current state.",
        Roleplay
    ),
    starter!(
        "scene-board",
        "Scene board",
        "Set the location, mood, and current scene for roleplay.",
        Roleplay
    ),
    starter!(
        "session-recap",
        "Session recap",
        "Record the last session's events, decisions, and next hook.",
        Roleplay
    ),
    starter!(
        "loot-log",
        "Loot log",
        "Track the party's important finds and who holds them.",
        Roleplay
    ),
    starter!(
        "table-agreement",
        "Table agreement",
        "Share table boundaries and point people to a help room.",
        Roleplay
    ),
    starter!(
        "look-for-group",
        "Looking for a group",
        "Show the game, available places, and where to join.",
        Roleplay
    ),
    starter!(
        "world-clock",
        "World clock",
        "Display the in-world clock using a configurable offset.",
        Roleplay
    ),
    starter!(
        "initiative-order",
        "Initiative order",
        "Make the current actor and next turns easy to see.",
        Roleplay
    ),
    starter!(
        "campaign-milestones",
        "Campaign milestones",
        "Mark the party's progress through major story beats.",
        Roleplay
    ),
];

#[derive(Clone)]
struct Entry {
    id: String,
    title: String,
    summary: String,
    category: Category,
    preset: Option<&'static Preset>,
}

fn category(id: &str) -> Category {
    match id {
        "banner" | "feed" | "rooms" | "online" | "events" | "poll" | "faq" => Category::Community,
        _ => Category::Utility,
    }
}

fn entries(registry: &Registry, scripts_allowed: bool) -> Vec<Entry> {
    let mut all = Vec::new();
    if scripts_allowed {
        all.extend(PRESETS.iter().map(|preset| Entry {
            id: preset.id.to_owned(),
            title: translate(preset.name),
            summary: translate(preset.summary),
            category: preset.category,
            preset: Some(preset),
        }));
    }
    all.extend(registry.addable().into_iter().map(|kind| {
        let id = kind.id();
        Entry {
            id: id.to_owned(),
            title: kind.name(),
            summary: freespeak_core::home::widget(id).map_or_else(
                || t("Custom widget").to_owned(),
                |spec| translate(spec.about),
            ),
            category: category(id),
            preset: None,
        }
    }));
    all
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Added {
    pub section: u64,
    pub block: u64,
    pub answered: u64,
}

/// Bundled scripts are installed only once per hub. A creator's existing script
/// with the same ID is never replaced, even if its name also matches a starter.
fn install(model: &Home, preset: &Preset) -> Option<(String, Option<HomeOp>)> {
    if let Some(existing) = model.scripts.iter().find(|s| s.source == preset.source) {
        return Some((format!("script:{}", existing.id), None));
    }
    if model.scripts.len() >= MAX_SCRIPTS {
        return None;
    }
    let id = (1..=MAX_SCRIPTS + 1)
        .map(|n| {
            if n == 1 {
                preset.id.to_owned()
            } else {
                format!("{}-{n}", preset.id)
            }
        })
        .find(|id| model.scripts.iter().all(|s| s.id != *id))?;
    let kind = format!("script:{id}");
    Some((
        kind,
        Some(HomeOp::PutScript(Script {
            id,
            name: translate(preset.name),
            source: preset.source.to_owned(),
        })),
    ))
}

fn add(fs: &Fs, section: u64, narrow: bool, entry: &Entry) -> Option<Added> {
    fs.act(|m| {
        let mut result = None;
        let mut error = None;
        on_session(m, |s| {
            if !home::may_edit(s) {
                return;
            }
            let Some((cur, answered, sending)) = home::read(m, |_, h| {
                h.home.clone().map(|cur| (cur, h.answered, h.sending()))
            })
            .flatten() else {
                return;
            };
            if sending {
                error = Some(t("Wait for the previous Home change.").into());
                return;
            }
            let Some(part) = section_of(&cur, section) else {
                return;
            };
            let (kind, script) = if let Some(preset) = entry.preset {
                if !s.is_host && !s.role_state.has(&s.own_fp, None, PERM_ADD_WIDGETS) {
                    return;
                }
                let Some(installed) = install(&cur, preset) else {
                    error = Some(t("This hub's custom widget library is full.").into());
                    return;
                };
                installed
            } else {
                if entry.id.starts_with("script:")
                    && !s.is_host
                    && !s.role_state.has(&s.own_fp, None, PERM_ADD_WIDGETS)
                {
                    return;
                }
                (entry.id.clone(), None)
            };
            let board = board_of(part, narrow);
            let columns = if narrow {
                board.columns
            } else {
                board.columns.min(6)
            };
            let height: u32 = match entry.preset.map(|preset| preset.name) {
                Some(
                    "Tabletop session" | "Session recap" | "Stream schedule" | "Community rules",
                ) => 216,
                Some(_) => 176,
                None if matches!(kind.as_str(), "feed" | "gallery" | "events") => 192,
                None => 144,
            };
            let rows = if narrow {
                1
            } else {
                height
                    .div_ceil(u32::from(part.row_height).max(1))
                    .clamp(2, 12)
            };
            let Ok((placed, area)) = board.add_area("", columns, rows) else {
                error = Some(t("That does not fit Home's grid.").into());
                return;
            };
            let Some(area) = placed.area(&area) else {
                return;
            };
            let place = match place_of(area) {
                Ok(p) => p,
                Err(reason) => {
                    error = Some(reason);
                    return;
                }
            };
            let id = next_id(&cur);
            let block = Block {
                id,
                kind,
                place,
                narrow: narrow.then_some(place),
                visible_to: Vec::new(),
                config: Vec::new(),
            };
            let ops: Vec<_> = script
                .into_iter()
                .chain([HomeOp::AddBlock { section, block }])
                .collect();
            if let Err(e) = cur.apply(&ops) {
                error = Some(crate::lang::error(&e));
                return;
            }
            if home::edit(s, ops) {
                result = Some(Added {
                    section,
                    block: id,
                    answered,
                });
            }
        });
        if let Some(reason) = error {
            m.error = Some(reason);
        }
        result
    })
}

const PAGE_SIZE: usize = 8;

pub(super) fn view(
    ui: &Ui,
    fs: &Fs,
    sections: &[(u64, String)],
    narrow: bool,
    registry: Rc<Registry>,
    editing: Signal<bool>,
    selection: Signal<Option<Added>>,
) -> El {
    if sections.is_empty() {
        return ui.el("empty");
    }
    let unit = ui.theme().spacing.unit;
    let open = Signal::new(false);
    let selector = show(ui, editing, {
        let ui = ui.clone();
        move || {
            let colors = ui.theme().colors;
            let ink = readable_widget_ink(colors.text, colors.text, colors.panel, colors.bg);
            let button = w::toggle_button(&ui, t("Widget library"), open).style(
                StylePatch::default()
                    .background(colors.panel)
                    .foreground(ink)
                    .border(colors.accent.mix_oklab(colors.panel, 0.35))
                    .border_width(1.0),
            );
            w::row(&ui).fill_width().child(button)
        }
    })
    .el();
    let (u, f, sections) = (ui.clone(), fs.clone(), sections.to_vec());
    let contents = show(
        ui,
        move || editing.get() && open.get(),
        move || {
            let (scripts_allowed, bundled) = f.with(|m| {
                home::read(m, |s, h| {
                    let bundled = h
                        .home
                        .iter()
                        .flat_map(|h| &h.scripts)
                        .filter(|script| {
                            PRESETS.iter().any(|preset| preset.source == script.source)
                        })
                        .map(|script| format!("script:{}", script.id))
                        .collect::<std::collections::HashSet<_>>();
                    (
                        s.is_host || s.role_state.has(&s.own_fp, None, PERM_ADD_WIDGETS),
                        bundled,
                    )
                })
                .unwrap_or_default()
            });
            let catalog = Rc::new(
                entries(&registry, scripts_allowed)
                    .into_iter()
                    .filter(|entry| !bundled.contains(&entry.id))
                    .collect::<Vec<_>>(),
            );
            let query = Signal::new(String::new());
            let page = Signal::new(0usize);
            let selected_category = Signal::new(0usize);
            let picked = Signal::new(0usize);
            let field = u
                .text_field("text_input", remedy_ui::view::FieldKind::Single)
                .purpose(remedy_ui::view::InputPurpose::Search)
                .label(t("Search widgets"))
                .placeholder(t("Search widgets"));
            w::text_edit_menu(&field);
            let input = field.clone();
            let field = field.on_change(move || {
                query.set(input.value());
                page.set(0);
            });
            let focus = field.el();
            u.after(std::time::Duration::ZERO, move || focus.focus());
            let mut choices = vec![t("All widgets").to_owned()];
            choices.extend(Category::ALL.into_iter().map(|c| c.label().to_owned()));
            let group = w::select(&u, t("Category"), choices, selected_category).width(168.0);
            let mut tools = w::wrap(&u)
                .fill_width()
                .align(Align::Center)
                .gap(unit * 2.0)
                .child(field.el().grow(1.0))
                .child(group);
            if sections.len() > 1 {
                let names = sections
                    .iter()
                    .enumerate()
                    .map(|(i, (_, title))| {
                        if title.is_empty() {
                            tf!("Section {}", i + 1)
                        } else {
                            title.clone()
                        }
                    })
                    .collect();
                tools = tools.child(w::select(&u, t("Section"), names, picked).width(172.0));
            }
            let cards = w::column(&u).fill_width().gap(unit * 3.0);
            let (c, u2, f2, sections) = (
                cards.clone(),
                u.clone(),
                f.clone(),
                Rc::new(sections.clone()),
            );
            let mut previous_category = 0;
            let mut examples = HashMap::new();
            let cards = cards.bind(move || {
                let category = selected_category.get();
                let text = query.get();
                let wanted_page = page.get();
                untrack(|| {
                    if category != previous_category {
                        previous_category = category;
                        page.set_if_changed(0);
                    }
                    let words = text
                        .split_whitespace()
                        .map(str::to_lowercase)
                        .collect::<Vec<_>>();
                    let chosen = category
                        .checked_sub(1)
                        .and_then(|i| Category::ALL.get(i))
                        .copied();
                    let matches: Vec<_> = catalog
                        .iter()
                        .filter(|entry| {
                            if chosen.is_some_and(|wanted| wanted != entry.category) {
                                return false;
                            }
                            let haystack =
                                format!("{} {} {}", entry.title, entry.summary, entry.id)
                                    .to_lowercase();
                            words.iter().all(|word| haystack.contains(word))
                        })
                        .collect();
                    c.clear();
                    if matches.is_empty() {
                        let _ = c.clone().child(
                            w::text(&u2, t("No widgets match this search.")).variant("muted"),
                        );
                        return;
                    }
                    let pages = matches.len().div_ceil(PAGE_SIZE);
                    let here = wanted_page.min(pages - 1);
                    let mut grid = w::wrap(&u2).fill_width().gap(unit * 3.0);
                    for entry in matches.into_iter().skip(here * PAGE_SIZE).take(PAGE_SIZE) {
                        let (entry, target, f3) = (entry.clone(), sections.clone(), f2.clone());
                        let sample = entry
                            .preset
                            .map(|preset| {
                                examples
                                    .entry(preset.id)
                                    .or_insert_with(|| example(preset))
                                    .as_slice()
                            })
                            .unwrap_or_default();
                        let tile = card(&u2, &entry, sample, {
                            let item = entry.clone();
                            move || {
                                let Some((section, _)) =
                                    target.get(picked.get_untracked().unwrap_or(0))
                                else {
                                    return;
                                };
                                if let Some(added) = add(&f3, *section, narrow, &item) {
                                    let _ = selection.try_set(Some(added));
                                    let _ = open.try_set(false);
                                }
                            }
                        });
                        grid = grid.child(tile);
                    }
                    let _ = c.clone().child(grid);
                    if pages > 1 {
                        let bar = w::wrap(&u2)
                            .fill_width()
                            .align(Align::Center)
                            .gap(unit * 2.0)
                            .child(
                                w::button(&u2, t("Previous"), move || {
                                    page.set(here.saturating_sub(1))
                                })
                                .disabled(here == 0),
                            )
                            .child(w::text(&u2, tf!("{} of {}", here + 1, pages)).variant("small"))
                            .child(
                                w::button(&u2, t("Next"), move || {
                                    page.set((here + 1).min(pages - 1))
                                })
                                .disabled(here + 1 == pages),
                            );
                        let _ = c.clone().child(bar);
                    }
                });
            });
            let header = w::wrap(&u)
                .fill_width()
                .align(Align::Center)
                .gap(unit * 2.0)
                .child(w::heading(&u, 2, t("Widget library")).grow(1.0))
                .child(w::button(&u, t("Done"), move || open.set(false)).variant("quiet"));
            w::column(&u)
                .fill_width()
                .gap(unit * 3.0)
                .semantics(Semantics::new(Role::Group).label(t("Widget library")))
                .child(header)
                .child(tools)
                .child(cards)
        },
    )
    .el();
    w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .child(selector)
        .child(contents)
}

/// Library examples use only shipped sources and synthetic data. Display a
/// compact subset of the result, without offering any actions in the example.
fn example(preset: &Preset) -> Vec<Element> {
    let Ok(mut widget) = ScriptWidget::load(preset.source, WidgetLimits::default()) else {
        return Vec::new();
    };
    let now = 1_800_000_000;
    let settings = widget
        .settings
        .iter()
        .map(|field| {
            let value = match (preset.name, field.key.as_str()) {
                ("Stream status", "status") => "Live".to_owned(),
                ("Supporter goal", "current") => "37".to_owned(),
                (_, "starts_at" | "starts_at_1") => (now + 36 * 3600).to_string(),
                (_, "starts_at_2") => (now + 4 * 86400).to_string(),
                _ => field.default.clone(),
            };
            (field.key.clone(), value)
        })
        .collect();
    let preview = WidgetContext {
        settings,
        members: 24,
        online: 8,
        now,
        ..Default::default()
    };
    let Ok(tree) = widget.view(&preview) else {
        return Vec::new();
    };

    fn collect(element: &Element, sample: &mut Vec<Element>) {
        if sample.len() >= 3 {
            return;
        }
        match element {
            Element::Column { children, .. }
            | Element::Row { children, .. }
            | Element::Grid { children, .. } => {
                for child in children {
                    collect(child, sample);
                }
            }
            Element::Text { text, bold, .. } if !text.is_empty() => {
                let text = text.lines().next().unwrap_or_default();
                let short = text
                    .char_indices()
                    .nth(72)
                    .map_or_else(|| text.to_owned(), |(i, _)| format!("{}…", &text[..i]));
                sample.push(Element::Text {
                    text: short,
                    size: Size::Small,
                    colour: freespeak_core::widget::Colour::Text,
                    bold: *bold,
                });
            }
            Element::Badge { text, .. } => sample.push(Element::Badge {
                text: text.clone(),
                colour: freespeak_core::widget::Colour::Text,
            }),
            Element::Progress { .. } => sample.push(element.clone()),
            _ => {}
        }
    }

    fn meter(element: &Element) -> Option<&Element> {
        match element {
            Element::Progress { .. } => Some(element),
            Element::Column { children, .. }
            | Element::Row { children, .. }
            | Element::Grid { children, .. } => children.iter().find_map(meter),
            _ => None,
        }
    }

    let mut sample = Vec::new();
    collect(&tree, &mut sample);
    if !sample
        .iter()
        .any(|part| matches!(part, Element::Progress { .. }))
    {
        if let Some(progress) = meter(&tree) {
            sample.truncate(2);
            sample.push(progress.clone());
        }
    }
    sample
}

fn surface(ui: &Ui, category: Category, tint: f32) -> StylePatch {
    let panel = ui.theme().colors.panel;
    let hue = category.hue(ui);
    StylePatch::default()
        .background(panel)
        .background_layers([Gradient::linear(
            124.0,
            [
                GradientStop::new(panel.mix_oklab(hue, tint)).at(0.0),
                GradientStop::new(panel.mix_oklab(hue, tint * 0.30)).at(0.62),
                GradientStop::new(panel).at(1.0),
            ],
        )])
        .border(panel.mix_oklab(hue, 0.50))
        .border_width(1.0)
        .radius(ui.theme().spacing.unit * 2.0)
}

fn category_mark(ui: &Ui, category: Category, icon: w::Icon) -> El {
    let colors = ui.theme().colors;
    let hue = category.hue(ui);
    let tile = colors.panel.mix_oklab(hue, 0.22);
    let ink = readable_widget_ink(hue, colors.text, tile, colors.bg);
    let unit = ui.theme().spacing.unit;
    w::row(ui)
        .align(Align::Center)
        .padding(Insets::all(unit * 1.4))
        .style(StylePatch::default().background(tile).radius(unit * 1.5))
        .child(w::icon(ui, icon, unit * 4.0).style(StylePatch::default().foreground(ink)))
}

pub(super) fn starter_frame(ui: &Ui, source: &str, tree: &Element, content: El, tick: u64) -> El {
    let Some(preset) = PRESETS.iter().find(|preset| preset.source == source) else {
        return content;
    };
    fn broadcast_is_live(tree: &Element) -> bool {
        match tree {
            Element::Column { children, .. }
            | Element::Row { children, .. }
            | Element::Grid { children, .. } => children.iter().any(broadcast_is_live),
            Element::Text { text, .. } | Element::Badge { text, .. } => text == "Live now",
            _ => false,
        }
    }
    let unit = ui.theme().spacing.unit;
    let mut marker = w::column(ui)
        .align(Align::Center)
        .gap(unit * 2.2)
        .child(category_mark(ui, preset.category, preset.icon()));
    if preset.name == "Stream status" && broadcast_is_live(tree) {
        let hue = preset.category.hue(ui);
        let step = if ui.reduced_motion() {
            0
        } else {
            tick as usize % 3
        };
        let mut signal = w::row(ui).align(Align::Center).gap(unit * 0.65);
        for (index, size) in [1.55, 2.55, 1.95].into_iter().enumerate() {
            let height = if index == step { size + 0.65 } else { size };
            let tint = if index == step {
                hue
            } else {
                ui.theme().colors.panel.mix_oklab(hue, 0.55)
            };
            signal = signal.child(
                ui.el("widget_signal")
                    .width(unit)
                    .height(unit * height)
                    .style(StylePatch::default().background(tint).radius(unit * 0.5)),
            );
        }
        marker = marker.child(signal);
    }
    w::row(ui)
        .fill_width()
        .grow(1.0)
        .align(Align::Start)
        .gap(unit * 3.0)
        .style(surface(ui, preset.category, 0.22))
        .padding(Insets::all(unit * 3.0))
        .child(marker)
        .child(content.grow(1.0))
}

fn card(ui: &Ui, entry: &Entry, sample: &[Element], press: impl Fn() + 'static) -> El {
    let unit = ui.theme().spacing.unit;
    let buttons = w::row(ui)
        .fill_width()
        .align(Align::Center)
        .child(w::button(ui, tf!("Add {}", entry.title), press));
    let colors = ui.theme().colors;
    let hue = entry.category.hue(ui);
    let tint = colors.panel.mix_oklab(hue, 0.24);
    let ink = readable_widget_ink(hue, colors.text, tint, colors.bg);
    let badge = w::text(ui, entry.category.label().to_owned())
        .variant("small")
        .padding(Insets::symmetric(unit * 0.65, unit * 1.4))
        .style(
            StylePatch::default()
                .background(tint)
                .foreground(ink)
                .radius(unit * 2.0),
        );
    let top = w::row(ui)
        .fill_width()
        .align(Align::Center)
        .gap(unit * 2.0)
        .child(category_mark(
            ui,
            entry.category,
            entry.preset.map_or(entry.category.icon(), Preset::icon),
        ))
        .child(w::heading(ui, 3, entry.title.clone()).grow(1.0));
    let preview = if sample.is_empty() {
        None
    } else {
        let on: OnPress = Rc::new(|_, _| {});
        let shell = w::column(ui)
            .fill_width()
            .gap(unit)
            .padding(Insets::all(unit * 2.0))
            .style(
                StylePatch::default()
                    .background(colors.panel)
                    .radius(unit * 1.4),
            );
        Some(sample.iter().fold(shell, |body, part| {
            let preview = element_el(ui, part, &on);
            if matches!(part, Element::Badge { .. }) {
                body.child(w::row(ui).child(preview))
            } else {
                body.child(preview)
            }
        }))
    };
    let mut card = w::card(ui)
        .width(292.0)
        .layout(|l| l.max_width = Length::Percent(1.0))
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 3.0))
        .style(surface(ui, entry.category, 0.30))
        .child(top)
        .child(
            w::row(ui)
                .align(Align::Center)
                .fill_width()
                .gap(unit * 2.0)
                .child(badge)
                .child(w::spacer(ui))
                .child(
                    w::text(
                        ui,
                        if entry.preset.is_some() {
                            "RemedyLua"
                        } else {
                            "FreeSpeak"
                        },
                    )
                    .variant("small"),
                ),
        )
        .child(w::text(ui, entry.summary.clone()).variant("small"));
    if let Some(preview) = preview {
        card = card.child(preview);
    }
    card.child(buttons)
}

#[cfg(test)]
mod tests {
    use super::*;
    use freespeak_core::widgets::{ScriptWidget, WidgetContext, WidgetLimits};

    #[test]
    fn packaged_widgets_run_with_declared_defaults() {
        assert_eq!(PRESETS.len(), 30);
        let mut ids = std::collections::HashSet::new();
        for preset in PRESETS {
            assert!(ids.insert(preset.id), "duplicate preset {}", preset.id);
            let mut widget = ScriptWidget::load(preset.source, WidgetLimits::default())
                .unwrap_or_else(|e| panic!("load {}: {e}", preset.id));
            assert!(!widget.settings.is_empty(), "{} has no settings", preset.id);
            let settings = widget
                .settings
                .iter()
                .map(|field| (field.key.clone(), field.default.clone()))
                .collect();
            let context = WidgetContext {
                settings,
                members: 34,
                online: 9,
                now: 1_800_000_000,
                ..Default::default()
            };
            widget
                .view(&context)
                .unwrap_or_else(|e| panic!("render {}: {e}", preset.id));
        }
    }

    #[test]
    fn installing_a_starter_never_replaces_existing_source() {
        let preset = &PRESETS[0];
        let mut home = Home::starter();
        home.scripts.push(Script {
            id: preset.id.into(),
            name: "Our custom widget".into(),
            source: "return {}".into(),
        });
        let (kind, op) = install(&home, preset).unwrap();
        assert_ne!(kind, format!("script:{}", preset.id));
        let Some(HomeOp::PutScript(added)) = op else {
            panic!("expected a new script")
        };
        assert_eq!(added.source, preset.source);
        home.scripts.push(added);
        let (reused, op) = install(&home, preset).unwrap();
        assert_eq!(reused, kind);
        assert!(op.is_none());
    }
}
