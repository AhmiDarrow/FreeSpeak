//! Android activity entry, the test builds' intent extras, and APK updates.
//!
//! The activity is RemedyUI's (`dev.remedyui.android.RemedyActivity`). Runtime permissions,
//! notifications and keeping voice running out of sight are RemedyUI's too, used by
//! `freespeak_ui::background` (see `docs/android.md`).

use std::path::{Path, PathBuf};

use android_activity::AndroidApp;
use jni::objects::{JByteArray, JObject, JString, JValue};
use jni::sys::jobject;
use jni::{jni_sig, jni_str, Env, JavaVM};

pub const APP_ID: &str = "app.freespeak.FreeSpeak";

/// The activity's entry point (RemedyActivity is a NativeActivity). The shared object is `libfreespeak.so`.
#[no_mangle]
fn android_main(app: AndroidApp) {
    // RemedyUI draws the window on this activity.
    freespeak_ui::android_attach(app.clone());
    // Android recreates the activity in the same process and calls this again: the update
    // installer must reach the live activity, never the first (destroyed) one.
    *APP.lock().unwrap_or_else(|e| e.into_inner()) = Some(app.clone());
    // The environment is set once per process: later calls run while other threads live.
    static SETUP: std::sync::Once = std::sync::Once::new();
    SETUP.call_once(|| setup_process(&app));
    run_activity(&app);
    // This activity is done; drop it unless a newer one already took its place.
    let mut slot = APP.lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().is_some_and(|a| a.activity_as_ptr() == app.activity_as_ptr()) {
        *slot = None;
    }
}

/// Process-wide setup, before any other thread exists: environment variables, hooks, assets.
fn setup_process(app: &AndroidApp) {
    freespeak_core::update::set_android_https(update_https);
    // In-app updates land in the app's own files/updates folder (the FileProvider's only
    // path), which the package installer reads through a content URI. Never the external
    // folder: on Android 8 and 9 any app with storage access may write there, and could
    // swap the APK between the check and the install.
    if let Some(dir) = app.internal_data_path() {
        std::env::set_var("FREESPEAK_UPDATE_ANDROID_OUT", dir.join("updates").join("update.apk"));
        // Rust otherwise stages under /data/local/tmp, which apps cannot write.
        let tmp = dir.join("tmp");
        let _ = std::fs::create_dir_all(&tmp);
        std::env::set_var("TMPDIR", tmp);
    }
    freespeak_ui::background::set_update_installer(|apk| match current_app() {
        Some(app) => install_apk(&app, &apk.to_path_buf()),
        None => Err("the activity is not running".into()),
    });
    freespeak_ui::background::set_put_away(|| {
        let moved = current_app().and_then(|app| {
            with_jni(&app, |env, activity| {
                env.call_method(&activity, jni_str!("moveTaskToBack"), jni_sig!("(Z)Z"), &[JValue::Bool(true)])?.z()
            })
        });
        moved == Some(true)
    });
    android_logger_stub();
    if let Some(p) = app.internal_data_path() {
        // SAFETY: single-threaded at startup, before other threads exist.
        std::env::set_var("FREESPEAK_DATA", &p);
        unpack_theme_assets(app, &p);
    }
    let test_extra = |name: &str| test_extra(app, name);
    // `am start` does not pass the shell environment into the app.
    if let Some(audio) = test_extra("freespeak_audio") {
        std::env::set_var("FREESPEAK_AUDIO", audio);
    }
    if let Some(flag) = test_extra("freespeak_emulator_host") {
        std::env::set_var("FREESPEAK_EMULATOR_HOST", flag);
    }
    if let Some(flag) = test_extra("freespeak_voice_stats") {
        std::env::set_var("FREESPEAK_VOICE_STATS", flag);
    }
    // The in-app update from a local releases server whose manifest is signed with a test
    // key: the whole path, check to the package installer, without a published release.
    if let Some(url) = test_extra("freespeak_releases_url") {
        std::env::set_var("FREESPEAK_RELEASES_URL", url);
    }
    if let Some(hex) = test_extra("freespeak_update_pub_hex") {
        std::env::set_var("FREESPEAK_UPDATE_ALLOW_PUB_OVERRIDE", "1");
        std::env::set_var("FREESPEAK_UPDATE_PUB_HEX", hex);
    }
    if let Some(secs) = test_extra("freespeak_voice_secs") {
        std::env::set_var("FREESPEAK_SMOKE_VOICE_SECS", secs);
    }
}

