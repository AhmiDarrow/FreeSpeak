//! The GIPHY tab's state and work, without any drawing: search and trending pages,
//! thumbnails fetched by four worker threads, and the download of a picked GIF. Every
//! request runs on a worker thread; what finishes comes back to the UI thread through
//! [`App::completion`] (which wakes the window), and the views follow the signals here.
//!
//! Nothing here contacts GIPHY unless [`freespeak_core::giphy::route`] said yes: search
//! on, a route chosen, the host allows it, and a key saved. A result that arrives after
//! the person started another search, or closed the picker, is dropped.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use freespeak_core::giphy::{self, GiphyGif, Query, Route, Unavailable};
use remedy_ui::paint::Image;
use remedy_ui::reactive::Signal;
use remedy_ui::App;

use crate::lang::t;

/// Thumbnails download on this many threads at once.
pub const THUMB_WORKERS: usize = 4;

/// Plain words for why search cannot run.
pub fn unavailable_text(why: Unavailable) -> &'static str {
    match why {
        Unavailable::Off => t("Online GIF search is off. Turn it on in Settings > Chat, under Privacy."),
        Unavailable::HostForbids => t("The host of this hub does not allow online GIF search."),
        Unavailable::NoRoute => t("Choose how search connects (Direct or My proxy) in Settings > Chat."),
        Unavailable::HostRoute => t("Searching through the host is not available yet. Choose Direct or My proxy in Settings > Chat."),
        Unavailable::CustomProvider => t("Only GIPHY is built in. Turn online search off and on again in Settings > Chat to use it."),
        Unavailable::NoProxy => t("Set a proxy in Settings > Chat, or choose Direct."),
        Unavailable::NoKey => t("Add your own GIPHY API key in Settings > Chat to search."),
    }
}

/// A thumbnail's pixels as a worker decoded them: premultiplied RGBA8.
struct Raw {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// Straight-alpha RGBA8 into the premultiplied form the painter draws.
pub fn premultiply(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for p in rgba.as_chunks::<4>().0 {
        let a = u32::from(p[3]);
        let mul = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
        out.extend([mul(p[0]), mul(p[1]), mul(p[2]), p[3]]);
    }
    out
}

/// Where one result's thumbnail stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Thumb {
    Loading,
    Ready(Image),
    Failed,
}

/// One result in the grid. `key` is stable for the life of one search.
#[derive(Clone, Debug)]
pub struct Item {
    pub key: (u64, usize),
    pub gif: GiphyGif,
    pub thumb: Signal<Thumb>,
}

struct State {
    items: Signal<Vec<Item>>,
    shown: Signal<Option<Query>>,
    next_offset: Signal<Option<u32>>,
    loading: Signal<bool>,
    sending: Signal<bool>,
    error: Signal<Option<String>>,
    /// Which search the results belong to; work for an older one is dropped.
    gen: Cell<u64>,
    gen_shared: Arc<AtomicU64>,
    /// A download to send counts only while this matches: closing the picker cancels it,
    /// so a GIF is never sent after the person moved on.
    send_gen: Cell<u64>,
    send_shared: Arc<AtomicU64>,
}

/// The GIPHY tab's state. Cheap to clone; make it where the picker is built.
#[derive(Clone)]
pub struct Panel {
    s: Rc<State>,
}

impl Default for Panel {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel {
    pub fn new() -> Panel {
        Panel {
            s: Rc::new(State {
                items: Signal::new(Vec::new()),
                shown: Signal::new(None),
                next_offset: Signal::new(None),
                loading: Signal::new(false),
                sending: Signal::new(false),
                error: Signal::new(None),
                gen: Cell::new(0),
                gen_shared: Arc::new(AtomicU64::new(0)),
                send_gen: Cell::new(0),
                send_shared: Arc::new(AtomicU64::new(0)),
            }),
        }
    }

    /// The results now showing.
    pub fn items(&self) -> Signal<Vec<Item>> {
        self.s.items
    }

    /// What the results are for (a search, or trending); `None` before the first one.
    pub fn shown(&self) -> Signal<Option<Query>> {
        self.s.shown
    }

