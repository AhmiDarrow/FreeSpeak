//! RemedyLua custom widgets (see `docs/widgets.md`),
//! run on each member's device while Home is on screen, in the same
//! sandbox as host bots ([`freespeak_lua`]): no files, no network, no other
//! widget's state; limits on time, memory and the size of what it shows.
//!
//! ```lua
//! return {
//!   name = "Server status",
//!   settings = {
//!     { key = "region", type = "choice", label = "Region", choices = {"EU", "NA"}, default = "EU" },
//!   },
//!   view = function(ctx)
//!     local s = ctx.data["status." .. ctx.settings.region] or "unknown"
//!     return ui.column {
//!       ui.text { "Servers: " .. s, size = "large" },
//!       ui.button { "Check again", id = "refresh" },
//!     }
//!   end,
//!   on_click = function(ctx, id)
//!     if id == "refresh" then ctx.request("status") end
//!   end,
//! }
//! ```
//!
//! `ctx` has `settings`, `data` (values the host and its bots publish),
//! `members`, `online` and `now`, and the functions `ctx.request(name)`,
//! `ctx.open_room(id)`, `ctx.open_page(id)`, `ctx.open_link(url)` (the
//! member is shown the link and asked first), `ctx.react(item, emoji)` and
//! `ctx.vote(choice, …)`. Elements: `ui.column`, `ui.row`, `ui.grid`,
//! `ui.text`, `ui.image`, `ui.button`, `ui.progress`, `ui.badge`,
//! `ui.divider`, `ui.spacer` (see [`crate::widget::Element`]).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use freespeak_hostbots::script::watchdog;
use freespeak_lua::{LimitKind, Limits, Sandbox, Value};

use crate::error::{Error, Result};
use crate::widget::{self, Element};

/// What a widget asked for, for the UI to carry out (after asking the
/// member, for links).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Ask the host's bots for fresh data under this name.
    Data(String),
    OpenRoom(u32),
    OpenPage(u64),
    OpenLink(String),
    React { item: u64, emoji: String },
    Vote(Vec<u8>),
}

/// A setting a script declares (the editor builds its panel from these).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptField {
    pub key: String,
    pub label: String,
    /// text, number, switch, choice, colour, room, role, time
    pub kind: String,
    pub default: String,
    pub choices: Vec<String>,
}

/// Limits for one widget. Defaults: 4 MiB, 2 million instructions and 5 ms of work a
/// call (50 ms of wall clock at most).
#[derive(Clone, Copy, Debug)]
pub struct WidgetLimits {
    pub memory: usize,
    pub instructions: u64,
    pub cpu_ms: u32,
    pub wall_ms: u32,
}

impl Default for WidgetLimits {
    fn default() -> Self {
        Self { memory: 4 << 20, instructions: 2_000_000, cpu_ms: 5, wall_ms: 50 }
    }
}

/// Most requests a click may make. The UI and host rate-limit what these turn into.
const MAX_REQUESTS: usize = 4;
const MODULE: &str = "__widget";

/// The `ui` constructors and the call wrappers that give `ctx` its
/// functions. The constructors mark a table with its kind; Rust reads the
/// tree back and checks it.
pub(crate) const PRELUDE: &str = r#"
ui = {}
for _, k in ipairs({ "column", "row", "grid", "text", "image", "button", "progress", "badge", "divider", "spacer" }) do
  ui[k] = function(t)
    t = t or {}
    if type(t) ~= "table" then t = { t } end
    t.__kind = k
    return t
  end
end
"#;

const WRAPPERS: &str = r#"
local w, call = __widget, widget
local function with(ctx)
  ctx = ctx or {}
  ctx.request = call.request
  ctx.open_room = call.open_room
  ctx.open_page = call.open_page
  ctx.open_link = call.open_link
  ctx.react = call.react
  ctx.vote = call.vote
  return ctx
end
__calls = {
  view = function(ctx) if w.view then return w.view(with(ctx)) end end,
  on_click = function(ctx, id) if w.on_click then w.on_click(with(ctx), id) end end,
  on_data = function(ctx, key) if w.on_data then w.on_data(with(ctx), key) end end,
  on_tick = function(ctx) if w.on_tick then w.on_tick(with(ctx)) end end,
}
"#;

/// The values a widget sees.
#[derive(Clone, Debug, Default)]
pub struct WidgetContext {
    pub settings: Vec<(String, String)>,
    pub data: Vec<(String, String)>,
    pub members: u32,
    pub online: u32,
    pub now: u64,
}

