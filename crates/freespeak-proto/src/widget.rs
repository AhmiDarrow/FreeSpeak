//! Custom Home widgets (`docs/design/home.md`, "Custom widgets"): the
//! element tree every custom widget produces, and **built** widgets, made
//! without code from an outline with values filled in.
//!
//! The UI engine draws an [`Element`] tree; widgets never draw pixels.
//! Sizes and colours come from a fixed set the skin defines, so a widget
//! looks like the rest of FreeSpeak.
//!
//! A built widget's outline is indented lines, one element each:
//!
//! ```text
//! column
//!   text "Servers: {data:server.status}" size=large
//!   text "All good" when=data:server.status=up colour=good
//!   progress value={data:players} max={data:slots}
//!   list each=data:leaderboard
//!     row
//!       text "{item.1}"
//!       text "{item.2}" colour=muted
//!   button id=refresh "Check again" action=request:status
//! ```
//!
//! Values: `{data:<key>}` (published by the host or a bot), `{setting:<key>}`
//! (the block's settings), `{members}`, `{online}`, `{item}` and
//! `{item.N}` (inside `list each=`, the item and its `|` parts). A list
//! repeats its children for each line of a value.

use crate::error::{Error, Result};
use crate::words::{split_words, Word};

/// Most elements one view may have.
pub const MAX_ELEMENTS: usize = 500;
/// Deepest nesting.
pub const MAX_DEPTH: usize = 16;
pub const MAX_TEXT: usize = 4096;
/// Most items a `list` repeats for.
pub const MAX_LIST: usize = 100;
/// Most steps one evaluation may take: every element looked at, shown or
/// not, and every list item.
pub const MAX_WORK: usize = 20_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    Small,
    #[default]
    Normal,
    Large,
    Title,
}

/// Colours by meaning; the skin decides the actual colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Colour {
    #[default]
    Text,
    Muted,
    Accent,
    Good,
    Warn,
    Bad,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gap {
    None,
    Small,
    #[default]
    Normal,
    Large,
}

/// What a button does when pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Tell the widget (a Lua widget's `on_click`); nothing for built ones.
    Click,
    OpenRoom(u32),
    OpenPage(u64),
    /// A web page: the member is shown the link and asked first.
    OpenLink(String),
    /// Ask the host's bots for fresh data under this name.
    Request(String),
}

/// A trusted FreeSpeak control that an approved local plugin may place in its panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NativeControl {
    Markup,
    Composer,
    Chat,
    VoiceBar,
    Mic,
    Deafen,
    TalkMode,
    HoldToTalk,
    ShareControls,
    ShareStage,
    Settings,
    Clock,
    Hub,
    Trust,
    Rooms,
    Room,
    People,
    Seat,
    Avatar,
    Image,
    Sprite,
    Scene,
    Orbit,
    Path,
    Knob,
    Fader,
    Tuner,
    Timeline,
    BigButton,
    BigToggle,
    Display,
}

impl NativeControl {
    pub const ALL: &'static [(Self, &'static str)] = &[
        (Self::Markup, "markup"),
        (Self::Composer, "composer"),
        (Self::Chat, "chat"),
        (Self::VoiceBar, "voice_bar"),
        (Self::Mic, "mic_button"),
        (Self::Deafen, "deafen_button"),
        (Self::TalkMode, "talk_mode"),
        (Self::HoldToTalk, "hold_to_talk"),
        (Self::ShareControls, "share_controls"),
        (Self::ShareStage, "share_stage"),
        (Self::Settings, "settings_button"),
        (Self::Clock, "clock"),
        (Self::Hub, "hub_sidebar"),
        (Self::Trust, "trust_strip"),
        (Self::Rooms, "rooms"),
        (Self::Room, "room"),
        (Self::People, "people"),
        (Self::Seat, "seat"),
        (Self::Avatar, "avatar"),
        (Self::Image, "image"),
        (Self::Sprite, "sprite"),
        (Self::Scene, "scene"),
        (Self::Orbit, "orbit"),
        (Self::Path, "path"),
        (Self::Knob, "knob"),
        (Self::Fader, "fader"),
        (Self::Tuner, "tuner"),
        (Self::Timeline, "timeline"),
        (Self::BigButton, "big_button"),
        (Self::BigToggle, "big_toggle"),
        (Self::Display, "display"),
    ];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, key)| *key == name).map(|(kind, _)| *kind)
    }
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(kind, _)| *kind == self).expect("registered control").1
    }
}

