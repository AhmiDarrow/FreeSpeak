# Windows work for a local session

Work that has to happen on Ahmi's Windows PC (DESKTOP-4J5DF41). The cloud
session can't reach that machine, so these wait for a local session there.
Nothing here blocks the cloud work; this list is kept current as it goes.

**Never change the PC's own display settings** (resolution, scaling, DPI, high
contrast or any other Windows display or accessibility setting), not even for a
test and not even to put them back afterwards. Check larger scaling inside
FreeSpeak instead: Settings > Appearance > Interface size, or
`FREESPEAK_TOUR_ZOOM=150` (or `200`) for the picture tour, with
`FREESPEAK_TOUR_SIZE` for the window size.

**The self-hosted runners are off (2026-11-27).** Ahmi asked for checks to run on this PC
directly, with GitHub for hosting only, and for the runners to be locked down: their jobs
ran as Ahmi's own account, so they could reach Ahmi's files and the Rust toolchain in
`C:\Program Files`. The Windows runner's logon entry is removed (restore steps in
`C:\actions-runner\freespeak\RE-ENABLE.txt`), `FREESPEAK_WINDOWS_RUNNER` is `false`, and
both WSL runner services are disabled. Workflows started by a push now wait with no runner;
that is expected. Build, test and package by hand on this PC (the workflow files list the
commands). Sections 1 to 3 and 5 to 6 below describe the runner as it was.