impl WidgetContext {
    fn value(&self) -> Value {
        let map = |v: &[(String, String)]| Value::Table(v.iter().map(|(k, x)| (Value::str(k.clone()), Value::str(x.clone()))).collect());
        Value::Table(vec![
            (Value::str("settings"), map(&self.settings)),
            (Value::str("data"), map(&self.data)),
            (Value::str("members"), Value::Int(self.members as i64)),
            (Value::str("online"), Value::Int(self.online as i64)),
            (Value::str("now"), Value::Int(self.now as i64)),
        ])
    }
}

pub struct ScriptWidget {
    sb: Sandbox,
    requests: Arc<Mutex<Vec<Request>>>,
    limits: WidgetLimits,
    /// Why it hit a limit: it stays stopped (and costs nothing) until it is loaded again.
    stopped: Option<String>,
    pub name: String,
    pub settings: Vec<ScriptField>,
}

fn lua_err(e: freespeak_lua::Error) -> Error {
    match e {
        freespeak_lua::Error::Limit(LimitKind::Instructions | LimitKind::Time | LimitKind::Interrupted) => {
            Error::protocol("This widget stopped: it ran too long")
        }
        freespeak_lua::Error::Limit(LimitKind::Memory) => Error::protocol("This widget stopped: it used too much memory"),
        other => Error::protocol(format!("This widget stopped: {other}")),
    }
}

/// A fresh work clock for one call (or the load).
fn time_limit(l: WidgetLimits) -> (freespeak_lua::Clock, Duration) {
    let cpu = Duration::from_millis(l.cpu_ms.into());
    (watchdog(cpu, Duration::from_millis(l.wall_ms.into())), cpu)
}

impl ScriptWidget {
    /// Load a widget's source. One that does not load is refused with the
    /// line it fails on.
    pub fn load(source: &str, limits: WidgetLimits) -> Result<Self> {
        let mut sb = Sandbox::new(Limits { memory: limits.memory, instructions: limits.instructions, time: None }).map_err(lua_err)?;
        let requests = Arc::new(Mutex::new(Vec::new()));
        register(&mut sb, &requests).map_err(lua_err)?;
        sb.run(PRELUDE, "ui").map_err(lua_err)?;
        // Widgets run on the window thread: the top level gets the same work clock as a call.
        sb.set_time_limit(Some(time_limit(limits)));
        sb.load_module(MODULE, source).map_err(lua_err)?;
        sb.run(&format!("if type({MODULE}) ~= 'table' then error('a widget returns a table', 0) end"), "check").map_err(lua_err)?;
        sb.run(WRAPPERS, "calls").map_err(lua_err)?;
        let meta = sb.run(&format!("return {MODULE}.name, {MODULE}.settings"), "meta").map_err(lua_err)?;
        let name = meta.first().and_then(Value::as_str).unwrap_or("").chars().take(crate::home::MAX_TITLE).collect();
        let settings = match meta.get(1) {
            Some(Value::Table(list)) => list.iter().take(crate::home::MAX_SETTINGS).filter_map(|(_, f)| field(f)).collect(),
            _ => Vec::new(),
        };
        Ok(Self { sb, requests, limits, stopped: None, name, settings })
    }

    fn call(&mut self, f: &str, args: &[Value]) -> Result<Option<Vec<Value>>> {
        self.requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        if let Some(why) = &self.stopped {
            return Err(Error::protocol(why.clone()));
        }
        self.sb.set_time_limit(Some(time_limit(self.limits)));
        self.sb.call("__calls", f, args).map_err(|e| {
            let limit = matches!(e, freespeak_lua::Error::Limit(_));
            let e = lua_err(e);
            if limit {
                self.stopped = Some(e.to_string());
            }
            e
        })
    }

    /// What the widget shows now.
    pub fn view(&mut self, ctx: &WidgetContext) -> Result<Element> {
        let out = self.call("view", &[ctx.value()])?.unwrap_or_default();
        let e = match out.first() {
            Some(v @ Value::Table(_)) => element(v, 0)?,
            _ => Element::Spacer,
        };
        e.check()?;
        Ok(e)
    }

    /// A button was pressed; returns what the widget asked for.
    pub fn click(&mut self, ctx: &WidgetContext, id: &str) -> Result<Vec<Request>> {
        self.call("on_click", &[ctx.value(), Value::str(id)])?;
        Ok(std::mem::take(&mut *self.requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner)))
    }

    /// A published value it shows changed. Only clicks can return requests.
    pub fn data_changed(&mut self, ctx: &WidgetContext, key: &str) -> Result<Vec<Request>> {
        self.call("on_data", &[ctx.value(), Value::str(key)])?;
        self.requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        Ok(Vec::new())
    }

    /// At most once a second while shown. Only clicks can return requests.
    pub fn tick(&mut self, ctx: &WidgetContext) -> Result<Vec<Request>> {
        self.call("on_tick", &[ctx.value()])?;
        self.requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        Ok(Vec::new())
    }
}

