//! Lua 5.4 for themes as a RemedyUI script engine (`remedy_ui::script::ScriptEngine`), over
//! `freespeak-lua`'s sandbox. Kept to this one module, behind [`engine`], so it can give way
//! to a first-class RemedyUI Lua engine without touching the rest of the theme code.
//!
//! A theme script returns a table:
//!
//! ```lua
//! return {
//!   view = function(ctx) return ui.column { ui.text { "Rooms" }, ui.room { room = 4, on = { go = 4 } } } end,
//!   on = function(ctx, value, arg) if value.go then stage.enter(value.go) end end,
//! }
//! ```
//!
//! `ui.<kind>{...}` makes an element (RemedyUI's protocol: column, row, text, button, link,
//! progress, divider, image, and every theme element in `api::ELEMENTS`); positional strings
//! are its text or label, positional tables its children. `on` and `on_...` values are handed
//! back to the script's `on` when the element fires. `stage.*` acts only inside `on`, that is
//! only from the person's own press, and at most a few times per press.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use freespeak_lua::{LimitKind, Limits as LuaLimits, Sandbox, Value as Lv};
use remedy_ui::core::time::WorkClock;
use remedy_ui::script::serde_json::{Map, Number, Value};
use remedy_ui::script::{describe_with, Action, Described, Language, Limits, Node, ScriptEngine, ScriptError, ScriptWidget, SettingSpec};

/// What a script's handler asked FreeSpeak to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Enter(u32),
    JoinVoice(u32),
    OpenText(u32),
    /// Turns the microphone off. A theme never turns it on, nor picks how it turns on.
    Mute,
    ToggleDeafen,
    SetVolume(u32, f32),
    OpenSettings,
    OpenThemePicker,
    Leave,
}

/// Most `stage.*` calls one press may make.
pub const MAX_CALLS: usize = 4;
/// Instructions one call (a view or a handler) may run, and memory one script may hold.
pub const INSTRUCTIONS: u64 = 3_000_000;
pub const MEMORY: usize = 8 << 20;

const MODULE: &str = "__theme";

const PRELUDE: &str = r#"
ui = setmetatable({}, { __index = function(_, kind)
  return function(t)
    if type(t) ~= "table" then t = { t } end
    t.kind = kind
    return t
  end
end })
"#;

/// The engine, handing each script's `stage.*` calls to `sink` and offering the element kinds
/// `offered` says yes to.
pub fn engine(sink: Rc<dyn Fn(Call)>, offered: Rc<dyn Fn(&str) -> bool>) -> Rc<dyn ScriptEngine> {
    Rc::new(LuaEngine { sink, offered })
}

struct LuaEngine {
    sink: Rc<dyn Fn(Call)>,
    offered: Rc<dyn Fn(&str) -> bool>,
}

impl ScriptEngine for LuaEngine {
    fn language(&self) -> Language {
        Language::new("lua")
    }

    fn load(&self, code: &[u8], limits: Limits) -> Result<Box<dyn ScriptWidget>, ScriptError> {
        let src = std::str::from_utf8(code).map_err(|_| ScriptError::Invalid("the script is not UTF-8 text".into()))?;
        // The chunk name goes first in the code as a comment line: `--name: scripts/x.lua`.
        let name = src.lines().next().and_then(|l| l.strip_prefix("--name: ")).unwrap_or("script").trim().to_owned();
        let memory = limits.memory.min(MEMORY);
        let instructions = limits.operations.unwrap_or(INSTRUCTIONS).min(INSTRUCTIONS);
        let mut sb = Sandbox::new(LuaLimits { memory, instructions, time: None }).map_err(err)?;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let acting = Arc::new(AtomicBool::new(false));
        register(&mut sb, &calls, &acting).map_err(err)?;
        sb.run(PRELUDE, "ui").map_err(err)?;
        // The top level runs on the window thread too: give it a call's time limit.
        let start = WorkClock::start();
        sb.set_time_limit(Some((Arc::new(move || start.work()), limits.time)));
        sb.load_module(MODULE, src).map_err(|e| match e {
            freespeak_lua::Error::Syntax(m) | freespeak_lua::Error::Runtime(m) => ScriptError::Invalid(m.replace("[string \"", "").replacen(MODULE, &name, 1)),
            other => err(other),
        })?;
        let kind = sb.run(&format!("return type({MODULE}), type({MODULE}) == 'table' and type({MODULE}.view)"), "check").map_err(err)?;
        if kind.first().and_then(Lv::as_str) != Some("table") || kind.get(1).and_then(Lv::as_str) != Some("function") {
            return Err(ScriptError::Invalid(format!("{name}: a theme script returns a table with a view function")));
        }
        Ok(Box::new(LuaWidget { sb, name, calls, acting, sink: self.sink.clone(), offered: self.offered.clone(), limits, last: None, host: Value::Null }))
    }
}

