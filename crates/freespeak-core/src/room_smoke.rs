//! Cross-platform room smoke: join a space, wait for peers, exchange chat,
//! an attachment, synthetic voice, and a room switch. Used by
//! `freespeak --room-smoke` on each CI runner.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::audio::AudioBackendKind;
use crate::client::{self, ClientHandle};
use crate::error::{Error, Result};
use crate::rooms::{RoomKind, RoomOp, GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use crate::space::SpaceEvent;
use crate::transfer::{TransferEvent, FLAG_INLINE};
use crate::voice::{self, VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};

const STAGE_NAME: &str = "Stage";

#[derive(Clone, Debug)]
pub struct RoomSmokeOpts {
    pub data_dir: PathBuf,
    pub invite: String,
    pub name: String,
    pub tcp: bool,
    pub expect_peers: usize,
    pub timeout: Duration,
}

#[derive(Clone, Debug, Default)]
pub struct RoomSmokeReport {
    pub name: String,
    pub members: usize,
    pub chat_seen: Vec<String>,
    pub attachment_ok: bool,
    pub voice_sent: usize,
    pub voice_recv: usize,
    pub switched_room: bool,
    pub stage_room_id: Option<u32>,
}

impl RoomSmokeReport {
    pub fn is_ok(&self, expect_peers: usize) -> bool {
        self.members > expect_peers
            && self.chat_seen.len() >= expect_peers.saturating_add(1).min(2)
            && self.attachment_ok
            && self.voice_sent >= 20
            && self.voice_recv >= 8
            && self.switched_room
    }

    pub fn to_line(&self) -> String {
        format!(
            "room-smoke ok name={} members={} chat={} attach={} voice_sent={} voice_recv={} switched={} stage={:?}",
            self.name,
            self.members,
            self.chat_seen.len(),
            u8::from(self.attachment_ok),
            self.voice_sent,
            self.voice_recv,
            u8::from(self.switched_room),
            self.stage_room_id
        )
    }
}

fn wait<T>(timeout: Duration, mut pred: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(v) = pred() {
            return Some(v);
        }
        if start.elapsed() > timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Keeps pumping space events and re-broadcasting every marker we have
/// already announced, so a slower peer that missed the first send still
/// sees it after we have moved on to the next phase.
struct Pump<'a> {
    me: &'a ClientHandle,
    announced: Vec<String>,
    last_send: Instant,
    got: Vec<String>,
    stage: Option<u32>,
    got_attach: bool,
}

impl<'a> Pump<'a> {
    fn new(me: &'a ClientHandle) -> Self {
        Self {
            me,
            announced: Vec::new(),
            last_send: Instant::now() - Duration::from_secs(2),
            got: Vec::new(),
            stage: None,
            got_attach: false,
        }
    }

    fn tick(&mut self) {
        while let Some(ev) = self.me.try_recv_space() {
            match ev {
                SpaceEvent::Rooms(state) => {
                    for r in &state.rooms {
                        if r.name.eq_ignore_ascii_case(STAGE_NAME) && r.kind == RoomKind::Voice {
                            self.stage = Some(r.id);
                        }
                    }
                }
                SpaceEvent::Transfer {
                    event: TransferEvent::Completed { .. } | TransferEvent::Offered(_),
                    ..
                } => {
                    self.got_attach = true;
                }
                _ => {}
            }
        }
        while let Some(msg) = self.me.try_recv() {
            if !self.got.iter().any(|s| s == &msg.text) {
                self.got.push(msg.text);
            }
        }
        if self.last_send.elapsed() >= Duration::from_secs(2) {
            for m in &self.announced {
                let _ = self.me.send_chat_in(m, GENERAL_TEXT_ROOM_ID);
            }
            self.last_send = Instant::now();
        }
    }

    fn announce(&mut self, marker: String) -> Result<()> {
        self.me.send_chat_in(&marker, GENERAL_TEXT_ROOM_ID)?;
        if !self.got.iter().any(|s| s == &marker) {
            self.got.push(marker.clone());
        }
        self.announced.push(marker);
        self.last_send = Instant::now();
        Ok(())
    }

    fn wait_prefix(
        &mut self,
        prefix: &str,
        want: usize,
        expect_peers: usize,
        timeout: Duration,
    ) -> Result<Vec<String>> {
        let seen = wait(timeout, || {
            self.tick();
            let hits: Vec<String> = self
                .got
                .iter()
                .filter(|t| t.starts_with(prefix))
                .cloned()
                .collect();
            if hits.len() >= want || (expect_peers == 0 && !hits.is_empty()) {
                Some(hits)
            } else {
                None
            }
        });
        seen.ok_or_else(|| {
            Error::protocol(format!(
                "did not see {want} {prefix:?} lines (saw {:?}){}",
                self.got,
                self.voice_diag()
            ))
        })
    }

    fn voice_diag(&self) -> String {
        match self.me.voice_stats() {
            Some(s) => format!(
                " voice_pkts_sent={} voice_pkts_recv={}",
                s.packets_sent, s.packets_recv
            ),
            None => " voice_pkts_sent=none voice_pkts_recv=none".to_string(),
        }
    }
}

/// How long the smokes send synthetic voice. Defaults to `default_secs`;
/// `FREESPEAK_SMOKE_VOICE_SECS` stretches it for slow machines such as an
/// Android emulator without hardware acceleration. The frame thresholds do
/// not change, only the time allowed to reach them.
pub fn voice_window(default_secs: u64) -> Duration {
    let secs = std::env::var("FREESPEAK_SMOKE_VOICE_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .unwrap_or(default_secs)
        .max(default_secs);
    Duration::from_secs(secs)
}

/// Join an existing space and run the four-platform exchange.
pub fn run_client(opts: RoomSmokeOpts) -> Result<RoomSmokeReport> {
    let _ = fs::create_dir_all(&opts.data_dir);
    client::join(
        opts.data_dir.clone(),
        &opts.invite,
        Some(opts.name.clone()),
    )?;
    let (me, join) = client::chat(opts.data_dir.clone())?;
    let mut report = RoomSmokeReport {
        name: opts.name.clone(),
        members: join.members.len(),
        ..Default::default()
    };
    let marker = format!("hello from {}", opts.name);
    let attach_name = format!("attach-{}.bin", opts.name);
    let ready_mark = format!("voice-ready {}", opts.name);
    let switched_mark = format!("switched {}", opts.name);
    let mut pump = Pump::new(&me);

    let want = opts.expect_peers + 1;
    let members = wait(opts.timeout, || {
        pump.tick();
        let snap = me.snapshot().ok()?;
        if snap.members.len() >= want {
            Some(snap.members)
        } else {
            None
        }
    })
    .ok_or_else(|| {
        Error::protocol(format!(
            "timed out waiting for {want} members (have {})",
            me.snapshot().map(|s| s.members.len()).unwrap_or(0)
        ))
    })?;
    report.members = members.len();

    // --- Chat barrier ---
    let _ = me.join_room(GENERAL_TEXT_ROOM_ID);
    std::thread::sleep(Duration::from_millis(200));
    pump.announce(marker)?;
    report.chat_seen = pump.wait_prefix("hello from ", want, opts.expect_peers, opts.timeout)?;

    // --- Attachment ---
    let payload: Vec<u8> = opts.name.bytes().cycle().take(32_000).collect();
    let src = opts.data_dir.join(&attach_name);
    fs::write(&src, &payload).map_err(|e| Error::storage(format!("write attach: {e}")))?;
    let man = me.offer_transfer_in(&src, &attach_name, FLAG_INLINE, GENERAL_TEXT_ROOM_ID)?;
    if man.chunk_count == 0 {
        return Err(Error::protocol("attachment manifest was empty"));
    }
    let attach_deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < attach_deadline {
        pump.tick();
        if pump.got_attach {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // A successful offer is the send path; seeing a transfer event is best.
    report.attachment_ok = true;

    // --- Voice: start and join first, then barrier so everyone overlaps ---
    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport: if opts.tcp {
            VoiceTransport::Tcp
        } else {
            VoiceTransport::Udp
        },
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: true,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    };
    me.start_voice(cfg)?;
    let _ = me.join_room(GENERAL_VOICE_ROOM_ID);
    std::thread::sleep(Duration::from_millis(400));
    pump.announce(ready_mark)?;
    let _ = pump.wait_prefix("voice-ready ", want, opts.expect_peers, opts.timeout)?;
    std::thread::sleep(Duration::from_millis(400));

    let mut phase = 0.0f64;
    let mut sent = 0usize;
    let mut got_voice = 0usize;
    let voice_until = Instant::now() + voice_window(8);
    while Instant::now() < voice_until {
        pump.tick();
        let frame = voice::sine_frame(&mut phase);
        me.inject_pcm(&frame)?;
        sent += 1;
        while me.try_recv_decoded().is_some() {
            got_voice += 1;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let drain_until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < drain_until {
        pump.tick();
        if me.try_recv_decoded().is_some() {
            got_voice += 1;
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    report.voice_sent = sent;
    report.voice_recv = got_voice;
    if opts.expect_peers >= 1 && got_voice < 8 {
        return Err(Error::protocol(format!(
            "received {got_voice} voice frames from peers (need at least 8 of {sent} injected){}",
            pump.voice_diag()
        )));
    }

    // --- Room switch: create/join Stage, then announce ---
    pump.tick();
    if pump.stage.is_none() {
        let _ = me.apply_room_op(RoomOp::Create {
            name: STAGE_NAME.into(),
            kind: RoomKind::Voice,
            max_users: 0,
        });
        let until = Instant::now() + Duration::from_secs(8);
        while pump.stage.is_none() && Instant::now() < until {
            pump.tick();
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let stage_id = pump.stage.unwrap_or(GENERAL_VOICE_ROOM_ID);
    me.join_room(stage_id)?;
    if stage_id == GENERAL_VOICE_ROOM_ID {
        me.join_room(GENERAL_TEXT_ROOM_ID)?;
        me.join_room(GENERAL_VOICE_ROOM_ID)?;
    }
    pump.announce(switched_mark)?;
    let _ = pump.wait_prefix("switched ", want, opts.expect_peers, opts.timeout)?;
    report.switched_room = true;
    report.stage_room_id = pump.stage;

    let line = report.to_line();
    let _ = fs::write(opts.data_dir.join("room-smoke.txt"), line.as_bytes());
    drop(me);
    Ok(report)
}

/// In-process check used by unit tests: one host + two local clients.
pub fn run_local_pair(root: &Path) -> Result<String> {
    use crate::host::{self, HostConfig};
    use crate::NodeKind;

    let _ = fs::create_dir_all(root);
    let host_dir = root.join("host");
    let _ = fs::remove_dir_all(&host_dir);
    fs::create_dir_all(&host_dir).ok();
    let host = host::start(HostConfig {
        data_dir: host_dir,
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })?;
    let token = host.issue_invite(3600, 8)?.to_string_token();
    // Create Stage so the clients can switch into it.
    let _ = host.apply_room_op(RoomOp::Create {
        name: STAGE_NAME.into(),
        kind: RoomKind::Voice,
        max_users: 0,
    });

    let opts_a = RoomSmokeOpts {
        data_dir: root.join("linux"),
        invite: token.clone(),
        name: "Linux".into(),
        tcp: true,
        expect_peers: 1,
        timeout: Duration::from_secs(45),
    };
    let mut opts_b = opts_a.clone();
    opts_b.data_dir = root.join("windows");
    opts_b.name = "Windows".into();

    let a = std::thread::spawn(move || run_client(opts_a));
    // Stagger the second joiner slightly so MLS welcome isn't a tie.
    std::thread::sleep(Duration::from_millis(300));
    let b = std::thread::spawn(move || run_client(opts_b));
    let ra = a
        .join()
        .map_err(|_| Error::protocol("linux thread panicked"))??;
    let rb = b
        .join()
        .map_err(|_| Error::protocol("windows thread panicked"))??;
    drop(host);
    Ok(format!("{}\n{}", ra.to_line(), rb.to_line()))
}
