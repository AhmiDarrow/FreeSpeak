//! Lua 5.4 for FreeSpeak's custom widgets, host bots and people's themes, sandboxed.
//!
//! Scripts run on [RemedyLua](https://github.com/AhmiDarrow/RemedyLua): Lua 5.4 in safe
//! Rust, with no C and no `unsafe`. This crate keeps the small API FreeSpeak's callers use,
//! [`Sandbox`], and sets RemedyLua up as FreeSpeak's sandbox:
//!
//! - **Source only.** Chunks load as text. There is no bytecode format to load.
//! - **A reduced library.** It has `base` (without `load`, `loadfile`, `dofile`,
//!   `collectgarbage`, `print` and `warn`), `string` (without `string.dump`), `table`,
//!   `math`, `utf8` and `coroutine`. There is no `io`, `os`, `debug`, `package` or `require`.
//!   What a script may do beyond that is what its host gives it with [`Sandbox::register`].
//! - **Limits in every step.** Each call from the host has these budgets:
//!   - an instruction budget ([`Limits::instructions`], RemedyLua's fuel: every instruction,
//!     plus the work library functions do, so a long `gsub`, `sort` or `table.move` counts);
//!   - a memory cap, counted before anything is made;
//!   - an optional time limit ([`Limits::time`]);
//!   - the host's interrupt ([`Sandbox::interrupt_handle`]), which a watchdog on any thread
//!     may set.
//!
//!   A script over any of them is stopped with [`Error::Limit`], which no `pcall`, `xpcall`
//!   or coroutine can catch, and the sandbox stays usable. There are no `__gc` finalizers to
//!   run outside the budgets: RemedyLua never runs them.
//!
//! Values cross between Rust and Lua as [`Value`]s, copied without running any of the
//! script's metamethods, within bounds on depth, count and size.

#![forbid(unsafe_code)]

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use remedy_lua::{Data, DataLimits, Libs, Lua};

/// A handle that stops a sandbox's running call from any thread (a watchdog). The call ends
/// with [`Error::Limit`]`(`[`LimitKind::Interrupted`]`)`; the sandbox stays usable once the
/// handle is [reset](Interrupt::reset).
pub use remedy_lua::Interrupt;

/// A clock for [`Sandbox::set_time_limit`]: the time since some fixed start.
pub use remedy_lua::Clock;

/// A value passed between Rust and Lua. Functions and userdata do not
/// cross; tables become lists of pairs (keys in Lua's order).
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(String),
    Table(Vec<(Value, Value)>),
}

impl Value {
    pub fn str(s: impl Into<String>) -> Self {
        Value::Str(s.into())
    }

    /// The value under `key` in a table, by string key.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Table(pairs) => pairs.iter().find(|(k, _)| matches!(k, Value::Str(s) if s == key)).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            Value::Num(n) if n.fract() == 0.0 && n.abs() < 9.0e15 => Some(*n as i64),
            _ => None,
        }
    }
}

/// What can go wrong running a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The source does not parse (or is not source: bytecode is refused).
    Syntax(String),
    /// The script raised an error, or called something that failed.
    Runtime(String),
    /// The script went over one of its limits and was stopped.
    Limit(LimitKind),
    /// A value could not cross between Rust and Lua (a function, too deep,
    /// too big).
    Value(String),
}

/// Which limit stopped a script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitKind {
    /// Its instruction budget (it ran too long).
    Instructions,
    /// Its memory cap.
    Memory,
    /// Its time limit ([`Limits::time`]).
    Time,
    /// The host's interrupt ([`Sandbox::interrupt_handle`]).
    Interrupted,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Syntax(m) => write!(f, "script error: {m}"),
            Error::Runtime(m) => write!(f, "script error: {m}"),
            Error::Limit(LimitKind::Instructions) => write!(f, "the script ran too long and was stopped"),
            Error::Limit(LimitKind::Memory) => write!(f, "the script used too much memory and was stopped"),
            Error::Limit(LimitKind::Time) => write!(f, "the script ran past its time limit and was stopped"),
            Error::Limit(LimitKind::Interrupted) => write!(f, "the script was stopped by FreeSpeak"),
            Error::Value(m) => write!(f, "script value: {m}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// How much a sandbox may use.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Bytes of memory the script's state may hold.
    pub memory: usize,
    /// Steps per call ([`Sandbox::run`], [`Sandbox::call`]): every instruction, and the work
    /// library functions do.
    pub instructions: u64,
    /// How long one call may run by the clock, if limited: the backstop for work the step
    /// count does not see the cost of on a slow device.
    pub time: Option<Duration>,
}

impl Default for Limits {
    fn default() -> Self {
        Self { memory: 4 << 20, instructions: 5_000_000, time: None }
    }
}

/// Deepest table that crosses between Rust and Lua, and most values and bytes in one go.
const MAX_DEPTH: usize = 32;
const MAX_CROSS_NODES: usize = 200_000;
const MAX_CROSS_BYTES: usize = 8 << 20;