fn err(e: freespeak_lua::Error) -> ScriptError {
    match e {
        freespeak_lua::Error::Limit(LimitKind::Instructions) => ScriptError::OutOfFuel,
        freespeak_lua::Error::Limit(LimitKind::Memory) => ScriptError::TooBig,
        freespeak_lua::Error::Limit(LimitKind::Time | LimitKind::Interrupted) => ScriptError::TooSlow,
        freespeak_lua::Error::Syntax(m) => ScriptError::Invalid(m),
        freespeak_lua::Error::Runtime(m) => ScriptError::Runtime(m),
        freespeak_lua::Error::Value(m) => ScriptError::Shape(m),
    }
}

fn register(sb: &mut Sandbox, calls: &Arc<Mutex<Vec<Call>>>, acting: &Arc<AtomicBool>) -> freespeak_lua::Result<()> {
    #[allow(clippy::type_complexity)]
    let mk: [(&str, fn(&[Lv]) -> Result<Call, String>); 10] = [
        ("stage.enter", |a| Ok(Call::Enter(id(a, 0)?))),
        ("stage.join_voice", |a| Ok(Call::JoinVoice(id(a, 0)?))),
        ("stage.open_text", |a| Ok(Call::OpenText(id(a, 0)?))),
        // Any press runs a handler, so a theme's script may only mute: the person turns
        // the microphone on, and chooses open mic, themselves.
        ("stage.mute", |_| Ok(Call::Mute)),
        ("stage.toggle_mic", |_| Ok(Call::Mute)),
        ("stage.toggle_deafen", |_| Ok(Call::ToggleDeafen)),
        ("stage.set_volume", |a| {
            let v = match a.get(1) {
                Some(Lv::Int(n)) => *n as f32,
                Some(Lv::Num(n)) if n.is_finite() => *n as f32,
                _ => return Err("a volume is a number".into()),
            };
            Ok(Call::SetVolume(id(a, 0)?, v.clamp(0.0, crate::views::voice::MAX_VOLUME)))
        }),
        ("stage.open_settings", |_| Ok(Call::OpenSettings)),
        ("stage.open_theme_picker", |_| Ok(Call::OpenThemePicker)),
        ("stage.leave", |_| Ok(Call::Leave)),
    ];
    for (name, f) in mk {
        let (calls, acting) = (calls.clone(), acting.clone());
        sb.register(name, move |a| {
            // Only a handler, run because the person pressed something, may act.
            if !acting.load(Ordering::SeqCst) {
                return Err(format!("{name} works only in a handler (on), when the person acts"));
            }
            let call = f(a)?;
            let mut list = calls.lock().map_err(|_| "busy".to_owned())?;
            if list.len() >= MAX_CALLS {
                return Err("a handler asked for too much at once".into());
            }
            list.push(call);
            Ok(vec![])
        })?;
    }
    Ok(())
}

fn id(a: &[Lv], i: usize) -> Result<u32, String> {
    a.get(i).and_then(Lv::as_i64).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| "expected an id".to_owned())
}

struct LuaWidget {
    sb: Sandbox,
    name: String,
    calls: Arc<Mutex<Vec<Call>>>,
    acting: Arc<AtomicBool>,
    sink: Rc<dyn Fn(Call)>,
    offered: Rc<dyn Fn(&str) -> bool>,
    limits: Limits,
    last: Option<Described>,
    host: Value,
}