pub(crate) fn field(v: &Value) -> Option<ScriptField> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let key = s("key")?;
    if key.is_empty() || key.len() > 64 {
        return None;
    }
    let choices = match v.get("choices") {
        Some(Value::Table(list)) => list.iter().filter_map(|(_, c)| c.as_str().map(str::to_string)).take(64).collect(),
        _ => Vec::new(),
    };
    Some(ScriptField {
        label: s("label").unwrap_or_else(|| key.clone()),
        kind: s("type").unwrap_or_else(|| "text".into()),
        default: match v.get("default") {
            Some(Value::Int(n)) => n.to_string(),
            Some(Value::Bool(b)) => if *b { "yes" } else { "no" }.into(),
            Some(other) => other.as_str().unwrap_or("").to_string(),
            None => String::new(),
        },
        key,
        choices,
    })
}

/// A Lua element table as an [`Element`].
pub(crate) fn element(v: &Value, depth: usize) -> Result<Element> {
    panel_element(v, depth, &|_| false)
}

pub(crate) fn panel_element(v: &Value, depth: usize, allowed: &dyn Fn(widget::NativeControl) -> bool) -> Result<Element> {
    if depth > widget::MAX_DEPTH {
        return Err(Error::protocol("a widget is nested too deeply"));
    }
    let kind = v.get("__kind").and_then(Value::as_str).ok_or_else(|| Error::protocol("a widget returned something that is not a ui element"))?;
    let s = |k: &str| v.get(k).and_then(|x| match x {
        Value::Str(s) => Some(s.clone()),
        Value::Int(n) => Some(n.to_string()),
        Value::Num(n) => Some(n.to_string()),
        _ => None,
    });
    let first = || match v {
        Value::Table(pairs) => pairs.iter().find(|(k, _)| matches!(k, Value::Int(1))).and_then(|(_, x)| match x {
            Value::Str(s) => Some(s.clone()),
            Value::Int(n) => Some(n.to_string()),
            Value::Num(n) => Some(n.to_string()),
            _ => None,
        }),
        _ => None,
    };
    let children = || -> Result<Vec<Element>> {
        let Value::Table(pairs) = v else { return Ok(Vec::new()) };
        let mut kids: Vec<(i64, &Value)> = pairs.iter().filter_map(|(k, x)| k.as_i64().map(|i| (i, x))).collect();
        kids.sort_by_key(|(i, _)| *i);
        kids.into_iter().filter(|(_, x)| matches!(x, Value::Table(_))).map(|(_, x)| panel_element(x, depth + 1, allowed)).collect()
    };
    let colour = || s("colour").map(|c| widget::parse_colour(&c)).transpose().map(Option::unwrap_or_default);
    let gap = || s("gap").map(|g| widget::parse_gap(&g)).transpose().map(Option::unwrap_or_default);
    Ok(match kind {
        "component" => {
            let name = s("__control").unwrap_or_default();
            let control = widget::NativeControl::parse(&name).ok_or_else(|| Error::protocol("unknown FreeSpeak component"))?;
            if !allowed(control) { return Err(Error::protocol(format!("permission required for component {name}"))); }
            let mut props = widget::ControlProps::new();
            if let Value::Table(pairs) = v {
                for (key, val) in pairs {
                    let Some(key) = key.as_str() else { continue };
                    if key.starts_with("__") { continue; }
                    let value = match val {
                        Value::Bool(b) => b.to_string(),
                        Value::Str(s) => s.clone(),
                        Value::Int(n) => n.to_string(),
                        Value::Num(n) if n.is_finite() => n.to_string(),
                        _ => return Err(Error::protocol("component properties must be text, numbers or switches")),
                    };
                    if key.len() > 48 || value.len() > widget::MAX_TEXT || props.len() >= 24 {
                        return Err(Error::protocol("component properties are too large"));
                    }
                    props.insert(key.to_owned(), value);
                }
            }
            Element::Native { kind: control, props, children: children()? }
        }
        "column" => Element::Column { gap: gap()?, children: children()? },
        "row" => Element::Row { gap: gap()?, children: children()? },
        "grid" => Element::Grid { columns: s("columns").and_then(|c| c.parse().ok()).unwrap_or(2), children: children()? },
        "text" => Element::Text {
            text: first().or_else(|| s("text")).unwrap_or_default(),
            size: s("size").map(|x| widget::parse_size(&x)).transpose()?.unwrap_or_default(),
            colour: colour()?,
            bold: matches!(v.get("bold"), Some(Value::Bool(true))),
        },
        "image" => Element::Image { src: s("src").unwrap_or_default(), alt: first().or_else(|| s("alt")).unwrap_or_default() },
        "button" => Element::Button {
            id: s("id").unwrap_or_default(),
            label: first().or_else(|| s("label")).unwrap_or_default(),
            action: widget::parse_action(s("action").as_deref())?,
        },
        "progress" => {
            let n = match v.get("value") {
                Some(Value::Num(n)) => *n as f32,
                Some(Value::Int(n)) => *n as f32,
                _ => 0.0,
            };
            Element::Progress { value: if n.is_finite() { n.clamp(0.0, 1.0) } else { 0.0 } }
        }
        "badge" => Element::Badge { text: first().or_else(|| s("text")).unwrap_or_default(), colour: colour()? },
        "divider" => Element::Divider,
        "spacer" => Element::Spacer,
        other => return Err(Error::protocol(format!("unknown element {other:?}"))),
    })
}