    /// Where the next page starts, when there is one.
    pub fn next_offset(&self) -> Signal<Option<u32>> {
        self.s.next_offset
    }

    /// A page is on its way.
    pub fn loading(&self) -> Signal<bool> {
        self.s.loading
    }

    /// A picked GIF is downloading to be sent.
    pub fn sending(&self) -> Signal<bool> {
        self.s.sending
    }

    /// Why the last request failed, in the person's language.
    pub fn error(&self) -> Signal<Option<String>> {
        self.s.error
    }

    /// True before anything was asked for and while nothing failed: the tab should open on
    /// what is trending.
    pub fn wants_trending(&self) -> bool {
        let s = &self.s;
        s.shown.get_untracked().ok().flatten().is_none()
            && !s.loading.get_untracked().unwrap_or(false)
            && s.error.get_untracked().ok().flatten().is_none()
    }

    /// Drop a GIF still downloading to be sent.
    pub fn cancel_send(&self) {
        let s = &self.s;
        let n = s.send_gen.get() + 1;
        s.send_gen.set(n);
        s.send_shared.store(n, Ordering::SeqCst);
        let _ = s.sending.try_set(false);
    }

    /// Forget results and stop listening to work still in flight.
    pub fn reset(&self) {
        let s = &self.s;
        let n = s.gen.get() + 1;
        s.gen.set(n);
        s.gen_shared.store(n, Ordering::SeqCst);
        // The pixels go now; the small signals stay with the runtime.
        for it in s.items.get_untracked().unwrap_or_default() {
            let _ = it.thumb.try_set(Thumb::Loading);
        }
        let _ = s.items.try_set(Vec::new());
        let _ = s.shown.try_set(None);
        let _ = s.next_offset.try_set(None);
        let _ = s.loading.try_set(false);
        let _ = s.error.try_set(None);
    }

    /// The picker closed: nothing in flight matters any more.
    pub fn close(&self) {
        self.reset();
        self.cancel_send();
    }

    /// Asks for a page. `offset` 0 starts the results over; a later offset of the same
    /// `query` adds to them.
    pub fn search(&self, app: &App, route: Route, key: String, query: Query, rating: String, offset: u32) {
        let s = &self.s;
        let append = offset > 0 && s.shown.get_untracked().ok().flatten().as_ref() == Some(&query);
        if !append {
            self.reset();
        }
        let _ = s.shown.try_set(Some(query.clone()));
        let _ = s.loading.try_set(true);
        let _ = s.error.try_set(None);
        let gen = s.gen.get();
        let (me, app2, route2) = (self.clone(), app.clone(), route.clone());
        let done = app.completion(move |result: Result<giphy::Page, String>| me.page_arrived(&app2, &route2, gen, append, result));
        std::thread::spawn(move || {
            let result = giphy::fetch_page(&route, &key, &query, &rating, offset).map_err(|e| crate::lang::error(&e));
            done.complete(result);
        });
    }

    fn page_arrived(&self, app: &App, route: &Route, gen: u64, append: bool, result: Result<giphy::Page, String>) {
        let s = &self.s;
        if gen != s.gen.get() {
            return;
        }
        let _ = s.loading.try_set(false);
        match result {
            Ok(page) => {
                let from = if append { s.items.get_untracked().map_or(0, |v| v.len()) } else { 0 };
                let fresh: Vec<Item> = page
                    .gifs
                    .into_iter()
                    .enumerate()
                    .map(|(i, gif)| Item { key: (gen, from + i), gif, thumb: Signal::new(Thumb::Loading) })
                    .collect();
                let _ = s.items.try_update(|v| {
                    if !append {
                        v.clear();
                    }
                    v.extend(fresh.iter().cloned());
                });
                let _ = s.next_offset.try_set(page.next_offset);
                self.fetch_thumbs(app, route, gen, &fresh);
            }
            Err(e) => {
                let _ = s.error.try_set(Some(e));
            }
        }
    }