/// Lua's value as the protocol's JSON: element tables get their positional text and children.
fn to_json(v: &Lv, depth: usize) -> Result<Value, ScriptError> {
    if depth > 64 {
        return Err(ScriptError::Shape("it nests too deeply".into()));
    }
    Ok(match v {
        Lv::Nil => Value::Null,
        Lv::Bool(b) => Value::Bool(*b),
        Lv::Int(n) => Value::Number((*n).into()),
        Lv::Num(n) => Number::from_f64(*n).map_or(Value::Null, Value::Number),
        Lv::Str(s) => Value::String(s.clone()),
        Lv::Table(pairs) => {
            let mut ints: Vec<(i64, &Lv)> = pairs.iter().filter_map(|(k, x)| k.as_i64().map(|i| (i, x))).collect();
            ints.sort_by_key(|(i, _)| *i);
            let named: Vec<(&str, &Lv)> = pairs.iter().filter_map(|(k, x)| k.as_str().map(|s| (s, x))).collect();
            if named.is_empty() && !ints.is_empty() {
                return Ok(Value::Array(ints.iter().map(|(_, x)| to_json(x, depth + 1)).collect::<Result<_, _>>()?));
            }
            let mut m = Map::new();
            for (k, x) in &named {
                m.insert((*k).to_owned(), to_json(x, depth + 1)?);
            }
            if m.contains_key("kind") {
                let mut kids = Vec::new();
                for (_, x) in &ints {
                    match x {
                        Lv::Str(s) => {
                            let key = if matches!(m.get("kind").and_then(Value::as_str), Some("text" | "display")) { "text" } else { "label" };
                            m.entry(key).or_insert_with(|| Value::String(s.clone()));
                        }
                        Lv::Table(_) => kids.push(to_json(x, depth + 1)?),
                        _ => {}
                    }
                }
                if !kids.is_empty() {
                    m.entry("children").or_insert(Value::Array(kids));
                }
            }
            Value::Object(m)
        }
    })
}

fn to_lua(v: &Value, depth: usize) -> Lv {
    if depth > 32 {
        return Lv::Nil;
    }
    match v {
        Value::Null => Lv::Nil,
        Value::Bool(b) => Lv::Bool(*b),
        Value::Number(n) => n.as_i64().map_or_else(|| Lv::Num(n.as_f64().unwrap_or(0.0)), Lv::Int),
        Value::String(s) => Lv::Str(s.clone()),
        Value::Array(a) => Lv::Table(a.iter().enumerate().map(|(i, x)| (Lv::Int(i as i64 + 1), to_lua(x, depth + 1))).collect()),
        Value::Object(m) => Lv::Table(m.iter().map(|(k, x)| (Lv::str(k.clone()), to_lua(x, depth + 1))).collect()),
    }
}

impl LuaWidget {
    /// Starts the next call's time limit: the backstop to the instruction count, by this
    /// thread's work clock so time the system gives other work does not count.
    fn clock(&mut self) {
        let start = WorkClock::start();
        self.sb.set_time_limit(Some((Arc::new(move || start.work()), self.limits.time)));
    }
}

impl ScriptWidget for LuaWidget {
    fn name(&self) -> &str {
        &self.name
    }
    fn settings(&self) -> &[SettingSpec] {
        &[]
    }
    fn limits(&self) -> Limits {
        self.limits
    }
    fn language(&self) -> Language {
        Language::new("lua")
    }

    fn render(&mut self, _: &Map<String, Value>, host: &Value) -> Result<Node, ScriptError> {
        self.host = host.clone();
        self.acting.store(false, Ordering::SeqCst);
        self.clock();
        let out = self.sb.call(MODULE, "view", &[to_lua(host, 0)]).map_err(err)?.unwrap_or_default();
        let tree = to_json(out.first().unwrap_or(&Lv::Nil), 0)?;
        let offered = self.offered.clone();
        let d = describe_with(&tree, &self.limits, &move |k| offered(k))?;
        let node = d.node.clone();
        self.last = Some(d);
        Ok(node)
    }

    fn act(&mut self, action: Action) -> Result<(), ScriptError> {
        self.act_with(action, &Value::Null)
    }

    fn act_with(&mut self, action: Action, value: &Value) -> Result<(), ScriptError> {
        let on = self.last.as_ref().ok_or_else(|| ScriptError::Shape("nothing is shown".into()))?.handler(action)?.clone();
        if let Ok(mut c) = self.calls.lock() {
            c.clear();
        }
        self.acting.store(true, Ordering::SeqCst);
        self.clock();
        let r = self.sb.call(MODULE, "on", &[to_lua(&self.host, 0), to_lua(&on, 0), to_lua(value, 0)]);
        self.acting.store(false, Ordering::SeqCst);
        r.map_err(err)?;
        let calls = self.calls.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default();
        for c in calls {
            (self.sink)(c);
        }
        Ok(())
    }