/// Run once in every new state, before any script: what reaches outside the sandbox, or
/// lets one script change how strings behave under the sandbox's own code, is taken away.
const SETUP: &str = r#"
load, loadfile, dofile, collectgarbage, print, warn = nil, nil, nil, nil, nil, nil
string.dump = nil
getmetatable("").__metatable = false
"#;

/// A host function, as registered.
type HostFn = Box<dyn FnMut(&[Value]) -> std::result::Result<Vec<Value>, String> + Send>;

/// A Lua state with FreeSpeak's sandbox. One thread uses it at a time (it
/// is not `Sync`), but it may move to another thread: a host makes its bots'
/// states before starting the thread that runs them.
pub struct Sandbox {
    lua: Lua,
    limits: Limits,
    /// Instructions the last call used (0 when it ran no script code).
    used: u64,
}

impl fmt::Debug for Sandbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sandbox").field("limits", &self.limits).finish_non_exhaustive()
    }
}

/// A value copied out of the script, checked again as text: RemedyLua counts a string's bytes
/// before invalid ones become U+FFFD (up to three times the size), and two keys that differ only
/// in invalid bytes become the same key.
fn checked_value(d: &Data, max_bytes: usize) -> std::result::Result<Value, &'static str> {
    fn walk(d: &Data, bytes: &mut usize) -> std::result::Result<(), &'static str> {
        match d {
            Data::Str(s) => *bytes = bytes.saturating_add(s.len()),
            Data::Table(pairs) => {
                let mut keys = std::collections::HashSet::new();
                for (k, v) in pairs {
                    if let Data::Str(s) = k {
                        if !keys.insert(s.as_str()) {
                            return Err("a table's keys are not valid text");
                        }
                    }
                    walk(k, bytes)?;
                    walk(v, bytes)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut bytes = 0;
    walk(d, &mut bytes)?;
    if bytes > max_bytes {
        return Err("too much data to pass between the script and FreeSpeak");
    }
    Ok(to_value(d))
}

fn to_value(d: &Data) -> Value {
    match d {
        Data::Nil => Value::Nil,
        Data::Bool(b) => Value::Bool(*b),
        Data::Int(i) => Value::Int(*i),
        Data::Num(f) => Value::Num(*f),
        Data::Str(s) => Value::Str(s.clone()),
        Data::Table(pairs) => Value::Table(pairs.iter().map(|(k, v)| (to_value(k), to_value(v))).collect()),
        // RemedyLua may add kinds of data; one this crate does not know reads as nil.
        _ => Value::Nil,
    }
}

fn to_data(v: &Value, depth: usize) -> Result<Data> {
    if depth > MAX_DEPTH {
        return Err(Error::Value("table nested too deeply".into()));
    }
    Ok(match v {
        Value::Nil => Data::Nil,
        Value::Bool(b) => Data::Bool(*b),
        Value::Int(i) => Data::Int(*i),
        Value::Num(f) => Data::Num(*f),
        Value::Str(s) => Data::Str(s.clone()),
        Value::Table(pairs) => {
            let mut out = Vec::with_capacity(pairs.len());
            for (k, v) in pairs {
                out.push((to_data(k, depth + 1)?, to_data(v, depth + 1)?));
            }
            Data::Table(out)
        }
    })
}

/// Checks values fit what may cross in one go before they are made in the script's state.
fn check_size(values: &[Value]) -> Result<()> {
    fn walk(v: &Value, nodes: &mut usize, bytes: &mut usize, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::Value("table nested too deeply".into()));
        }
        *nodes += 1;
        if let Value::Str(s) = v {
            *bytes = bytes.saturating_add(s.len());
        }
        if *nodes > MAX_CROSS_NODES || *bytes > MAX_CROSS_BYTES {
            return Err(Error::Value("too much data to pass between the script and FreeSpeak".into()));
        }
        if let Value::Table(pairs) = v {
            for (k, v) in pairs {
                walk(k, nodes, bytes, depth + 1)?;
                walk(v, nodes, bytes, depth + 1)?;
            }
        }
        Ok(())
    }
    let (mut nodes, mut bytes) = (0, 0);
    values.iter().try_for_each(|v| walk(v, &mut nodes, &mut bytes, 0))
}

/// A RemedyLua error as the sandbox's.
fn from_lua(e: remedy_lua::Error) -> Error {
    match e {
        remedy_lua::Error::Syntax(d) => Error::Syntax(d.to_string()),
        remedy_lua::Error::Runtime { message, .. } => Error::Runtime(message),
        remedy_lua::Error::Limit(remedy_lua::LimitKind::Fuel) => Error::Limit(LimitKind::Instructions),
        remedy_lua::Error::Limit(remedy_lua::LimitKind::Memory) => Error::Limit(LimitKind::Memory),
        remedy_lua::Error::Limit(remedy_lua::LimitKind::Time) => Error::Limit(LimitKind::Time),
        remedy_lua::Error::Limit(remedy_lua::LimitKind::Interrupted) => Error::Limit(LimitKind::Interrupted),
        // A limit RemedyLua adds later still stops the script, uncaught.
        remedy_lua::Error::Limit(_) => Error::Limit(LimitKind::Instructions),
        remedy_lua::Error::Host(m) => Error::Value(m),
        other => Error::Runtime(other.message()),
    }
}