    /// Thumbnails download on [`THUMB_WORKERS`] threads; each lands as it finishes.
    fn fetch_thumbs(&self, app: &App, route: &Route, gen: u64, items: &[Item]) {
        let mut jobs = VecDeque::new();
        for it in items {
            let (me, thumb) = (self.clone(), it.thumb);
            let done = app.completion(move |raw: Option<Raw>| {
                if gen != me.s.gen.get() {
                    return;
                }
                let _ = thumb.try_set(match raw {
                    Some(r) => Thumb::Ready(Image::new(r.width, r.height, r.pixels.into())),
                    None => Thumb::Failed,
                });
            });
            jobs.push_back((it.gif.thumb_url.clone(), done));
        }
        let workers = THUMB_WORKERS.min(jobs.len());
        let queue = Arc::new(Mutex::new(jobs));
        for _ in 0..workers {
            let (queue, route, shared) = (queue.clone(), route.clone(), self.s.gen_shared.clone());
            std::thread::spawn(move || loop {
                let job = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop_front();
                let Some((url, done)) = job else { break };
                // A newer search has begun: the rest of this one is not wanted.
                if shared.load(Ordering::SeqCst) != gen {
                    continue;
                }
                let raw = giphy::fetch_thumb(&route, &url)
                    .ok()
                    .and_then(|b| freespeak_core::media::decode_still(&b, 128).ok())
                    .map(|f| Raw { width: f.width, height: f.height, pixels: premultiply(&f.rgba) });
                done.complete(raw);
            });
        }
    }

    /// Downloads `gif` to send it; `then` gets its file name and bytes on the UI thread.
    /// A failure shows in [`Panel::error`].
    pub fn send(&self, app: &App, route: Route, gif: GiphyGif, then: impl FnOnce(String, Vec<u8>) + 'static) {
        let s = &self.s;
        self.cancel_send();
        let _ = s.sending.try_set(true);
        let _ = s.error.try_set(None);
        let gen = s.send_gen.get();
        let me = self.clone();
        let done = app.completion(move |result: Result<(String, Vec<u8>), String>| {
            if gen != me.s.send_gen.get() {
                return;
            }
            let _ = me.s.sending.try_set(false);
            match result {
                Ok((name, bytes)) => then(name, bytes),
                Err(e) => {
                    let _ = me.s.error.try_set(Some(e));
                }
            }
        });
        let shared = s.send_shared.clone();
        std::thread::spawn(move || {
            if shared.load(Ordering::SeqCst) != gen {
                return;
            }
            let result = giphy::fetch_for_send(&route, &gif).map(|bytes| (gif.file_name(), bytes)).map_err(|e| crate::lang::error(&e));
            done.complete(result);
        });
    }

    /// Results made here, for the picture tour and the tests: no network at all. Returns
    /// the search words they stand for.
    pub fn show_sample(&self) -> String {
        self.reset();
        let s = &self.s;
        let gen = s.gen.get();
        let words = "cats".to_owned();
        let _ = s.shown.try_set(Some(Query::Search(words.clone())));
        let shades = [
            [231u8, 111, 81],
            [42, 157, 143],
            [233, 196, 106],
            [38, 70, 83],
            [244, 162, 97],
            [138, 177, 125],
            [94, 84, 142],
            [224, 122, 95],
        ];
        let mut items = Vec::new();
        for (i, c) in shades.iter().enumerate() {
            let (w, h) = (100usize, 56 + (i % 3) * 22);
            let mut rgba = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                for x in 0..w {
                    let k = if (x / 10 + y / 10) % 2 == 0 { 1.0 } else { 0.82 };
                    rgba.extend([(f32::from(c[0]) * k) as u8, (f32::from(c[1]) * k) as u8, (f32::from(c[2]) * k) as u8, 255]);
                }
            }
            items.push(Item {
                key: (gen, i),
                gif: GiphyGif { id: format!("Sample{i}"), title: format!("Sample result {}", i + 1), thumb_url: String::new(), renditions: Vec::new() },
                thumb: Signal::new(Thumb::Ready(Image::new(w as u32, h as u32, premultiply(&rgba).into()))),
            });
        }
        let _ = s.items.try_set(items);
        let _ = s.next_offset.try_set(Some(shades.len() as u32));
        words
    }
}
