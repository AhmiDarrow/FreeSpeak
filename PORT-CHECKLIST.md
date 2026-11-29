# FreeSpeak egui interface: port checklist for RemedyUI

Every screen, dialog, control, shortcut, setting, data file and platform behaviour of the shipped egui interface (`crates/freespeak-cli/src/gui/*.rs`, `crates/freespeak-cli/src/android.rs`, `crates/freespeak-cli/src/lib.rs`), so each item can be checked in the new interface. Labels are FreeSpeak's own English words (they all go through `lang::t`/`tf!`, so each also has to be translatable). `app.rs:N` means `crates/freespeak-cli/src/gui/app.rs` near line N. "Before" pictures of the egui interface are in `port-evidence/before/` (named in the last section).

How to use: tick an item only when it works in the new interface the same way (or better, with the same words and the same stored data).

---

## 0. Launch, process and command line

- [x] `freespeak` with no arguments, `freespeak gui`, any argument starting with `--`, or a `freespeak:` link opens the window (`lib.rs:225`) — evidence: freespeak-cli/src/gui.rs + freespeak-ui/src/logic.rs parse_gui_args (unchanged rules); test logic parse_args_data_and_smoke; invite_links_are_normalized
- [x] `--data <dir>`: use that data directory instead of the default (`logic.rs parse_gui_args`) — evidence: logic.rs parse_gui_args `--data`; test parse_args_data_and_smoke
- [x] `--minimized`: start hidden in the tray (`logic.rs:158`) — evidence: logic.rs `minimized` → background.rs start_in_tray (runs in the window's build since fff8ea45; minimizes until the tray icon is up, b. review fix)
- [x] `--auto-join` (test builds only): join the invite on the command line on the first frame; in a normal build an invite on the command line only fills the invite box (`logic.rs:162`, `app.rs maybe_auto_join`) — evidence: logic.rs/model.rs maybe_auto_join (test builds only, CI_HOOKS)
- [x] `--smoke`: open a window for two frames and close; falls back to a logic-only smoke when no display (`mod.rs:24`, `app.rs smoke_logic`); `FREESPEAK_GUI=none` skips the window — evidence: logic.rs smoke + gui.rs FREESPEAK_GUI; test parse_args_data_and_smoke; Windows `--smoke` opened on the GPU (FreeSpeak-REPORT)
- [x] `--shot-tour --out <dir>`: the built-in picture tour (see section 21) — evidence: tour.rs `--shot-tour --out`; ran in the finish pass: port-evidence/after/{dark,light}-{en,es}, dark-en-narrow-960x600, linux-wsl
- [x] `--remedyui`: already routes to `freespeak_ui::app::run` on the same data directory (`mod.rs:21`) — evidence: the RemedyUI window is now the only interface (egui removed ea9f0b5c); `--remedyui` is an ordinary `--` argument and opens it
- [x] `--e2e-marker`: writes `e2e-argv.txt` (pid and argv) into the data dir for release tests (`logic.rs write_e2e_argv`) — evidence: logic.rs write_e2e_argv; test e2e_marker_writes_argv_file
- [x] `freespeak:` / `freespeak-invite:` link on the command line becomes an invite (`single_instance::invite_from_args`, `logic::normalize_invite`) — evidence: freespeak-core single_instance::invite_from_args + logic::normalize_invite (unchanged); test invite_links_are_normalized
- [x] Other subcommands stay in the same binary: `host`, `relay`, `join`, `bot`, `chat`, `voice`, `--version`/`-V`, `--check-update`, `--apply-update`, `--pair-smoke`, `--two-pc-smoke`, `--gen-update-keypair`, `--sign-update-manifest`, `--verify-authenticode`, `-h/--help` (`lib.rs:85-236`) — evidence: freespeak-cli main unchanged; gui.rs only handles the window path
- [x] Single instance: a second launch hands its arguments to the first, brings it to the front (show, unminimize, focus) and exits with "FreeSpeak is already running; brought it to the front."; if the lock fails the app still opens (`mod.rs:46-64`, `app.rs handle_activations`) — evidence: gui.rs single-instance lock and "already running" hand-off; model.rs on_second_instance shows, unminimizes and focuses (tray-hidden window too since the review fix)
- [x] An invite passed by a later launch fills the first-run invite box or the Home join box (`app.rs:5245`) — evidence: model.rs second-instance invite fills the first-run or Home join box
- [x] `FREESPEAK_ALLOW_MULTIPLE` env skips the single-instance lock (`mod.rs:81`); the shot tour never takes the lock — evidence: gui.rs NO_SINGLE_INSTANCE_ENV `FREESPEAK_ALLOW_MULTIPLE`; `!launch.shot_tour` skips the lock (gui.rs:26)
- [x] `FREESPEAK_CI_QUIET=1`: window opens off-screen, no focus, no taskbar button, no tray icon or balloon (`update::ci_quiet`, `app.rs:197-216`) — evidence: app.rs/model.rs ci_quiet: off-screen, no activation, no taskbar button (engine WindowSpec::activate/in_taskbar 81c0e8d), no tray or notifications
- [x] `FREESPEAK_TEST_SIZE=WxH` (CI_QUIET only): window size, clamped to 960x600 minimum (`app.rs:203`); `FREESPEAK_TEST_LANG=<code>` (CI_QUIET only) forces a language (`app.rs:671`) — evidence: app.rs FREESPEAK_TEST_SIZE, model.rs FREESPEAK_TEST_LANG (CI_QUIET only)
- [x] `FREESPEAK_DATA` env on Android sets the data dir (`android.rs:30`) — evidence: freespeak-core paths.rs + freespeak-cli android.rs FREESPEAK_DATA (unchanged core)
- [x] Startup restore: a restore chosen last run is moved in before anything opens the data folder; failure shows "The restore could not be finished:" (`mod.rs:70-79`) — evidence: gui.rs restore before the data folder opens; "The restore could not be finished:" in lang
- [x] Startup note: finished restore shows `tf_restore_done` status band (`app.rs note_startup`) — evidence: tf_restore_done status band (lang.rs, app note_startup)
- [x] Startup housekeeping: diagnostic log to `logs/freespeak.log` when "Write a diagnostic log file" is on; history older than `history_days` pruned (`mod.rs:63-69`) — evidence: gui.rs diagnostic log + history_days pruning; settings.rs switch; test a_switch_in_settings_saves_to_the_settings_file
- [x] Window title "FreeSpeak"; default size 1080x760, minimum 960x600 (`app.rs native_options`) — evidence: app.rs:114 WindowSpec "FreeSpeak" 1080x760; minimum is now 360x480 on purpose so the phone/narrow layouts work (finish pass narrow tour 960x600 and a11y at 400 px)
- [x] Graphics start-up: Glow renderer; tries hardware then software per Settings > Graphics > Renderer; on Windows relaunches with bundled Mesa llvmpipe when native OpenGL fails; writes `last-launch-error.txt` and shows a message box when no window can open (`app.rs run`, `mesa.rs`) — evidence: RemedyUI renderer replaces Glow/Mesa: GPU then CPU per Settings → Graphics → Renderer (C 74e30e7 vsync/frame cap/adapter); start-up failure writes last-launch-error.txt + Windows error box (fc817a4f)
- [x] Frame-rate cap sleeps (max 50 ms) to honour `fps_cap`; repaint every 40 ms when visible, every 2 s while hidden in the tray (`app.rs update`) — evidence: App::set_frame_rate_limit (74e30e7); RemedyUI redraws only on change; 2 s ticks while hidden in the tray (review fix ec27ced8)
- [x] Panic message capture while starting (`app.rs panic_message`) — evidence: gui.rs panic capture → last-launch-error.txt + error box (fc817a4f)
- [x] First run: a fresh data dir takes the system language when FreeSpeak has it and saves it (`logic.rs load_or_init_settings`) — evidence: logic.rs load_or_init_settings; test the_system_language_finds_the_closest_offer
- [x] First run: display name is generated on the device (adjective + noun style, "Velvet Pickle") and saved — evidence: freespeak-core name generator (unchanged); tests reroll_button_changes_generated_name, unique_name_appends_number
- [x] Which screen opens first: first-run wizard until `onboarded` is true, then Home (`logic.rs:85`) — evidence: logic.rs onboarded → first run else Home; tests first_run_needed_on_empty_dir, a_new_data_directory_starts_the_first_run_and_skipping_lands_on_home
- [x] Update progress bar at the bottom of the window while an update downloads ("update_progress" panel; indeterminate animated bar when the size is unknown) (`app.rs update`) — evidence: app.rs update_bar along the bottom (19c1dc11), indeterminate when the size is unknown; test progress_label_shows_percent

## 1. Window frame, rail and bands (every screen)

- [x] Left rail, fixed 60 px wide, on every screen (`app.rs update`, `ui_rail`) — evidence: views/rail.rs fixed-width rail on every screen; port-evidence/after/dark-en/03-home.png, 05-session.png
- [x] Rail: Home tile (tooltip "Your spaces and friends"; inside a space "Leave this space and go home"); hidden during first run — evidence: views/rail.rs Home tile tooltips (both texts in lang), hidden in first run; 01-welcome.png shows no rail
- [x] Rail: thin separator under Home — evidence: views/rail.rs separator under Home; 03-home.png
- [x] Rail: one tile per space, two-letter initials, tooltip is the space name, highlighted when open — evidence: views/rail.rs space tiles: initials (test two_letters_stand_for_a_name), name tooltip, current one lit; 05-session.png
- [x] Rail: one round tile per non-blocked friend, initials, unread badge, tooltip "{name}, {n} unread" — evidence: views/rail.rs round friend tiles with unread badge and "{name}, {n} unread"; 13-friends-dm.png
- [x] Rail: scrolls vertically with the scroll bar hidden when many tiles — evidence: views/rail.rs scroll list with hidden bar
- [x] Rail foot: Help tile (tooltip "Help and guide (F1)") toggles the guide — evidence: views/rail.rs Help tile toggles the guide; 32-help.png
- [x] Rail foot: Settings tile (tooltip "Settings") toggles Settings; clicking it while the guide is open opens Settings — evidence: views/rail.rs Settings tile; opens Settings from the guide too
- [x] Clicking Home / a space / a friend closes Settings and the guide, leaves the current session — evidence: views/rail.rs place tiles close overlays and leave the session (rail act)
- [x] Error band across the top (danger lamp, one line truncated with full text on hover) with a Dismiss button — evidence: app.rs bands(): danger lamp, one line cut with "…" + full text on hover (El::truncate 0567f21, 0308e23), Dismiss
- [x] Status band across the top (accent lamp) with a Dismiss button — evidence: app.rs bands(): status band with accent lamp and Dismiss
- [x] Central area shows exactly one of: Guide, Settings, first-run, Home, Connecting, Session — evidence: app.rs screen(): exactly one of guide/settings/first-run/Home/connecting/session
- [x] Connecting screen: centred label ("Joining…", "Connecting…", "Starting your space…", "Opening conversation…", "Adding friend…") and "This stays on your machine." — evidence: views/connecting: every label from the egui list + "This stays on your machine." (lang template)
- [x] Path-prompt dialog (see section 18) drawn over everything — evidence: views/path_prompt.rs over everything (19c1dc11)
- [x] Backup / restore dialog (section 17) drawn over everything — evidence: views/backup.rs dialogs over everything; test the_backup_dialog_writes_an_encrypted_backup_where_it_is_told
- [x] GIF library window and emoji/sticker picker window drawn over everything (sections 9, 8) — evidence: GIF window and pickers as overlays; 09-gif-library.png, 26-emoji-picker.png, 27-sticker-picker.png; tests in gifs.rs
- [x] Ctrl and + / Ctrl and - / Ctrl and 0 zoom; the zoom value is stored in `ui_scale` (50 to 300 percent) (`app.rs handle_app_keys`) — evidence: app.rs keys(): Ctrl + / - / 0 → ui_scale 50–300 %; test the_window_takes_the_interface_size_and_follows_a_change
- [x] F1 toggles the guide (`app.rs:5231`) — evidence: app.rs keys(): F1 toggles the guide
- [x] Narrow layout switches: Home gutter below 640 px; Settings nav 136 vs 168 px below 760 px; members column 208 vs 240 px below 720 px; share column 232 vs 264 px below 620 px; message box on its own line below 520 px; voice bar wraps to a second line — evidence: C's layout work (df308d41, a6c58727, e56577c4) keeps every egui break point; a11y test wide + narrow passes; dark-en-narrow-960x600 tour
- [x] Skin colours, rounding, fonts, spacing applied everywhere through the skin (`theme.rs apply_skin`) — evidence: theme.rs/style.rs skin → RemedyUI theme; tests every_bundled_skin_becomes_a_theme_that_keeps_its_colors, sizes_spacing_and_fonts_follow_the_skin; skin-*.png pictures
- [x] Reduced motion honoured everywhere that animates — evidence: App::set_reduce_motion (59ad2a5) applied to every animation (ring, bars, transitions)

## 2. First-run wizard (Screen::FirstRun, `ui_first_run` app.rs:1010)

Progress: "Step N of 5" with five bars for the guided steps Welcome, Name, Look, Voice, Ready.

- [x] Welcome: title, intro text "A private space for chat and voice, running on a machine you control. No account. No company in the middle.", "Setting up takes about a minute…" — evidence: views/first_run.rs Welcome texts (lang template); 01-welcome.png
- [x] Welcome: Language drop-down (field label "Language") — evidence: views/first_run.rs Language drop-down; test picking_a_language_saves_it_and_the_page_speaks_it
- [x] Welcome: "Get started" button — evidence: views/first_run.rs "Get started"; 01-welcome.png
- [x] Welcome: "Skip setup" button (tooltip "Keep the generated name and the default look and devices.") marks onboarded and opens Home — evidence: views/first_run.rs "Skip setup" + tooltip; test a_new_data_directory_starts_the_first_run_and_skipping_lands_on_home
- [x] Welcome: link "Moving from another computer? Restore a backup" opens the restore dialog — evidence: views/first_run.rs "Restore a backup" link opens views/backup restore
- [x] Name: generated name shown large — evidence: views/first_run.rs Name step; 02-name.png
- [x] Name: "Reroll" button gives a new generated name (status "New name: {}") — evidence: "Reroll" + "New name: {}"; test reroll_button_changes_generated_name
- [x] Name: "Or type your own" field (hint "A name you choose"); Enter continues — evidence: "Or type your own" field, Enter continues; prefilled with the generated name as egui did (1b1252d6)
- [x] Name: help "Your picture is drawn from your key. You can pick a photo of your own later in Settings → General." — evidence: Name help text (lang template); 02-name.png
- [x] Name: Back / Continue; a typed name is saved as a custom name (invalid name shows error and stays) — evidence: Back/Continue; a typed name saved as custom, invalid name shows the error and stays (first_run.rs)
- [x] Look: "Skin" tiles for every available skin (built-in plus `.fskin` files in `skins/`), live preview as you click, saved — evidence: Look step skin tiles from built-in + skins/ with live preview; 34-first-run-look.png
- [x] Look: "Interface size" segmented 80% / 90% / 100% / 115% / 130% / 150%, shows "Now {}%" for other values, help about Ctrl +/-/0 — evidence: Interface size segmented 80–150 % with "Now {}%" and Ctrl help (shared with settings.rs); 34-first-run-look.png
- [x] Look: Back / Continue — evidence: Look Back/Continue (first_run.rs)
- [x] Voice: "Microphone" and "Speaker" device drop-downs — evidence: Voice step device drop-downs; 35-first-run-voice.png
- [x] Voice: "Test microphone" button (3-second record and play back; "Testing…", spinner, "Say something for three seconds, then listen."; result lines for no device / works / almost nothing / error; disabled while in a voice room with note "Leave the voice room to test your microphone.") — evidence: settings.rs mic_test used by first_run.rs:234 (three seconds, "Testing…", result lines, disabled in voice) (e56577c4)
- [x] Voice: "Talk by" segmented Voice activation / Push to talk / Open mic with per-mode help text — evidence: "Talk by" segmented with per-mode help (first_run.rs, shared voice texts); 35-first-run-voice.png
- [x] Voice: Back / Continue — evidence: Voice Back/Continue (first_run.rs)
- [x] Ready: "You are {name}. To talk with people…" text — evidence: Ready text (lang template); 36-first-run-ready.png
- [x] Ready: three clickable cards: "Host a space", "Join with an invite", "Look around first" — evidence: three cards Host a space / Join with an invite / Look around first; 36-first-run-ready.png
- [x] Ready: Back and "Open the guide (F1)" buttons — evidence: Back and "Open the guide (F1)" (first_run.rs)
- [x] Host step: "Listen address" field with default `0.0.0.0:7420` and the UPnP help text; Back (to Home) / "Create space" — evidence: Host step with listen address 0.0.0.0:7420 + UPnP help; 04-host-setup.png
- [x] Join step: multi-line invite box (hint "freespeak-invite:…"), help "An invite starts with freespeak-invite: — check that the whole text was copied."; Back / Join (disabled until text starts with `freespeak-invite:`) — evidence: Join step invite box, help text, Join disabled until it starts with freespeak-invite: (first_run.rs)
- [x] Choosing Host/Join/Home marks `onboarded=true` and saves settings — evidence: choosing Host/Join/Home saves onboarded=true (first_run.rs, logic.rs); test a_new_data_directory_starts_the_first_run_and_skipping_lands_on_home
- [x] The page scrolls and is centred in a column of 280 to 480 px — evidence: page scrolls, centred column 280–480 px (first_run.rs); a11y narrow audit passes

## 3. Home (`ui_home` app.rs:1410)

- [x] Title "Home" and line "Signed in on this device as {name}" — evidence: views/home.rs title + "Signed in on this device as {}"; port-evidence/after/dark-en/03-home.png
- [x] Buttons: "Host a space" (primary), "Join with invite", "Add friend" — evidence: views/home.rs action buttons; 03-home.png
- [x] Section "Friends" with link "Have a friend invite?" (opens the paste-friend dialog) — evidence: views/home.rs Friends section + "Have a friend invite?" link
- [x] Friends empty state: "No friends yet. Add a friend to start a private conversation." + blurb + buttons "Add friend" and "Have a friend invite?" — evidence: views/home.rs friends empty state texts and buttons; 03-home.png
- [x] Friend card: avatar, name, unread count badge, status "Online" / "Offline" / "Blocked", last-seen text ("Just now" style), "Open" button, "···" menu — evidence: views/home.rs friend card (avatar, name, unread, status, last seen, Open, ···); 13-friends-dm.png
- [x] Friend menu: Rename, Safety number, Block / Unblock, Remove — evidence: views/home.rs friend menu Rename / Safety number / Block-Unblock / Remove; tests/home_dialogs.rs
- [x] Section "Spaces you host" (tooltip "Spaces that run on this computer. People join with an invite you share.") — evidence: views/home.rs "Spaces you host" + tooltip
- [x] Hosted empty state: "You are not hosting a space yet." + button "Host a space" — evidence: views/home.rs hosted empty state; 03-home.png
- [x] Section "Spaces you've joined" (tooltip "Spaces someone else invited you to. Rejoin with one click.") — evidence: views/home.rs "Spaces you've joined" + tooltip
- [x] Joined empty state: "You have not joined a space yet." + button "Join with invite" — evidence: views/home.rs joined empty state
- [x] Space card: avatar/initials, name, "Online"/"Offline", member count ("2 members"), last-seen, "Open" (hosted) or "Rejoin" (joined), "···" menu — evidence: views/home.rs space card with Open/Rejoin and ···; 03-home.png
- [x] Space menu: Rename, Host settings (hosted only; opens Settings > Host for that space), "Stop hosting" (hosted) or "Leave" (joined) — evidence: views/home.rs space menu Rename / Host settings (opens Settings → Host for that space) / Stop hosting or Leave; tests/home_dialogs.rs
- [x] Online status probing every 8 s (`probe_online`); background hosts started for hosted spaces (`ensure_background_hosts`); pending friend refresh (`refresh_pending_friends`) — evidence: model.rs probe_online every 8 s, ensure_background_hosts, refresh_pending_friends (same core calls)
- [x] Content column max 720 px — evidence: views/home.rs column max 720 px; phone width cards wrap (595b8694)
- [x] Home dialogs (`HomeModal`): Host (goes to first-run Host step), Join ("Join a space" / "Paste a space invite." / Join / Cancel), PasteFriend ("Add a friend" / "Paste a freespeak-friend: invite." / Add friend / Cancel), FriendInvite ("Friend invite" window with one-time invite, Copy invite, Done; status "Friend invite copied."), Rename ("Rename", "This name stays on this device.", Save / Cancel), ConfirmRemove (titles "Remove this friend?" / "Stop hosting this space?" / "Leave this space?", text "This only changes what is stored on this device. It does not notify a server — there is no server.", Remove / Cancel), FriendSafety ("Safety number" window: "Compare this out of band with your friend.", Peer fingerprint, Safety number, Copy safety number, Close) — evidence: views/home.rs HomeModal dialogs with egui texts; tests/home_dialogs.rs (a_dialog_open_when_home_gives_way_to_a_space_goes_with_it); Android 13-join-invite-scrolls-inside-its-box.png
- [x] Add friend creates a one-time friend invite (`start_friend_offer`); pasting one accepts it ("Adding friend…", "You're friends. Open the conversation when you are both around.") — evidence: model.rs start_friend_offer + paste accepts ("Adding friend…", "You're friends…")
- [x] Errors: "That space is no longer on this device.", "That friend is no longer on this device.", "This peer is blocked on this device.", "Paste an invite first." — evidence: model.rs/home.rs error texts (all four in lang template)

## 4. Session layout (`ui_session` app.rs:1587)

- [x] Members/rooms column on the left (fixed width) — evidence: views/session.rs members/rooms column 208/240 px; phone width uses a drawer (9ea08237); 05-session.png, 14-rooms-session.png
- [x] Top strip with encryption chip, safety number chip, connection chips, Invite, stats — evidence: views/session.rs strip(): encryption, safety, connection chips, Invite, stats; 05-session.png
- [x] Voice bar along the bottom — evidence: views/voice.rs voice bar along the bottom; 05-session.png
- [x] Ring (people in your voice room) above the chat, when in voice and the ring is not hidden; in the side column instead while a share is active — evidence: views/voice.rs ring above chat in voice unless hidden; moves into the side column while sharing (df308d41)
- [x] Stage (shared screen) above the chat when a share is being watched — evidence: views/share.rs stage above chat while watching; 29-share-stage-stand-in.png
- [x] Right side column (264/232 px) when a share panel or a share is shown — evidence: views/session.rs side column 264/232 px for the share panel/share; 30-share-panel.png
- [x] Chat fills the rest with 16 px margin — evidence: views/session.rs chat fills the rest with 16 px margin
- [x] Heights adapt: ring 50% of room (36% when short < 480 px), stage 60% (34% when short) — evidence: ring 50 %/36 % and stage 60 %/34 % of room height (df308d41)
- [x] Session title area: space name, caption "hosted on this device" / "you joined this space" / "just the two of you" (direct message) / "Direct call" — evidence: views/session.rs title area with all four captions (lang template)

### 4a. Top strip (`ui_strip`)

- [x] Chip "End-to-end encrypted" with tooltip about keys held only by members — evidence: views/session.rs:125 chip + tooltip; contrast ≥4.5:1 (264c18ae)
- [x] Chip "Safety number {short}" (click toggles the safety panel; tooltip "Press to see the full number and the host's fingerprint…") — evidence: views/session.rs safety chip toggles the panel, opens on join (746be6dc)
- [x] Chip "Reconnecting, try {n}" / "Reconnecting, try {n}, next in {s}s" (warn) and "Reconnected" (ok) — evidence: reconnect chips warn/ok (df308d41)
- [x] Button "Invite" (host of a space, not in a DM) toggles invite panel and issues an invite on first use — evidence: views/session.rs Invite button for hosts outside DMs; invite panel only with a token (df308d41)
- [x] Button "Show ring" when in voice and the ring is hidden — evidence: views/session.rs "Show ring" in voice when hidden
- [x] Voice stats while in voice: "delay {n} ms" (warn at 150 ms) and "voice loss {x}%" (warn at 5%) with explanatory tooltips — evidence: views/session.rs delay/voice loss stats with warn levels and tooltips

### 4b. Safety panel (top of chat)

- [x] "Compare these out of band." — evidence: views/session.rs:255 "Compare these out of band."
- [x] "Host fingerprint" (monospace), "Group safety number" (monospace) — evidence: views/session.rs fingerprint + group safety number in mono; Android 13-join-invite-scrolls-inside-its-box.png (safety scrolls above the ring, 845602b1)
- [x] "Copy safety number" button — evidence: views/session.rs "Copy safety number"

### 4c. Invite panel (top of chat)

- [x] "Share this invite only with people you trust. It never contains conversation keys." — evidence: views/session.rs:288 invite warning text
- [x] Read-only multi-line invite text, "Copy invite" button — evidence: views/session.rs read-only invite text + "Copy invite"
- [x] Default TTL and max uses from `host::DEFAULT_INVITE_TTL_SECS/MAX_USES`, or the host's invite defaults — evidence: model.rs host::DEFAULT_INVITE_TTL_SECS/MAX_USES or the host's defaults (core unchanged)

### 4d. Game files panel (hosts with the game area on)

- [x] "Game files" list: "{filename} · {size} bytes" with "Download" per entry; "No packs published yet." — evidence: views/chat.rs:1057 game_files(): list "{filename} · {size} bytes", Download, empty text
- [x] "Publish…" button (permission checked) opens the path prompt "Publish a game file" — evidence: views/chat.rs Publish… with permission check → path prompt "Publish a game file"
- [x] Shown when the space has game files or the host setting is on (`game_on`) — evidence: views/chat.rs game_files(): shown when entries exist or the host setting is on, never in DMs

## 5. Rooms and members column (`ui_members` app.rs:1894)

- [x] Section "Voice": one block per voice room: dot, name, ", private" suffix, count "n/max" or "n"; the room you are in is boxed — evidence: views/session.rs voice room blocks (dot, name, private, count n/max), current boxed; 14-rooms-session.png
- [x] Click a voice room joins it (leaves the previous voice room) — evidence: views/session.rs click joins a voice room (leaves the previous)
- [x] People listed under each voice room: avatar, name, " (you)", " (bot)", mute marker — evidence: views/voice.rs:351 / session.rs:369 people with " (you)"/" (bot)"; the egui source had no mute marker beside names (checked against 343ab585's egui app.rs), voice state shows on the ring
- [x] Person menu (click a name): "How loud they are for you" volume slider 0 to max; moderation block (section 6) — evidence: views/session.rs person menu volume slider stays open while dragging (df308d41) + moderation
- [x] Section "Text": text rooms with unread badge and ", private" suffix; click switches room; per-room Delete "×" with tooltip "Delete this room" (when permitted) — evidence: views/session.rs text rooms with unread badge, private suffix, switch, Delete × with permission
- [x] Section "Not in voice": members not in a voice room (menu per name as above) — evidence: views/session.rs "Not in voice" section
- [x] "Add a room" section (when the member may create rooms): name field (hint "Room name") + "Chat" and "Voice" buttons (disabled until a name is typed; hidden when the space's node kind forbids that type) — evidence: views/session.rs "Add a room" with Chat/Voice disabled until named and hidden by node kind; 15-room-create.png
- [x] Unread counts per text room; "Lounge"-style room badges — evidence: unread counts update on their own without rebuilding the list (746be6dc)
- [x] Occupancy refresh when people join/leave — evidence: occupancy follows joins/leaves (model events → room list)
- [x] Moderation toasts: "{} was removed from the space.", "{} was banned.", "{} is muted for everyone.", "{} can speak again.", "{} was moved.", "{} has a new role.", "Done." — evidence: views/session.rs:583 moderation toasts (all texts in lang template)

## 6. Moderation menu on a member (`member_actions` app.rs:6800)

- [x] Label "Moderation" — evidence: views/session.rs "Moderation" label only over an action (df308d41)
- [x] "Role" submenu listing roles (assign role) — evidence: views/session.rs Role submenu; re-choosing an old role sends it (746be6dc); 18-roles-permissions.png
- [x] "Mute for everyone" / "Let them speak again" (tooltip "A space-wide mute: their voice is not passed on to anyone until it is lifted.") — evidence: "Mute for everyone"/"Let them speak again" + tooltip
- [x] "Move to" submenu listing voice rooms — evidence: "Move to" voice rooms submenu
- [x] "Remove from space…" submenu: "They leave now and can come back with a new invite." + red "Remove" — evidence: "Remove from space…" with explanation and red Remove
- [x] "Ban…" submenu: "They leave now and cannot come back, even with an invite, until unbanned in Settings → Host." + red "Ban" — evidence: "Ban…" with explanation and red Ban; test a_banned_member_is_listed_and_unbanned_with_the_button
- [x] Each action shown only when the viewer holds the permission (Kick, Ban, Mute, Move, Assign roles) and, for per-room ones, in that room — evidence: actions gated by Kick/Ban/Mute/Move/Assign roles permissions and room (session.rs member_actions)

## 7. Chat (`ui_chat` app.rs:2292)

Message list

- [x] Scroll area that sticks to the bottom — evidence: views/chat.rs RemedyUI chat_list with anchoring, sticks to the bottom; trimmed history keeps its place (engine 3f59789); 25-emoji-chat.png
- [x] Message header: author name ("  · bot" suffix for bots, host-labelled names via `space_view_labels`), avatar, time (when "Show timestamps" is on), grouped consecutive messages from the same sender within a short time — evidence: views/chat.rs header: name, " · bot", host labels, avatar, timestamps when on, grouped 5 min (test a_message_continues_its_author_s_group_for_five_minutes)
- [x] Compact message list mode — evidence: views/chat.rs compact mode (Settings → Chat)
- [x] Text rendering with Markdown when "Format messages" is on: `**bold**`, `*italic*`/`_italic_`, `~~strike~~`, `` `code` ``, `||spoiler||` (`markdown.rs`) — evidence: views/rich.rs Markdown spans; tests bold_italic_code_spoiler, lone_markers_stay_as_typed, escapes_and_unicode_do_not_panic, formatting_becomes_spans_and_links_become_targets
- [x] Spoilers are hidden until clicked — evidence: views/rich.rs spoilers hidden until clicked; test plain_hides_spoilers
- [x] Emoji shortcodes `:name:` shown as built-in art; stickers shown larger (2.4x vs 1.4x) — evidence: glyphs as inline images (engine El::inline_images 5d4a81d) at 1.4x / 2.4x (a6c58727); test glyphs_become_inline_objects_named_by_their_shortcode; 25-emoji-chat.png
- [x] Links: opened in the system browser; link text shown with the real domain and a warning when the link looks deceptive (look-alike/Cyrillic characters) (`link_safety::inspect_url`, `paint_text_with_links`) — evidence: link_safety unchanged core; links open in the system browser; test links_only_when_asked
- [x] Link previews (sender-fetched) when enabled (`link_previews`) — evidence: the egui window never drew previews (only the setting, app.rs:4564/4813 in 343ab585); the setting and the host's permission are kept (settings.rs, views/host.rs)
- [x] Mentions of your name highlighted (whole-word match, `mentions_name`) — evidence: model.rs:1581 mentions_name decides notifications as egui did (egui app.rs:6203); test mentions_are_whole_words
- [x] "(edited)" marker with tooltip "Changed by its author after it was sent." — evidence: "(edited)" + tooltip; rows redraw when a message changes (746be6dc)
- [x] Deleted message shows "This message was deleted." in italics — evidence: "This message was deleted." in italics (rows redraw, 746be6dc); test plain_messages_are_edited_and_deleted_by_their_id
- [x] Reply quote block above a reply ("An earlier message" when the original is gone) — evidence: reply quote, "An earlier message" when gone
- [x] System lines (e.g. "Your space is running. Share an invite to bring people in.", "Connected. Compare the host fingerprint and safety number with the host.") — evidence: system lines in lang template, shown as system rows
- [x] Reaction chips under a message (emoji + count; click toggles your own; max `MAX_REACTIONS`, status "That message has all the reactions it can hold."), "+" button "Add a reaction" — evidence: reaction chips, own toggle, MAX_REACTIONS status, "+" opens the picker; test reactions_add_remove_and_cap
- [x] Hover row of actions on a message: "Reply" (tooltip "Answer this message"), "Copy" ("Copy the text", status "Copied."), "Edit" (own messages; tooltip "Change your message (Up arrow edits your last one)"), "Delete" then "Delete for everyone?" (two-step; tooltip "Delete this message for everyone" / "This cannot be undone. People on older versions of FreeSpeak may still see it."); confirmation drops when the pointer leaves — evidence: hover/focus toolbar Reply/Copy/Edit/Delete with egui tooltips; keyboard reachable (focus-within 8e9203c, Role::Toolbar d5522b7)
- [x] Moderators with Manage messages can delete others' messages — evidence: Manage messages permission lets moderators delete others' messages (chat.rs actions)
- [x] Reaction button at the right end of the hover row opens the emoji picker in reaction mode — evidence: reaction button at the right of the toolbar ("Add a reaction") opens the picker in reaction mode
- [x] Right-click a sticker someone sent: "Add to my stickers" (status "Added :{}: to your stickers."; "In your stickers" when kept) — evidence: sticker context menu "Add to my stickers" / "In your stickers"
- [x] Bot rich messages: cards (title, description, colour bar), buttons/callbacks (`paint_rich`, `paint_card`, `flush_pending_callback`); bot edit/delete of its own rich messages only (`apply_rich_edit/delete`) — evidence: views/chat.rs:803 rich_parts: cards, colour bar, buttons/callbacks; tests one_bot_cannot_wipe_out_another_bots_commands, only_the_author_changes_a_rich_message; 22-bot-card.png
- [x] Label "from a bot" on bot files — evidence: "from a bot" flag on bot files
- [x] Per-room message history, trimmed to "Chat lines kept in memory per conversation" — evidence: per-room history trimmed to the setting (core + chat_list Trimmed)

Files in chat

- [x] File offers: "Accept" (tooltip "Receive this file. Until you do, none of it is stored on this device.") / "Decline" — evidence: file offer Accept/Decline with tooltip
- [x] Flags: "program" (tooltip "This file can run code. Open it only if you trust who sent it."), "executable blocked", "from a bot" — evidence: program / executable blocked / from a bot flags with tooltips
- [x] Transfer state: "Cancelled", "Received", progress bar "{}/{} chunks", "Pause" / "Resume" / "Cancel", failure text — evidence: transfer states, progress "{}/{} chunks", Pause/Resume/Cancel; rows update in place (746be6dc)
- [x] "Save" for received files (save-as dialog or path prompt; status "Saved {}") — evidence: Save via file dialog or path prompt (try_file_dialog 34540f3), "Saved {}"
- [x] Inline picture preview for received images and GIFs (when "Show pictures in the chat" is on; animated when allowed); preview size scaling (`preview_size`) — evidence: inline picture preview 220–360 px, animated when allowed (a6c58727)
- [x] Scan result labels (`scan_label`) when ClamAV scanning is on; flagged files blocked when "Block" is selected — evidence: scan_label via t() (review fix ec27ced8); Block applies
- [x] Auto-receive policy applied (pictures up to 8 MiB without asking) — evidence: auto-receive policy (core unchanged)

Message box

- [x] Multi-line box, hint "Write a message   (:name for emoji)" — evidence: multi-line box with the egui hint (df308d41)
- [x] Enter sends, Shift+Enter inserts a new line — evidence: Enter sends, Shift+Enter new line (df308d41)
- [x] Up arrow in an empty composer edits your own last message — evidence: Up in an empty box edits your last message (df308d41)
- [x] Esc cancels an edit or a reply (and the "Cancel" button, tooltip "Esc") — evidence: Esc cancels edit/reply; Cancel button with "Esc" tooltip
- [x] Reply bar "Replying to {who}" with short quote; edit bar "Editing your message" — evidence: reply and edit bars; caret moves into the box (df308d41)
- [x] `:name` emoji completion strip beneath the box; Tab accepts the first suggestion — evidence: :name completion strip, Tab accepts; tests completion_only_for_a_half_typed_name, completion_and_escaping; 28-emoji-complete.png
- [x] `/` at the start shows bot command suggestions (up to 8) and arguments (`paint_command_picker`) — evidence: / bot command suggestions (up to 8) with arguments
- [x] Buttons: emoji button (tooltip "Emoji and stickers"), "Attach", "GIFs", "Send" — evidence: emoji, Attach, GIFs, Send buttons with tooltips
- [x] Narrow room (< 520 px): buttons move under the box — evidence: buttons move under the box below 520 px
- [x] Pasting an emoji glyph is converted to its name; sending converts shortcodes (`send_text`) — evidence: glyph paste → name, shortcodes on send (send_text); test wire_tokens_and_glyph_detection
- [x] Per-room unsent draft kept while switching rooms (`s.draft`) — evidence: one unsent draft per conversation kept while switching rooms (s.draft, as egui)
- [x] Paste of text; clipboard copy of text via `copy_text` (invite, safety number, message) — evidence: paste and copy_text through RemedyUI's clipboard (invite, safety number, message)
- [x] Drag and drop of files onto the window while in a session sends them (`handle_drops`; file by path or by bytes named "dropped.bin" when unnamed) — evidence: views/session.rs:95 on_drop sends dropped files (as egui's handle_drops); egui's bytes-only branch came from eframe web builds, which FreeSpeak doesn't ship
- [x] "Attach" opens a native file picker (rfd) or the path prompt "Send a file" — evidence: Attach: native picker or path prompt "Send a file" (try_file_dialog 34540f3)
- [x] Typing state / input focus tracked so single-key shortcuts do not fire while typing (`input_focused`) — evidence: single-key keybinds only when no field took the key (app.rs keys(): fields consume keys first in RemedyUI's routing)

Direct messages (friends)

- [x] Open a friend from Home or the rail: DM session with the same chat, safety number chip, no Invite button, caption "just the two of you" — evidence: DM session: same chat, safety chip, no Invite, "just the two of you"; 13-friends-dm.png
- [x] Friend opens the DM as host or as client depending on who is reachable (`DmSession::Host/Client`) — evidence: DmSession::Host/Client chosen by reachability (model.rs, core unchanged)
- [x] Unread counter per friend, cleared on open; "Hello — private message, just the two of us." style lines — evidence: per-friend unread cleared on open; "Hello — private message…" was only the egui tour's sample line

## 8. Emoji and stickers (`emoji.rs`, `ui_emoji_picker` app.rs:5915)

- [x] Picker window titled "Emoji and stickers" (or "Add a reaction" in reaction mode), closes on Esc or outside — evidence: views/picker.rs titled "Emoji and stickers" / "Add a reaction", Esc or outside closes (and resets, a6c58727); 26-emoji-picker.png
- [x] Tabs "Emoji" / "Stickers" — evidence: Emoji / Stickers tabs; 27-sticker-picker.png
- [x] Search box (hint "Search"), "Nothing matches." — evidence: search "Search" + "Nothing matches."
- [x] Skin tone selector (tooltip "Skin tone"), stored as `emoji_tone` — evidence: skin tone selector (24 px targets, 264c18ae) stored as emoji_tone
- [x] "Recent" row from `emoji_recent` — evidence: Recent row; test recents_are_newest_first_without_repeats
- [x] Emoji insert `:name:` into the draft (caret moves to end); sticker sends immediately — evidence: emoji inserts :name:, caret to end; sticker sends at once
- [x] "My stickers" section from `stickers/*.fsa` (right-click "Remove from my stickers") — evidence: My stickers from stickers/*.fsa with "Remove from my stickers"; test the_sticker_folder_keeps_only_valid_stickers
- [x] Stickers tab help: "Stickers are small text files (.fsa). Import one, or right-click a sticker someone sent to keep it. See docs/emoji.md to draw your own." — evidence: Stickers tab help text
- [x] "Import…" (file picker; errors: "that sticker file is too large (8 KiB at most)", "':{}:' is already a built-in name", "your sticker folder is full", "no sticker folder") and "Open folder" — evidence: Import… with every egui error text (lang template)
- [x] Reactions: picker in reaction mode sends add/remove reaction for a message and records recents — evidence: reaction mode adds/removes and records recents; test reactions_add_remove_and_cap
- [x] Wire tokens for emoji + tone (`emoji::wire_token`) — evidence: emoji::wire_token; test wire_tokens_and_glyph_detection

## 9. GIF library and GIPHY (`ui_gif_picker` app.rs:7717, `giphy.rs`)

- [x] Window "GIF library" with segmented "My library" / "GIPHY" — evidence: views/gifs.rs "GIF library" with My library / GIPHY; 09-gif-library.png
- [x] My library: help text, search "Search your GIFs", grid of thumbnails (animated), "No GIFs yet. Import a file, or drag one into the chat." — evidence: library help, "Search your GIFs", animated grid, empty text; test the_library_lists_starred_first_and_removing_deletes_the_file
- [x] Star toggle on a GIF (tooltips "Star" / "Remove star"), starred sort first — evidence: star toggle shown on hover/focus or when starred (a6c58727), starred first
- [x] Right-click menu "Remove from my library" — evidence: "Remove from my library" context menu (same test)
- [x] Host pack entries labelled "{name} (host pack)" — evidence: "{name} (host pack)" labels
- [x] "Import…" button (path prompt "Add a GIF to your library"); dragging a GIF into the chat imports it — evidence: Import… path prompt; dragging a GIF into chat imports it
- [x] Click a GIF sends it — evidence: click sends; test picking_a_library_gif_closes_the_window_and_close_and_escape_do_too
- [x] "Close" button; Esc closes — evidence: Close and Esc (same test)
- [x] GIPHY tab: explanatory note ("Results come from GIPHY. Your search words and IP address go to GIPHY…"), search "Search GIPHY" + "Search" (Enter), "Trending" toggle, grid with spinner thumbs, tooltip is the GIF title or "Send this GIF", "More results", "No GIFs found.", "Downloading the GIF to send it…", "Powered by GIPHY" — evidence: GIPHY note, search, Trending; test the_giphy_tab_shows_made_up_results_a_screen_reader_can_reach; 09b-gif-giphy.png
- [x] Unavailable reasons (with "Open settings" button): off, host forbids, no route, host route, custom provider, no proxy, no key (texts from `giphy::unavailable_text`) — evidence: unavailable reasons with "Open settings"; test the_giphy_tab_says_why_search_is_unavailable_and_opens_settings
- [x] Rating applied to search; query length limit `MAX_QUERY_CHARS` — evidence: rating + MAX_QUERY_CHARS (giphy.rs)
- [x] Settings for it live in Settings > Chat > Privacy (section 12) — evidence: settings in Chat → Privacy; test chat_saves_privacy_scanning_and_the_giphy_key

## 10. Voice bar and voice (`ui_voice_bar` app.rs:3061)

- [x] "Mic on" lit button / "Mic off" alarm button (tooltip "Turn your microphone on or off" plus key in brackets when a mute key is set) — evidence: views/voice.rs Mic on lit / Mic off alarm + key in tooltip (df308d41)
- [x] "Deafen" alarm toggle (tooltip "Stop hearing everyone. Your microphone is not changed.") — evidence: Deafen alarm toggle + tooltip
- [x] Segmented "PTT" / "VAD" / "Open mic" — evidence: PTT / VAD / Open mic segmented
- [x] "Hold to talk" button in PTT mode (hold with pointer) — evidence: Hold to talk keeps the pointer (df308d41)
- [x] Share controls in the bar ("Share screen" / "Stop sharing", "Watch {name}" buttons) (`share.ui_bar`) — evidence: share controls in the bar (Share screen / Stop sharing lit / Watch {name})
- [x] Poor-connection suggestion line "This call looks lossy. Turn on Poor connection in Settings?" with "Enable" and "Dismiss" — evidence: lossy-call suggestion with Enable / Dismiss
- [x] Window keybinds (only when no text box is focused): Space = push to talk (hold), M = mute, D = deafen; configurable — evidence: Space/M/D keybinds anywhere in a session incl. mouse buttons (df308d41); test keybinds_read_like_settings_write_them, chords_parse
- [x] Per-person volume (drag a seat in the ring, or slider in the member menu); stored per session — evidence: per-person volume: ring drag or member slider, per session
- [x] Voice transport UDP or TCP fallback; mode, mute, deafen, PTT forwarded to the voice engine for host and client — evidence: voice transport and state forwarding (core unchanged); test tray_actions_drive_voice_without_the_ui
- [x] Joining a voice room starts voice (`start_voice_on`); leaving stops it — evidence: start_voice_on / leaving stops it
- [x] Voice settings applied live to the session (`apply_settings_to_session`): devices, noise suppression, echo cancellation, poor connection, bitrate, FEC, jitter, voice delay, transport — evidence: apply_settings_to_session live; test voice_saves_modes_delay_and_the_advanced_details
- [x] Join / leave chimes for people entering or leaving your voice room (section 15) — evidence: join/leave chimes; test chimes_are_short_and_never_clip

## 11. The ring (`ring.rs`, `ui_ring`)

- [x] Circle of avatars for everyone in your voice room, room name and running time "00:00:05" in the centre — evidence: views/voice.rs ring with room name and running time (ticks in a quiet room, f50480ef); 05-session.png
- [x] Speaking outline (speaking colour, 3 px) for ~400 ms after sound — evidence: speaking outline 400 ms fade (df308d41)
- [x] Muted/silenced seats dimmed with danger outline; "microphone off" label — evidence: muted seats dimmed with danger outline, "microphone off"
- [x] Screen-share badge on a seat while that person shares — evidence: screen-share badge on a sharer's seat
- [x] Bot seats labelled " (bot)"; own seat " (you)" — evidence: " (bot)" / " (you)" seats (voice.rs:351)
- [x] Drag a seat up/down to set that person's volume (not your own); label "volume {n}%" while adjusting or when not 100% — evidence: drag a seat for volume (not your own), "volume {n}%" (df308d41); test many_people_share_the_last_seat_and_volume_stays_in_range
- [x] "Hide ring" button; hint "Drag a seat up or down to set how loud that person is for you." — evidence: Hide ring + drag hint when the ring is big enough (df308d41)
- [x] Compact mode (no name labels, tooltips instead) in the side column — evidence: compact ring in the side column (tooltips)
- [x] Ring height / seat size / seat rounding come from the skin — evidence: ring height, seat size, rounding from the skin; test sizes_spacing_and_fonts_follow_the_skin
- [x] `ring_hidden` setting (also in Settings > Appearance > The ring) — evidence: ring_hidden setting in Appearance too; test appearance_saves_the_skin_the_scale_and_the_editor_writes_a_skin_file

## 12. Screen sharing (`share.rs`)

- [x] Start panel "Share your screen": "Who sees it" ("This room" / "One person" with member drop-down; disabled "Nobody else is here.") — evidence: views/share.rs start panel, "One person" disabled with "Nobody else is here." (df308d41); 30-share-panel.png
- [x] "What to show": per-display buttons "Screen {n}" (tooltip "{w}x{h} on {gpu}") or "One window…" drop-down with "Refresh" (tooltip "Look for windows again."), "No other program has a window open.", "(minimized)" suffix, note about window sharing and borders — evidence: displays "Screen {n}" with size/GPU tooltip, One window… + Refresh; on Wayland the desktop's picker (db138531); test the_switch_names_a_display_a_window_or_the_first_display
- [x] "Share sound" switch (tooltip about system sound minus FreeSpeak's own) — evidence: Share sound switch + tooltip (Windows loopback; Linux PulseAudio monitors, ca3d2c8b)
- [x] "Picture" size drop-down (Original / 1440p / 1080p / 720p / Custom) and frame rate drop-down (15 / 30 / 60 fps) — evidence: Picture size and frame rate drop-downs; a stored rate outside 15/30/60 is shown (87bf7f7b)
- [x] "Encode on" choice (graphics card list / processor) — evidence: Encode on (cards / processor), only when there are cards (db138531)
- [x] Note "Encrypted on this device for the people it is shared with. The host passes it on and cannot see it." — evidence: encryption note text
- [x] "Start sharing" / "Cancel" — evidence: Start sharing / Cancel
- [x] Sender side: "You are sharing", "{n} pictures a second · {x} Mbit/s", "Encoded by {encoder}{ on the processor}", sound note, minimized warning, "Starting", "Stop sharing", "Your own share is not shown back to you." — evidence: sender lines incl. "Encoded by {encoder}"; only the rate line updates (746be6dc); test a_real_share_travels_from_one_member_to_another
- [x] Share bitrate bounded by host limit (85%) minus sound cost, minimum 250 kbit/s — evidence: bitrate bound (core share_bitrate unchanged); test one_member_cannot_fill_every_share_place
- [x] Viewer: "Watch {name}" per sharer, stage with the picture, "Waiting for the first picture…", "Paused: the shared window is minimized", errors — evidence: viewer: Watch, stage, waiting/paused texts, errors; late joiners see a running share (e57a58cc), test someone_who_comes_in_after_a_share_started_is_told_about_it_and_can_open_it
- [x] Stage band: "{name}'s screen" / "{name}'s screen (only to you)", target label "to the room" / "only to you", size chip "{w}x{h} · {fps} fps", sound button "Sound"/"Sound off" (tooltip), share volume slider up to 2.0, "Stop watching" (tooltip "Stops decoding on this device. Watch brings it back."), "Pop out" (tooltip "Show this share in a window of its own.") — evidence: stage band texts, size chip, Sound; narrow drops items (df308d41)
- [x] Pop-out window per share with "Back beside the ring" — evidence: pop-out as a real window with "Back beside the ring"; closing it stops watching (df308d41)
- [x] Several shares at once; keyframe requests every 1 s, up to 5 unanswered; viewer retries — evidence: several shares, keyframe requests 1 s × 5, retries (core unchanged); Linux decoder fallback asks for a keyframe (25045b37)
- [x] Hardware video decoding (`hw_decode`), software fallback — evidence: hardware decoding with fallback; decoders proven before choosing (engine 3eb29ce), Graphics shows "Decodes with" (e97ee362)
- [x] Errors: "No display was found to share.", "Could not list displays: {}", "Sharing stopped: {}", "The sound stopped: {}" — evidence: all four error texts; missing dependencies named with the package to install (engine playback::deps)
- [x] Windows and Linux only for capture/encode (`#[cfg(any(windows, target_os="linux"))]`); Android view-only — evidence: Windows and Linux capture/encode (Linux added on the owner's request: X11 + Wayland portal, 23d79cb7); Android view-only; Windows↔Linux interop passed in the WSL run

## 13. Settings (`ui_settings` app.rs:3175)

Layout

- [x] Title "Settings" with "Done" at the right (saves settings, applies to session, saves host settings) — evidence: port-evidence/after/dark-en/06-settings-general.png; `Done` persists + applies + persist_host in settings.rs screen(); test tests/settings.rs general_saves_name_keys_and_switches
- [x] Left nav: General, Voice, Chat, Appearance, Graphics, Host (only when this device hosts), About — evidence: port-evidence/after/dark-en/06..12, 31 (nav); tabs() in settings.rs; test tests/settings.rs every_settings_tab_passes_the_accessibility_audit
- [x] Host tab shown when: identity is host, or any hosted space exists, or the open session is a hosted space — evidence: settings.rs tabs() (identity_is_host / hosted() / open hosted session), live Memo since e56577c4; port-evidence/after/dark-en/10-settings-host.png
- [x] Body scrolls, column up to 600 px — evidence: settings.rs screen(): scroll body max_width 600 (e56577c4); nav 136/168 by width

### 13.1 General

- [x] Name: avatar preview, current name, "Reroll", "Choose image…" (file picker / path prompt "Choose an avatar"), "Or type your own" field (hint "A name you choose"), help about cropping to a circle and metadata — evidence: port-evidence/after/dark-en/06-settings-general.png; settings.rs general(); path prompt fallback views/path_prompt.rs; test tests/settings.rs general_saves_name_keys_and_switches
- [x] Avatar is cropped to a circle and re-encoded; avatar published to the space (`apply_avatar_path`, `publish_name`) — evidence: model.rs apply_avatar_path (avatar::prepare_custom, publish_name); unchanged core code
- [x] Language drop-down (English, Spanish "Español", plus every `langs/*.flang`); help "More languages are plain text files in the langs folder of the data directory. See docs/languages.md."; error "That language could not be used: {}" — evidence: settings.rs language_choice (+ stored-but-missing entry, B 976316e5); tests/settings_language.rs picking_a_language_saves_it_and_the_page_speaks_it; port-evidence/after/dark-en/06
- [x] Data directory path (monospace, wrapped) with "This folder never leaves this device on its own." — evidence: port-evidence/after/dark-en/06-settings-general.png (data directory row)
- [x] Backup: "Back up identity…" and "Restore from backup…"; "A restore is waiting for FreeSpeak to restart." with "Finish" — evidence: views/backup.rs dialogs; tests/settings.rs the_backup_dialog_writes_an_encrypted_backup_where_it_is_told
- [x] Keybinds section: help "These work while FreeSpeak is in front and you are not typing…"; fields for Push to talk (default Space), Mute (M), Deafen (D); "Not a key FreeSpeak knows" error — evidence: settings.rs keybinds; keys.rs keybinds_read_like_settings_write_them; tests/settings.rs general_saves_name_keys_and_switches
- [x] Background and gaming: "Closing the window keeps FreeSpeak running in the tray" — evidence: settings.rs background(); app.rs hide/minimize via tray_shown (19c1dc11)
- [x] "Start minimized to the tray" — evidence: settings.rs background() start_minimized; app.rs start hidden (B 976316e5: waits for the tray)
- [x] "Start FreeSpeak when I sign in" (HKCU Run on Windows; `~/.config/autostart/freespeak.desktop` on Linux; error "start at sign-in: {}") — evidence: background.rs set_start_with_os (HKCU Run / XDG autostart); background::tests an_autostart_path_cannot_break_out_of_its_quotes
- [x] "Global hotkeys (work while a game or another app has focus)" switch — evidence: settings.rs background() global_hotkeys switch; tests/settings.rs general_saves_name_keys_and_switches
- [x] Global fields: "Push to talk (hold)", "Mute", "Deafen" (hint "off"; "not a key" warning; help "Examples: Ctrl+Shift+M, Mouse4, F13, `. Leave empty to turn one off."); defaults Ctrl+Shift+M mute, Ctrl+Shift+D deafen, PTT empty — evidence: settings.rs background() global fields + 'not a key'; background::tests chords_parse
- [x] Diagnostic log: "Write a diagnostic log file" switch with help; takes effect on next start; log at `logs/freespeak.log`; Log level setting `log_level` (default info) — evidence: settings.rs diagnostics (log_to_file, log_level); freespeak-cli gui.rs send_diagnostics_to; port-evidence/after/dark-en/06

### 13.2 Voice (Simple / Advanced segmented)

- [x] Devices: Microphone and Speaker drop-downs (default device entry); "Test microphone" — evidence: port-evidence/after/dark-en/07-settings-voice.png; settings.rs device_choice (+ '(not connected)' entry) and mic_test
- [x] Voice delay: segmented Lowest / Balanced / Smoothest with three help texts; note "Poor connection is on, which uses its own deeper buffer instead." — evidence: tests/settings.rs voice_saves_modes_delay_and_the_advanced_details; port-evidence/after/dark-en/07
- [x] Voice mode: Push to talk / Voice activation / Open mic — evidence: port-evidence/after/dark-en/07; settings.rs voice_mode_choice
- [x] Sound: "Reduce background noise (RNNoise)" (default on), "Cancel speaker-to-mic echo (AEC3)" (default on), "Poor connection" (switch with help) — evidence: port-evidence/after/dark-en/07; tests/settings.rs voice_saves_modes_delay_and_the_advanced_details
- [x] Advanced: "Poor connection details" help (80 kbit/s, 120 ms default); sliders "Bitrate (kbit/s)" 12 to 64, "FEC strength" 0 to 50 %, "Jitter buffer (ms)" 80 to 320 — evidence: settings.rs voice advanced (ranges 12-64 / 0-50 / 80-320, audited); tests/settings.rs voice_saves_modes_delay_and_the_advanced_details
- [x] Advanced: "Voice transport": "UDP (default)" / "TCP fallback" — evidence: settings.rs voice advanced transport; tests/settings.rs voice_saves_modes_delay_and_the_advanced_details

### 13.3 Chat

- [x] Chat: "Show timestamps", "Compact message list", "Show pictures in the chat", "Play animated GIFs", "Reduce motion (hold animations on the first frame)", "Format messages" (with the markdown example help) — evidence: port-evidence/after/dark-en/08-settings-chat.png; tests/settings.rs chat_saves_privacy_scanning_and_the_giphy_key
- [x] "Message text size" control (`font_size`) — evidence: settings.rs chat 'Message text size' 10-22; app.rs theme_for (font_size)
- [x] Notifications: "Notify on a new message" (help "While FreeSpeak is in the background."), "Show the message in the notification" (help about lock screens) — evidence: port-evidence/after/dark-en/08; app.rs notifications() + model notify (focused via B 976316e5)
- [x] History: "Keep chat history on this device (days, 0 = keep all)", "Chat lines kept in memory per conversation" (default 5000) with help texts — evidence: port-evidence/after/dark-en/08; settings.rs history fields; freespeak-cli gui.rs prune_tree
- [x] Sounds: "Play sounds" switch; "Volume" slider (default 60); switches "Mention or direct message", "Every message in other rooms", "Someone joins or leaves your voice room"; "Hear them:" preview buttons Mention / Message / Joins / Leaves; help "The sounds are made by FreeSpeak itself and play on the speaker chosen in Voice." — evidence: port-evidence/after/dark-en/08; sounds.rs chimes_are_short_and_never_clip; previews in settings.rs
- [x] "Files other people send": segmented "Take pictures, ask for the rest" / "Ask every time" / "Take everything" with help (applied live to the session) — evidence: port-evidence/after/dark-en/08; settings.rs auto_receive, apply_settings_to_session
- [x] "Attachment scanning": "Scan inbound attachments with ClamAV" (+ help); Scanner details: "Scanner path (optional)" (hint "clamscan"), "When a file is flagged" Warn / Block, "Signature updates (network contact)": "Database mirror (optional)", "HTTP proxy (optional)", "Update signatures…" button (freshclam) — evidence: tests/settings.rs chat_saves_privacy_scanning_and_the_giphy_key; port-evidence/after/dark-en/08
- [x] Privacy: "Enable online GIF search with GIPHY (off by default)" (+ help); "GIF search proxy (optional)"; "Route search through" Off / My proxy / Direct (leaks my IP); "Content rating"; "Your GIPHY API key" field with "Save key", "Remove key", "Get a free key…" (opens developers.giphy.com), status lines "GIPHY key saved on this device." / "Removed the GIPHY key from this device."; stored sealed in `giphy-key.bin` — evidence: tests/settings.rs chat_saves_privacy_scanning_and_the_giphy_key (key sealed in giphy-key.bin; refused key kept in the box, 746be6dc); tests/gifs.rs the_giphy_tab_says_why_search_is_unavailable_and_opens_settings
- [x] Link previews: "Off (default)" / "I fetch, then send the preview" + help; "HTTP proxy for opt-in network features" — evidence: port-evidence/after/dark-en/08; settings.rs link_previews / http_proxy

### 13.4 Appearance

- [x] "Interface size" 80/90/100/115/130/150 % (+ Ctrl shortcuts help) — evidence: port-evidence/after/dark-en/12-settings-appearance.png; tests/settings_language.rs the_window_takes_the_interface_size_and_follows_a_change
- [x] "Skin": tiles for every skin (13 built-in: Dark Forest `forest`, `dark`, `light`, `lime`, `neutral`, `green`, `purple`, `alien`, `orange`, `cyan`, `deutan`, `protan`, `tritan`; plus user `.fskin` in `skins/`), help "Skins are plain-text .fskin files. Nothing in a skin is executed. See docs/skins.md." — evidence: port-evidence/after/dark-en/skin-*.png (13 built-in); tests/settings.rs appearance_saves_the_skin_the_scale_and_the_editor_writes_a_skin_file; skin.rs every_bundled_skin_becomes_a_theme_that_keeps_its_colors
- [x] "Fonts": "Text" and "Numbers and fingerprints" drop-downs ("From the skin" or a font from the `fonts/` folder); help about adding .ttf/.otf — evidence: views/appearance.rs font_choice + fonts.rs (7 shipped fonts, fonts/ folder, -Bold pair), applied in app.rs theme_for (b5aa61ba)
- [x] "Sharp text" switch (hinting) and "Text rendering" Like Windows / Subpixel / Grayscale — evidence: views/appearance.rs; app.rs text_rendering -> Ui::set_text_rendering (engine f1850b1: hinting, LCD, ClearType)
- [x] "The ring": "Show the ring of people while I am in a voice room" — evidence: port-evidence/after/dark-en/12; settings ring_hidden (voice.rs ring_area / share side)
- [x] "Editor / preview": live skin editor: twelve colour fields (bg, panel, card, text, muted, accent, danger, warn, ok, speaking, line, rail; hex input with swatch; `line` and `rail` show the worked-out colour), ring sliders "Height", "Seat size", "Seat rounding" — evidence: port-evidence/after/dark-en/12 (editor); tests/settings.rs appearance_saves_the_skin_the_scale_and_the_editor_writes_a_skin_file; colour box kept while typing (746be6dc)
- [x] Editor buttons: "Save to skins folder" (status "Skin saved. Editing the file will reload it live."), "Export…" (path prompt "Export skin"), "Import…" (path prompt "Import skin", status "Skin imported.") — evidence: views/appearance.rs save/export/import (path prompt when no dialog, 19c1dc11); tests/settings.rs appearance_saves_the_skin_the_scale_and_the_editor_writes_a_skin_file
- [x] Live reload: editing the current `.fskin` on disk reapplies it (`SkinWatcher`) — evidence: model.rs tick: skin_watcher (SkinWatcher) reapplies the file

### 13.5 Graphics

- [x] "Drawing the window": "Now drawing with" (Graphics card / Software (the processor)), Device, Maker, OpenGL — evidence: port-evidence/after/dark-en/31-settings-graphics.png, port-evidence/after/linux-wsl/31-settings-graphics.png; settings.rs graphics(): Now drawing with / Device / Maker / Graphics API (replaces the OpenGL line: wgpu adapter, engine 74e30e7; software adapter named, 9cae48c2)
- [x] "Renderer" Automatic / Graphics card / Software with help per choice; note when drawing in software; status "The renderer changes the next time FreeSpeak starts." — evidence: tests/settings.rs graphics_saves_the_renderer_the_frame_limit_and_sharing; renderer applied at start in app.rs config (cpu_only / gpu_first)
- [x] "Smoothness": "Vertical sync" (restart note), "Frame rate limit" Unlimited / 30 / 60 / 120 / 144 — evidence: tests/settings.rs graphics_saves_the_renderer_the_frame_limit_and_sharing; AppConfig::vsync + App::set_frame_rate_limit (engine 74e30e7)
- [x] "Screen sharing": "Hardware video decoding"; encoder choice; "Bitrate (Mbit/s)"; help — evidence: port-evidence/after/dark-en/31; settings.rs sharing(): Hardware video decoding, Decodes with / Encodes with (e97ee362), encoder choice, bitrate
- [x] "Graphics help" button (opens guide page graphics) — evidence: port-evidence/after/dark-en/31; Graphics help sets help_topic 'graphics' (views/help.rs)

### 13.6 Host (per hosted space; Simple / Advanced segmented)

- [x] Heading "Host settings for this space" + help — evidence: port-evidence/after/dark-en/10-settings-host.png; views/host.rs; tests/settings.rs host_edits_go_to_the_spaces_host_settings_file
- [x] "Reaching this space": reach status text (Open with router forward / through relay / shared address / port closed / checking), IPv6 line, "Ask my router to open the port (UPnP or NAT-PMP)", "Relay (optional)" (hint `relay.example.org:7430`), relay help — evidence: port-evidence/after/dark-en/10; views/host.rs reach section
- [x] "Node": Chat / Speak / Combined / Game segmented — evidence: port-evidence/after/dark-en/10; tests/settings.rs host_edits_go_to_the_spaces_host_settings_file
- [x] "Listen address", "Largest attachment" (0 to 4096 MiB, "0 means no limit.") — evidence: port-evidence/after/dark-en/10; views/host.rs (0-4096 MiB)
- [x] "Rooms": "Members can create rooms", "Members can rename and delete rooms" — evidence: port-evidence/after/dark-en/16-settings-host-rooms-simple.png, 17-settings-host-rooms-advanced.png
- [x] "Invite defaults": "TTL (days)" 1 to 90 — evidence: port-evidence/after/dark-en/17; views/host.rs TTL 1-90
- [x] "Invites, limits, retention": "Max uses", "Max members", "Most people connected at once", "Chat retention (days, 0 = keep all)" — evidence: port-evidence/after/dark-en/17; tests/settings.rs host_edits_go_to_the_spaces_host_settings_file
- [x] "Screen sharing in this space": "Allow screen sharing", "Highest share bitrate (Mbit/s)" 1 to 50 — evidence: port-evidence/after/dark-en/17; views/host.rs (1-50 Mbit/s)
- [x] "Voice bitrate" slider — evidence: port-evidence/after/dark-en/17; views/host.rs voice bitrate
- [x] Switches: "Allow members to use online GIF search", "Allow sender-fetched link previews", "Game file area (mods, maps, configs)", "Members can issue invites", "Members can publish game files" — evidence: port-evidence/after/dark-en/10/17; tests/settings.rs host_edits_go_to_the_spaces_host_settings_file
- [x] "Attachment scanning policy": Optional / Off / Requested — evidence: port-evidence/after/dark-en/17; views/host.rs scan policy
- [x] "Advertise address (optional)" — evidence: port-evidence/after/dark-en/17; views/host.rs advertise
- [x] "Log connections" (writes `connections.log` in the space folder) — evidence: port-evidence/after/dark-en/17; views/host.rs log connections (core writes connections.log)
- [x] "The Host Space folder" path — evidence: port-evidence/after/dark-en/17; views/host.rs host space folder
- [x] "Roles and permissions": role grid (owner, admin, moderator, member, guest) with permission columns View, Join, Speak, Send, Attach, Add rooms, Edit rooms, Delete messages, Kick, Ban, Mute, Give roles, Edit roles, Bots, Move, Invite; "built-in" labels; "All permissions"; "Delete" on custom roles (Advanced); "New role" name field + "Add" — evidence: port-evidence/after/dark-en/18-roles-permissions.png; views/host.rs roles_editor (Simple/Advanced columns); test tests/settings.rs the_host_tab_passes_the_accessibility_audit_in_simple_and_advanced
- [x] "Room override": Room and Role drop-downs, "Private room" check, "User limit (0 = none)", permission overrides, "Clear override" — evidence: port-evidence/after/dark-en/19-room-override.png; views/host.rs override_body (perms follow Simple/Advanced, e56577c4)
- [x] "Bots": help; "Scopes for the next invite" (chat, voice, files, moderate, rooms); "Add bot" ("Start hosting this space to issue a bot invite.", "Open the space, then add a bot from Host settings."); "Give this invite to the bot process (one use):" + "Copy invite"; "Bots in this space" list ("bot  {fingerprint}") with "Stop"; "Recent bot actions (this device)" audit list — evidence: port-evidence/after/dark-en/20-bot-in-space.png, 21-bot-permissions.png, 24-bot-audit.png; views/host.rs bots section
- [x] "Banned and muted": list with "banned" / "muted for everyone" tags and "Unban" (tooltip "They can join again with an invite.") / "Unmute" (tooltip "Their voice is passed on again."); empty text "Nobody is banned or muted for everyone. Moderators do that from a member's name in the room list." — evidence: tests/settings.rs a_banned_member_is_listed_and_unbanned_with_the_button
- [x] Changes persist on edit to `host-settings.txt` of the space (`persist_host`) — evidence: tests/settings.rs host_edits_go_to_the_spaces_host_settings_file (persist_host)

### 13.7 About

- [x] "FreeSpeak" title, "Version  {version}", tagline, licence line — evidence: port-evidence/after/dark-en/11-settings-about.png; views/about.rs
- [x] "Updates": help "Only a build signed with the pinned FreeSpeak certificate is installed."; "Check for updates" (primary) -> status "Version {} is available…" / "FreeSpeak {} is up to date." / "update check failed: {}"; "Install update" (download, verify, install, relaunch, progress bar); "Open releases page" — evidence: port-evidence/after/dark-en/11; tests/settings.rs about_keeps_the_update_source_sealed_and_shows_the_crypto_choices; update bar at the bottom of every screen (19c1dc11)
- [x] "Advanced" / "Hide Advanced" toggle: "Update URL (optional)" (hint "https://… or leave blank for GitHub"), "GitHub token (optional, repo scope)" (saved flag, help "Stored on this device only, encrypted with your local identity."), "Save", "Clear saved source" (statuses "Update source saved on this device.", "Cleared the saved update source.") — evidence: port-evidence/after/dark-en/11 (Advanced open); tests/settings.rs about_keeps_the_update_source_sealed_and_shows_the_crypto_choices; unreadable source not written over (746be6dc)
- [x] "Crypto safety (read-only)" in Advanced with help "These cannot be changed. A weaker choice would be a downgrade." — evidence: port-evidence/after/dark-en/11; tests/settings.rs about_keeps_the_update_source_sealed_and_shows_the_crypto_choices

## 14. Help and guide (`help.rs`)

- [x] Opens over the page from F1, the rail Help tile, "Open the guide (F1)", or "Graphics help" — evidence: port-evidence/after/dark-en/32-help.png; app.rs F1, rail Help tile, first_run 'Open the guide', Graphics help
- [x] Title "Help", "Done" button, search box "Search the guide", result list with snippets, "Nothing in the guide matches. Try fewer or other words." — evidence: port-evidence/after/dark-en/32-help.png, 33-help-search.png; help.rs search_finds_by_title_first, snippets_keep_formatting_marks_paired
- [x] Back stack between pages; links `[text](target)` between pages — evidence: views/help.rs back trail kept between opens (e56577c4); help.rs every_guide_link_goes_somewhere
- [x] Eighteen pages from `docs/wiki/*.md` compiled in: getting-started, hosting, joining, friends, chat, voice, screen-sharing, rooms-and-roles, appearance, graphics, notifications, backup, privacy-and-security, bots, updates, keyboard-shortcuts, troubleshooting, faq — evidence: help.rs PAGES; every_page_has_a_title_and_unique_slug
- [x] Markdown blocks: `#`..`###` headings, paragraphs, lists (`-`, `1.`), code fences, `>` notes, bold/italic/strike/code, links — evidence: help.rs blocks_of_a_page; markdown.rs bold_italic_code_spoiler
- [x] Ranking by title hit (+100) and word counts; opening a page scrolls to the top — evidence: help.rs search_finds_by_title_first; views/help.rs scroll to top on open

## 15. Notifications and sounds (`sounds.rs`, `background.rs`)

- [x] Four generated chimes (sine notes, nothing loaded from disk): Mention (mention or DM), Message (message in a room you are not viewing), Join, Leave — evidence: sounds.rs chimes_are_short_and_never_clip (generated, nothing from disk)
- [x] Per-event switches and volume honoured (`Chime::wanted`); previews in Settings — evidence: sounds.rs Chime::wanted + Settings previews (13.3)
- [x] Desktop notification for a new message when the window is not in front: Windows balloon from the tray icon; Linux desktop notification; at most one per 5 s; text shows sender and room only unless "Show the message in the notification" is on — evidence: app.rs notifications() via App::notify (Windows toast, Linux D-Bus), one per 5 s, text only when allowed; focus via Window::on_focus (B 976316e5); WSL X11 notification pass (A, board)
- [x] First hide to tray shows once "FreeSpeak is still running" / "Voice keeps going in the background. Right-click the tray icon to mute, deafen or quit." (`tray_tip_shown`) — evidence: app.rs notifications(): tray_tip_shown once, only with a tray and not at a hidden start (B 976316e5)
- [x] Android: runtime permissions RECORD_AUDIO and POST_NOTIFICATIONS requested at start; voice foreground service with a notification having Mute and Deafen actions and room name (now RemedyUI's `App::request_permission` / `start_foreground` with Mute mic, Deafen and Quit FreeSpeak, in `background.rs`; was `android.rs`) — open: Android pass — evidence: port-evidence/after/android/00-permission-dialog.png (asked at start), 06-voice-notification-actions.png, 36-recheck-voice-notification-backgrounded.png, 37-recheck-muted-from-notification.png (Mute from the notification shows in the app), 08/09 Deafen and Quit; API 30 emulator

## 16. Tray, background and hotkeys (`background.rs`, `tray_linux.rs`, `dbus_sni.rs`)

- [x] Tray icon: Windows Shell_NotifyIcon; Linux StatusNotifierItem + DBusMenu, falling back to XEmbed tray — evidence: engine tray (Windows Shell_NotifyIcon, Linux SNI + XEmbed fix/freespeak-xembed-tray); port-evidence/after/linux-wsl/x11-xembed-menu.png
- [x] Tray menu: "Open FreeSpeak", separator, "Mute mic", "Deafen" (both enabled only in voice; check/label state follows), room label line while in voice, separator, "Quit FreeSpeak" — evidence: app.rs tray(): Open, sep, Mute mic, Deafen (enabled in voice, check mark), room line, sep, Quit; port-evidence/after/linux-wsl/x11-xembed-menu.png
- [x] Tray tooltip text "FreeSpeak" with voice state — evidence: background.rs tip_text
- [x] Closing the window hides to tray when "Closing the window keeps FreeSpeak running in the tray" is on (and not smoke/tour); without a tray icon it minimizes instead — evidence: app.rs follow_model: hide_on_close only while tray_shown, else minimize_on_close (19c1dc11); Wayland minimizes (fix/freespeak-wayland-hide)
- [x] Start hidden: `--minimized`, "Start minimized to the tray", or relaunch after update with hidden flag; waits for the tray before hiding — evidence: app.rs start hidden waits for tray_shown (B 976316e5); port-evidence/after/linux-wsl/x11-hidden.png
- [x] Hidden window: UI wakes every 2 s; session still polled; voice runs on its own threads — evidence: fs.rs tick loop slows while hidden (B 976316e5); voice on its own threads (core)
- [x] Left-click / menu Open shows and focuses the window (`Bridge::show`); second launch also shows it — evidence: app.rs tray Activate/Open + wants_front with dirty bit (B 976316e5); port-evidence/after/linux-wsl/x11-xembed-shown-again.png (repaint fix 9bae21f)
- [x] Tray "Quit FreeSpeak" leaves the session and closes — evidence: app.rs tray Quit: set_quitting, leave_session, quit
- [x] Global hotkeys (Windows by `GetAsyncKeyState` polling; Linux X11 by `XQueryKeymap`; pure Wayland: none; macOS: none) for mute, deafen and push-to-talk; key spec grammar: modifiers Ctrl/Shift/Alt, letters, digits, F1 to F24, Space, Tab, backtick, CapsLock, Insert, Home, End, PageUp, PageDown, Pause, ScrollLock, Mouse3/Mouse4/Mouse5 (aliases XButton1/2, back, forward, middle), a lone modifier for PTT — evidence: background.rs hotkeys (Windows GetAsyncKeyState, X11 XQueryKeymap); chords_parse
- [x] Hotkeys never swallow the key from the game — evidence: background.rs polls key state, never hooks (keys pass through)
- [x] Tray/hotkey mute and deafen sync back into the voice bar buttons (`tick_background`) — evidence: model.rs sync_background; background::tests tray_actions_drive_voice_without_the_ui
- [x] Start with OS toggle (section 13.1) — evidence: see 13.1 Start FreeSpeak when I sign in
- [x] Linux autostart file writes the program path safely quoted (`an_autostart_path_cannot_break_out_of_its_quotes`) — evidence: background::tests an_autostart_path_cannot_break_out_of_its_quotes

## 17. Backup and restore dialog (`backup_ui.rs`)

- [x] Window "Back up your identity" / "Restore from a backup" — evidence: views/backup.rs; tests/settings.rs the_backup_dialog_writes_an_encrypted_backup_where_it_is_told
- [x] Explanatory text per mode — evidence: views/backup.rs texts per mode
- [x] "Save to" / "Backup file" path field (default `Documents/FreeSpeak-YYYY-MM-DD.<ext>`) with "Browse…" (rfd save/open dialog filtered "FreeSpeak backup") — evidence: views/backup.rs path field + Browse (native dialog, path prompt when none)
- [x] "Passphrase" (and "Passphrase again" + minimum length help + checkbox "I understand: anyone with this file and its passphrase can be me." for backup) — evidence: views/backup.rs passphrase fields + understood check
- [x] Validation lines: "Use at least {} characters.", "The two passphrases differ." — evidence: views/backup.rs validation lines
- [x] "Save backup" / "Restore" and "Cancel"; "Working… this takes a few seconds." — evidence: views/backup.rs buttons and 'Working…'
- [x] Success: status "Backup saved to {} ({} files). Keep it and its passphrase somewhere safe." — evidence: tests/settings.rs the_backup_dialog_writes_an_encrypted_backup_where_it_is_told
- [x] Restore ready: "The backup is ready. FreeSpeak restarts to finish; your current data is kept in a folder beside it, named …before-restore." with "Restart now" (relaunches; error "FreeSpeak could not restart itself ({}). Close it and open it again to finish the restore."), "Later" (tooltip "The restore finishes the next time FreeSpeak starts."), "Cancel the restore" — evidence: views/backup.rs restore ready: Restart now / Later / Cancel the restore
- [x] Pending restore is finished at the next start (`finish_pending_restore`) — evidence: freespeak-cli gui.rs finish_pending_restore + 'The restore could not be finished:'

## 18. Path prompt dialog (`ui_path_prompt` app.rs:4994)

- [x] Fallback dialog when no native picker: titles "Send a file", "Choose an avatar", "Save attachment", "Export skin", "Import skin", "Publish a game file", "Add a GIF to your library" — evidence: views/path_prompt.rs ask_path: App::try_file_dialog Unsupported -> prompt, for every title (19c1dc11, engine 34540f3)
- [x] Text "Type or paste a path. You can also drop a file onto the window." with field (hint "/path/to/file"), "OK" and "Cancel" — evidence: views/path_prompt.rs texts, hint /path/to/file, OK / Cancel
- [x] Results: statuses "Saved {}", "Exported {}", "Skin imported." — evidence: model.rs save_attachment_to 'Saved {}', appearance.rs 'Exported {}', import 'Skin imported.'
- [x] Native pickers (rfd) used for images, any file and save-as (`pick_image`, `pick_any_file`, `save_file_dialog`) — evidence: App::try_file_dialog / file_dialog (Windows common dialog, Linux portal, Android picker)

## 19. Persistence and settings keys (`freespeak-core/src/settings.rs`)

Every key of `settings.txt` the GUI reads or writes. Each must still round-trip (same names, same values):

- [x] `display_name`, `name_is_custom` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `scan_enabled`, `scan_bin`, `scan_on_flag` (warn/block), `freshclam_mirror`, `freshclam_proxy` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `voice_mode` (vad/ptt/open), `voice_transport` (udp/tcp), `mic_device`, `speaker_device` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `noise_suppression`, `echo_cancellation`, `poor_connection` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `voice_bitrate`, `voice_fec_loss_pct`, `voice_jitter_ms`, `voice_delay` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `share_gpu`, `share_on_processor`, `share_height`, `share_fps`, `share_kbps` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `ring_hidden` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `ptt_key`, `mute_key`, `deafen_key` (window keybinds) — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `close_to_tray`, `tray_tip_shown`, `start_minimized`, `start_with_os` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `global_hotkeys`, `global_ptt_key`, `global_mute_key`, `global_deafen_key` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `show_timestamps`, `compact_chat`, `font_size`, `inline_images` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `auto_receive` (pictures/ask/all), `animate_gifs`, `reduced_motion` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `emoji_tone`, `emoji_recent` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `skin` (id; legacy `freespeak` reads as `forest`), `ui_font`, `mono_font`, `sharp_text`, `text_rendering` (auto/subpixel/grayscale) — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `language` (code) — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `gif_search_enabled`, `gif_search_via` (off/proxy/direct), `gif_search_provider`, `gif_search_proxy`, `gif_search_rating` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `link_previews` (off / sender fetches), `http_proxy` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `log_level`, `log_to_file` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `notify_on_message`, `notify_show_text` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `onboarded` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `renderer` (auto/hardware/software), `vsync`, `fps_cap`, `hw_decode` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `ui_scale` (percent) — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `markdown` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `sounds`, `sound_volume`, `sound_mention`, `sound_message`, `sound_voice` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] `history_days`, `chat_lines` — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting
- [x] Format is plain `key=value` lines, `#` comments, unknown keys ignored, written atomically; keep it readable by the existing egui build — evidence: same freespeak-core Settings parse/serialize, saved by Model::persist on every change; tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored + a_change_in_the_remedyui_window_changes_only_that_setting

## 20. Data directory files the GUI reads or writes

Default data dir: `%APPDATA%\FreeSpeak` (Windows), `$XDG_DATA_HOME/freespeak` or `~/.local/share/freespeak` (Linux), `~/Library/Application Support/FreeSpeak` (macOS), app-internal files dir on Android (`freespeak_core::default_data_dir`, `paths.rs:4`). Paths below are relative to it (`paths.rs DataDir`).

- [x] `settings.txt`: all settings above. Read `logic.rs load_or_init_settings`, written `logic.rs save_settings` via `app.rs persist` — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `identity.bin`: device identity and host flag (`logic.rs identity_is_host`; Settings tab visibility) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `roster.bin`: friends and spaces list (`Roster::load` app.rs:696, saved by roster calls in app.rs) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `spaces/<hex16>/`: one folder per space (hosted or joined): state, `host-settings.txt`, `host-space/`, rooms, history (`app.rs:5123`, `5473`, `Space dir()`) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `host-settings.txt` (device root and per space): host settings (`HostSettings::load/save`, `app.rs:682`, `persist_host`) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `friends/`: friend conversations and keys (`paths.rs friends`, `open_friend_dm`) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `shot-friend-bob/`: only created by the picture tour inside the data dir (`app.rs:9641`) — evidence: created only by the picture tour (tests/tour.rs / freespeak_ui::tour)
- [x] `avatars/`: cached avatar images by fingerprint (`avatar_tex` app.rs:816, `DataDir::avatar_file`) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `display-names.txt`: names seen per fingerprint — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `rooms/` (chat store), `messages.log`, `home/data`, `home/home.fsh`: message history and the home board (`paths.rs`) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `inbound/`, `transfers/`: received files and in-progress transfers (`save_attachment`, `apply_transfer`) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `skins/*.fskin`: user skins (listed in tiles, saved by "Save to skins folder", imported/exported; `logic.rs:72`, `app.rs:1323`, `4440`); built-in skins compiled in (`freespeak-core/src/skins.rs`), also copies in repo `skins/` — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored; skin.rs a_remedy_theme_comes_back_as_a_skin
- [x] `langs/*.flang`: user languages (`app.rs:677`, `3247`); shipped Spanish `lang/es.flang` compiled in; `lang/template.flang` lists every text — evidence: lang.rs every_shipped_language_is_valid_and_only_translates_real_texts, the_template_lists_every_text_the_app_can_show (template regenerated once at the end of the finish pass)
- [x] `fonts/*.ttf|*.otf`: user fonts (`app.rs:4287`, `theme.rs:452`) — evidence: fonts.rs reads fonts/ (b5aa61ba)
- [x] `stickers/*.fsa`: user stickers (`emoji.rs Art::ensure_loaded`, `app.rs:5916`) — evidence: emoji.rs the_sticker_folder_keeps_only_valid_stickers
- [x] `gifs/`: GIF library (and starred state); `host-space/gifs`: host-curated pack (`paths.rs gifs`, `host_gifs`, `import_gif_path`) — evidence: tests/gifs.rs the_library_lists_starred_first_and_removing_deletes_the_file
- [x] `giphy-key.bin`: GIPHY API key sealed with the local identity (`freespeak-core/src/giphy.rs:382-414`); never in `settings.txt` — evidence: tests/settings.rs chat_saves_privacy_scanning_and_the_giphy_key
- [x] `update-source.bin`: saved update URL and GitHub token (`update::load_stored_source`, `app.rs:699`) — evidence: tests/settings.rs about_keeps_the_update_source_sealed_and_shows_the_crypto_choices
- [x] `host-space/` including `game/` pack files and `gifs/` (`paths.rs`) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `host-bots/`, `bot-audit.log`, `bot-dm-allow.txt`: bots (`ui_host_roles`, "Recent bot actions") — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `invite.txt`, `invites.bin`, `admitted.bin`, `commits.bin`, `host-info.bin`, `node-kind`, `mls-state.bin`, `group-id.bin`: host and group state written by core (kept compatible, the GUI only triggers them) — evidence: same freespeak-core DataDir paths and code as the egui GUI (C's 19/20 audit, 3d2e1ad7); tests/upgrade.rs the_remedyui_window_keeps_everything_the_egui_version_stored
- [x] `logs/freespeak.log`: diagnostic log (`mod.rs:69`, `app.rs:4653`); `connections.log` in a space's folder (host "Log connections") — evidence: freespeak-cli gui.rs send_diagnostics_to(logs/freespeak.log); host Log connections (core)
- [x] `last-launch-error.txt`: renderer failure note (`app.rs:267`) — evidence: freespeak-cli gui.rs writes last-launch-error.txt (B: also panic capture and message box)
- [x] `update-trace.log` and the update resume marker (`logic.rs:338`, `UpdateResume`) — evidence: logic.rs trace_update / UpdateResume::update_resume_round_trips_and_expires; test-auto-update.flag restored (3d2e1ad7)
- [x] `e2e-argv.txt`: test marker (`logic.rs:224`) — evidence: logic.rs write_e2e_argv (gui.rs)
- [x] `*.fsbackup` backup file chosen by the user (`backup::EXTENSION`, `backup_ui.rs`), `…before-restore` folder next to the data dir after a restore — evidence: tests/settings.rs the_backup_dialog_writes_an_encrypted_backup_where_it_is_told; core backup::finish_pending_restore
- [x] Outside the data dir: `Documents/` default for backups; Linux `~/.config/autostart/freespeak.desktop`; Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value "FreeSpeak" — evidence: views/backup.rs default Documents; background.rs autostart file / HKCU Run

## 21. Built-in picture tour (`--shot-tour`, `tick_shot` app.rs:8867)

The tour is the best parity test: the new interface should offer the same screens. It writes these files (and one `skin-<id>.png` for each built-in skin):

- [x] 01-welcome, 02-name, 04-host-setup (first-run steps), 03-home — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 05-session, 06-settings-general, 07-settings-voice, 08-settings-chat, 12-settings-appearance, 10-settings-host, 11-settings-about (Advanced open) — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 09-gif-library, 09b-gif-giphy (made-up results, no network) — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 13-friends-dm — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 14-rooms-session, 15-room-create, 16-settings-host-rooms-simple, 17-settings-host-rooms-advanced — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 18-roles-permissions, 19-room-override — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 20-bot-in-space, 21-bot-permissions, 22-bot-card, 23-bot-link-warning, 24-bot-audit — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 25-emoji-chat, 26-emoji-picker, 27-sticker-picker, 28-emoji-complete — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 29-share-stage (real capture) or 29-share-stage-stand-in (still picture), 30-share-panel — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 31-settings-graphics — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 32-help, 33-help-search — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] 34-first-run-look, 35-first-run-voice, 36-first-run-ready — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)
- [x] skin-alien, skin-cyan, skin-dark, skin-deutan, skin-forest, skin-green, skin-light, skin-lime, skin-neutral, skin-orange, skin-protan, skin-purple, skin-tritan — evidence: port-evidence/after/{dark-en,light-en,dark-es,light-es,dark-en-narrow-960x600}/ and linux-wsl/tour/ (tests/tour.rs picture_tour; --shot-tour runs freespeak_ui::tour)

## 22. Languages

- [x] English (built in, code `en`) — evidence: lang.rs (English is the source text)
- [x] Spanish (shipped, `lang/es.flang`, name "Español") — evidence: lang/es.flang; port-evidence/after/dark-es/, light-es/; lang.rs every_shipped_language_is_valid_and_only_translates_real_texts
- [x] No German or other languages are shipped: others are user `.flang` files in `langs/` (up to 256), a file named like a shipped language replaces it — evidence: lang.rs a_language_file_is_read_and_bounded; settings_language picking_a_language_saves_it_and_the_page_speaks_it
- [x] Language file format: plain text, nothing executed (`freespeak-ui/src/lang.rs`, `docs/languages.md`); `lang/template.flang` is generated from the source texts and tested for being up to date — evidence: lang.rs the_template_lists_every_text_the_app_can_show (template regenerated once at the end)
- [x] First run picks the system language when offered (`lang::system_language`, `best_match`) — evidence: lang.rs the_system_language_finds_the_closest_offer; first-run test a_new_data_directory_starts_the_first_run_and_skipping_lands_on_home
- [x] Languages needing other fonts load a font with the language (`app.rs:666`) — evidence: fonts.rs load: the language's font joins as the fallback (b5aa61ba)
- [x] Right-to-left text: not handled specially in the egui UI (record what the new UI does) — evidence: the new UI lays the window out mirrored for a right-to-left language (A 64671246: .flang direction or code); lang.rs right_to_left_languages_are_known_by_code_or_said_in_the_file; docs/languages.md
- [x] Every text passes through `t()` / `tf!`; wording of the English strings is the key and must stay stable — evidence: lang.rs the_template_lists_every_text_the_app_can_show (every t()/tf! text is in the template)

## 23. Platforms

- [x] Windows (primary): tray, balloon, global hotkeys, start with Windows, Mesa software fallback, Authenticode-verified updates, window and display capture, console attach for CLI subcommands — evidence: port-evidence/after/{dark-en,...}/ Windows tours; tray, toast, hotkeys, autostart in background.rs/app.rs; Mesa fallback replaced by RemedyUI's CPU renderer (no OpenGL); Authenticode updates in core; window and display capture (freespeak-video)
- [x] Linux X11: tray (SNI or XEmbed), global hotkeys, XDG autostart, desktop notification. screen share capture (owner decision 2026-11-19: added beyond the egui app; X11 MIT-SHM/Composite, Wayland portal + PipeWire, GStreamer H.264, libpulse per-program sound) — evidence: port-evidence/after/linux-wsl/ (x11-session, x11-xembed-menu, x11-hidden, x11-xembed-shown-again, tour/); Linux share both ways tested in WSL (share::tests a_real_share, A)
- [x] Linux Wayland: no global hotkeys and no X11-id hide/show (documented limits); tray via StatusNotifierItem — evidence: docs/wiki/notifications.md and keyboard-shortcuts.md (Wayland limits, A 1c181fac); Wayland hide minimizes (fix/freespeak-wayland-hide)
- [x] Android: `android_main` entry, no window options, internal data path, runtime permissions, voice foreground service and notification actions, APK update install (`install_apk`), invite via intent extra (fills the invite box only in normal builds), no screen capture — open: Android pass — evidence: Android recheck on the API 30 emulator: android_main runs (30-38); data path /data/user/0/app.freespeak.FreeSpeak/files shown in Settings; permissions and voice notification as above; invite intent extra fills the Join box without joining (38-recheck-invite-intent-extra-fills-join-box.png); no screen-share control in voice (35); update found (17-update-found.png); the APK install handoff to the system installer (model.rs install_apk path) is read in code, not run end to end, because that needs a signed release; upgrade 0.2.0 -> 0.3.0 keeps the profile (30, 31); hardware Back works after RemedyUI fix/android-keys 7096895
- [ ] macOS: no tray or global hotkeys; release signing doc only — open: not checked: no macOS build or run in this pass
- [x] The same binary also serves the CLI (`host`, `relay`, `join`, `bot`, `chat`, `voice`) — evidence: freespeak-cli lib.rs routes subcommands unchanged (cli smoke in the workspace run, A: 69 suites ok)
- [x] App icon: the chain-break icon in window, taskbar, tray, notifications, installer, exe, Linux/macOS packages and Android launcher — evidence: B: branding/icon everywhere (d5914205 and remedyui-icon); Android launcher in the Android pass

## 24. Quality checks the old interface already covered (verify in the new one)

- [x] Nothing drawn outside the window at the smallest size (960x600) on every screen above — evidence: port-evidence/after/dark-en-narrow-960x600/ (all 50 pictures); tests/a11y.rs every_screen_passes_the_audit_wide_and_narrow (OffWindow)
- [x] Hover tooltips and menus stay on screen near the edges — evidence: engine place_near_within keeps tooltips and menus inside the window; a11y audit OffWindow
- [x] Keyboard: Tab and Shift+Tab move focus, Space/Enter press the focused button — evidence: tests/a11y.rs every_screen_passes_the_audit_wide_and_narrow (focus ring, reachable actions); message toolbar by keyboard (87bf7f7b)
- [x] Long names, long messages and many rooms/members scroll instead of clipping — evidence: scrolling lists everywhere (chat_list, rooms scroll, home board); narrow tour pictures
- [x] Zoom 80% to 150% usable; 50% to 300% accepted — evidence: app.rs zoom keys clamp 50-300; tests/settings_language.rs the_window_takes_the_interface_size_and_follows_a_change
- [x] Reduce-motion and Play-animated-GIFs settings respected on every animated element — evidence: App::set_reduce_motion (engine 59ad2a5) + GIF animate settings in chat/gifs
- [x] Colour-blind skins (deutan, protan, tritan) keep state colours distinguishable — evidence: port-evidence/after/*/skin-deutan.png, skin-protan.png, skin-tritan.png; settings every_screen_passes_the_accessibility_audit_in_every_skin
- [x] Right-to-left and long German/Spanish strings do not break layouts (Spanish is shipped, see `before/dark-es/`) — evidence: port-evidence/after/dark-es/, light-es/ (long Spanish strings), RTL mirrored layout (A 64671246)

## "Before" pictures (`port-evidence/before/`)

Each folder holds the full tour (37 numbered pictures plus 13 skin pictures) taken from the shipped egui build:

- `dark-en/` (default skin Dark Forest, English, 1080x760)
- `light-en/` (`skin=light`, English)
- `dark-es/` (Spanish, the only shipped translation)
- `dark-en-narrow-960x600/` (smallest allowed window)