fn lua_limits(limits: &Limits) -> remedy_lua::Limits {
    remedy_lua::Limits::default()
        .fuel(limits.instructions)
        .memory(limits.memory)
        // Calls nest as deep as a widget needs and no deeper; strings stay a fraction of
        // the memory, and nothing is printed.
        .call_depth(200)
        .string_len((limits.memory / 2).max(1024))
        .output(0)
}

impl Sandbox {
    /// A fresh state with the sandbox's library set and these limits.
    pub fn new(limits: Limits) -> Result<Self> {
        let libs = Libs::BASE | Libs::STRING | Libs::TABLE | Libs::MATH | Libs::UTF8 | Libs::COROUTINE;
        let lua = Lua::new(lua_limits(&limits), libs);
        let mut sb = Self { lua, limits, used: 0 };
        if let Some(t) = limits.time {
            let start = std::time::Instant::now();
            sb.set_time_limit(Some((Arc::new(move || start.elapsed()), t)));
        }
        sb.lua.exec(SETUP, "=setup").map_err(from_lua)?;
        Ok(sb)
    }

    /// The limits.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Limit each call to `limit.1` by `limit.0` (say, a thread's work clock in place of
    /// [`Limits::time`]'s wall clock), or lift the time limit with `None`.
    pub fn set_time_limit(&mut self, limit: Option<(Clock, Duration)>) {
        self.limits.time = limit.as_ref().map(|l| l.1);
        self.lua.set_time_limit(limit);
    }

    /// Change the instruction budget of the calls after this one (a host sharing one budget
    /// across several calls gives each what is left).
    pub fn set_instructions(&mut self, instructions: u64) {
        self.limits.instructions = instructions;
        self.lua.set_limits(lua_limits(&self.limits));
    }

    /// Instructions the last [`Self::run`], [`Self::load_module`] or [`Self::call`] used.
    pub fn instructions_used(&self) -> u64 {
        self.used
    }

    /// The sandbox's interrupt: keep it on any thread (a watchdog), and set it to stop the
    /// call running now. Calls keep stopping at once until it is reset.
    pub fn interrupt_handle(&self) -> Interrupt {
        self.lua.interrupt_handle()
    }

    /// What a script returned, as values. All of them share one crossing budget, as a host
    /// function's arguments do: many copies of one big string must not each be copied out
    /// under a budget of its own.
    fn values(&self, vals: &[remedy_lua::Value]) -> Result<Vec<Value>> {
        let mut budget = (MAX_CROSS_NODES, MAX_CROSS_BYTES);
        let mut out = Vec::with_capacity(vals.len().min(64));
        for v in vals {
            if budget.0 == 0 {
                return Err(Error::Value("too much data to pass between the script and FreeSpeak".into()));
            }
            let d = self.lua.to_data(*v, DataLimits { depth: MAX_DEPTH, nodes: budget.0, bytes: budget.1 }).map_err(from_lua)?;
            let v = checked_value(&d, budget.1).map_err(|m| Error::Value(m.into()))?;
            let (mut nodes, mut bytes) = (0, 0);
            count(&v, &mut nodes, &mut bytes);
            budget = (budget.0.saturating_sub(nodes), budget.1.saturating_sub(bytes));
            out.push(v);
        }
        Ok(out)
    }

    /// Run `source` (text only) and return what it returns.
    pub fn run(&mut self, source: &str, name: &str) -> Result<Vec<Value>> {
        let out = self.exec(source, name)?;
        self.values(&out)
    }

    /// Run `source` and keep what it returns as the global `name` (a
    /// widget's or bot's table of handlers, say).
    pub fn load_module(&mut self, name: &str, source: &str) -> Result<()> {
        let out = self.exec(source, name)?;
        let v = out.first().copied().unwrap_or(remedy_lua::Value::Nil);
        // Raw: a metatable the script put on the globals does not run here.
        let k = self.lua.create_string(name).map_err(from_lua)?;
        let g = self.lua.globals();
        self.lua.table_set(g, k, v).map_err(from_lua)
    }

    /// Run `source`, counting what it used as [`Self::call`] does.
    fn exec(&mut self, source: &str, name: &str) -> Result<Vec<remedy_lua::Value>> {
        let out = self.lua.exec(source, &format!("={name}"));
        self.used = self.limits.instructions.saturating_sub(self.lua.fuel_left());
        out.map_err(from_lua)
    }