    fn memory_used(&self) -> usize {
        self.sb.memory_used()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn load(src: &str) -> (Box<dyn ScriptWidget>, Rc<RefCell<Vec<Call>>>) {
        let got = Rc::new(RefCell::new(Vec::new()));
        let g = got.clone();
        let e = engine(Rc::new(move |c| g.borrow_mut().push(c)), Rc::new(|k| k == "room" || k == "sprite"));
        let w = e.load(src.as_bytes(), Limits::default().operations(Some(200_000))).unwrap_or_else(|e| unreachable!("{e}"));
        (w, got)
    }

    const ROOMS: &str = "--name: scripts/rooms.lua\nreturn {\n view = function(ctx)\n  local kids = {}\n  for _, r in ipairs(ctx.rooms) do kids[#kids + 1] = ui.room { room = r.id, on = { go = r.id }, ui.sprite { art = 'art/fire.pixel', of = 'room:' .. r.id } } end\n  return ui.column(kids)\n end,\n on = function(ctx, v) if v.go then stage.enter(v.go) end end,\n}\n";

    #[test]
    fn a_view_becomes_elements_and_a_press_becomes_commands() {
        let (mut w, got) = load(ROOMS);
        let host = remedy_ui::script::serde_json::json!({ "rooms": [{ "id": 4 }, { "id": 9 }] });
        let node = w.render(&Map::new(), &host).unwrap();
        let Node::Column { children, .. } = node else { unreachable!() };
        assert_eq!(children.len(), 2);
        let Some(Node::Element { kind, handlers, children: inner, .. }) = children.get(1) else { unreachable!() };
        assert_eq!(kind, "room");
        assert_eq!(inner.len(), 1);
        w.act(handlers[0].1).unwrap();
        assert_eq!(got.borrow().as_slice(), &[Call::Enter(9)]);
    }

    #[test]
    fn a_press_can_mute_but_never_open_the_microphone() {
        let (mut w, got) = load("return { view = function() return ui.button { 'Settings', on = 1 } end, on = function() stage.set_mode('open') end }");
        w.render(&Map::new(), &Value::Null).unwrap();
        assert!(w.act(Action(0)).is_err(), "a theme picked open mic");
        assert!(got.borrow().is_empty());
        let (mut w, got) = load("return { view = function() return ui.button { 'Go', on = 1 } end, on = function() stage.toggle_mic() stage.mute() end }");
        w.render(&Map::new(), &Value::Null).unwrap();
        w.act(Action(0)).unwrap();
        assert_eq!(got.borrow().as_slice(), &[Call::Mute, Call::Mute], "toggling is muting, for a script");
    }

    #[test]
    fn a_view_cannot_act_and_a_handler_cannot_act_much() {
        let (mut w, got) = load("return { view = function() stage.toggle_mic() return ui.text { 'x' } end }");
        assert!(matches!(w.render(&Map::new(), &Value::Null), Err(ScriptError::Runtime(m)) if m.contains("only in a handler")));
        let (mut w, _) = load("return { view = function() return ui.button { 'Go', on = 1 } end, on = function() for i = 1, 10 do stage.toggle_mic() end end }");
        w.render(&Map::new(), &Value::Null).unwrap();
        assert!(w.act(Action(0)).is_err());
        assert!(got.borrow().is_empty(), "nothing was done");
    }

    #[test]
    fn unknown_elements_runaways_and_non_widgets_are_refused() {
        let (mut w, _) = load("return { view = function() return ui.iframe { src = 'x' } end }");
        assert!(matches!(w.render(&Map::new(), &Value::Null), Err(ScriptError::Shape(_))));
        let (mut w, _) = load("return { view = function() while true do end end }");
        let r = w.render(&Map::new(), &Value::Null).err();
        assert!(matches!(r, Some(ScriptError::OutOfFuel | ScriptError::TooSlow)), "{r:?}");
        let e = engine(Rc::new(|_| {}), Rc::new(|_| false));
        assert!(e.load(b"return 5", Limits::default()).is_err());
        let r = e.load(b"--name: scripts/bad.lua\nreturn {", Limits::default());
        assert!(matches!(r, Err(ScriptError::Invalid(m)) if m.contains("scripts/bad.lua")), "the error names the file");
    }
}