fn register(sb: &mut Sandbox, requests: &Arc<Mutex<Vec<Request>>>) -> freespeak_lua::Result<()> {
    fn push(r: &Arc<Mutex<Vec<Request>>>, req: Request) -> std::result::Result<Vec<Value>, String> {
        let mut list = r.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if list.len() >= MAX_REQUESTS {
            return Err("a widget asked for too much at once".into());
        }
        list.push(req);
        Ok(vec![])
    }
    let text = |a: &[Value], what: &str| -> std::result::Result<String, String> {
        a.first().and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 1024).map(str::to_string).ok_or_else(|| format!("{what} must be text"))
    };
    let r = requests.clone();
    sb.register("widget.request", move |a| push(&r, Request::Data(text(a, "the name")?)))?;
    let r = requests.clone();
    sb.register("widget.open_room", move |a| {
        let id = a.first().and_then(Value::as_i64).and_then(|n| u32::try_from(n).ok()).ok_or("a node is a number")?;
        push(&r, Request::OpenRoom(id))
    })?;
    let r = requests.clone();
    sb.register("widget.open_page", move |a| {
        let id = a.first().and_then(Value::as_i64).and_then(|n| u64::try_from(n).ok()).ok_or("a page is a number")?;
        push(&r, Request::OpenPage(id))
    })?;
    let r = requests.clone();
    sb.register("widget.open_link", move |a| {
        let url = text(a, "the link")?;
        if !url.starts_with("https://") || url.chars().any(char::is_whitespace) {
            return Err("a link must start with https://".into());
        }
        push(&r, Request::OpenLink(url))
    })?;
    let r = requests.clone();
    sb.register("widget.react", move |a| {
        let item = a.first().and_then(Value::as_i64).and_then(|n| u64::try_from(n).ok()).ok_or("the item is a number")?;
        let emoji = a.get(1).and_then(Value::as_str).filter(|e| !e.is_empty() && e.len() <= 32).ok_or("the reaction must be text")?;
        push(&r, Request::React { item, emoji: emoji.to_string() })
    })?;
    let r = requests.clone();
    sb.register("widget.vote", move |a| {
        let choices = a.iter().take(16).map(|c| c.as_i64().and_then(|n| u8::try_from(n).ok()).ok_or("a choice is a number")).collect::<std::result::Result<Vec<u8>, _>>()?;
        push(&r, Request::Vote(choices))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::{Colour, Size};

    const STATUS: &str = r#"
return {
  name = "Server status",
  settings = {
    { key = "region", type = "choice", label = "Region", choices = { "EU", "NA" }, default = "EU" },
  },
  view = function(ctx)
    local s = ctx.data["status." .. ctx.settings.region] or "unknown"
    local rows = {}
    for i = 1, 3 do rows[#rows + 1] = ui.text { "row " .. i, colour = "muted" } end
    return ui.column {
      ui.text { "Servers: " .. s, size = "large" },
      ui.progress { value = ctx.online / math.max(ctx.members, 1) },
      ui.column(rows),
      ui.button { "Check again", id = "refresh" },
    }
  end,
  on_click = function(ctx, id)
    if id == "refresh" then ctx.request("status." .. ctx.settings.region) end
    if id == "wiki" then ctx.open_link("https://example.com") end
  end,
}
"#;

    fn ctx() -> WidgetContext {
        WidgetContext {
            settings: vec![("region".into(), "EU".into())],
            data: vec![("status.EU".into(), "up".into())],
            members: 200,
            online: 50,
            now: 0,
        }
    }

    #[test]
    fn a_lua_widget_shows_a_view_and_asks_for_things() {
        let mut w = ScriptWidget::load(STATUS, WidgetLimits::default()).unwrap();
        assert_eq!(w.name, "Server status");
        assert_eq!(w.settings[0].choices, vec!["EU", "NA"]);
        let v = w.view(&ctx()).unwrap();
        let kids = v.children();
        assert_eq!(kids[0], Element::Text { text: "Servers: up".into(), size: Size::Large, colour: Colour::Text, bold: false });
        assert_eq!(kids[1], Element::Progress { value: 0.25 });
        assert_eq!(kids[2].children().len(), 3);
        assert!(matches!(&kids[3], Element::Button { id, label, .. } if id == "refresh" && label == "Check again"));
        assert_eq!(w.click(&ctx(), "refresh").unwrap(), vec![Request::Data("status.EU".into())]);
        assert_eq!(w.click(&ctx(), "wiki").unwrap(), vec![Request::OpenLink("https://example.com".into())]);
        assert!(w.click(&ctx(), "nothing").unwrap().is_empty());
    }

    #[test]
    fn only_widget_clicks_can_request_actions() {
        const SOURCE: &str = r#"
local n = 0
local function update(ctx)
  n = n + 1
  ctx.open_room(3)
  ctx.open_link("https://example.com")
  ctx.react(1, "yes")
  ctx.vote(1)
end
return {
  view = function() return ui.text { tostring(n) } end,
  on_data = update,
  on_tick = update,
  on_click = update,
}
"#;
        let mut widget = ScriptWidget::load(SOURCE, WidgetLimits::default()).unwrap();
        assert!(widget.tick(&ctx()).unwrap().is_empty());
        assert!(widget.data_changed(&ctx(), "status").unwrap().is_empty());
        assert!(matches!(widget.view(&ctx()).unwrap(), Element::Text { text, .. } if text == "2"));
        assert_eq!(
            widget.click(&ctx(), "button").unwrap(),
            vec![
                Request::OpenRoom(3),
                Request::OpenLink("https://example.com".into()),
                Request::React { item: 1, emoji: "yes".into() },
                Request::Vote(vec![1]),
            ],
        );
    }

    #[test]
    fn a_widget_cannot_reach_out_or_run_away() {
        // No files or network to reach.
        let mut w = ScriptWidget::load("return { view = function() return ui.text { tostring(io) .. tostring(os) .. tostring(require) } end }", WidgetLimits::default()).unwrap();
        assert!(matches!(w.view(&ctx()).unwrap(), Element::Text { text, .. } if text == "nilnilnil"));
        // Links only to https.
        let mut w = ScriptWidget::load("return { on_click = function(ctx) ctx.open_link('javascript:alert(1)') end }", WidgetLimits::default()).unwrap();
        assert!(w.click(&ctx(), "x").is_err());
        // A runaway is stopped, and says so.
        let mut w = ScriptWidget::load("return { view = function() while true do end end }", WidgetLimits { instructions: 100_000, ..WidgetLimits::default() }).unwrap();
        let e = w.view(&ctx()).unwrap_err();
        assert!(e.to_string().contains("stopped"), "{e}");
        // Too big a view is refused.
        let mut w = ScriptWidget::load("return { view = function() local t = {} for i = 1, 1000 do t[i] = ui.text{'x'} end return ui.column(t) end }", WidgetLimits::default()).unwrap();
        assert!(w.view(&ctx()).is_err());
        // Something that is not a widget.
        assert!(ScriptWidget::load("return 5", WidgetLimits::default()).is_err());
        assert!(ScriptWidget::load("return {", WidgetLimits::default()).is_err());
    }

    #[test]
    fn a_slow_widget_is_stopped_on_the_work_clock_and_stays_stopped() {
        // Few instructions, each slow: only the time limit catches it.
        const SLOW: &str = "local n = 0 while true do n = n + #string.rep('x', 1 << 20) end";
        let start = std::time::Instant::now();
        let mut w = ScriptWidget::load(&format!("return {{ on_tick = function() {SLOW} end, view = function() return ui.text {{ 'ok' }} end }}"), WidgetLimits::default()).unwrap();
        let e = w.tick(&ctx()).unwrap_err();
        assert!(e.to_string().contains("ran too long"), "{e}");
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
        // A view that would work does not run again until it is loaded again.
        assert!(w.view(&ctx()).unwrap_err().to_string().contains("ran too long"));
        // The top level has the limit too.
        let start = std::time::Instant::now();
        assert!(ScriptWidget::load(&format!("{SLOW} return {{}}"), WidgetLimits::default()).is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }
}