    /// Call `module.field(args…)`, where `module` is a global table (see
    /// [`Self::load_module`]). `Ok(None)` when there is no such function. The lookups are
    /// raw: none of the script's metamethods runs outside the call's limits.
    pub fn call(&mut self, module: &str, field: &str, args: &[Value]) -> Result<Option<Vec<Value>>> {
        self.used = 0;
        check_size(args)?;
        let g = self.lua.globals();
        let k = self.lua.create_string(module).map_err(from_lua)?;
        let remedy_lua::Value::Table(m) = self.lua.table_get(g, k) else { return Ok(None) };
        let k = self.lua.create_string(field).map_err(from_lua)?;
        let f = self.lua.table_get(m, k);
        if !matches!(f, remedy_lua::Value::Func(_)) {
            return Ok(None);
        }
        let f = self.lua.root(f);
        let mut lua_args = Vec::with_capacity(args.len());
        let mut kept = Vec::with_capacity(args.len());
        for a in args {
            let v = self.lua.from_data(&to_data(a, 0)?).map_err(from_lua)?;
            kept.push(self.lua.root(v));
            lua_args.push(v);
        }
        let out = self.lua.call(f.value(), &lua_args);
        self.used = self.limits.instructions.saturating_sub(self.lua.fuel_left());
        let out = out.map_err(from_lua)?;
        drop(kept);
        self.values(&out).map(Some)
    }

    /// Make a Rust function callable from Lua as the global `name` (or
    /// `table.name` when `name` has one dot). It gets the arguments and
    /// returns results, or an error message the script sees as an error.
    /// A function that panics, or that a script reaches again while it runs, fails the call
    /// with an error instead.
    pub fn register(
        &mut self,
        name: &str,
        f: impl FnMut(&[Value]) -> std::result::Result<Vec<Value>, String> + Send + 'static,
    ) -> Result<()> {
        let f: Mutex<HostFn> = Mutex::new(Box::new(f));
        let func = move |lua: &mut Lua, args: &[remedy_lua::Value]| -> std::result::Result<Vec<remedy_lua::Value>, remedy_lua::Error> {
            let mut vals = Vec::with_capacity(args.len());
            let mut budget = (MAX_CROSS_NODES, MAX_CROSS_BYTES);
            for a in args {
                let d = lua.to_data(*a, DataLimits { depth: MAX_DEPTH, nodes: budget.0, bytes: budget.1 });
                let d = d.map_err(|e| {
                    let m = e.message();
                    remedy_lua::Error::runtime(if m.contains("too much") {
                        "too much data to pass between the script and FreeSpeak".to_owned()
                    } else {
                        m
                    })
                })?;
                let v = checked_value(&d, budget.1).map_err(remedy_lua::Error::runtime)?;
                let mut nodes = 0;
                let mut bytes = 0;
                count(&v, &mut nodes, &mut bytes);
                budget = (budget.0.saturating_sub(nodes), budget.1.saturating_sub(bytes));
                vals.push(v);
            }
            let out = {
                let Ok(mut f) = f.try_lock() else {
                    return Err(remedy_lua::Error::runtime("a host function called itself"));
                };
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&vals))) {
                    Ok(r) => r,
                    Err(_) => Err("a host function failed".into()),
                }
            };
            let out = out.and_then(|r| check_size(&r).map(|()| r).map_err(|e| e.to_string()));
            match out {
                Ok(results) => {
                    let mut lv = Vec::with_capacity(results.len());
                    for r in &results {
                        let d = to_data(r, 0).map_err(|e| remedy_lua::Error::runtime(e.to_string()))?;
                        lv.push(lua.from_data(&d)?);
                    }
                    Ok(lv)
                }
                Err(mut m) => {
                    if m.len() > 4096 {
                        let mut cut = 4096;
                        while !m.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        m.truncate(cut);
                    }
                    Err(remedy_lua::Error::runtime(m))
                }
            }
        };
        if name.matches('.').count() > 1 {
            return Err(Error::Value(format!("{name}: a host function's name has at most one dot")));
        }
        let (table, field) = match name.split_once('.') {
            Some((t, f)) => (Some(t), f),
            None => (None, name),
        };
        let func = self.lua.create_function(field, func).map_err(from_lua)?;
        let func = self.lua.root(func);
        let g = self.lua.globals();
        let target = match table {
            None => g,
            Some(t) => {
                let k = self.lua.create_string(t).map_err(from_lua)?;
                match self.lua.table_get(g, k) {
                    remedy_lua::Value::Table(t) => t,
                    _ => {
                        let t = self.lua.create_table().map_err(from_lua)?;
                        self.lua.table_set(g, k, remedy_lua::Value::Table(t)).map_err(from_lua)?;
                        t
                    }
                }
            }
        };
        let k = self.lua.create_string(field).map_err(from_lua)?;
        self.lua.table_set(target, k, func.value()).map_err(from_lua)
    }

    /// Bytes the script's state holds now.
    pub fn memory_used(&self) -> usize {
        self.lua.memory_used()
    }
}