Branches from that time: FreeSpeak `claude/project-thread-9tj2al` (PR #55), RemedyUI
`claude/project-thread-9tj2al` (PR #160); both are merged and the branches are gone.

## 1. Windows runner (done; turned off 2026-11-27)

- **Where:** the PC itself.
- **Do:** start the self-hosted runner service on DESKTOP-4J5DF41 (it shows
  offline on GitHub). If it was removed, re-register it with
  `pack/install-windows-runner.ps1`, which also sets the repo variable
  `FREESPEAK_WINDOWS_RUNNER=true`.
- **Confirm:** the runner shows Idle under Settings > Actions > Runners, and a
  manual run of `Windows runner probe` (windows-runner-probe.yml) finishes green.
- **Done 2026-11-26 (local session):** the runner was still registered but
  nothing started it after the reboot on Nov 17. It now starts at logon with no
  window (a per-user Run entry, "FreeSpeak Windows runner":
  `conhost.exe --headless C:\actions-runner\freespeak\run.cmd`), runs as
  Administrator, and is online. `FREESPEAK_WINDOWS_RUNNER=true` is set. Probe
  run 45776836866 is green. The runner's `.env` sets `CARGO_BUILD_JOBS=6`:
  with 20 parallel rustc and the WSL runners building the Linux leg on the
  same PC, the first Windows build ran out of memory.

## 2. RemedyUI clone on the Windows runner (done)

- **Where:** branch `claude/project-thread-9tj2al`, `.github/actions/remedyui/action.yml`.
- **Do:** the action now clones RemedyUI with the runner's own git
  credentials, then `gh auth git-credential`, then SSH. The Linux runner uses a
  read-only deploy key. Give the Windows runner's service account the same kind
  of access (a deploy key in its `~/.ssh`, or a signed-in `gh`). No token is
  set in the workflow.
- **Confirm:** the `RemedyUI beside FreeSpeak` step passes in the Windows leg of
  CI (ci.yml) on PR #55.
- **Done 2026-11-26 (local session):** nothing to add. The runner runs as
  Administrator, whose saved git sign-in already reads RemedyUI, so the first
  branch of the action works; the step passed in run 45776858255. A read-only
  deploy key is only needed if the runner ever moves to a service account.

## 3. CI's Windows leg on PR #55

- **Where:** PR #55, ci.yml, matrix entry `windows` (only added when
  `FREESPEAK_WINDOWS_RUNNER=true`).
- **Do:** once 1 and 2 are done, re-run CI on the PR head. Fix anything that
  fails only on Windows (path separators, CRLF in snapshot or fixture files,
  font fallback, DPI scaling in theme screenshots).
- **Confirm:** the Windows job is green on the latest commit of
  `claude/project-thread-9tj2al`.
- **Status 2026-11-26 (local session):** the Windows leg runs and builds. No
  Windows-only failure found so far. On 017abffe it failed the same three
  tests as Linux (the language template, "Mailbox" in es, theme API parity).
  On ba562068 Linux failed `every_screen_passes_the_audit_wide_and_narrow` and
  `every_theme_conforms`; both passed on Windows. Windows failed
  `a_space_hosted_here_keeps_its_rooms_when_it_is_opened_again` once, while
  the local session was running theme tours that hosted spaces on the same PC;
  it passes 4 of 4 on Windows with nothing else running. Not green yet: the
  Linux failures are open.
- **Cloud session, 2026-11-26:** both Linux failures are fixed on the branch.
  `every_theme_conforms` asked for a Share button where the runner has no
  display, so sharing is off by design; the check now asks for Share only where
  this machine can share. The audit panic was a codec lookup finishing after
  Settings closed. The hosted-space test now prints the reason if it fails again.

## 4. Themes on a real Windows desktop

- **Where:** same branch.
- **Do:** run FreeSpeak on Windows and switch through each finished theme
  (Traditional and the twelve built-in themes; the list is `FINISHED` in
  `crates/freespeak-ui/src/themes/mod.rs`). Check at FreeSpeak's own
  Interface size of 100%, 150% and 200% (`FREESPEAK_TOUR_ZOOM` for the tour;
  never the PC's display settings). Compare against
  `docs/design/themes/<id>.jpg`.
- **Confirm:** each theme reads like its picture, nothing is clipped at 150%
  or 200% Interface size, and the theme switch works from every theme.
- **Partly done 2026-11-26 (local session), at ba562068, 100% scaling only:**
  the app builds and the live tour (`freespeak gui --shot-tour`, a real window
  on the GPU) finishes in all eight finished themes with 50 pictures each and
  no error. The tour takes its theme from the new `FREESPEAK_TOUR_THEME`;
  `--theme` never reached it. Each theme shows its own layout and controls on
  Windows. Seen in the pictures, probably not Windows-only:
  - Metro, `14-rooms-session`: right after rooms are added, every station of
    a line is drawn stacked at the start of the line, labels over each other
    and cut off at the top. Later pictures have them spread correctly.
  - Metro: "New voice room" is cut off at the right end of its line, and
    "Off-topic" touches the end of the text line.
  - Notebook and Treehouse: the space name is cut to "M..." and "My spa...".
  - Traditional tour: pictures 16 to 19, 21 and 24 are the same Host settings
    picture; the steps that should scroll to rooms, roles and bots show the
    top of the page.
  Not checked: 150% and 200% scaling and switching themes by hand from inside
  each theme. Scaling is checked with FreeSpeak's own Interface size
  (`FREESPEAK_TOUR_ZOOM`), never by changing the PC's display settings.
- **Cloud session, 2026-11-26:** all twelve themes are finished now (the list
  in `FINISHED`). Fixed from the pictures above and from pictures of every
  theme at FreeSpeak's first window size (1080x760):
  - Metro: stations no longer run past the end of their line, so "New voice
    room" and "Off-topic" sit whole inside the map. The stacked stations in
    `14-rooms-session` were not reproduced in the cloud: the cloud tour at
    1080x760 shows each line's stations spread along it. Check once more on
    the next tour on the GPU.
  - Notebook, Treehouse, Campfire and Harbor: the space name keeps room to be
    read; the encryption strip gives way first.
  - Harbor: the boat now fills the water at sizes between one and two times
    the art, and the names over the deck no longer sit under its clock.
  - Radio: a station's listener count has a line of its own, so it isn't cut.
  - Traditional tour: pictures 16 to 24 now scroll to rooms, roles, the room
    override, bots and recent bot actions.
  Still to do here: 150% and 200% Interface size (`FREESPEAK_TOUR_ZOOM`, never
  the PC's display settings), switching themes by
  hand from inside each theme, and Settings > Appearance > Animated
  backgrounds (Full, Light, Still) watched in a real window for how much CPU
  each uses.
- **Treehouse fast clicking (needs the GPU):** Ahmi saw tearing when clicking
  through rooms quickly in Treehouse. In the cloud (CPU renderer) the tree
  keeps the same place and size through six room clicks one frame apart, so
  this is not the layout jumping. On the PC: pick Treehouse, click quickly
  between the rooms in the list and the houses, and say whether the tearing
  shows on the whole window or only the tree, and whether
  Settings > Appearance > Animated backgrounds set to Still changes it.
- **Local session, 2026-11-26 evening (branch `windows-local`, not merged):**
  - Scaling, real display: the live tour ran in all thirteen themes at 100, 125, 150 and
    175% (50 pictures each, no error); 200% is not offered on these 1080p monitors. The
    layout is the same at every scale and nothing is clipped that is not also clipped at 100%.
  - Scaling, 200%: drawn offscreen with the new `FREESPEAK_TOUR_SCALE=2` on the in-memory
    tour (`tests/tour.rs`), all thirteen themes, clean. Use this for scale checks; do not
    change the PC's display settings from a session.
  - Found and fixed: at 125% and above on a 1080p display the first window (1080x760) was
    larger than the screen, so the message box and voice controls opened below the bottom
    edge. RemedyUI now fits a new window to its screen (RemedyUI PR #164); measured after
    the fix at 100, 125, 150 and 175%: the window fits at each.
  - Metro on the GPU, `14-rooms-session`: stations are spread along their lines and every
    label is whole. The stacked stations did not come back.
  - Found and fixed: joining with a used-up invite showed "protocol error: expected
    JoinAccept"; it now gives the reason.
  - The safety numbers box that opens on a first join is three short lines with a Hide button.
  - High contrast: FreeSpeak does not read Windows' high contrast setting at all (RemedyUI
    fills `high_contrast` on the web and Android only), so there is nothing to check yet.
  - Animated backgrounds CPU: not measured. A first pass was thrown away (most clients had
    not joined, the invite ran out) and the second was stopped. To measure: a `ci-hooks`
    release build, a local `freespeak host`, then per theme and mode a client started with
    `--invite <token> --auto-join --theme <id>` and `animated_backgrounds=full|light|still`
    in its `settings.txt`; read the process's CPU time over 15 seconds. An invite has eight
    uses, so take a new one per theme.
  - For Ahmi to do by hand (they need the display settings changed): look at FreeSpeak at
    150% and at 200% on a display that offers it, and turn high contrast on once FreeSpeak
    follows it.
- **Local session, 2026-11-26 night (PR #62, RemedyUI #166):**
  - Animated backgrounds CPU, measured as above (idle client in a hub, share of one core).
    Before: Treehouse, Terrarium, Constellation, Campfire and Harbor 1200 to 1600% (about
    fifteen cores), Metro 430%. Cause: `%APPDATA%\FreeSpeak\gpu\gpu-health.txt` had the RTX
    3080 marked `hung` with no end, so every start drew through WARP on every core. RemedyUI
    #166 dates a hang and tries the card again after a day. After that, and with every
    moving painter on `cx.ambient_at` (at most 15 a second) instead of `request_next_frame`:
    every theme 1 to 10% on Still and Light, except River (28%) and Constellation (34%) on
    Light; on Full the same, except River 34 to 49% and Constellation 51 to 61%. Those two
    spend it in the engine's GPU redraw of damaged areas: the next gain is in RemedyUI.
  - Switching themes from inside each theme is now in `tests/themes.rs` (presses Theme and
    a tile in every finished theme and the example custom theme). It found the Theme part
    of Settings > Appearance starting folded after the folding Settings change; fixed.
  - Treehouse tearing: most likely the WARP drawing above (a software present is not tied
    to the display's refresh). Not confirmed by eye on the fixed build.
  - Do not run test windows of FreeSpeak while `windows-installer.yml` runs on this PC: its
    Restart Manager closes them, and one taking the foreground fails its real-use check.

- **Local session, 2026-11-26 night, after PR #58 (branch `windows-sweep`):** every finished
  theme was swept at the first window size (1080x760) with people in voice, by the new test
  `crates/freespeak-ui/tests/theme_sweep.rs` (`FREESPEAK_SWEEP_OUT=<folder>` saves pictures
  and a report) and by eye from its pictures.
  - Seats ride with their volume and follow the drag in the six themes that seat people
    (Traditional, Notebook, Terrarium, Constellation, River, Tabletop, where nearer the table
    is louder). Metro, Arcade, Radio and Studio set volume with their own bars, stick and
    faders; Treehouse, Campfire and Harbor use the Volumes button.
  - Every usable thing shows a tooltip in the theme's own colours, inside the window; no grey
    box in any of the thirteen.
  - Safety numbers: closed in a hub you host; on a first join they show large for a few
    seconds and fold into their chip (PR #59, `tests/safety_intro.rs`).
  - Overlaps found and fixed: River's seats rode off the pier, Notebook's doodles covered the
    node's name, Terrarium's lid label ran over the rim (PR #60 keeps its name tags apart),
    Traditional showed two "Jump to latest" buttons and pushed "Add a node" past the bottom
    edge. Also fixed: an internal error when the pointer left a message that had been redrawn.
  - Treehouse: the trunk's foot and roots and the ladder (it climbs to the lowest house on
    the left) are right in the test pictures and in a real window on the GPU. The Home tile
    shows the FreeSpeak mark in front of a house in every theme.
  - Treehouse fast clicking on the GPU: a real window, clicks posted to it with no pause and
    16 ms apart through five nodes (list and houses), the window pictured after every click:
    384 pictures with Animated backgrounds Full and Still. No torn or half-drawn frame; only
    the lit windows, lanterns, labels and fireflies differ between pictures. A window picture
    shows what FreeSpeak drew, not what the monitor showed between refreshes, so if Ahmi still
    sees tearing by eye it is in presenting, not drawing: say which monitor and whether the
    window was full screen.
  - Seen, not changed: Arcade's third cabinet is cut off at the bottom of the stage with three
    people in a node at 1080x760; Tabletop shows Theme and Invite twice (top bar and beside
    the seal).

## 5. Windows installer

- **Where:** windows-installer.yml (runs on push to main and on tags, or by
  hand).
- **Do:** after the merge, dispatch it by hand on main, install the result on
  the PC, launch it, join a room.
- **Confirm:** the job is green, the installer runs, and the app starts and
  connects.
- **Local session, 2026-11-26 evening:** the job has failed on main since Nov 15 in
  `Update E2E`: its in-app phase started the shipped build, which ignores
  `test-auto-update.flag` by design, and waited out 240 seconds. On `windows-local` that
  phase reinstalls the test baseline and lets it update itself. Not yet run on the runner,
  so no installer from main has been installed or launched.
- **Local session, 2026-11-27:** on main `8f630e23` the runner's job passed every check
  (real-use check, Update E2E from 0.1.4, Defender watch) and failed only at the upload:
  the artifact storage quota, still counted from before 172 old artifacts were deleted.
  Built locally too (unsigned: the certificate is a GitHub secret) and put through
  `pack/ci-install-check.ps1` and `pack/ci-smoke.ps1` here: install, launch from the exe
  and both shortcuts, single instance, firewall rules, uninstall, pair-smoke and two-PC
  smoke all pass. Ahmi: checks run on this PC now, GitHub is for hosting (credits are used
  up), so the installer is built and checked locally.

## 6. Room on the Windows runner

- **Where:** room-on-windows.yml (host, Windows client, WSL Linux client,
  Android emulator over WHPX).
- **Do:** dispatch it on the branch once the runner is back.
- **Confirm:** the run is green and its uploaded screenshots show all four
  clients in the room.
- **Local session, 2026-11-26 evening:** not dispatched.
- **Local session, 2026-11-27, run by hand on this PC** (the repo variable
  `FREESPEAK_ROOM_ON_WINDOWS` stays false): the workflow's steps with main `8f630e23`, the
  APK and Linux client built in WSL, the room through `pack/ci-four-platform-*.sh` with a
  local rendezvous file and `ADVERTISE_HOST` the WSL adapter (172.23.96.1). Green: Windows,
  Linux and Android each saw the room, chat 3, attachment 1, a room switch and voice both
  ways. Fixed on the way: the Windows picture saved to a `\c\Users\...` path and grabbed the
  whole desktop (now FreeSpeak's own window through PrintWindow); the Linux picture was
  blank because WSLg's `WAYLAND_DISPLAY` beat Xvfb's `DISPLAY`; Android's was the launcher
  because the smoke run closes the app (now reopened, with the microphone granted).
  Pictures are taken after the room ends, so they show Home with the joined hub, offline.
  Known here: the Linux client receives little voice because WSL's Hyper-V firewall blocks
  inbound to the VM (`DefaultInboundAction: Block`); opening it needs an elevated rule.
  Do not run the room while `windows-installer.yml` runs on this PC: it stops every
  FreeSpeak process.

## 7. Android

- **Do:** dispatch `android-package.yml` (it builds on the Linux runner), then install the
  APK on a phone over `adb` and join a node.
- **Status 2026-11-26:** not built. No phone was plugged in (`adb devices` listed none), so
  the on-device checks wait for one.
- **2026-11-27:** builds again (#63: RemedyUI 1.1 keeps the bridge dex in
  remedy-ui-platform). The x86_64 test APK ran in the room above on the emulator.
- **2026-11-27, real phone** (Ahmi's G84, Android 14, arm64, over USB with `adb reverse`
  to a host on this PC, beside a Windows client): the arm64 test APK passed room-smoke,
  chat 2, attachment 1, a room switch and voice both ways (about 1460 packets each way). The
  phone now has the regular arm64 0.3.0 build; the test build and its data are gone. The
  room script no longer takes pictures on a real device: a capture there showed the
  phone's lock screen and notifications.