pub type ControlProps = std::collections::BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Element {
    Native { kind: NativeControl, props: ControlProps, children: Vec<Element> },
    Column { gap: Gap, children: Vec<Element> },
    Row { gap: Gap, children: Vec<Element> },
    Grid { columns: u8, children: Vec<Element> },
    Text { text: String, size: Size, colour: Colour, bold: bool },
    /// `https://…` or `asset:<id>`.
    Image { src: String, alt: String },
    Button { id: String, label: String, action: Action },
    /// 0.0 to 1.0.
    Progress { value: f32 },
    Badge { text: String, colour: Colour },
    Divider,
    Spacer,
}

impl Element {
    /// Elements in this tree (counting itself).
    pub fn count(&self) -> usize {
        1 + self.children().iter().map(Element::count).sum::<usize>()
    }

    pub fn children(&self) -> &[Element] {
        match self {
            Self::Native { children, .. } | Self::Column { children, .. } | Self::Row { children, .. } | Self::Grid { children, .. } => children,
            _ => &[],
        }
    }

    /// Check the limits on a finished tree.
    pub fn check(&self) -> Result<()> {
        fn walk(e: &Element, depth: usize) -> Result<()> {
            if depth > MAX_DEPTH {
                return Err(Error::protocol("a widget is nested too deeply"));
            }
            match e {
                Element::Text { text, .. } | Element::Badge { text, .. } if text.len() > MAX_TEXT => {
                    return Err(Error::protocol("a widget's text is too long"))
                }
                Element::Image { src, .. } => crate::home::check_value(&crate::home::FieldType::Image, src, "a widget's picture")?,
                Element::Button { action: Action::OpenLink(url), .. } if !url.starts_with("https://") => {
                    return Err(Error::protocol("a widget's link must start with https://"))
                }
                Element::Grid { columns, .. } if *columns == 0 || *columns > 12 => return Err(Error::protocol("a grid has 1 to 12 columns")),
                _ => {}
            }
            e.children().iter().try_for_each(|c| walk(c, depth + 1))
        }
        if self.count() > MAX_ELEMENTS {
            return Err(Error::protocol("a widget has too many elements"));
        }
        walk(self, 0)
    }
}

pub fn parse_size(s: &str) -> Result<Size> {
    Ok(match s {
        "small" => Size::Small,
        "normal" => Size::Normal,
        "large" => Size::Large,
        "title" => Size::Title,
        _ => return Err(Error::protocol(format!("unknown size {s:?}"))),
    })
}

pub fn parse_colour(s: &str) -> Result<Colour> {
    Ok(match s {
        "text" => Colour::Text,
        "muted" => Colour::Muted,
        "accent" => Colour::Accent,
        "good" => Colour::Good,
        "warn" => Colour::Warn,
        "bad" => Colour::Bad,
        _ => return Err(Error::protocol(format!("unknown colour {s:?}"))),
    })
}

pub fn parse_gap(s: &str) -> Result<Gap> {
    Ok(match s {
        "none" => Gap::None,
        "small" => Gap::Small,
        "normal" => Gap::Normal,
        "large" => Gap::Large,
        _ => return Err(Error::protocol(format!("unknown gap {s:?}"))),
    })
}

/// `room:<id>`, `page:<id>`, `https://…` or `request:<name>`; nothing is a click.
pub fn parse_action(s: Option<&str>) -> Result<Action> {
    let Some(s) = s.filter(|s| !s.is_empty()) else { return Ok(Action::Click) };
    if let Some(r) = s.strip_prefix("room:") {
        return r.parse().map(Action::OpenRoom).map_err(|_| Error::protocol("room: takes a node number"));
    }
    if let Some(p) = s.strip_prefix("page:") {
        return p.parse().map(Action::OpenPage).map_err(|_| Error::protocol("page: takes a page number"));
    }
    if let Some(n) = s.strip_prefix("request:") {
        if n.is_empty() || n.len() > 64 {
            return Err(Error::protocol("request: takes a name"));
        }
        return Ok(Action::Request(n.to_string()));
    }
    if s.starts_with("https://") && s.len() <= 1024 && !s.chars().any(char::is_whitespace) {
        return Ok(Action::OpenLink(s.to_string()));
    }
    Err(Error::protocol(format!("{s:?} is not room:, page:, request: or an https:// link")))
}

// ---- built widgets ----