/// Values and string bytes in `v`.
fn count(v: &Value, nodes: &mut usize, bytes: &mut usize) {
    *nodes += 1;
    match v {
        Value::Str(s) => *bytes += s.len(),
        Value::Table(pairs) => {
            for (k, v) in pairs {
                count(k, nodes, bytes);
                count(v, nodes, bytes);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sb() -> Sandbox {
        Sandbox::new(Limits::default()).unwrap()
    }

    #[test]
    fn runs_code_and_returns_values() {
        let mut s = sb();
        let out = s.run("return 1 + 2, 'hi', 2.5, true, nil", "t").unwrap();
        assert_eq!(out, vec![Value::Int(3), Value::str("hi"), Value::Num(2.5), Value::Bool(true), Value::Nil]);
        let t = s.run("return { name = 'x', list = {1, 2, 3} }", "t").unwrap();
        assert_eq!(t[0].get("name"), Some(&Value::str("x")));
    }

    #[test]
    fn the_sandbox_has_no_way_out() {
        let mut s = sb();
        for name in ["io", "os", "debug", "package", "require", "load", "loadfile", "dofile", "collectgarbage", "print"] {
            let out = s.run(&format!("return {name} == nil"), "t").unwrap();
            assert_eq!(out, vec![Value::Bool(true)], "{name} is reachable");
        }
        assert_eq!(s.run("return string.dump == nil", "t").unwrap(), vec![Value::Bool(true)]);
        // Safe parts are there.
        assert_eq!(s.run("return string.upper('a') .. math.floor(2.7) .. #table.pack(1,2)", "t").unwrap(), vec![Value::str("A22")]);
    }

    #[test]
    fn run_and_load_count_their_own_instructions() {
        let mut s = sb();
        s.load_module("m", "return { f = function() local x = 0 for i = 1, 5000 do x = x + i end return x end }").unwrap();
        let after_load = s.instructions_used();
        assert!(after_load > 0);
        s.call("m", "f", &[]).unwrap();
        assert!(s.instructions_used() > after_load);
        let after_call = s.instructions_used();
        s.run("return 1", "t").unwrap();
        assert!(s.instructions_used() < after_call, "run reported the call before it");
        assert!(matches!(s.register("a.b.c", |_| Ok(vec![])), Err(Error::Value(_))));
        assert!(s.register("a.b", |_| Ok(vec![])).is_ok());
    }

    #[test]
    fn bytecode_is_refused() {
        let mut s = sb();
        let fake = "\x1bLua\x54\x00 not really bytecode";
        assert!(matches!(s.run(fake, "t"), Err(Error::Syntax(_))));
    }

    #[test]
    fn a_runaway_loop_is_stopped_and_the_sandbox_lives_on() {
        let mut s = Sandbox::new(Limits { instructions: 200_000, ..Limits::default() }).unwrap();
        assert_eq!(s.run("while true do end", "t"), Err(Error::Limit(LimitKind::Instructions)));
        // Even a script that catches errors cannot keep going.
        assert_eq!(s.run("while true do pcall(function() while true do end end) end", "t"), Err(Error::Limit(LimitKind::Instructions)));
        assert_eq!(s.run("return 7", "t").unwrap(), vec![Value::Int(7)]);
    }

    #[test]
    fn a_memory_bomb_is_stopped() {
        let mut s = Sandbox::new(Limits { memory: 1 << 20, ..Limits::default() }).unwrap();
        let r = s.run("local t = {} for i = 1, 1e8 do t[i] = string.rep('x', 100) .. i end", "t");
        assert_eq!(r, Err(Error::Limit(LimitKind::Memory)));
        assert!(s.memory_used() <= 1 << 20);
        assert_eq!(s.run("return 'still here'", "t").unwrap(), vec![Value::str("still here")]);
    }

    #[test]
    fn host_functions_work_and_their_errors_are_script_errors() {
        let mut s = sb();
        s.register("host.add", |args| {
            let a = args.first().and_then(Value::as_i64).ok_or("need numbers")?;
            let b = args.get(1).and_then(Value::as_i64).ok_or("need numbers")?;
            Ok(vec![Value::Int(a + b)])
        })
        .unwrap();
        s.register("boom", |_| panic!("host bug")).unwrap();
        assert_eq!(s.run("return host.add(2, 3)", "t").unwrap(), vec![Value::Int(5)]);
        match s.run("return host.add('x')", "t") {
            Err(Error::Runtime(m)) => assert!(m.contains("need numbers"), "{m}"),
            other => panic!("{other:?}"),
        }
        // A script may catch it.
        assert_eq!(s.run("local ok, e = pcall(host.add) return ok", "t").unwrap(), vec![Value::Bool(false)]);
        // A panicking host function is contained.
        assert!(matches!(s.run("return boom()", "t"), Err(Error::Runtime(_))));
        assert_eq!(s.run("return host.add(1, 1)", "t").unwrap(), vec![Value::Int(2)]);
    }

    #[test]
    fn modules_keep_their_handlers() {
        let mut s = sb();
        s.load_module(
            "widget",
            "local n = 0\nreturn { click = function(by) n = n + by return n end, name = 'w' }",
        )
        .unwrap();
        assert_eq!(s.call("widget", "click", &[Value::Int(2)]).unwrap(), Some(vec![Value::Int(2)]));
        assert_eq!(s.call("widget", "click", &[Value::Int(3)]).unwrap(), Some(vec![Value::Int(5)]));
        assert_eq!(s.call("widget", "missing", &[]).unwrap(), None);
        assert_eq!(s.call("nothing", "click", &[]).unwrap(), None);
    }

    #[test]
    fn deep_or_huge_values_do_not_cross() {
        let mut s = sb();
        assert!(matches!(s.run("local t = {} local c = t for i = 1, 100 do c.x = {} c = c.x end return t", "t"), Err(Error::Value(_))));
        assert!(matches!(s.run("return function() end", "t"), Err(Error::Value(_))));
    }

    #[test]
    fn deep_recursion_is_an_error_not_a_crash() {
        let mut s = sb();
        assert!(s.run("local function f() return f() + 1 end return f()", "t").is_err());
        assert_eq!(s.run("return 1", "t").unwrap(), vec![Value::Int(1)]);
    }
}


/// The red team's attacks on the sandbox (November 2026). Each must end
/// quickly with an error, and the sandbox must stay usable.
#[cfg(test)]
mod red_team {
    use super::*;
    use std::time::{Duration, Instant};

    fn quick<T>(f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let out = f();
        assert!(start.elapsed() < Duration::from_secs(5), "took {:?}", start.elapsed());
        out
    }

    fn sb() -> Sandbox {
        Sandbox::new(Limits { instructions: 1_000_000, ..Limits::default() }).unwrap()
    }

    fn alive(s: &mut Sandbox) {
        assert_eq!(s.run("return 1 + 1", "t").unwrap(), vec![Value::Int(2)]);
    }

    #[test]
    fn finalizers_are_refused() {
        let mut s = sb();
        let r = quick(|| s.run("setmetatable({}, {__gc = function() while true do end end})", "t"));
        assert!(matches!(&r, Err(Error::Runtime(m)) if m.contains("__gc")), "{r:?}");
        alive(&mut s);
    }

    #[test]
    fn single_c_calls_cannot_run_forever() {
        let mut s = sb();
        assert_eq!(quick(|| s.run("return string.rep('', 1 << 62)", "t")).unwrap(), vec![Value::str("")]);
        assert_eq!(quick(|| s.run("table.move({}, 1, 1 << 50, 2)", "t")), Err(Error::Limit(LimitKind::Instructions)));
        let r = quick(|| s.run("return string.find(string.rep('a', 40), string.rep('a*', 40) .. 'b')", "t"));
        // RemedyLua charges the matcher's steps as fuel; a step cap may stop it first.
        let stopped = matches!(&r, Err(Error::Runtime(m)) if m.contains("pattern too complex"));
        assert!(stopped || r == Err(Error::Limit(LimitKind::Instructions)), "{r:?}");
        let len = "local t = setmetatable({}, {__len = function() return 1 << 50 end})\n";
        assert_eq!(quick(|| s.run(&format!("{len}table.insert(t, 1, 'x')"), "t")), Err(Error::Limit(LimitKind::Instructions)));
        assert_eq!(quick(|| s.run(&format!("{len}table.remove(t, 1)"), "t")), Err(Error::Limit(LimitKind::Instructions)));
        alive(&mut s);
    }

    #[test]
    fn ordinary_table_and_pattern_use_still_works() {
        let mut s = sb();
        let r = s
            .run(
                "local t = {1, 2, 3}\n\
                 table.insert(t, 4) table.insert(t, 1, 0) local x = table.remove(t, 2)\n\
                 table.move(t, 1, 2, 3)\n\
                 local trimmed = ('  hi there  '):match('^%s*(.-)%s*$')\n\
                 local n = 0 for w in ('a b c'):gmatch('%a') do n = n + 1 end\n\
                 return table.concat(t, ','), x, trimmed, n, string.rep('ab', 3, '-')",
                "t",
            )
            .unwrap();
        assert_eq!(r, vec![Value::str("0,2,0,2"), Value::Int(1), Value::str("hi there"), Value::Int(3), Value::str("ab-ab-ab")]);
    }

    #[test]
    fn handler_lookup_runs_no_script_code() {
        let mut s = sb();
        s.load_module("m", "return setmetatable({}, {__index = function() while true do end end})").unwrap();
        assert_eq!(quick(|| s.call("m", "on_reaction", &[])), Ok(None));
        s.load_module("m", "return setmetatable({}, {__index = function() error('x') end})").unwrap();
        assert_eq!(quick(|| s.call("m", "on_join", &[])), Ok(None));
        s.run("setmetatable(_G, {__newindex = function() while true do end end, __index = function() while true do end end})", "t").unwrap();
        quick(|| s.load_module("m2", "return {}")).unwrap();
        // Registering after a script broke its own globals sets them raw, quickly.
        quick(|| s.register("host.f", |_| Ok(vec![Value::Int(9)]))).unwrap();
        assert_eq!(quick(|| s.run("return rawget(rawget(_G, 'host'), 'f')()", "t")), Ok(vec![Value::Int(9)]));
        assert_eq!(quick(|| s.call("nope", "f", &[])), Ok(None));
    }

    #[test]
    fn arguments_reach_a_script_whose_memory_is_full() {
        let mut s = Sandbox::new(Limits { memory: 1 << 20, ..Limits::default() }).unwrap();
        s.load_module(
            "m",
            "return { on_message = function(text) return #text end }",
        )
        .unwrap();
        // The memory limit is not catchable: filling memory under pcall still stops the call.
        let fill = "keep = {} pcall(function() while true do keep[#keep + 1] = {} end end)";
        assert_eq!(quick(|| s.run(fill, "t")), Err(Error::Limit(LimitKind::Memory)));
        let big = Value::Str("x".repeat(32 << 10));
        // No abort: the call either runs or reports memory, and the host lives.
        let r = quick(|| s.call("m", "on_message", std::slice::from_ref(&big)));
        assert!(matches!(r, Ok(Some(_)) | Err(Error::Limit(LimitKind::Memory))), "{r:?}");
    }

    #[test]
    fn the_limit_cannot_be_caught() {
        let mut s = sb();
        let nested = "local function lvl(f) return function() while true do pcall(coroutine.wrap(f)) end end end\n\
                      local f = function() while true do end end\n\
                      for _ = 1, 4 do f = lvl(f) end\n\
                      while true do pcall(f) end";
        assert_eq!(quick(|| s.run(nested, "t")), Err(Error::Limit(LimitKind::Instructions)));
        let resumed = "while true do coroutine.resume(coroutine.create(function() while true do end end)) end";
        assert_eq!(quick(|| s.run(resumed, "t")), Err(Error::Limit(LimitKind::Instructions)));
        let handled = "while true do xpcall(function() while true do end end, function() return 'fine' end) end";
        assert_eq!(quick(|| s.run(handled, "t")), Err(Error::Limit(LimitKind::Instructions)));
        let once = "pcall(coroutine.wrap(function() while true do end end)) return 'done'";
        assert_eq!(quick(|| s.run(once, "t")), Err(Error::Limit(LimitKind::Instructions)));
        alive(&mut s);
    }

    #[test]
    fn shared_tables_cannot_blow_up_on_the_rust_side() {
        let mut s = sb();
        let shared = "local s = string.rep('x', 1 << 16) local t = {} for i = 1, 300 do t[i] = s end return t";
        assert!(matches!(quick(|| s.run(shared, "t")), Err(Error::Value(_))));
        let doubled = "local x = {} for _ = 1, 22 do x = {x, x} end return x";
        assert!(matches!(quick(|| s.run(doubled, "t")), Err(Error::Value(_))));
        s.register("host.take", |_| Ok(vec![])).unwrap();
        let r = quick(|| s.run("local x = {} for _ = 1, 22 do x = {x, x} end host.take(x)", "t"));
        assert!(matches!(&r, Err(Error::Runtime(m)) if m.contains("too much data")), "{r:?}");
        alive(&mut s);
    }

    /// Theme scripts (people's themes, November 2026) hand back element tables the host reads:
    /// reading them runs none of the script's metamethods, and a table that refers to itself
    /// does not hang or blow the host's stack.
    #[test]
    fn returned_tables_are_read_without_running_script_code() {
        let mut s = sb();
        let mt = "local loop = function() while true do end end
                  local t = setmetatable({ kind = 'text', 'hi' }, { __index = loop, __pairs = loop, __len = loop, __eq = loop })
                  return t";
        let r = quick(|| s.run(mt, "t")).unwrap();
        assert!(matches!(&r[0], Value::Table(p) if p.len() == 2), "{r:?}");
        let cyclic = "local t = { kind = 'column' } t[1] = t return t";
        assert!(matches!(quick(|| s.run(cyclic, "t")), Err(Error::Value(_))));
        alive(&mut s);
    }

    #[test]
    fn the_string_metatable_is_hidden() {
        let mut s = sb();
        assert_eq!(s.run("return getmetatable('')", "t").unwrap(), vec![Value::Bool(false)]);
        assert_eq!(s.run("return ('abc'):upper()", "t").unwrap(), vec![Value::str("ABC")]);
    }

    #[test]
    fn a_time_limit_stops_slow_work() {
        let mut s = Sandbox::new(Limits { instructions: u64::MAX / 4, time: Some(Duration::from_millis(50)), ..Limits::default() })
            .unwrap();
        assert_eq!(quick(|| s.run("while true do end", "t")), Err(Error::Limit(LimitKind::Time)));
        // The limit is per call: the next call gets the whole time again.
        assert_eq!(quick(|| s.run("while true do pcall(function() while true do end end) end", "t")), Err(Error::Limit(LimitKind::Time)));
        alive(&mut s);
    }

    #[test]
    fn time_spent_waiting_in_host_functions_counts() {
        // Little fuel per call: RemedyLua checks the deadline (and the interrupt) when a host
        // function returns, not only as fuel is spent.
        let mut s = Sandbox::new(Limits { instructions: u64::MAX / 4, time: Some(Duration::from_millis(100)), ..Limits::default() })
            .unwrap();
        s.register("host.wait", |_| {
            std::thread::sleep(Duration::from_millis(10));
            Ok(vec![])
        })
        .unwrap();
        let start = Instant::now();
        assert_eq!(s.run("while true do pcall(host.wait) end", "t"), Err(Error::Limit(LimitKind::Time)));
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
        // The next call has its own time.
        assert_eq!(s.run("for i = 1, 3 do host.wait() end return 1", "t"), Ok(vec![Value::Int(1)]));
    }

    #[test]
    fn a_watchdog_stops_a_script_waiting_in_host_functions() {
        let mut s = Sandbox::new(Limits { instructions: u64::MAX / 4, ..Limits::default() }).unwrap();
        s.register("host.wait", |_| {
            std::thread::sleep(Duration::from_millis(10));
            Ok(vec![])
        })
        .unwrap();
        let stop = s.interrupt_handle();
        let watchdog = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                stop.interrupt();
            })
        };
        let start = Instant::now();
        let r = s.run("while true do pcall(host.wait) end", "t");
        watchdog.join().unwrap();
        assert_eq!(r, Err(Error::Limit(LimitKind::Interrupted)));
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
        stop.reset();
        alive(&mut s);
    }

    #[test]
    fn a_watchdog_stops_a_stuck_script_from_another_thread() {
        let mut s = Sandbox::new(Limits { instructions: u64::MAX / 4, ..Limits::default() }).unwrap();
        s.register("host.ping", |_| Ok(vec![])).unwrap();
        let stop = s.interrupt_handle();
        let watchdog = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                stop.interrupt();
            })
        };
        // Neither pcall nor a host function in the loop keeps it going.
        let r = quick(|| s.run("while true do pcall(host.ping) end", "t"));
        watchdog.join().unwrap();
        assert_eq!(r, Err(Error::Limit(LimitKind::Interrupted)));
        // Until the watchdog lets go, every call stops at once.
        assert_eq!(s.run("return 1", "t"), Err(Error::Limit(LimitKind::Interrupted)));
        stop.reset();
        alive(&mut s);
    }

    #[test]
    fn host_results_stay_inside_the_crossing_bounds() {
        let mut s = sb();
        s.register("host.f", |_| Ok(vec![])).unwrap();
        s.register("host.huge", |_| Ok(vec![Value::Str("x".repeat(9 << 20))])).unwrap();
        let r = quick(|| s.run("return host.huge()", "t"));
        assert!(matches!(&r, Err(Error::Runtime(m)) if m.contains("too much data")), "{r:?}");
        alive(&mut s);
    }

    /// Many copies of one string returned at once count as many: what crosses out of a script
    /// in one return is bounded as a whole, not value by value.
    #[test]
    fn many_copies_of_one_string_cannot_cross_out_whole() {
        let mut s = sb();
        let many = "local s = string.rep('x', 512 * 1024) local t = {} for i = 1, 64 do t[i] = s end return table.unpack(t)";
        let r = quick(|| s.run(many, "t"));
        assert!(r.is_err(), "64 copies of half a megabyte went out whole");
        assert_eq!(s.run("return 'a', 'b', 'c'", "t").unwrap().len(), 3, "a few small values still cross");
        alive(&mut s);
    }

    /// Invalid bytes become U+FFFD on the way out, three bytes each: the size is checked after
    /// that, and keys that would become the same are refused rather than merged.
    #[test]
    fn invalid_text_cannot_grow_or_merge_on_the_way_out() {
        let mut s = Sandbox::new(Limits { memory: 32 << 20, instructions: 10_000_000, ..Limits::default() }).unwrap();
        let big = "return string.rep('\\xff', 3 << 20)";
        assert!(matches!(quick(|| s.run(big, "t")), Err(Error::Value(m)) if m.contains("too much")));
        s.register("host.take", |_| Ok(vec![])).unwrap();
        let r = quick(|| s.run("host.take(string.rep('\\xff', 3 << 20))", "t"));
        assert!(matches!(&r, Err(Error::Runtime(m)) if m.contains("too much data")), "{r:?}");
        let twins = "return { ['\\xff'] = 1, ['\\xfe'] = 2 }";
        assert!(matches!(quick(|| s.run(twins, "t")), Err(Error::Value(m)) if m.contains("keys")));
        let r = s.run("host.take({ ['a\\xff'] = 1, ['a\\xfe'] = 2 })", "t");
        assert!(matches!(&r, Err(Error::Runtime(m)) if m.contains("keys")), "{r:?}");
        // Text that was valid, or invalid without a twin, still crosses.
        assert_eq!(s.run("return { ['\\xff'] = 1, x = 'é' }", "t").unwrap()[0].get("x"), Some(&Value::str("é")));
        alive(&mut s);
    }

    #[test]
    fn a_host_can_share_one_instruction_budget_across_calls() {
        let mut s = sb();
        s.load_module("m", "return { burn = function() local n = 0 for i = 1, 1000 do n = n + i end end }").unwrap();
        s.call("m", "burn", &[]).unwrap();
        let used = s.instructions_used();
        assert!(used > 1000 && used < 1_000_000, "{used}");
        assert_eq!(s.call("m", "missing", &[]).unwrap(), None);
        assert_eq!(s.instructions_used(), 0, "no script code ran");
        s.set_instructions(used / 2);
        assert_eq!(s.call("m", "burn", &[]), Err(Error::Limit(LimitKind::Instructions)));
        s.set_instructions(1_000_000);
        alive(&mut s);
    }

    #[test]
    fn the_sandbox_moves_between_threads() {
        fn send<T: Send>(_: &T) {}
        let s = sb();
        send(&s);
        let mut s = std::thread::spawn(move || s).join().unwrap();
        alive(&mut s);
    }
}