/// The activity is exported so the launcher can start it, which means any
/// app on the device can start it with extras of its choosing. Extras that
/// run commands, change the environment or join without a tap are read
/// only in a build made for the release tests. In a build people use the
/// only extra honoured is an invite, and it only fills the invite box.
fn test_extra(app: &AndroidApp, name: &str) -> Option<String> {
    if freespeak_core::update::CI_HOOKS { intent_extra(app, name) } else { None }
}

/// One activity's run: the test builds' commands, else the window.
fn run_activity(app: &AndroidApp) {
    let app = app.clone();
    let test_extra = |name: &str| test_extra(&app, name);
    let cmd = test_extra("freespeak_cmd").unwrap_or_default();
    let data = std::env::var("FREESPEAK_DATA").unwrap_or_else(|_| {
        app.internal_data_path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("/data/data/{APP_ID}/files"))
    });
    let out = PathBuf::from(&data).join("last-cmd.txt");
    if cmd.contains("--version") || cmd == "version" {
        let msg = format!("FreeSpeak {}", freespeak_core::update::app_version());
        report(&app, &out, &msg);
        return;
    }
    if cmd.contains("--pair-smoke") {
        let result = freespeak_core::pair_smoke::run(&PathBuf::from(&data))
            .unwrap_or_else(|e| format!("error: {e}"));
        report(&app, &out, &result);
        return;
    }
    if cmd.contains("--two-pc-smoke") {
        let result = freespeak_core::pair_smoke::run_two_pc(&PathBuf::from(&data))
            .unwrap_or_else(|e| format!("error: {e}"));
        report(&app, &out, &result);
        return;
    }
    if cmd.contains("room-smoke") {
        let invite = intent_extra(&app, "freespeak_invite").unwrap_or_default();
        let name = intent_extra(&app, "freespeak_name").unwrap_or_else(|| "Android".into());
        let expect = intent_extra(&app, "freespeak_expect")
            .and_then(|s| s.parse().ok())
            .unwrap_or(3);
        let timeout = intent_extra(&app, "freespeak_timeout")
            .and_then(|s| s.parse().ok())
            .unwrap_or(180);
        if invite.is_empty() {
            report(&app, &out, "error: missing freespeak_invite");
            return;
        }
        let opts = freespeak_core::room_smoke::RoomSmokeOpts {
            data_dir: PathBuf::from(&data),
            invite,
            name,
            tcp: true,
            expect_peers: expect,
            timeout: std::time::Duration::from_secs(timeout),
        };
        match freespeak_core::room_smoke::run_client(opts) {
            Ok(r) => {
                let line = r.to_line();
                if r.is_ok(expect) {
                    report(&app, &out, &line);
                } else {
                    report(
                        &app,
                        &out,
                        &format!("error: room-smoke assertions failed: {line}"),
                    );
                }
            }
            Err(e) => {
                report(&app, &out, &format!("error: {e}"));
            }
        }
        return;
    }
    if cmd.contains("--apply-update") {
        match freespeak_core::update::apply_update(
            &PathBuf::from(&data),
            freespeak_core::update::app_version(),
        ) {
            Ok(rel) => {
                report(&app, &out, &format!("applied {}", rel.tag));
                if let Ok(apk) = std::env::var("FREESPEAK_UPDATE_ANDROID_OUT") {
                    let _ = install_apk(&app, &PathBuf::from(apk));
                }
            }
            Err(e) => {
                report(&app, &out, &format!("error: {e}"));
            }
        }
        return;
    }
    let mut args = Vec::new();
    if !cmd.trim().is_empty() && !cmd.contains("--pair-smoke") {
        args.extend(cmd.split_whitespace().map(|s| s.to_string()));
    }
    if test_extra("freespeak_auto_join").is_some()
        && !args.iter().any(|a| a == "--auto-join")
    {
        args.push("--auto-join".into());
    }
    // Any app may start this activity with extras or a link: take only what is an invite.
    // shortcut: a link that arrives while the activity runs (singleTask's onNewIntent) is not
    // read; RemedyActivity would have to call setIntent or hand it over.
    let invite = intent_extra(&app, "freespeak_invite")
        .filter(|v| crate::is_invite_text(v))
        .or_else(|| intent_data(&app).filter(|v| crate::is_invite_text(v)));
    if let Some(invite) = invite {
        let has_invite = args
            .iter()
            .any(|a| a == "--invite" || a.starts_with("--invite="));
        if !has_invite {
            args.push("--invite".into());
            args.push(invite);
        }
    }
    if let Err(e) = crate::entry_from(args) {
        report(&app, &out, &format!("error: {e}"));
        eprintln!("error: {e}");
    }
}