/// What a built widget's values are filled from.
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub data: Vec<(String, String)>,
    pub settings: Vec<(String, String)>,
    pub members: u32,
    pub online: u32,
}

impl Context {
    fn data(&self, key: &str) -> &str {
        self.data.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("")
    }
    fn setting(&self, key: &str) -> &str {
        self.settings.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("")
    }
}

/// One line of an outline, and its children.
#[derive(Clone, Debug, PartialEq)]
struct Node {
    kind: String,
    text: Option<String>,
    named: Vec<(String, String)>,
    children: Vec<Node>,
}

/// A widget built in the editor: an outline evaluated against [`Context`].
#[derive(Clone, Debug, PartialEq)]
pub struct Built {
    root: Node,
}

const KINDS: &[&str] = &["column", "row", "grid", "text", "image", "button", "progress", "badge", "divider", "spacer", "list"];

impl Built {
    /// Read an outline; its shape and every fixed word are checked here.
    pub fn parse(outline: &str) -> Result<Self> {
        // (indent, node) for each line, then nested by indent.
        let mut flat: Vec<(usize, Node)> = Vec::new();
        for (n, raw) in outline.lines().enumerate() {
            if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
                continue;
            }
            let at = |e: Error| Error::protocol(format!("widget line {}: {e}", n + 1));
            let indent = raw.len() - raw.trim_start().len();
            let mut words = split_words(raw.trim()).map_err(at)?.into_iter();
            let kind = match words.next() {
                Some(Word { key: None, value }) if KINDS.contains(&value.as_str()) => value,
                Some(w) => return Err(at(Error::protocol(format!("unknown element {:?}", w.value)))),
                None => continue,
            };
            let (mut text, mut named) = (None, Vec::new());
            for w in words {
                match w.key {
                    Some(k) => named.push((k, w.value)),
                    None if text.is_none() => text = Some(w.value),
                    None => return Err(at(Error::protocol("one text per element; quote text with spaces"))),
                }
            }
            flat.push((indent, Node { kind, text, named, children: Vec::new() }));
        }
        if flat.len() > MAX_ELEMENTS {
            return Err(Error::protocol("a widget has too many elements"));
        }
        fn nest(flat: &[(usize, Node)], i: &mut usize, indent: usize, depth: usize) -> Result<Vec<Node>> {
            if depth > MAX_DEPTH {
                return Err(Error::protocol("a widget is nested too deeply"));
            }
            let mut out = Vec::new();
            while *i < flat.len() && flat[*i].0 == indent {
                let mut node = flat[*i].1.clone();
                *i += 1;
                if *i < flat.len() && flat[*i].0 > indent {
                    let inner = flat[*i].0;
                    node.children = nest(flat, i, inner, depth + 1)?;
                }
                out.push(node);
            }
            if *i < flat.len() && flat[*i].0 > indent {
                return Err(Error::protocol("an outline's indents do not line up"));
            }
            Ok(out)
        }
        let first = flat.first().map(|f| f.0).ok_or_else(|| Error::protocol("a widget needs at least one element"))?;
        let mut i = 0;
        let mut top = nest(&flat, &mut i, first, 0)?;
        if i < flat.len() {
            return Err(Error::protocol("an outline's indents do not line up"));
        }
        let root = if top.len() == 1 { top.remove(0) } else { Node { kind: "column".into(), text: None, named: Vec::new(), children: top } };
        let b = Self { root };
        // A trial run with empty values catches bad fixed words now.
        b.eval(&Context::default())?;
        Ok(b)
    }

    /// The element tree for these values.
    pub fn eval(&self, ctx: &Context) -> Result<Element> {
        let mut count = Work { shown: 0, steps: 0 };
        let mut out = eval_node(&self.root, ctx, None, &mut count)?;
        let e = out.pop().unwrap_or(Element::Spacer);
        e.check()?;
        Ok(e)
    }
}

/// Fill `{…}` values in.
fn fill(text: &str, ctx: &Context, item: Option<&str>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = &after[..close];
        let value: Option<String> = if let Some(k) = name.strip_prefix("data:") {
            Some(ctx.data(k).to_string())
        } else if let Some(k) = name.strip_prefix("setting:") {
            Some(ctx.setting(k).to_string())
        } else if name == "members" {
            Some(ctx.members.to_string())
        } else if name == "online" {
            Some(ctx.online.to_string())
        } else if name == "item" {
            item.map(str::to_string)
        } else if let Some(n) = name.strip_prefix("item.").and_then(|n| n.parse::<usize>().ok()) {
            item.map(|i| i.split('|').nth(n.saturating_sub(1)).unwrap_or("").trim().to_string())
        } else {
            None
        };
        match value {
            Some(v) => out.push_str(&v),
            None => {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
        }
        rest = &after[close + 1..];
        if out.len() > MAX_TEXT * 4 {
            break;
        }
    }
    out.push_str(rest);
    out
}

/// `data:key=value`, `data:key!=value`, `data:key>number`, `data:key<number`,
/// or just `data:key` (not empty). The left side may be any value.
fn holds(cond: &str, ctx: &Context, item: Option<&str>) -> bool {
    let val = |s: &str| fill(&format!("{{{}}}", s.trim()), ctx, item);
    let num = |s: &str| s.trim().parse::<f64>().ok();
    if let Some((l, r)) = cond.split_once("!=") {
        return val(l) != r.trim();
    }
    if let Some((l, r)) = cond.split_once('=') {
        return val(l) == r.trim();
    }
    if let Some((l, r)) = cond.split_once('>') {
        return matches!((num(&val(l)), num(r)), (Some(a), Some(b)) if a > b);
    }
    if let Some((l, r)) = cond.split_once('<') {
        return matches!((num(&val(l)), num(r)), (Some(a), Some(b)) if a < b);
    }
    !val(cond).is_empty()
}

/// What an evaluation has used.
struct Work {
    shown: usize,
    steps: usize,
}

fn eval_node(n: &Node, ctx: &Context, item: Option<&str>, count: &mut Work) -> Result<Vec<Element>> {
    let get = |k: &str| n.named.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
    // Every element looked at costs, shown or not.
    count.steps += 1;
    if count.steps > MAX_WORK {
        return Err(Error::protocol("a widget does too much work"));
    }
    if let Some(c) = get("when") {
        if !holds(c, ctx, item) {
            return Ok(Vec::new());
        }
    }
    count.shown += 1;
    if count.shown > MAX_ELEMENTS {
        return Err(Error::protocol("a widget has too many elements"));
    }
    let text = || fill(n.text.as_deref().unwrap_or(""), ctx, item);
    let colour = || get("colour").map(parse_colour).transpose().map(Option::unwrap_or_default);
    let kids = |count: &mut Work, item: Option<&str>| -> Result<Vec<Element>> {
        let mut out = Vec::new();
        for c in &n.children {
            out.extend(eval_node(c, ctx, item, count)?);
        }
        Ok(out)
    };
    Ok(vec![match n.kind.as_str() {
        "column" => Element::Column { gap: get("gap").map(parse_gap).transpose()?.unwrap_or_default(), children: kids(count, item)? },
        "row" => Element::Row { gap: get("gap").map(parse_gap).transpose()?.unwrap_or_default(), children: kids(count, item)? },
        "grid" => Element::Grid {
            columns: get("columns").map(|c| c.parse().map_err(|_| Error::protocol("columns is a number"))).transpose()?.unwrap_or(2),
            children: kids(count, item)?,
        },
        "list" => {
            let source = get("each").ok_or_else(|| Error::protocol("a list needs each=data:<key>"))?;
            let lines = fill(&format!("{{{source}}}"), ctx, item);
            let mut children = Vec::new();
            for line in lines.lines().filter(|l| !l.trim().is_empty()).take(MAX_LIST) {
                children.extend(kids(count, Some(line))?);
            }
            Element::Column { gap: get("gap").map(parse_gap).transpose()?.unwrap_or(Gap::Small), children }
        }
        "text" => Element::Text {
            text: text(),
            size: get("size").map(parse_size).transpose()?.unwrap_or_default(),
            colour: colour()?,
            bold: get("bold") == Some("yes"),
        },
        "image" => Element::Image { src: fill(get("src").unwrap_or(""), ctx, item), alt: text() },
        "button" => Element::Button {
            id: get("id").unwrap_or("").to_string(),
            label: text(),
            action: parse_action(get("action").map(|a| fill(a, ctx, item)).as_deref())?,
        },
        "progress" => {
            let v = fill(get("value").unwrap_or("0"), ctx, item).trim().parse::<f32>().unwrap_or(0.0);
            let max = fill(get("max").unwrap_or("1"), ctx, item).trim().parse::<f32>().unwrap_or(1.0);
            let value = if max > 0.0 { (v / max).clamp(0.0, 1.0) } else { 0.0 };
            Element::Progress { value: if value.is_finite() { value } else { 0.0 } }
        }
        "badge" => Element::Badge { text: text(), colour: colour()? },
        "divider" => Element::Divider,
        "spacer" => Element::Spacer,
        other => return Err(Error::protocol(format!("unknown element {other:?}"))),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = r#"
column
  text "Servers: {data:server.status}" size=large
  text "All good" when=data:server.status=up colour=good
  text "Trouble" when=data:server.status!=up colour=bad
  progress value={data:players} max={data:slots}
  list each=data:leaderboard
    row
      text "{item.1}"
      text "{item.2}" colour=muted
  button id=refresh "Check again" action=request:status
  button id=wiki "Wiki" action=https://example.com/wiki
"#;

    fn ctx(status: &str) -> Context {
        Context {
            data: vec![
                ("server.status".into(), status.into()),
                ("players".into(), "30".into()),
                ("slots".into(), "120".into()),
                ("leaderboard".into(), "ann | 120\nben | 80".into()),
            ],
            ..Context::default()
        }
    }

    #[test]
    fn a_built_widget_fills_in_its_values() {
        let w = Built::parse(STATUS).unwrap();
        let e = w.eval(&ctx("up")).unwrap();
        let Element::Column { children, .. } = &e else { panic!("{e:?}") };
        assert_eq!(children[0], Element::Text { text: "Servers: up".into(), size: Size::Large, colour: Colour::Text, bold: false });
        assert!(matches!(&children[1], Element::Text { text, colour: Colour::Good, .. } if text == "All good"), "the shown condition");
        assert_eq!(children[2], Element::Progress { value: 0.25 }, "the hidden one is gone");
        let Element::Column { children: rows, .. } = &children[3] else { panic!() };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], Element::Row { gap: Gap::Normal, children: vec![
            Element::Text { text: "ben".into(), size: Size::Normal, colour: Colour::Text, bold: false },
            Element::Text { text: "80".into(), size: Size::Normal, colour: Colour::Muted, bold: false },
        ] });
        assert_eq!(children[4], Element::Button { id: "refresh".into(), label: "Check again".into(), action: Action::Request("status".into()) });
        let down = w.eval(&ctx("down")).unwrap();
        assert!(matches!(&down.children()[1], Element::Text { text, .. } if text == "Trouble"));
    }

    #[test]
    fn mistakes_are_caught_when_saved() {
        assert!(Built::parse("column\n  sparkle").is_err(), "unknown element");
        assert!(Built::parse("text hi size=enormous").is_err());
        assert!(Built::parse("button x action=javascript:alert(1)").is_err(), "only room:, page:, request: and https:");
        assert!(Built::parse("column\n    text a\n  text b").is_err(), "indents");
        assert!(Built::parse("").is_err());
        let deep: String = (0..20).map(|i| format!("{}column\n", " ".repeat(i))).collect();
        assert!(Built::parse(&deep).is_err(), "too deep");
    }

    #[test]
    fn red_team_hidden_elements_and_nested_lists_cost_work() {
        // Lists of a hundred literal lines, nested, around hidden elements.
        let lines: String = (0..100).map(|i| format!("{i}\\n")).collect();
        let mut outline = format!("list each=\"x}}\\n{lines}{{y\"\n  list each=\"x}}\\n{lines}{{y\"\n");
        for _ in 0..400 {
            outline.push_str("    text x when=a=b\n");
        }
        let start = std::time::Instant::now();
        let r = Built::parse(&outline);
        assert!(start.elapsed() < std::time::Duration::from_millis(500), "{:?}", start.elapsed());
        assert!(r.is_err(), "refused for too much work");
    }

    #[test]
    fn a_list_cannot_make_an_endless_view() {
        let w = Built::parse("list each=data:many\n  text \"{item}\"").unwrap();
        let many: String = (0..10_000).map(|i| format!("{i}\n")).collect();
        let e = w.eval(&Context { data: vec![("many".into(), many)], ..Context::default() }).unwrap();
        assert_eq!(e.children().len(), MAX_LIST);
        // A link filled from data is still checked when the widget runs.
        let w = Built::parse("button x action={data:url}").unwrap();
        let with = |url: &str| Context { data: vec![("url".into(), url.into())], ..Context::default() };
        assert!(w.eval(&with("https://example.com")).is_ok());
        assert!(w.eval(&with("javascript:alert(1)")).is_err());
    }
}