#[link(name = "log")]
extern "C" {
    fn __android_log_write(
        prio: i32,
        tag: *const std::ffi::c_char,
        text: *const std::ffi::c_char,
    ) -> i32;
}

/// The built-in themes' art ships in the package's assets (pack/android/app/build.gradle), and
/// the program reads it from files: it is unpacked into the app's own folder once per version
/// and named by `FREESPEAK_ASSETS` (`freespeak_ui::themes::common::install_assets_dirs`).
fn unpack_theme_assets(app: &AndroidApp, data: &std::path::Path) {
    let root = data.join("assets");
    let stamp = root.join(".version");
    let ver = env!("CARGO_PKG_VERSION");
    if std::fs::read_to_string(&stamp).ok().as_deref() != Some(ver) {
        let am = app.asset_manager();
        // The stamp is written only when every file was, so a cut-off unpack (a full disk) is
        // tried again on the next start.
        let mut whole = true;
        // Files the package has, per theme folder; a folder that could not be listed is left as it is.
        let mut shipped = std::collections::HashMap::new();
        // shortcut: one folder level per theme (AssetDir lists files only); nest deeper when a
        // theme's art needs folders.
        for theme in freespeak_ui::themes::all() {
            let dir = format!("themes/{}", theme.id);
            let Some(list) = std::ffi::CString::new(dir.clone()).ok().and_then(|c| am.open_dir(&c)) else {
                whole = false;
                shipped.insert(theme.id.to_string(), None);
                continue;
            };
            let out = root.join(&dir);
            whole &= std::fs::create_dir_all(&out).is_ok();
            let mut names = std::collections::HashSet::new();
            for name in list {
                let Ok(name) = name.into_string() else { continue };
                if name.starts_with('.') || name.contains('/') {
                    continue;
                }
                names.insert(name.clone());
                let Some(mut asset) = std::ffi::CString::new(format!("{dir}/{name}")).ok().and_then(|c| am.open(&c)) else {
                    whole = false;
                    continue;
                };
                let mut bytes = Vec::new();
                whole &= std::io::Read::read_to_end(&mut asset, &mut bytes).is_ok()
                    && std::fs::write(out.join(&name), bytes).is_ok();
            }
            shipped.insert(theme.id.to_string(), Some(names));
        }
        // Take away what this version no longer ships: whole theme folders, and files in a theme.
        if let Ok(dirs) = std::fs::read_dir(root.join("themes")) {
            for d in dirs.flatten() {
                let id = d.file_name().to_string_lossy().into_owned();
                match shipped.get(&id) {
                    None => whole &= std::fs::remove_dir_all(d.path()).is_ok(),
                    Some(None) => {}
                    Some(Some(names)) => {
                        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
                            if !names.contains(&*f.file_name().to_string_lossy()) {
                                let p = f.path();
                                whole &= (if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) }).is_ok();
                            }
                        }
                    }
                }
            }
        }
        if whole {
            let _ = std::fs::write(&stamp, ver);
        }
    }
    // SAFETY: single-threaded at startup, before other threads exist.
    std::env::set_var("FREESPEAK_ASSETS", &root);
}

/// Record a command result where CI can read it from a release (not
/// debuggable) APK: the app's private file, the app-specific external
/// folder, and logcat under the `FreeSpeakCmd` tag (one line per message).
fn report(app: &AndroidApp, out: &std::path::Path, text: &str) {
    let _ = std::fs::write(out, text);
    if let Some(ext) = app.external_data_path() {
        let _ = std::fs::create_dir_all(&ext);
        let _ = std::fs::write(ext.join("last-cmd.txt"), text);
    }
    let one_line = text.replace(['\n', '\r'], " ").replace('\0', " ");
    if let (Ok(tag), Ok(msg)) = (
        std::ffi::CString::new("FreeSpeakCmd"),
        std::ffi::CString::new(one_line),
    ) {
        // SAFETY: both pointers are valid NUL-terminated strings for the call.
        unsafe {
            __android_log_write(4, tag.as_ptr(), msg.as_ptr());
        }
    }
}

fn android_logger_stub() {
    // NativeActivity has no stdout console; errors go to logcat via stderr
    // when the app is started with `adb shell`.
}

fn with_jni<T>(
    app: &AndroidApp,
    f: impl FnOnce(&mut Env, JObject) -> jni::errors::Result<T>,
) -> Option<T> {
    let ptr = app.vm_as_ptr() as *mut jni::sys::JavaVM;
    if ptr.is_null() {
        return None;
    }
    // SAFETY: AndroidApp gives a live JavaVM for the process lifetime.
    let vm = unsafe { JavaVM::from_raw(ptr) };
    let raw = app.activity_as_ptr() as jobject;
    vm.attach_current_thread(|env| {
        // SAFETY: the Activity jobject is a global owned by the NativeActivity.
        let activity = unsafe { JObject::from_raw(env, raw) };
        f(env, activity)
    })
    .ok()
}

fn intent_extra(app: &AndroidApp, name: &str) -> Option<String> {
    with_jni(app, |env, activity| {
        let intent = env
            .call_method(
                &activity,
                jni_str!("getIntent"),
                jni_sig!("()Landroid/content/Intent;"),
                &[],
            )?
            .l()?;
        let jname = env.new_string(name)?;
        let value = env.call_method(
            &intent,
            jni_str!("getStringExtra"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
            &[JValue::Object(&jname)],
        )?;
        let obj = value.l()?;
        if obj.is_null() {
            return Ok(String::new());
        }
        let s = env.cast_local::<JString>(obj)?;
        s.try_to_string(env)
    })
    .filter(|s| !s.is_empty())
}

/// The link the activity was opened with (a VIEW intent's data), as text.
fn intent_data(app: &AndroidApp) -> Option<String> {
    with_jni(app, |env, activity| {
        let intent = env
            .call_method(&activity, jni_str!("getIntent"), jni_sig!("()Landroid/content/Intent;"), &[])?
            .l()?;
        if intent.is_null() {
            return Ok(String::new());
        }
        let uri = env
            .call_method(&intent, jni_str!("getDataString"), jni_sig!("()Ljava/lang/String;"), &[])?
            .l()?;
        if uri.is_null() {
            return Ok(String::new());
        }
        let s = env.cast_local::<JString>(uri)?;
        s.try_to_string(env)
    })
    .filter(|s| !s.is_empty())
}

/// The live activity, for the update installer the window calls later; replaced each time
/// Android recreates the activity.
static APP: std::sync::Mutex<Option<AndroidApp>> = std::sync::Mutex::new(None);

fn current_app() -> Option<AndroidApp> {
    APP.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn update_https(
    method: &str,
    url: &str,
    headers: &[String],
    cap: u64,
    dest: Option<&Path>,
    timeout: u32,
) -> freespeak_core::error::Result<Vec<u8>> {
    use freespeak_core::error::Error;
    let app = current_app().ok_or_else(|| Error::storage("the Android activity is not running"))?;
    let mut failure = None;
    let result = with_jni(&app, |env, activity| {
        let call = |env: &mut Env| -> jni::errors::Result<Vec<u8>> {
            let helper = jni::refs::LoaderContext::FromObject(&activity).load_class(
                env,
                jni_str!("app.freespeak.FreeSpeak.UpdateInstaller"),
                false,
            )?;
            let method = env.new_string(method)?;
            let url = env.new_string(url)?;
            let agent = env.new_string(freespeak_core::update::USER_AGENT)?;
            let args = env.new_object_array(headers.len() as i32, jni_str!("java/lang/String"), JObject::null())?;
            for (i, header) in headers.iter().enumerate() {
                let header = env.new_string(header)?;
                env.set_object_array_element(&args, i, &header)?;
            }
            let path = match dest {
                Some(path) => env.new_string(path.to_string_lossy())?.into(),
                None => JObject::null(),
            };
            let bytes = env.call_static_method(
                &helper,
                jni_str!("fetch"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;JLjava/lang/String;I)[B"),
                &[
                    JValue::Object(&method), JValue::Object(&url), JValue::Object(&agent),
                    JValue::Object(&args), JValue::Long(cap as i64), JValue::Object(&path),
                    JValue::Int(timeout as i32),
                ],
            )?.l()?;
            let bytes = env.cast_local::<JByteArray>(bytes)?;
            env.convert_byte_array(&bytes)
        };
        match call(env) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) => {
                failure = pending_exception(env).or_else(|| Some(error.to_string()));
                Ok(None)
            }
        }
    });
    result.flatten().ok_or_else(|| Error::storage(format!(
        "Android update request failed: {}",
        failure.as_deref().unwrap_or("no Java VM"),
    )))
}

pub fn install_apk(app: &AndroidApp, apk: &PathBuf) -> Result<(), String> {
    // The same APK the signed manifest named, checked again right before it is handed over.
    freespeak_core::update_manifest::check_android_package(apk).map_err(|e| e.to_string())?;
    let mut why = String::new();
    let started = with_jni(app, |env, activity| {
        let run = |env: &mut Env| -> jni::errors::Result<()> {
            // The update runs on a thread Rust started, where FindClass sees only the
            // system's classes: FreeSpeak's own come from the activity's class loader.
            let helper = jni::refs::LoaderContext::FromObject(&activity).load_class(
                env,
                jni_str!("app.freespeak.FreeSpeak.UpdateInstaller"),
                false,
            )?;
            let path = env.new_string(apk.to_string_lossy())?;
            env.call_static_method(
                &helper,
                jni_str!("install"),
                jni_sig!("(Landroid/app/Activity;Ljava/lang/String;)V"),
                &[JValue::Object(&activity), JValue::Object(&path)],
            )?;
            Ok(())
        };
        let out = run(env);
        if let Err(e) = &out {
            why = pending_exception(env).unwrap_or_else(|| e.to_string());
        }
        Ok(out.is_ok())
    });
    match started {
        Some(true) => Ok(()),
        Some(false) => Err(format!("failed to start the Android package installer: {why}")),
        None => Err("failed to start the Android package installer: no Java VM".into()),
    }
}

/// The Java exception a failed call left pending, as Java describes it, cleared so the
/// thread can go on calling Java.
fn pending_exception(env: &mut Env) -> Option<String> {
    let ex = env.exception_occurred()?;
    env.exception_clear();
    let text = env.call_method(&ex, jni_str!("toString"), jni_sig!("()Ljava/lang/String;"), &[]).ok()?.l().ok()?;
    if text.is_null() {
        return None;
    }
    let text = env.cast_local::<JString>(text).ok()?;
    text.try_to_string(env).ok()
}
