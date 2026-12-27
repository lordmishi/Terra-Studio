// Terra Studio: a local desktop toolkit for YouTube creators.
// Serves the UI on 127.0.0.1, shows it in its own WebView2 window (browser fallback), proxies
// generation requests to the Anthropic Messages API with the user's own key,
// and imports YouTube Studio CSV/ZIP exports. Everything is stored per user
// in %APPDATA%\TerraStudio.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![recursion_limit = "256"]

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response, Server};

mod cli_ai;
mod clip;
mod facebook;
mod film;
mod look;
mod flow;
mod geminitts;
mod stock;
mod store;
mod voicestudio;

const PAGE: &str = concat!(
    include_str!("../assets/head.part"),
    include_str!("../assets/style.part"),
    include_str!("../assets/mid.part"),
    include_str!("../assets/body.part"),
    include_str!("../assets/tail.part")
);
const PORTS: [u16; 4] = [47815, 47816, 47817, 47818];
const API_URL: &str = "https://api.anthropic.com/v1/messages";
const API_VERSION: &str = "2026-10-21";
const MODELS: [&str; 3] = ["claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5"];

/// A model saved by an older version, as its successor. The prices are the same.
fn current_model(m: &str) -> &str {
    match m {
        "claude-opus-5-5" => MODELS[0],
        "claude-sonnet-5-5" => MODELS[1],
        m => m,
    }
}
/// Seconds without a heartbeat from the window before the app exits.
const IDLE_EXIT_SECS: u64 = 180;
const MAX_UPLOAD: u64 = 60 * 1024 * 1024;
/// One saved result. "work" holds every video's details in one value and grows with the channel.
const MAX_LAST: u64 = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Config {
    /// Plaintext key, in memory only. On Windows it is written to disk
    /// encrypted (`api_key_dpapi`); older plaintext files are migrated on load.
    #[serde(skip_serializing_if = "String::is_empty")]
    api_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    api_key_dpapi: String,
    /// "claude", "gemini", "antigravity_cli", "claude_cli", "gemini_cli", "manual", or "".
    provider: String,
    #[serde(default)]
    antigravity_cli_model: String,
    #[serde(default)]
    antigravity_cli_fast_model: String,
    #[serde(default)]
    claude_cli_model: String,
    /// Claude Code follows the ANTHROPIC_ settings in Windows, such as a router's address, instead of the user's own login.
    claude_router: bool,
    /// Claude and Antigravity do not take over from each other.
    no_stand_in: bool,
    #[serde(default)]
    gemini_cli_model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    gemini_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    gemini_key_dpapi: String,
    /// Gemini model id such as "gemini-x-flash"; empty picks the newest Flash.
    gemini_model: String,
    /// Separate Gemini key for images: image models need a billed project,
    /// while the text key above can stay on the free tier.
    #[serde(skip_serializing_if = "String::is_empty")]
    image_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    image_key_dpapi: String,
    image_model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    eleven_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    eleven_key_dpapi: String,
    eleven_voice: String,
    eleven_voice_name: String,
    eleven_model: String,
    /// "eleven", "voicestudio", or "gemini" (Gemini 3.8 Flash TTS + Voice Design).
    voice_provider: String,
    voicestudio_url: String,
    voicestudio_voice: String,
    voicestudio_voice_name: String,
    voicestudio_model: String,
    gemini_tts_voice: String,
    gemini_tts_voice_name: String,
    gemini_tts_model: String,
    gemini_tts_style: String,
    /// Line-based "term = phonetic" pronunciation rules applied before sending text to any TTS engine.
    #[serde(default)]
    pronunciations: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pexels_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pexels_key_dpapi: String,
    /// "gemini" (default) or "flow": who makes thumbnail images.
    image_provider: String,
    /// "flow": built-in Google Flow makes video clips from Flow prompts.
    clip_provider: String,
    /// YouTube (Google OAuth "Desktop app" client the user creates in Google Cloud).
    yt_client_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    yt_secret: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    yt_secret_dpapi: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    yt_refresh: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    yt_refresh_dpapi: String,
    yt_channel: String,
    yt_synced: u64,
    /// Google ended the permission (every 7 days while the Google app is in Testing).
    yt_expired: bool,
    /// Facebook Page (Meta Graph API v22.0).
    fb_app_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    fb_app_secret: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    fb_app_secret_dpapi: String,
    fb_page_id: String,
    fb_page_name: String,
    #[serde(default)]
    ig_user_id: String,
    #[serde(default)]
    ig_username: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    fb_page_token: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    fb_page_token_dpapi: String,
    fb_synced: u64,
    model: String,
    effort: String,
    profile: Value,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            api_key: String::new(),
            api_key_dpapi: String::new(),
            provider: String::new(),
            antigravity_cli_model: String::new(),
            antigravity_cli_fast_model: String::new(),
            claude_cli_model: String::new(),
            claude_router: false,
            no_stand_in: false,
            gemini_cli_model: String::new(),
            gemini_key: String::new(),
            gemini_key_dpapi: String::new(),
            gemini_model: String::new(),
            image_key: String::new(),
            image_key_dpapi: String::new(),
            image_model: String::new(),
            eleven_key: String::new(),
            eleven_key_dpapi: String::new(),
            eleven_voice: String::new(),
            eleven_voice_name: String::new(),
            eleven_model: String::new(),
            voice_provider: String::new(),
            voicestudio_url: String::new(),
            voicestudio_voice: String::new(),
            voicestudio_voice_name: String::new(),
            voicestudio_model: String::new(),
            gemini_tts_voice: String::new(),
            gemini_tts_voice_name: String::new(),
            gemini_tts_model: String::new(),
            gemini_tts_style: String::new(),
            pronunciations: String::new(),
            pexels_key: String::new(),
            pexels_key_dpapi: String::new(),
            image_provider: String::new(),
            clip_provider: String::new(),
            yt_client_id: String::new(),
            yt_secret: String::new(),
            yt_secret_dpapi: String::new(),
            yt_refresh: String::new(),
            yt_refresh_dpapi: String::new(),
            yt_channel: String::new(),
            yt_synced: 0,
            yt_expired: false,
            fb_app_id: String::new(),
            fb_app_secret: String::new(),
            fb_app_secret_dpapi: String::new(),
            fb_page_id: String::new(),
            fb_page_name: String::new(),
            ig_user_id: String::new(),
            ig_username: String::new(),
            fb_page_token: String::new(),
            fb_page_token_dpapi: String::new(),
            fb_synced: 0,
            model: MODELS[1].into(),
            effort: "medium".into(),
            profile: json!({}),
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn app_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("TerraStudio");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(data)?;
    // Without this a power cut right after the rename can leave an empty file.
    f.sync_all()?;
    drop(f);
    let mut tries = 0;
    loop {
        match fs::rename(&tmp, path) {
            // Antivirus can hold the old file open for a moment on Windows.
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && tries < 8 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(60));
            }
            done => return done,
        }
    }
}

fn load_config(dir: &Path) -> Config {
    let mut c: Config = store::read(dir, "config.json")
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    // KIE.ai was removed: a choice saved before that goes back to automatic, or Settings would show an empty menu.
    for p in [&mut c.provider, &mut c.image_provider, &mut c.clip_provider] {
        if p == "kie" {
            p.clear();
        }
    }
    // A key still in plaintext comes from an older version or a failed encryption.
    let had_plain = !c.api_key.is_empty() || !c.gemini_key.is_empty() || !c.image_key.is_empty() || !c.eleven_key.is_empty()
        || !c.pexels_key.is_empty() || !c.yt_secret.is_empty() || !c.yt_refresh.is_empty()
        || !c.fb_app_secret.is_empty() || !c.fb_page_token.is_empty();
    let open = |enc: &str| from_hex(enc).and_then(|b| secret::unprotect(&b)).unwrap_or_default();
    if !c.api_key_dpapi.is_empty() {
        c.api_key = open(&c.api_key_dpapi);
    }
    if !c.gemini_key_dpapi.is_empty() {
        c.gemini_key = open(&c.gemini_key_dpapi);
    }
    if !c.image_key_dpapi.is_empty() {
        c.image_key = open(&c.image_key_dpapi);
    }
    if !c.eleven_key_dpapi.is_empty() {
        c.eleven_key = open(&c.eleven_key_dpapi);
    }
    if !c.pexels_key_dpapi.is_empty() {
        c.pexels_key = open(&c.pexels_key_dpapi);
    }
    if !c.yt_secret_dpapi.is_empty() {
        c.yt_secret = open(&c.yt_secret_dpapi);
    }
    if !c.yt_refresh_dpapi.is_empty() {
        c.yt_refresh = open(&c.yt_refresh_dpapi);
    }
    if !c.fb_app_secret_dpapi.is_empty() {
        c.fb_app_secret = open(&c.fb_app_secret_dpapi);
    }
    if !c.fb_page_token_dpapi.is_empty() {
        c.fb_page_token = open(&c.fb_page_token_dpapi);
    }
    if had_plain && secret::AVAILABLE {
        let _ = save_config(dir, &c);
    }
    c.model = current_model(&c.model).to_string();
    c
}

/// Writes config.json with the API key encrypted for the current Windows user.
fn save_config(dir: &Path, c: &Config) -> Result<(), String> {
    let mut disk = c.clone();
    disk.api_key_dpapi.clear();
    disk.gemini_key_dpapi.clear();
    disk.image_key_dpapi.clear();
    disk.eleven_key_dpapi.clear();
    disk.pexels_key_dpapi.clear();
    disk.yt_secret_dpapi.clear();
    disk.yt_refresh_dpapi.clear();
    disk.fb_app_secret_dpapi.clear();
    disk.fb_page_token_dpapi.clear();
    for (plain, enc) in [
        (&c.yt_secret, &mut disk.yt_secret_dpapi),
        (&c.yt_refresh, &mut disk.yt_refresh_dpapi),
        (&c.fb_app_secret, &mut disk.fb_app_secret_dpapi),
        (&c.fb_page_token, &mut disk.fb_page_token_dpapi),
    ] {
        if !plain.is_empty() {
            if let Some(e) = secret::protect(plain.as_bytes()) {
                *enc = to_hex(&e);
            }
        }
    }
    if !disk.yt_secret_dpapi.is_empty() {
        disk.yt_secret.clear();
    }
    if !disk.yt_refresh_dpapi.is_empty() {
        disk.yt_refresh.clear();
    }
    if !disk.fb_app_secret_dpapi.is_empty() {
        disk.fb_app_secret.clear();
    }
    if !disk.fb_page_token_dpapi.is_empty() {
        disk.fb_page_token.clear();
    }
    if !c.eleven_key.is_empty() {
        if let Some(enc) = secret::protect(c.eleven_key.as_bytes()) {
            disk.eleven_key_dpapi = to_hex(&enc);
            disk.eleven_key.clear();
        }
    }
    if !c.pexels_key.is_empty() {
        if let Some(enc) = secret::protect(c.pexels_key.as_bytes()) {
            disk.pexels_key_dpapi = to_hex(&enc);
            disk.pexels_key.clear();
        }
    }
    if !c.api_key.is_empty() {
        if let Some(enc) = secret::protect(c.api_key.as_bytes()) {
            disk.api_key_dpapi = to_hex(&enc);
            disk.api_key.clear();
        }
    }
    if !c.gemini_key.is_empty() {
        if let Some(enc) = secret::protect(c.gemini_key.as_bytes()) {
            disk.gemini_key_dpapi = to_hex(&enc);
            disk.gemini_key.clear();
        }
    }
    if !c.image_key.is_empty() {
        if let Some(enc) = secret::protect(c.image_key.as_bytes()) {
            disk.image_key_dpapi = to_hex(&enc);
            disk.image_key.clear();
        }
    }
    let bytes = serde_json::to_vec_pretty(&disk).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("config.json"), &bytes).map_err(|e| e.to_string())
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Windows DPAPI: data encrypted this way can only be decrypted by the same
/// Windows user account, so a copied config.json does not leak the key.
#[cfg(windows)]
mod secret {
    use std::ffi::c_void;
    pub const AVAILABLE: bool = true;
    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(input: *const Blob, descr: *const u16, entropy: *const Blob, reserved: *mut c_void,
            prompt: *mut c_void, flags: u32, output: *mut Blob) -> i32;
        fn CryptUnprotectData(input: *const Blob, descr: *mut *mut u16, entropy: *const Blob, reserved: *mut c_void,
            prompt: *mut c_void, flags: u32, output: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    fn run(input: &[u8], encrypt: bool) -> Option<Vec<u8>> {
        let inp = Blob { len: input.len() as u32, data: input.as_ptr() as *mut u8 };
        let mut out = Blob { len: 0, data: std::ptr::null_mut() };
        let ok = unsafe {
            if encrypt {
                CryptProtectData(&inp, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            } else {
                CryptUnprotectData(&inp, std::ptr::null_mut(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            }
        };
        if ok == 0 || out.data.is_null() {
            return None;
        }
        let v = unsafe { std::slice::from_raw_parts(out.data, out.len as usize).to_vec() };
        unsafe { LocalFree(out.data as *mut c_void) };
        Some(v)
    }
    pub fn protect(b: &[u8]) -> Option<Vec<u8>> {
        run(b, true)
    }
    pub fn unprotect(b: &[u8]) -> Option<String> {
        run(b, false).and_then(|v| String::from_utf8(v).ok())
    }
}

/// Development builds on other systems keep the key in plaintext.
#[cfg(not(windows))]
mod secret {
    pub const AVAILABLE: bool = false;
    pub fn protect(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn unprotect(_: &[u8]) -> Option<String> {
        None
    }
}

/// Serialises read-modify-write of last.json.
static LAST_JSON_LOCK: Mutex<()> = Mutex::new(());
/// Serialises read-modify-write of data.json (import and delete).
static DATA_JSON_LOCK: Mutex<()> = Mutex::new(());
/// Largest size one CSV inside a ZIP may expand to.
const MAX_CSV: u64 = 100 * 1024 * 1024;

fn load_data(dir: &Path) -> Value {
    store::read(dir, "data.json").unwrap_or_else(|_| json!({}))
}

fn load_json(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{FEFF}')).ok())
        .filter(|v: &Value| v.is_object())
        .unwrap_or_else(|| json!({}))
}

fn main() {
    // Second launch: the same version is already running, so just open another window.
    // An older version (after an update) is asked to quit so the new exe takes over.
    for &p in &PORTS {
        match ping(p) {
            Some(v) if v == PING_ID => {
                // Bring the running app's own window to the front; fall back to a browser window.
                let shown = ureq::AgentBuilder::new()
                    .timeout(Duration::from_millis(1500))
                    .try_proxy_from_env(false)
                    .build()
                    .post(&format!("http://127.0.0.1:{p}/api/show"))
                    .set("X-Terra", "1")
                    .call()
                    .ok()
                    .and_then(|r| r.into_json::<Value>().ok())
                    .is_some_and(|j| j["shown"] == true);
                if !shown {
                    open_window(p);
                }
                return;
            }
            Some(_) => {
                let _ = ureq::AgentBuilder::new()
                    .timeout(Duration::from_millis(1500))
                    .try_proxy_from_env(false)
                    .build()
                    .post(&format!("http://127.0.0.1:{p}/api/quit"))
                    .set("X-Terra", "1")
                    .call();
                for _ in 0..20 {
                    std::thread::sleep(Duration::from_millis(150));
                    if ping(p).is_none() {
                        break;
                    }
                }
            }
            None => {}
        }
    }
    let Some((server, port)) = PORTS
        .iter()
        .find_map(|&p| Server::http(("127.0.0.1", p)).ok().map(|s| (s, p)))
    else {
        show_error("Terra Studio could not start: ports 47815 to 47818 are in use by another program.");
        return;
    };

    let dir = app_dir();
    let mut first = load_config(&dir);
    store::daily_copy(&dir);
    first_run_setup(&dir, &mut first);
    if voicestudio::is_active(&first) {
        let vs_url = first.voicestudio_url.clone();
        std::thread::spawn(move || {
            let _ = voicestudio::ensure_running(&vs_url);
        });
    }
    let cfg = Arc::new(Mutex::new(first));
    // Give the window a minute of grace to load before the idle timer counts.
    let last_seen = Arc::new(AtomicU64::new(now() + 60));
    {
        let last_seen = last_seen.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(10));
            // With the app's own window, closing it ends the process, so no idle timer is needed.
            if !NATIVE.load(Ordering::Relaxed)
                && now().saturating_sub(last_seen.load(Ordering::Relaxed)) > IDLE_EXIT_SECS
            {
                voicestudio::stop_owned();
                std::process::exit(0);
            }
        });
    }

    let web_dir = dir.join("webview");
    let app_dir_native = dir.clone();
    let serve = move || {
        for req in server.incoming_requests() {
            let cfg = cfg.clone();
            let dir = dir.clone();
            let last_seen = last_seen.clone();
            std::thread::spawn(move || handle(req, port, &cfg, &dir, &last_seen));
        }
    };

    #[cfg(windows)]
    {
        std::thread::spawn(serve);
        // Runs until the window closes. Returns only if WebView2 is unavailable.
        native::run(port, app_dir_native, web_dir);
        open_window(port);
        loop {
            std::thread::park();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = web_dir;
        open_window(port);
        serve();
    }
}

/// True while the app shows its own WebView2 window (Windows).
static NATIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The app's own window: WebView2 (built into Windows 10/11) inside a native frame,
/// so no Edge or Chrome process opens. Falls back to the browser window if WebView2 is missing.
#[cfg(windows)]
mod native {
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use tao::dpi::{LogicalSize, PhysicalSize};
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
    use tao::platform::windows::IconExtWindows;
    use tao::window::{Icon, Window, WindowBuilder};
    use wry::{WebContext, WebView, WebViewBuilder};

    #[derive(Clone, Debug)]
    pub enum UserEvent {
        ShowMain,
        OpenFlow,
        SyncFlow(bool),
        NavigateFlow(String),
    }

    /// Seconds the page gets to save the last edits before the app closes anyway.
    const CLOSE_WAIT_SECS: u64 = 4;

    static PROXY: OnceLock<Mutex<EventLoopProxy<UserEvent>>> = OnceLock::new();
    static HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const std::ffi::c_void, size: u32) -> i32;
    }

    /// Paints the Windows title bar in the app's own background colour so the
    /// window reads as one surface. Windows 11 honours the colours; Windows 10
    /// only switches the bar to dark. Failures are harmless and ignored.
    pub fn tint_title(skin: &str) {
        let hwnd = HWND.load(Ordering::Relaxed);
        if hwnd == 0 {
            return;
        }
        let dark = skin == "batu";
        let (bg, ink) = if dark { ((0xE9, 0xEC, 0xEB), (0x14, 0x14, 0x14)) } else { ((0xEB, 0xF2, 0xEC), (0x15, 0x3B, 0x24)) };
        let colorref = |(r, g, b): (u32, u32, u32)| r | (g << 8) | (b << 16);
        let set = |attr: u32, v: u32| unsafe {
            DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as *const std::ffi::c_void, 4);
        };
        set(20, 0); // Outer backdrop stays light sage/mist in both Forest and Charcoal skins
        set(35, colorref(bg)); // DWMWA_CAPTION_COLOR
        set(34, colorref(bg)); // DWMWA_BORDER_COLOR
        set(36, colorref(ink)); // DWMWA_TEXT_COLOR
    }

    fn send(ev: UserEvent) -> bool {
        PROXY.get().and_then(|p| p.lock().ok().map(|p| p.send_event(ev).is_ok())).unwrap_or(false)
    }

    /// Asks the window to come to the front. False when there is no native window.
    pub fn show() -> bool {
        send(UserEvent::ShowMain)
    }

    /// Opens or focuses the built-in Google Flow WebView2 window.
    pub fn open_flow() {
        let _ = send(UserEvent::OpenFlow);
    }

    /// Pushes the active prompt queue state into the open Google Flow window.
    pub fn sync_flow(auto_fill: bool) {
        let _ = send(UserEvent::SyncFlow(auto_fill));
    }

    fn local(url: &str, port: u16) -> bool {
        url.starts_with(&format!("http://127.0.0.1:{port}/")) || url == "about:blank"
    }

    fn build_flow_window(
        target: &EventLoopWindowTarget<UserEvent>,
        app_dir: &std::path::Path,
    ) -> Option<(Window, WebContext, WebView)> {
        let win = WindowBuilder::new()
            .with_title("Terra Studio - Google Flow")
            .with_inner_size(LogicalSize::new(1280.0, 880.0))
            .with_min_inner_size(LogicalSize::new(900.0, 640.0))
            .with_window_icon(Icon::from_resource(1, Some(PhysicalSize::new(64, 64))).ok())
            .build(target)
            .ok()?;
        let flow_dir = app_dir.join("webview-flow");
        let _ = std::fs::create_dir_all(&flow_dir);
        let mut fctx = WebContext::new(Some(flow_dir));
        let app_dl = app_dir.to_path_buf();
        let app_done = app_dir.to_path_buf();
        let wv = WebViewBuilder::with_web_context(&mut fctx)
            .with_url(super::flow::FLOW_URL)
            .with_clipboard(true)
            .with_initialization_script_for_main_only(super::flow::INIT_SCRIPT, true)
            .with_ipc_handler(|req| super::flow::on_ipc(req.body()))
            .with_navigation_handler(|u| {
                if super::flow::is_google_url(&u) {
                    return true;
                }
                super::open_browser(&u);
                false
            })
            .with_new_window_req_handler(|u| {
                if super::flow::is_flow_app_url(&u) {
                    let _ = send(UserEvent::NavigateFlow(u));
                    return false;
                }
                if super::flow::is_google_url(&u) {
                    return true;
                }
                super::open_browser(&u);
                false
            })
            .with_download_started_handler(move |uri, path| super::flow::begin_download(&app_dl, &uri, path))
            .with_download_completed_handler(move |_uri, path, ok| super::flow::finish_download(&app_done, path, ok))
            .build(&win)
            .ok()?;
        Some((win, fctx, wv))
    }

    pub fn run(port: u16, app_dir: PathBuf, data_dir: PathBuf) {
        let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
        let Ok(window) = WindowBuilder::new()
            .with_title("Terra Studio")
            .with_inner_size(LogicalSize::new(1440.0, 920.0))
            .with_min_inner_size(LogicalSize::new(1024.0, 680.0))
            .with_window_icon(Icon::from_resource(1, Some(PhysicalSize::new(64, 64))).ok())
            .build(&event_loop)
        else {
            return;
        };
        let main_id = window.id();
        {
            use tao::platform::windows::WindowExtWindows;
            HWND.store(window.hwnd(), Ordering::Relaxed);
            tint_title("terang");
        }
        let _ = std::fs::create_dir_all(&data_dir);
        let mut ctx = WebContext::new(Some(data_dir));
        let url = format!("http://127.0.0.1:{port}/");
        let webview = WebViewBuilder::with_web_context(&mut ctx)
            .with_url(&url)
            .with_background_color((235, 242, 236, 255))
            .with_navigation_handler(move |u| {
                if local(&u, port) {
                    return true;
                }
                super::open_browser(&u);
                false
            })
            .with_new_window_req_handler(move |u| {
                if !local(&u, port) {
                    super::open_browser(&u);
                }
                false
            })
            .build(&window);
        let Ok(webview) = webview else {
            drop(window);
            return;
        };
        super::NATIVE.store(true, Ordering::Relaxed);
        let _ = PROXY.set(Mutex::new(event_loop.create_proxy()));
        let mut flow_win: Option<(Window, WebContext, WebView)> = None;
        let mut closing = false;
        event_loop.run(move |event, target, flow| {
            *flow = ControlFlow::Wait;
            let _ = (&webview, &ctx);
            match event {
                Event::UserEvent(UserEvent::ShowMain) => {
                    window.set_minimized(false);
                    window.set_visible(true);
                    window.set_focus();
                }
                Event::UserEvent(UserEvent::OpenFlow) => {
                    if flow_win.is_none() {
                        flow_win = build_flow_window(target, &app_dir);
                    }
                    if let Some((fw, _, _)) = &flow_win {
                        fw.set_minimized(false);
                        fw.set_visible(true);
                        fw.set_focus();
                    }
                }
                Event::UserEvent(UserEvent::SyncFlow(auto_fill)) => {
                    if let Some((_, _, fwv)) = &flow_win {
                        let payload = super::flow::bar_payload(auto_fill);
                        let _ = fwv.evaluate_script(&format!(
                            "window.__terraFlowUpdate && window.__terraFlowUpdate({payload});"
                        ));
                    }
                }
                Event::UserEvent(UserEvent::NavigateFlow(url)) => {
                    if let Some((fw, _, fwv)) = &flow_win {
                        let _ = fwv.load_url(&url);
                        fw.set_minimized(false);
                        fw.set_visible(true);
                        fw.set_focus();
                    }
                }
                Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. } => {
                    if window_id == main_id {
                        // The page saves edits a moment after typing stops, so let it save first; it then
                        // calls /api/quit itself. A second click, or a page that does not answer, closes at once.
                        if closing || webview.evaluate_script("window.terraClose();").is_err() {
                            super::quit();
                        }
                        closing = true;
                        std::thread::spawn(|| {
                            std::thread::sleep(std::time::Duration::from_secs(CLOSE_WAIT_SECS));
                            super::quit();
                        });
                        return;
                    }
                    if let Some((fw, _, _)) = &flow_win {
                        if fw.id() == window_id {
                            fw.set_visible(false);
                            super::flow::set_open(false);
                        }
                    }
                }
                _ => {}
            }
        });
    }
}

/// Ends the app, after any save that is still being written.
fn quit() -> ! {
    let _last = LAST_JSON_LOCK.lock();
    let _data = DATA_JSON_LOCK.lock();
    voicestudio::stop_owned();
    std::process::exit(0);
}

/// Opens a URL in the user's normal browser (Google sign-in should not run inside the app window).
fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

const PING_ID: &str = concat!("terra-studio ", env!("CARGO_PKG_VERSION"));

/// Some(id) when a Terra Studio (any version) answers on this port.
fn ping(port: u16) -> Option<String> {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(800))
        .try_proxy_from_env(false)
        .build()
        .get(&format!("http://127.0.0.1:{port}/api/ping"))
        .call()
        .ok()
        .and_then(|r| r.into_string().ok())
        .filter(|s| s.starts_with("terra-studio"))
}

fn open_window(port: u16) {
    let url = format!("http://127.0.0.1:{port}/");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Prefer an app-style window (no tabs or address bar) in Edge or Chrome.
        let mut candidates: Vec<PathBuf> = Vec::new();
        for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                let base = PathBuf::from(base);
                candidates.push(base.join(r"Microsoft\Edge\Application\msedge.exe"));
                candidates.push(base.join(r"Google\Chrome\Application\chrome.exe"));
            }
        }
        for exe in candidates.iter().filter(|p| p.exists()) {
            if Command::new(exe)
                .arg(format!("--app={url}"))
                .arg("--window-size=1280,860")
                .spawn()
                .is_ok()
            {
                return;
            }
        }
        let _ = Command::new("cmd")
            .args(["/C", "start", "", &url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        eprintln!("Terra Studio running at {url}");
        let _ = Command::new("xdg-open").arg(&url).spawn();
    }
}

#[cfg(windows)]
fn show_error(msg: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: *mut core::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (t, c) = (wide(msg), wide("Terra Studio"));
    unsafe {
        MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), 0x10);
    }
}

#[cfg(not(windows))]
fn show_error(msg: &str) {
    eprintln!("{msg}");
}

fn respond(req: Request, code: u16, ctype: &str, body: Vec<u8>) {
    let resp = Response::from_data(body)
        .with_status_code(code)
        .with_header(Header::from_bytes("Content-Type", ctype).unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
        .with_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap());
    let _ = req.respond(resp);
}

/// The byte range asked for, as (first, last). None means the whole file, Err an impossible range.
fn parse_range(h: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let (a, b) = h.trim().strip_prefix("bytes=")?.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        // "bytes=-500": the last 500 bytes.
        let n: u64 = b.parse().ok()?;
        return Some(if n == 0 || len == 0 { Err(()) } else { Ok((len.saturating_sub(n), len - 1)) });
    }
    let from: u64 = a.parse().ok()?;
    let to: u64 = if b.is_empty() { u64::MAX } else { b.parse().ok()? };
    Some(if from >= len || to < from { Err(()) } else { Ok((from, to.min(len - 1))) })
}

/// Sends an audio or video file, or the part the player asks for, so seeking works.
fn respond_media(req: Request, path: &Path, ctype: &str) {
    use std::io::{Seek, SeekFrom};
    let opened = fs::File::open(path).and_then(|f| f.metadata().map(|m| (f, m.len())));
    let Ok((mut file, len)) = opened else {
        return respond_json(req, 404, json!({"error": "not found"}));
    };
    let h = |k: &str, v: &str| Header::from_bytes(k, v).unwrap();
    let mut headers = vec![
        h("Content-Type", ctype),
        h("Cache-Control", "no-store"),
        h("X-Content-Type-Options", "nosniff"),
        h("Accept-Ranges", "bytes"),
    ];
    let (code, from, size) = match header(&req, "Range").and_then(|r| parse_range(&r, len)) {
        Some(Ok((a, b))) => {
            headers.push(h("Content-Range", &format!("bytes {a}-{b}/{len}")));
            (206, a, b - a + 1)
        }
        Some(Err(())) => {
            headers.push(h("Content-Range", &format!("bytes */{len}")));
            (416, 0, 0)
        }
        None => (200, 0, len),
    };
    if file.seek(SeekFrom::Start(from)).is_err() {
        return respond_json(req, 500, json!({"error": "The file could not be read."}));
    }
    let resp = Response::new(code.into(), headers, file.take(size), Some(size as usize), None)
        .with_chunked_threshold(usize::MAX);
    let _ = req.respond(resp);
}

fn respond_json(req: Request, code: u16, v: Value) {
    respond(req, code, "application/json; charset=utf-8", v.to_string().into_bytes());
}

fn header(req: &Request, name: &str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_string())
}

fn read_body(req: &mut Request, limit: u64) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    req.as_reader()
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() as u64 > limit {
        return Err("The file is too large.".into());
    }
    Ok(buf)
}

/// Reads a JSON request body; malformed JSON becomes an empty object.
fn read_json(req: &mut Request, limit: u64) -> Result<Value, String> {
    let body = read_body(req, limit)?;
    Ok(serde_json::from_slice(&body).unwrap_or_else(|_| json!({})))
}

fn handle(mut req: Request, port: u16, cfg: &Mutex<Config>, dir: &Path, last_seen: &AtomicU64) {
    let path = req.url().split('?').next().unwrap_or("/").to_string();
    let method = req.method().clone();

    // Only answer requests addressed to this app (blocks DNS-rebinding tricks).
    let host = header(&req, "Host").unwrap_or_default();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return respond_json(req, 403, json!({"error": "forbidden"}));
    }
    // State-changing calls must carry a custom header, which other websites
    // cannot send to this server without a CORS preflight we never approve.
    let mutating = !matches!(method, Method::Get | Method::Head);
    if mutating && path.starts_with("/api/") && header(&req, "X-Terra").as_deref() != Some("1") {
        return respond_json(req, 403, json!({"error": "forbidden"}));
    }

    match (method, path.as_str()) {
        (Method::Get, "/") | (Method::Get, "/index.html") => {
            respond(req, 200, "text/html; charset=utf-8", PAGE.as_bytes().to_vec())
        }
        // Fonts ship inside the exe so the app looks the same offline.
        (Method::Get, "/fonts/archivo.woff2") => {
            respond(req, 200, "font/woff2", include_bytes!("../assets/archivo.woff2").to_vec())
        }
        (Method::Get, "/fonts/familjen.woff2") => {
            respond(req, 200, "font/woff2", include_bytes!("../assets/familjen.woff2").to_vec())
        }
        (Method::Get, "/fonts/anton.woff2") => {
            respond(req, 200, "font/woff2", include_bytes!("../assets/anton.woff2").to_vec())
        }
        (Method::Get, "/fonts/jost.woff2") => {
            respond(req, 200, "font/woff2", include_bytes!("../assets/jost.woff2").to_vec())
        }
        (Method::Get, "/fonts/caslon.woff2") => {
            respond(req, 200, "font/woff2", include_bytes!("../assets/caslon.woff2").to_vec())
        }
        (Method::Get, "/logo.png") => {
            respond(req, 200, "image/png", include_bytes!("../assets/logo.png").to_vec())
        }
        (Method::Get, "/api/ping") => respond(req, 200, "text/plain", PING_ID.as_bytes().to_vec()),
        (Method::Post, "/api/heartbeat") => {
            last_seen.store(now(), Ordering::Relaxed);
            respond_json(req, 200, json!({"ok": true}))
        }
        (Method::Get, "/api/config") => {
            let c = cfg.lock().unwrap().clone();
            let hint: String = c.api_key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
            respond_json(
                req,
                200,
                json!({
                    "has_key": !c.api_key.is_empty(),
                    "has_gemini": !c.gemini_key.is_empty(),
                    "gemini_hint": c.gemini_key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                    "gemini_model": c.gemini_model,
                    "has_image": !c.image_key.is_empty(),
                    "image_hint": c.image_key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                    "image_model": gemini::image_model(&c),
                    "thumb_dir": eleven::out_dir(dir).display().to_string(),
                    "provider": active_provider(&c),
                    "provider_choice": c.provider,
                    "claude_via": claude_via(&c),
                    "antigravity_cli_model": c.antigravity_cli_model,
                    "antigravity_cli_fast_model": c.antigravity_cli_fast_model,
                    "claude_cli_model": c.claude_cli_model,
                    "claude_router": c.claude_router,
                    "stand_in": !c.no_stand_in,
                    "gemini_cli_model": c.gemini_cli_model,
                    "cli_ai": cli_ai::status(),
                    "has_eleven": !c.eleven_key.is_empty(),
                    "eleven_hint": c.eleven_key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                    "eleven_voice": c.eleven_voice,
                    "eleven_voice_name": c.eleven_voice_name,
                    "eleven_model": c.eleven_model,
                    "voice_provider": if geminitts::is_active(&c) { "gemini" } else if voicestudio::is_active(&c) { "voicestudio" } else { "eleven" },
                    "voicestudio_url": if c.voicestudio_url.is_empty() { voicestudio::DEFAULT_URL } else { &c.voicestudio_url },
                    "voicestudio_voice": c.voicestudio_voice,
                    "voicestudio_voice_name": c.voicestudio_voice_name,
                    "voicestudio_model": c.voicestudio_model,
                    "gemini_tts_voice": c.gemini_tts_voice,
                    "gemini_tts_voice_name": c.gemini_tts_voice_name,
                    "gemini_tts_model": geminitts::model(&c),
                    "gemini_tts_style": c.gemini_tts_style,
                    "pronunciations": c.pronunciations,
                    "audio_dir": eleven::out_dir(dir).display().to_string(),
                    "has_pexels": !c.pexels_key.is_empty(),
                    "pexels_hint": c.pexels_key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                    "image_provider": flow::image_provider(&c),
                    "clip_provider": flow::clip_provider(&c),
                    "pack_dir": pack::root(dir).display().to_string(),
                    "yt_client_id": c.yt_client_id,
                    "has_yt_secret": !c.yt_secret.is_empty(),
                    "yt_connected": !c.yt_refresh.is_empty(),
                    "yt_channel": c.yt_channel,
                    "yt_synced": c.yt_synced,
                    "yt_expired": c.yt_expired && c.yt_refresh.is_empty(),
                    "fb_connected": !c.fb_page_token.is_empty() && !c.fb_page_id.is_empty(),
                    "fb_page_id": c.fb_page_id,
                    "fb_page_name": c.fb_page_name,
                    "ig_connected": !c.ig_user_id.is_empty() && !c.fb_page_token.is_empty(),
                    "ig_user_id": c.ig_user_id,
                    "ig_username": c.ig_username,
                    "fb_app_id": c.fb_app_id,
                    "has_fb_secret": !c.fb_app_secret.is_empty(),
                    "fb_token_hint": c.fb_page_token.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                    "fb_synced": c.fb_synced,
                    "key_hint": hint,
                    "model": c.model,
                    "effort": c.effort,
                    "profile": c.profile,
                    "dir": dir.display().to_string(),
                }),
            )
        }
        (Method::Post, "/api/config") => {
            let v = match read_json(&mut req, 256 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let mut c = cfg.lock().unwrap();
            if v["clear_key"].as_bool() == Some(true) {
                c.api_key.clear();
            }
            if v["clear_yt"].as_bool() == Some(true) {
                c.yt_refresh.clear();
                c.yt_channel.clear();
                c.yt_expired = false;
            }
            if let Some(x) = v["yt_client_id"].as_str().map(str::trim).filter(|x| x.len() < 200 && x.ends_with(".apps.googleusercontent.com")) {
                c.yt_client_id = x.to_string();
            }
            if let Some(x) = v["yt_secret"].as_str().map(str::trim).filter(|x| !x.is_empty() && x.len() < 200) {
                c.yt_secret = x.to_string();
            }
            if v["clear_eleven"].as_bool() == Some(true) {
                c.eleven_key.clear();
            }
            if let Some(k) = v["eleven_key"].as_str().map(str::trim).filter(|k| !k.is_empty()) {
                c.eleven_key = k.to_string();
            }
            if let Some(x) = v["eleven_voice"].as_str().filter(|x| safe_id(x)) {
                c.eleven_voice = x.to_string();
                c.eleven_voice_name = v["eleven_voice_name"].as_str().unwrap_or("").chars().take(80).collect();
            }
            if let Some(x) = v["eleven_model"].as_str().filter(|x| safe_id(x)) {
                c.eleven_model = x.to_string();
            }
            if let Some(p) = v["voice_provider"].as_str().filter(|p| ["eleven", "voicestudio", "gemini"].contains(p)) {
                c.voice_provider = p.to_string();
            }
            if let Some(x) = v["gemini_tts_voice"].as_str().map(str::trim).filter(|x| x.len() < 120 && x.chars().all(|ch| ch.is_ascii_alphanumeric() || "-_".contains(ch))) {
                c.gemini_tts_voice = x.to_string();
                c.gemini_tts_voice_name = v["gemini_tts_voice_name"].as_str().unwrap_or(x).chars().take(120).collect();
            }
            if let Some(x) = v["gemini_tts_model"].as_str().map(str::trim).filter(|x| x.is_empty() || safe_id(x)) {
                c.gemini_tts_model = x.to_string();
            }
            if let Some(x) = v["gemini_tts_style"].as_str() {
                c.gemini_tts_style = x.trim().chars().take(240).collect();
            }
            if let Some(x) = v["pronunciations"].as_str() {
                c.pronunciations = x.chars().take(32_000).collect();
            }
            if let Some(u) = v["voicestudio_url"].as_str() {
                if let Ok(clean) = voicestudio::base_url(u) {
                    c.voicestudio_url = clean;
                }
            }
            if let Some(x) = v["voicestudio_voice"].as_str().map(str::trim).filter(|x| !x.is_empty() && x.len() < 120 && !x.chars().any(char::is_control)) {
                c.voicestudio_voice = x.to_string();
                c.voicestudio_voice_name = v["voicestudio_voice_name"].as_str().unwrap_or(x).chars().take(120).collect();
            }
            if let Some(x) = v["voicestudio_model"].as_str().map(str::trim).filter(|x| x.is_empty() || safe_id(x)) {
                c.voicestudio_model = x.to_string();
            }
            if v["clear_pexels"].as_bool() == Some(true) {
                c.pexels_key.clear();
            }
            if let Some(k) = v["pexels_key"].as_str().map(str::trim).filter(|k| !k.is_empty() && k.len() < 200) {
                c.pexels_key = k.to_string();
            }
            if let Some(p) = v["image_provider"].as_str().filter(|p| ["gemini", "flow"].contains(p)) {
                c.image_provider = p.to_string();
            }
            if let Some(p) = v["clip_provider"].as_str().filter(|p| ["flow"].contains(p)) {
                c.clip_provider = p.to_string();
            }
            if v["clear_gemini"].as_bool() == Some(true) {
                c.gemini_key.clear();
            }
            if let Some(k) = v["gemini_key"].as_str().map(str::trim).filter(|k| !k.is_empty()) {
                c.gemini_key = k.to_string();
            }
            if let Some(m) = v["gemini_model"].as_str().filter(|m| m.is_empty() || (m.len() < 80 && m.chars().all(|ch| ch.is_ascii_alphanumeric() || "-._".contains(ch)))) {
                c.gemini_model = m.to_string();
            }
            if v["clear_image"].as_bool() == Some(true) {
                c.image_key.clear();
            }
            if let Some(k) = v["image_key"].as_str().map(str::trim).filter(|k| !k.is_empty() && k.len() < 200) {
                c.image_key = k.to_string();
            }
            if let Some(m) = v["image_model"].as_str().filter(|m| m.is_empty() || gemini::safe_model(m)) {
                c.image_model = m.to_string();
            }
            if let Some(p) = v["provider"].as_str().filter(|p| ["", "manual", "claude", "gemini", "antigravity_cli", "claude_cli", "gemini_cli"].contains(p)) {
                c.provider = p.to_string();
            }
            let safe_cli_model = |m: &str| m.is_empty() || (m.len() < 100 && m.chars().all(|ch| ch.is_ascii_alphanumeric() || "-._:/".contains(ch)));
            if let Some(m) = v["antigravity_cli_model"].as_str().map(str::trim).filter(|m| safe_cli_model(m)) {
                c.antigravity_cli_model = m.to_string();
            }
            if let Some(m) = v["antigravity_cli_fast_model"].as_str().map(str::trim).filter(|m| safe_cli_model(m)) {
                c.antigravity_cli_fast_model = m.to_string();
            }
            if let Some(m) = v["claude_cli_model"].as_str().map(str::trim).filter(|m| safe_cli_model(m)) {
                c.claude_cli_model = m.to_string();
            }
            if let Some(on) = v["claude_router"].as_bool() {
                c.claude_router = on;
            }
            if let Some(on) = v["stand_in"].as_bool() {
                c.no_stand_in = !on;
            }
            REST.lock().unwrap().clear();
            if let Some(m) = v["gemini_cli_model"].as_str().map(str::trim).filter(|m| safe_cli_model(m)) {
                c.gemini_cli_model = m.to_string();
            }
            if let Some(k) = v["api_key"].as_str() {
                let k = k.trim();
                if !k.is_empty() {
                    c.api_key = k.to_string();
                }
            }
            if let Some(m) = v["model"].as_str() {
                if MODELS.contains(&m) {
                    c.model = m.to_string();
                }
            }
            if let Some(e) = v["effort"].as_str() {
                if ["low", "medium", "high"].contains(&e) {
                    c.effort = e.to_string();
                }
            }
            if v["profile"].is_object() {
                c.profile = v["profile"].clone();
            }
            let saved = save_config(dir, &c);
            drop(c);
            match saved {
                Ok(()) => respond_json(req, 200, json!({"ok": true})),
                Err(e) => respond_json(req, 500, json!({"error": format!("Could not save settings: {e}")})),
            }
        }
        (Method::Post, "/api/generate") => {
            let v = match read_json(&mut req, 512 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            let tier = v["tier"].as_str().unwrap_or("");
            let mut c = c;
            // Infographics are always written by Claude, whichever AI the rest of the app uses.
            if v["via"] == "claude" {
                match claude_via(&c) {
                    "" => return respond_json(req, 409, json!({"error": "Claude is not connected yet. Follow the steps on the Infographics page."})),
                    p => c.provider = p.into(),
                }
            }
            let (code, out) = generate(&c, v["prompt"].as_str().unwrap_or(""), v["test"].as_bool().unwrap_or(false), tier);
            respond_json(req, code, out)
        }
        (Method::Post, "/api/cli-login") => {
            let v = match read_json(&mut req, 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match cli_ai::sign_in(v["who"] != "antigravity") {
                Ok(()) => respond_json(req, 200, json!({"ok": true})),
                Err(e) => respond_json(req, 409, json!({"error": e})),
            }
        }
        (Method::Post, "/api/cli-signed") => {
            let v = match read_json(&mut req, 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let p = if v["who"] == "antigravity" { "antigravity_cli" } else { "claude_cli" };
            let on = if p == "claude_cli" { cli_ai::claude_signed_in() } else { cli_ai::list_antigravity_models().is_ok() };
            if on {
                REST.lock().unwrap().retain(|r| r.0 != p);
            }
            respond_json(req, 200, json!({"signed_in": on}))
        }
        (Method::Post, "/api/antigravity-models") => {
            match cli_ai::list_antigravity_models() {
                Ok(list) => {
                    let models: Vec<Value> = list.into_iter().map(|(id, label)| json!({"id": id, "label": label})).collect();
                    respond_json(req, 200, json!({"models": models}))
                }
                Err(e) => respond_json(req, 502, json!({"error": e})),
            }
        }
        (Method::Get, "/api/data") => respond_json(req, 200, load_data(dir)),
        (Method::Post, "/api/gemini-models") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let key = v["key"].as_str().map(str::trim).filter(|k| !k.is_empty()).map(String::from)
                .unwrap_or_else(|| cfg.lock().unwrap().gemini_key.clone());
            if key.is_empty() {
                return respond_json(req, 400, json!({"error": "The Gemini API key is empty."}));
            }
            match gemini::models(&key) {
                Ok(list) => {
                    let def = gemini::pick_default(&list);
                    respond_json(req, 200, json!({"models": list, "default": def}))
                }
                Err((code, body)) => respond_json(req, 502, json!({"error": gemini::friendly(code, &body)})),
            }
        }
        (Method::Post, "/api/image-models") => {
            let key = cfg.lock().unwrap().image_key.clone();
            if key.is_empty() {
                return respond_json(req, 400, json!({"error": "The Gemini key for images is empty."}));
            }
            match gemini::image_models(&key) {
                Ok(list) => respond_json(req, 200, json!({"models": list})),
                Err((code, body)) => respond_json(req, 502, json!({"error": gemini::friendly_image(code, &body)})),
            }
        }
        // One image per call, saved under gen/ so a restart does not cost a new generation.
        (Method::Post, "/api/image") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            let prov = flow::image_provider(&c);
            let prompt = v["prompt"].as_str().unwrap_or("").trim().to_string();
            if prompt.is_empty() || prompt.len() > 6000 {
                return respond_json(req, 400, json!({"error": "The image prompt is empty or too long."}));
            }
            let slot = v["slot"].as_u64().unwrap_or(0).min(9);
            let stem = match v["id"].as_str() {
                Some("test") => "test".to_string(),
                Some(id) => match thumb_stem(id) {
                    Some(s) => s,
                    None => return respond_json(req, 400, json!({"error": "invalid id"})),
                },
                None => "free".to_string(),
            };
            if prov == "flow" {
                let kind = if stem == "test" { "test" } else { "thumbnail" };
                let req_val = json!({"kind": kind, "id": v["id"].as_str().unwrap_or("test"), "slot": slot, "prompt": prompt});
                return match flow::send(dir, &req_val) {
                    Ok(st) => respond_json(req, 200, json!({"flow": true, "provider": "flow", "status": st})),
                    Err((code, e)) => respond_json(req, code, json!({"error": e})),
                };
            }
            if c.image_key.is_empty() {
                return respond_json(req, 400, json!({"error": "The Gemini key for images is not set. Open Settings, section Thumbnail images (or choose Google Flow)."}));
            }
            let model = gemini::image_model(&c);
            let made = gemini::image(&c.image_key, &model, &prompt);
            match made {
                Ok((bytes, ext)) => {
                    let gdir = dir.join("gen");
                    let _ = fs::create_dir_all(&gdir);
                    for old in ["png", "jpg", "webp"] {
                        let _ = fs::remove_file(gdir.join(format!("{stem}-{slot}.{old}")));
                    }
                    let name = format!("{stem}-{slot}.{ext}");
                    match fs::write(gdir.join(&name), &bytes) {
                        Ok(()) => respond_json(req, 200, json!({"file": name, "v": now(), "model": model, "provider": "gemini"})),
                        Err(e) => respond_json(req, 500, json!({"error": format!("Could not save the image: {e}")})),
                    }
                }
                Err(e) => respond_json(req, 502, json!({"error": e, "model": model})),
            }
        }
        (Method::Get, "/api/flow/status") => respond_json(req, 200, flow::status()),
        (Method::Post, "/api/flow/open") => respond_json(req, 200, flow::open()),
        (Method::Post, "/api/flow/send") => {
            let v = match read_json(&mut req, 512 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match flow::send(dir, &v) {
                Ok(st) => respond_json(req, 200, st),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/flow/step") => {
            let v = match read_json(&mut req, 16 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let delta = v["delta"].as_i64().unwrap_or(1).clamp(-10, 10) as isize;
            respond_json(req, 200, flow::step(delta))
        }
        (Method::Post, "/api/flow/clear") => respond_json(req, 200, flow::clear()),
        (Method::Get, p) if p.starts_with("/api/gen/") => {
            let name = percent_decode(&p["/api/gen/".len()..]);
            let ct = match name.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() && stem.len() <= 48 && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => match ext {
                    "png" => Some("image/png"),
                    "jpg" => Some("image/jpeg"),
                    "webp" => Some("image/webp"),
                    _ => None,
                },
                _ => None,
            };
            match ct.and_then(|ct| fs::read(dir.join("gen").join(&name)).ok().map(|b| (b, ct))) {
                Some((bytes, ct)) => respond(req, 200, ct, bytes),
                None => respond_json(req, 404, json!({"error": "not found"})),
            }
        }
        // The finished 1280x720 thumbnail, composed in the window, goes to Downloads for upload in YouTube Studio.
        (Method::Post, "/api/save-jpg") => {
            let name = query_param(req.url(), "name").unwrap_or_default();
            let body = match read_body(&mut req, 8 * 1024 * 1024) {
                Ok(b) => b,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            if !body.starts_with(&[0xFF, 0xD8, 0xFF]) {
                return respond_json(req, 400, json!({"error": "Not a JPG image."}));
            }
            // With folder=<video folder> it goes into 06 Thumbnail; with pack=<slug> into the old flat edit pack folder.
            if let Some(f) = query_param(req.url(), "folder").filter(|f| !f.is_empty()) {
                let d = match video::ensure(dir, &f) {
                    Ok(d) => d,
                    Err((code, e)) => return respond_json(req, code, json!({"error": e})),
                };
                return match video::save_new(&d.join(video::SUBS[5]), &format!("{}.jpg", thumb_file_stem(&name)), &body) {
                    Ok(path) => respond_json(req, 200, json!({"path": path.display().to_string(), "folder": f,
                        "file": path.file_name().map(|n| n.to_string_lossy().into_owned())})),
                    Err(e) => respond_json(req, 500, json!({"error": format!("Could not save the JPG: {}", video::why(&e))})),
                };
            }
            let path = match query_param(req.url(), "pack") {
                Some(p) => {
                    let Some(slug) = pack::slug(&p) else {
                        return respond_json(req, 400, json!({"error": "The folder name is not valid."}));
                    };
                    let d = pack::root(dir).join(slug);
                    let _ = fs::create_dir_all(&d);
                    for old in ["png", "webp"] {
                        let _ = fs::remove_file(d.join(format!("thumbnail.{old}")));
                    }
                    d.join("thumbnail.jpg")
                }
                None => eleven::out_dir(dir).join(format!("{}.jpg", file_slug(&name, "thumbnail"))),
            };
            match fs::write(&path, &body) {
                Ok(()) => respond_json(req, 200, json!({"path": path.display().to_string()})),
                Err(e) => respond_json(req, 500, json!({"error": format!("Could not save the JPG: {e}")})),
            }
        }
        (Method::Post, "/api/eleven/info") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let key = v["key"].as_str().map(str::trim).filter(|k| !k.is_empty()).map(String::from)
                .unwrap_or_else(|| cfg.lock().unwrap().eleven_key.clone());
            if key.is_empty() {
                return respond_json(req, 400, json!({"error": "The ElevenLabs API key is empty."}));
            }
            match eleven::info(&key) {
                Ok(info) => respond_json(req, 200, info),
                Err(e) => respond_json(req, 502, json!({"error": e})),
            }
        }
        (Method::Post, "/api/voicestudio/info") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let url = v["url"].as_str().map(str::trim).filter(|u| !u.is_empty()).map(String::from)
                .unwrap_or_else(|| cfg.lock().unwrap().voicestudio_url.clone());
            match voicestudio::info(&url) {
                Ok(info) => respond_json(req, 200, info),
                Err(e) => respond_json(req, 502, json!({"error": e})),
            }
        }
        (Method::Post, "/api/voicestudio/open") => {
            match voicestudio::open_app() {
                Ok(()) => respond_json(req, 200, json!({"ok": true})),
                Err(e) => respond_json(req, 500, json!({"error": e})),
            }
        }
        (Method::Post, "/api/gemini-tts/voices") => {
            let c = cfg.lock().unwrap().clone();
            match geminitts::list_voices(&geminitts::api_key(&c)) {
                Ok(v) => respond_json(req, 200, v),
                Err(e) => respond_json(req, 502, json!({"error": e})),
            }
        }
        (Method::Post, "/api/gemini-tts/design") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            let model = v["model"].as_str().unwrap_or(&geminitts::model(&c)).to_string();
            let name = v["name"].as_str().unwrap_or("");
            let gender = v["gender"].as_str().unwrap_or("male");
            let lang = v["language_code"].as_str().unwrap_or("en-US");
            let prompt = v["prompt"].as_str().unwrap_or("");
            match geminitts::design_voice(&geminitts::api_key(&c), &model, name, gender, lang, prompt) {
                Ok(out) => respond_json(req, 200, out),
                Err(e) => respond_json(req, 502, json!({"error": e})),
            }
        }
        (Method::Post, "/api/gemini-tts/delete") => {
            let v = match read_json(&mut req, 16 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            let id = v["id"].as_str().unwrap_or("");
            match geminitts::delete_voice(&geminitts::api_key(&c), id) {
                Ok(()) => respond_json(req, 200, json!({"ok": true})),
                Err(e) => respond_json(req, 502, json!({"error": e})),
            }
        }
        (Method::Post, "/api/eleven/tts") => {
            let v = match read_json(&mut req, 512 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            let prov = v["provider"].as_str().map(String::from).unwrap_or_else(|| {
                if geminitts::is_active(&c) { "gemini".into() }
                else if voicestudio::is_active(&c) { "voicestudio".into() }
                else { "eleven".into() }
            });
            let parts: Vec<String> = v["parts"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect();
            // The folder is checked before ElevenLabs is paid, not after.
            let target = match video::from_req(dir, &v) {
                Ok(t) => t,
                Err((code, e)) => return respond_json(req, code, json!({"error": e})),
            };
            let spoken = if prov == "gemini" {
                let text = parts.join("\n\n");
                let style = v["style"].as_str().unwrap_or("");
                geminitts::speak_act(&c, &text, style).map(|(act, _)| eleven::Spoken {
                    audio: act.audio,
                    chars: act.chars,
                    chunks: act.chunks,
                })
            } else if prov == "voicestudio" {
                let voice = v["voice"].as_str().filter(|x| !x.is_empty()).unwrap_or(&c.voicestudio_voice).to_string();
                voicestudio::speak(&c, &parts, &voice)
            } else {
                let voice = v["voice"].as_str().filter(|x| !x.is_empty()).unwrap_or(&c.eleven_voice).to_string();
                eleven::speak(&c, &parts, &voice)
            };
            let spoken = match spoken {
                Ok(s) => s,
                Err(e) => return respond_json(req, 502, json!({"error": e})),
            };
            let saved = match target {
                Some((name, d)) => {
                    let _g = video::LOCK.lock().unwrap();
                    video::save_take(&d, &name, &spoken)
                }
                None => eleven::save_flat(dir, v["title"].as_str().unwrap_or("voice over"), &spoken).map_err(|e| (500, e)),
            };
            match saved {
                Ok(out) => respond_json(req, 200, out),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/yt/connect") => {
            let c = cfg.lock().unwrap().clone();
            match youtube::auth_url(&c, port) {
                Ok(url) => {
                    open_browser(&url);
                    respond_json(req, 200, json!({"url": url}))
                }
                Err(e) => respond_json(req, 400, json!({"error": e})),
            }
        }
        (Method::Get, "/oauth/callback") => {
            let q = req.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
            let get = |k: &str| q.split('&').find_map(|kv| kv.split_once('=').filter(|(a, _)| *a == k).map(|(_, b)| percent_decode(b)));
            let result = match (get("code"), get("state"), get("error")) {
                (_, _, Some(err)) => Err(format!("Google refused permission ({err}).")),
                (Some(code), Some(state), None) => {
                    let c = cfg.lock().unwrap().clone();
                    youtube::finish(&c, port, &code, &state).and_then(|refresh| {
                        let mut c = cfg.lock().unwrap();
                        c.yt_refresh = refresh;
                        c.yt_expired = false;
                        save_config(dir, &c)
                    })
                }
                _ => Err("Google's reply was incomplete. Try connecting again.".into()),
            };
            let (title, msg) = match &result {
                Ok(()) => ("Connected", "YouTube is now connected to Terra Studio. Close this tab, go back to the app and click Pull data now.".to_string()),
                Err(e) => ("Failed", e.clone()),
            };
            let html = format!("<!doctype html><meta charset=utf-8><title>Terra Studio</title><body style=\"font:18px system-ui;margin:15vh auto;max-width:520px;padding:0 16px;color:#1C1F1A\"><h1 style=\"font-size:24px\">{title}</h1><p>{}</p></body>", msg.replace('<', "&lt;"));
            respond(req, 200, "text/html; charset=utf-8", html.into_bytes())
        }
        (Method::Post, "/api/yt/sync") => {
            let c = cfg.lock().unwrap().clone();
            match youtube::sync(&c, dir) {
                Ok((channel, summary)) => {
                    let mut c = cfg.lock().unwrap();
                    c.yt_channel = channel;
                    c.yt_synced = now();
                    let _ = save_config(dir, &c);
                    respond_json(req, 200, summary)
                }
                Err(e) if e.starts_with(youtube::EXPIRED) => {
                    // The saved permission no longer works, so drop it; Connect again asks Google for a new one.
                    let mut c = cfg.lock().unwrap();
                    c.yt_refresh.clear();
                    c.yt_expired = true;
                    let _ = save_config(dir, &c);
                    respond_json(req, 400, json!({"error": e, "expired": true}))
                }
                Err(e) => respond_json(req, 400, json!({"error": e})),
            }
        }
        (Method::Post, "/api/fb/connect") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let prev = cfg.lock().unwrap().clone();
            let token = v["token"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&prev.fb_page_token).to_string();
            let app_id = v["app_id"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&prev.fb_app_id).to_string();
            let app_secret = v["app_secret"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&prev.fb_app_secret).to_string();
            let page_id = v["page_id"].as_str().map(str::trim).unwrap_or("");
            match facebook::connect(&token, &app_id, &app_secret, page_id) {
                Ok(res) => {
                    let mut c = cfg.lock().unwrap();
                    c.fb_app_id = app_id;
                    c.fb_app_secret = app_secret;
                    c.fb_page_id = res.page_id.clone();
                    c.fb_page_name = res.page_name.clone();
                    c.ig_user_id = res.ig_user_id.clone();
                    c.ig_username = res.ig_username.clone();
                    c.fb_page_token = res.page_token;
                    if let Err(e) = save_config(dir, &c) {
                        return respond_json(req, 500, json!({"error": e}));
                    }
                    respond_json(req, 200, json!({
                        "ok": true,
                        "page_id": res.page_id,
                        "page_name": res.page_name,
                        "ig_user_id": res.ig_user_id,
                        "ig_username": res.ig_username,
                        "followers_count": res.followers_count,
                        "pages": res.pages
                    }))
                }
                Err(e) => respond_json(req, 400, json!({"error": e})),
            }
        }
        (Method::Post, "/api/fb/disconnect") => {
            let mut c = cfg.lock().unwrap();
            c.fb_page_token.clear();
            c.fb_page_token_dpapi.clear();
            c.fb_page_id.clear();
            c.fb_page_name.clear();
            c.ig_user_id.clear();
            c.ig_username.clear();
            c.fb_app_secret.clear();
            c.fb_app_secret_dpapi.clear();
            c.fb_synced = 0;
            let _ = save_config(dir, &c);
            respond_json(req, 200, json!({"ok": true}))
        }
        (Method::Post, "/api/fb/media-list") => {
            let v = read_json(&mut req, 32 * 1024).unwrap_or(Value::Null);
            let folder = v["folder"].as_str().unwrap_or("");
            let root = pack::root(dir);
            let mut videos: Vec<Value> = Vec::new();
            let mut images: Vec<Value> = Vec::new();
            let push_dir = |out: &mut Vec<Value>, base: &Path, rel_prefix: &str, exts: &[&str], tag: &str| {
                if let Ok(rd) = fs::read_dir(base) {
                    let mut files: Vec<String> = rd
                        .filter_map(|e| e.ok())
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                        .filter_map(|e| e.file_name().into_string().ok())
                        .filter(|n| {
                            let l = n.to_ascii_lowercase();
                            exts.iter().any(|x| l.ends_with(x))
                        })
                        .collect();
                    files.sort();
                    for f in files.into_iter().rev().take(24) {
                        out.push(json!({"label": format!("{tag}: {f}"), "rel": format!("{rel_prefix}/{f}")}));
                    }
                }
            };
            push_dir(&mut videos, &root.join("Shorts"), "Shorts", &[".mp4", ".mov", ".m4v"], "Shorts");
            if !folder.is_empty() && video::valid_name(folder) {
                let vdir = root.join(folder);
                push_dir(&mut videos, &vdir.join(video::SUBS[7]), &format!("{folder}/{}", video::SUBS[7]), &[".mp4", ".mov", ".m4v"], "08 Premiere");
                push_dir(&mut videos, &vdir.join(video::SUBS[3]), &format!("{folder}/{}", video::SUBS[3]), &[".mp4", ".mov", ".m4v"], "04 Clips");
                push_dir(&mut videos, &vdir.join(video::SUBS[6]), &format!("{folder}/{}", video::SUBS[6]), &[".mp4", ".mov", ".m4v"], "07 Upload");
                push_dir(&mut images, &vdir.join(video::SUBS[5]), &format!("{folder}/{}", video::SUBS[5]), &[".png", ".jpg", ".jpeg", ".webp"], "06 Thumbnail");
                push_dir(&mut images, &vdir.join(video::SUBS[2]), &format!("{folder}/{}", video::SUBS[2]), &[".png", ".jpg", ".jpeg", ".webp"], "03 Images");
            }
            respond_json(req, 200, json!({"ok": true, "videos": videos, "images": images}))
        }
        (Method::Post, "/api/fb/publish") => {
            let v = match read_json(&mut req, 25 * 1024 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            if c.fb_page_id.is_empty() || c.fb_page_token.is_empty() {
                return respond_json(req, 400, json!({"error": "Facebook Page is not connected. Go to Settings -> Channel to connect."}));
            }
            let kind = v["kind"].as_str().unwrap_or("text").trim().to_string();
            let title = v["title"].as_str().unwrap_or("").trim().to_string();
            let message = v["message"].as_str().unwrap_or("").trim().to_string();
            let first_comment = v["first_comment"].as_str().unwrap_or("").trim().to_string();
            let scheduled_unix = v["scheduled_unix"].as_i64().filter(|&x| x > 0);

            let safe_rel = |rel: &str| -> Option<PathBuf> {
                let r = rel.trim().replace('\\', "/");
                if r.is_empty() || r.starts_with('/') || r.contains(':') || r.contains("..") {
                    return None;
                }
                let mut cur = pack::root(dir);
                for seg in r.split('/').filter(|s| !s.is_empty()) {
                    if !video::valid_file(seg) && !video::valid_name(seg) {
                        return None;
                    }
                    cur = cur.join(seg);
                }
                cur.is_file().then_some(cur)
            };

            let mut image_bytes = None;
            let mut video_path = None;
            if kind == "photo" {
                if let Some(durl) = v["image_data_url"].as_str().filter(|s| !s.is_empty()) {
                    match facebook::decode_data_url_image(durl) {
                        Ok(img) => image_bytes = Some(img),
                        Err(e) => return respond_json(req, 400, json!({"error": e})),
                    }
                } else if let Some(rel) = v["media_rel"].as_str().filter(|s| !s.is_empty()) {
                    let Some(p) = safe_rel(rel) else {
                        return respond_json(req, 400, json!({"error": "Selected image file could not be found safely."}));
                    };
                    let bytes = match fs::read(&p) {
                        Ok(b) => b,
                        Err(e) => return respond_json(req, 400, json!({"error": format!("Could not read image: {e}")})),
                    };
                    let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("image.png").to_string();
                    let ct = video::image_type(&fname).unwrap_or("image/png").to_string();
                    image_bytes = Some((bytes, fname, ct));
                }
            } else if kind == "reel" || kind == "video" {
                let Some(rel) = v["media_rel"].as_str().filter(|s| !s.is_empty()) else {
                    return respond_json(req, 400, json!({"error": "Pick an MP4 video from Shorts or the video folder."}));
                };
                let Some(p) = safe_rel(rel) else {
                    return respond_json(req, 400, json!({"error": "Selected video file could not be found."}));
                };
                video_path = Some(p);
            }

            let also_ig = v["also_instagram"].as_bool() == Some(true);
            // Instagram has no scheduling here, so a scheduled post must not go out there at once.
            let ig_img = if also_ig && scheduled_unix.is_none() && kind == "photo" && !c.ig_user_id.is_empty() {
                image_bytes.clone()
            } else {
                None
            };
            let ig_cap = message.clone();
            let preq = facebook::PublishReq {
                kind,
                title,
                message,
                first_comment,
                scheduled_unix,
                image_bytes,
                video_path,
            };
            match facebook::publish(&c.fb_page_id, &c.fb_page_token, &preq, now() as i64) {
                Ok(mut res) => {
                    if let Some((bytes, fname, ct)) = ig_img {
                        match facebook::publish_instagram_photo(&c.fb_page_id, &c.ig_user_id, &c.fb_page_token, &bytes, &fname, &ct, &ig_cap) {
                            Ok(ig_res) => {
                                if let Some(obj) = res.as_object_mut() {
                                    obj.insert("ig_result".into(), ig_res);
                                }
                            }
                            Err(ig_err) => {
                                if let Some(obj) = res.as_object_mut() {
                                    obj.insert("ig_warning".into(), json!(ig_err));
                                }
                            }
                        }
                    }
                    respond_json(req, 200, res)
                }
                Err(e) => respond_json(req, 400, json!({"error": e})),
            }
        }
        (Method::Post, "/api/ig/publish") => {
            let v = match read_json(&mut req, 25 * 1024 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            if c.fb_page_id.is_empty() || c.fb_page_token.is_empty() || c.ig_user_id.is_empty() {
                return respond_json(req, 400, json!({"error": "Instagram Business account is not linked. Connect your Facebook Page with a linked IG Business account in Settings -> Channel."}));
            }
            let kind = v["kind"].as_str().unwrap_or("photo");
            let caption = v["message"].as_str().unwrap_or("").trim().to_string();
            if kind == "reel" {
                let video_url = v["video_url"].as_str().unwrap_or("");
                match facebook::publish_instagram_reel_url(&c.ig_user_id, &c.fb_page_token, video_url, &caption) {
                    Ok(res) => respond_json(req, 200, res),
                    Err(e) => respond_json(req, 400, json!({"error": e})),
                }
            } else {
                let img = if let Some(durl) = v["image_data_url"].as_str().filter(|s| !s.is_empty()) {
                    facebook::decode_data_url_image(durl)
                } else if let Some(rel) = v["media_rel"].as_str().filter(|s| !s.is_empty()) {
                    let r = rel.trim().replace('\\', "/");
                    let mut cur = pack::root(dir);
                    let mut ok = !r.is_empty() && !r.starts_with('/') && !r.contains(':') && !r.contains("..");
                    for seg in r.split('/').filter(|s| !s.is_empty()) {
                        if !video::valid_file(seg) && !video::valid_name(seg) {
                            ok = false;
                            break;
                        }
                        cur = cur.join(seg);
                    }
                    if ok && cur.is_file() {
                        match fs::read(&cur) {
                            Ok(b) => {
                                let fname = cur.file_name().and_then(|s| s.to_str()).unwrap_or("card.png").to_string();
                                let ct = video::image_type(&fname).unwrap_or("image/png").to_string();
                                Ok((b, fname, ct))
                            }
                            Err(e) => Err(format!("Could not read image: {e}")),
                        }
                    } else {
                        Err("Selected image file could not be found safely.".into())
                    }
                } else {
                    Err("Provide a Photo Card canvas image or select an image file.".into())
                };
                match img {
                    Ok((bytes, fname, ct)) => {
                        match facebook::publish_instagram_photo(&c.fb_page_id, &c.ig_user_id, &c.fb_page_token, &bytes, &fname, &ct, &caption) {
                            Ok(res) => respond_json(req, 200, res),
                            Err(e) => respond_json(req, 400, json!({"error": e})),
                        }
                    }
                    Err(e) => respond_json(req, 400, json!({"error": e})),
                }
            }
        }
        (Method::Post, "/api/fb/comment") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            if c.fb_page_token.is_empty() {
                return respond_json(req, 400, json!({"error": "Facebook Page is not connected."}));
            }
            let post_id = v["post_id"].as_str().unwrap_or("");
            let msg = v["message"].as_str().unwrap_or("");
            match facebook::post_comment(post_id, &c.fb_page_token, msg) {
                Ok(cid) => respond_json(req, 200, json!({"ok": true, "comment_id": cid})),
                Err(e) => respond_json(req, 400, json!({"error": e})),
            }
        }
        (Method::Post, "/api/fb/sync") => {
            let c = cfg.lock().unwrap().clone();
            match facebook::sync_insights(&c.fb_page_id, &c.fb_page_token) {
                Ok(res) => {
                    let mut c = cfg.lock().unwrap();
                    if let Some(name) = res["page_name"].as_str().filter(|s| !s.is_empty()) {
                        c.fb_page_name = name.to_string();
                    }
                    c.fb_synced = now();
                    let _ = save_config(dir, &c);
                    respond_json(req, 200, res)
                }
                Err(e) => respond_json(req, 400, json!({"error": e})),
            }
        }
        (Method::Post, "/api/open-folder") => {
            open_folder(&eleven::out_dir(dir));
            respond_json(req, 200, json!({"ok": true}))
        }
        (Method::Post, "/api/shorts/open") => {
            let shorts_dir = pack::root(dir).join("Shorts");
            let _ = fs::create_dir_all(&shorts_dir);
            open_folder(&shorts_dir);
            respond_json(req, 200, json!({"ok": true, "dir": shorts_dir.display().to_string()}))
        }
        (Method::Post, "/api/video/folder") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let root = pack::root(dir);
            let name = match v["name"].as_str().filter(|n| !n.is_empty()) {
                Some(n) => n.to_string(),
                None if v["title"].is_string() => {
                    let base = video::folder_name(v["date"].as_str().unwrap_or(""), v["title"].as_str().unwrap_or(""));
                    if v["new"] == true { video::unique_name(&base, |n| root.join(n).exists()) } else { base }
                }
                None => return respond_json(req, 400, json!({"error": "Send the video folder name, or a title and upload date."})),
            };
            let d = match video::dir(dir, &name) {
                Ok(d) => d,
                Err((code, e)) => return respond_json(req, code, json!({"error": e})),
            };
            if v["create"] != false {
                if let Err((code, e)) = video::ensure(dir, &name) {
                    return respond_json(req, code, json!({"error": e}));
                }
            }
            respond_json(req, 200, video::summary(&d, &name))
        }
        (Method::Post, "/api/video/open") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let d = match video::ensure(dir, v["name"].as_str().unwrap_or("")) {
                Ok(d) => d,
                Err((code, e)) => return respond_json(req, code, json!({"error": e})),
            };
            let target = match v["sub"].as_str().filter(|s| !s.is_empty()) {
                None => d,
                Some(s) if video::SUBS.contains(&s) => d.join(s),
                Some(s) if s == video::OLDER || s == format!("{}/{}", video::NARR, video::OLDER) => d.join(video::NARR).join(video::OLDER),
                Some(_) => return respond_json(req, 400, json!({"error": "That subfolder does not exist."})),
            };
            open_folder(&target);
            respond_json(req, 200, json!({"ok": true, "dir": target.display().to_string()}))
        }
        (Method::Post, "/api/video/takes") | (Method::Post, "/api/video/take") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let name = v["name"].as_str().unwrap_or("").to_string();
            let d = match video::dir(dir, &name) {
                Ok(d) => d,
                Err((code, e)) => return respond_json(req, code, json!({"error": e})),
            };
            let _g = video::LOCK.lock().unwrap();
            if path == "/api/video/take" {
                if let Err((code, e)) = video::use_take(&d, v["file"].as_str().unwrap_or("")) {
                    return respond_json(req, code, json!({"error": e}));
                }
            }
            respond_json(req, 200, video::takes(&d, &name))
        }
        (Method::Post, "/api/video/migrate") => {
            let v = match read_json(&mut req, 2 * 1024 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let Some(videos) = v["videos"].as_array().filter(|a| a.len() <= 1000) else {
                return respond_json(req, 400, json!({"error": "Send the list of videos (at most 1000)."}));
            };
            let root = pack::root(dir);
            let _g = video::LOCK.lock().unwrap();
            let (moves, errors) = video::plan(&root, &eleven::out_dir(dir), videos);
            let mut out = if v["dry"] == false {
                video::run(&root, &moves)
            } else {
                json!({"dry": true, "count": moves.len(), "moves": moves.iter().map(|m| m.json(&root)).collect::<Vec<_>>()})
            };
            out["errors"] = json!(errors);
            respond_json(req, 200, out)
        }
        (Method::Post, "/api/edit/scan") | (Method::Post, "/api/edit/premiere") => {
            let v = match read_json(&mut req, 8 * 1024 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let root = pack::root(dir);
            let out = if path == "/api/edit/scan" { edit::scan(&root, &v) } else { edit::premiere(&root, &v) };
            match out {
                Ok(out) => respond_json(req, 200, out),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Get, "/api/edit/filmcraft/status") => respond_json(req, 200, filmcraft::status()),
        (Method::Post, "/api/edit/filmcraft/open")
        | (Method::Post, "/api/edit/filmcraft/sync")
        | (Method::Post, "/api/edit/filmcraft/export") => {
            let v = match read_json(&mut req, 8 * 1024 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let root = pack::root(dir);
            let out = match path.as_str() {
                "/api/edit/filmcraft/open" => filmcraft::open(&root, &v),
                "/api/edit/filmcraft/sync" => filmcraft::sync(&root, &v),
                _ => filmcraft::export(&root, &v),
            };
            match out {
                Ok(out) => respond_json(req, 200, out),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/edit/library") => {
            let lib = edit::library(&pack::root(dir));
            if let Err(e) = fs::create_dir_all(&lib) {
                return respond_json(req, 500, json!({"error": format!("Could not make the Sound library folder: {}", video::why(&e))}));
            }
            open_folder(&lib);
            respond_json(req, 200, json!({"ok": true, "dir": lib.display().to_string()}))
        }
        (Method::Get, "/api/edit/library-list") => {
            respond_json(req, 200, edit::library_info(&pack::root(dir)))
        }
        (Method::Post, "/api/edit/sfx-generate")
        | (Method::Post, "/api/edit/bgm-generate")
        | (Method::Post, "/api/edit/audio-generate") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let raw_kind = if path == "/api/edit/bgm-generate" {
                "bgm".to_string()
            } else {
                v["kind"].as_str().unwrap_or("sfx").trim().to_ascii_lowercase()
            };
            let kind = match raw_kind.as_str() {
                "music" | "bgm" => "bgm",
                "amb" | "ambience" => "ambience",
                _ => "sfx",
            };
            let prompt = v["prompt"].as_str().unwrap_or("").trim();
            if prompt.is_empty() {
                return respond_json(req, 400, json!({"error": "Describe the audio you want to generate."}));
            }
            let overwrite = v["overwrite"].as_bool().unwrap_or(false);
            let replace_file = v["replace_file"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let raw_name = v["name"].as_str().unwrap_or("").trim();
            let slug = eleven::title_slug(if raw_name.is_empty() { prompt } else { raw_name });
            let slug = if slug.is_empty() { format!("{kind}-{}", now()) } else { slug };
            let c = cfg.lock().unwrap().clone();
            let generated = match kind {
                "bgm" => {
                    let dur = v["duration"].as_f64().filter(|d| d.is_finite()).unwrap_or(60.0).clamp(10.0, 300.0);
                    let instrumental = v["instrumental"].as_bool().unwrap_or(true);
                    eleven::generate_music(&c, prompt, dur, instrumental)
                }
                "ambience" => {
                    let dur = v["duration"].as_f64().filter(|d| d.is_finite()).unwrap_or(22.0).clamp(5.0, 30.0);
                    let looping = v["loop"].as_bool().unwrap_or(true);
                    eleven::generate_sfx(&c, prompt, Some(dur), looping)
                }
                _ => {
                    let dur = v["duration"].as_f64().filter(|d| d.is_finite() && (0.5..=30.0).contains(d));
                    let looping = v["loop"].as_bool().unwrap_or(false);
                    eleven::generate_sfx(&c, prompt, dur, looping)
                }
            };
            match generated {
                Ok(bytes) => {
                    let lib = edit::library(&pack::root(dir));
                    match edit::save_library_audio(&lib, &slug, &bytes, overwrite, replace_file) {
                        Ok(saved) => {
                            let fname = saved.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            let secs = edit::sound_info(&saved).map(|(s, _, _)| (s * 1000.0).round() / 1000.0);
                            respond_json(req, 200, json!({
                                "file": fname,
                                "kind": kind,
                                "path": saved.display().to_string(),
                                "url": format!("/api/edit/library-audio/{}", video::enc(&fname)),
                                "seconds": secs
                            }))
                        }
                        Err(e) => respond_json(req, 500, json!({"error": format!("Could not save audio: {}", video::why(&e))})),
                    }
                }
                Err(e) => respond_json(req, 502, json!({"error": e})),
            }
        }
        (Method::Get, p) if p.starts_with("/api/edit/library-audio/") => {
            let lib = edit::library(&pack::root(dir));
            let name = percent_decode(&p["/api/edit/library-audio/".len()..]);
            let lower = name.to_ascii_lowercase();
            let ok = video::valid_file(&name) && (lower.ends_with(".mp3") || lower.ends_with(".wav") || lower.ends_with(".ogg") || lower.ends_with(".m4a"));
            match ok.then(|| lib.join(&name)).filter(|f| f.is_file()) {
                Some(f) => {
                    let ct = match f.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
                        "wav" => "audio/wav",
                        "ogg" => "audio/ogg",
                        "m4a" => "audio/mp4",
                        _ => "audio/mpeg",
                    };
                    respond_media(req, &f, ct)
                }
                None => respond_json(req, 404, json!({"error": "not found"})),
            }
        }
        (Method::Post, "/api/edit/attach-shot") => {
            let folder = query_param(req.url(), "folder").unwrap_or_default();
            let shot = query_param(req.url(), "shot").unwrap_or_default();
            let ext = query_param(req.url(), "ext").unwrap_or_default().to_ascii_lowercase();
            if !video::valid_name(&folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let slug: String = shot.trim().replace('.', "-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            if slug.is_empty() || slug.len() > 24 {
                return respond_json(req, 400, json!({"error": "Invalid shot number."}));
            }
            let is_img = matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp");
            let is_vid = matches!(ext.as_str(), "mp4" | "mov" | "m4v");
            if !is_img && !is_vid {
                return respond_json(req, 400, json!({"error": "Unsupported file type. Use JPG, PNG, WebP, MP4, or MOV."}));
            }
            let mut bytes = Vec::new();
            const MAX_ATTACH: u64 = 150 * 1024 * 1024;
            if let Err(e) = req.as_reader().take(MAX_ATTACH + 1).read_to_end(&mut bytes) {
                return respond_json(req, 400, json!({"error": format!("Could not read uploaded file: {e}")}));
            }
            if bytes.is_empty() || bytes.len() as u64 > MAX_ATTACH {
                return respond_json(req, 400, json!({"error": "File is empty or larger than 150 MB."}));
            }
            let sub = if is_img { video::SUBS[2] } else { video::SUBS[3] };
            let vdir = pack::root(dir).join(&folder);
            let dest_dir = vdir.join(sub);
            if let Err(e) = fs::create_dir_all(&dest_dir) {
                return respond_json(req, 500, json!({"error": format!("Could not open {sub}: {}", video::why(&e))}));
            }
            let fname = format!("shot-{slug}.{ext}");
            match replace_shot_file(&vdir, &slug, &dest_dir.join(&fname), &bytes) {
                Ok(()) => respond_json(req, 200, json!({"ok": true, "file": fname, "sub": sub, "bytes": bytes.len()})),
                Err(e) => respond_json(req, 500, json!({"error": format!("Could not save {fname}: {}", video::why(&e))})),
            }
        }
        (Method::Post, "/api/edit/dedup-clips") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match edit::dedup_clips(&pack::root(dir), &v) {
                Ok(out) => respond_json(req, 200, out),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/edit/remove-shot") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let slug: String = v["shot"].as_str().unwrap_or("").trim().replace('.', "-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            let sub = v["sub"].as_str().unwrap_or("");
            let file = v["file"].as_str().unwrap_or("");
            let vdir = pack::root(dir).join(folder);
            let mut removed = Vec::new();
            if !file.is_empty() && video::valid_file(file) && [video::SUBS[2], video::SUBS[3]].contains(&sub) {
                let sdir = vdir.join(sub);
                let src = sdir.join(file);
                if src.is_file() {
                    let rem_dir = sdir.join("_removed");
                    if let Err(e) = fs::create_dir_all(&rem_dir) {
                        return respond_json(req, 500, json!({"error": format!("Could not create _removed: {}", video::why(&e))}));
                    }
                    let dst = video::free_path(&rem_dir, file, |p| p.exists());
                    if let Err(e) = fs::rename(&src, &dst) {
                        return respond_json(req, 500, json!({"error": format!("Could not remove {file}: {}", video::why(&e))}));
                    }
                    removed.push(format!("{sub}/{file}"));
                }
            }
            if !slug.is_empty() && slug.len() <= 24 {
                removed.extend(archive_shot_files(&vdir, &slug));
            }
            respond_json(req, 200, json!({"ok": true, "removed": removed}))
        }
        (Method::Post, "/api/edit/clear-stock") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            match stock::clear_stock_files(&pack::root(dir).join(folder)) {
                Ok(out) => respond_json(req, 200, out),
                Err(e) => respond_json(req, 500, json!({"error": e})),
            }
        }
        (Method::Post, "/api/edit/autofill-shot") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let slug: String = v["shot"].as_str().unwrap_or("").trim().replace('.', "-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            if slug.is_empty() || slug.len() > 24 {
                return respond_json(req, 400, json!({"error": "Invalid shot number."}));
            }
            let prompt = v["prompt"].as_str().unwrap_or("").trim().to_string();
            if prompt.is_empty() || prompt.len() > 6000 {
                return respond_json(req, 400, json!({"error": "Shot prompt is empty or too long."}));
            }
            let overwrite = v["overwrite"].as_bool() == Some(true);
            let use_ref = v["use_ref"].as_bool() != Some(false);
            let topic = v["topic"].as_str().unwrap_or("").trim();
            let style = v["style"].as_str().unwrap_or("").trim();
            let vdir = pack::root(dir).join(folder);
            let img_dir = vdir.join(video::SUBS[2]);
            if let Err(e) = fs::create_dir_all(&img_dir) {
                return respond_json(req, 500, json!({"error": format!("Could not open 03 Images: {}", video::why(&e))}));
            }
            if overwrite {
                archive_shot_files(&vdir, &slug);
                let rf = v["replace_file"].as_str().unwrap_or("");
                let rs = v["replace_sub"].as_str().unwrap_or("");
                if !rf.is_empty() && video::valid_file(rf) && [video::SUBS[2], video::SUBS[3]].contains(&rs) {
                    let sdir = vdir.join(rs);
                    let src = sdir.join(rf);
                    if src.is_file() {
                        let rem_dir = sdir.join("_removed");
                        if fs::create_dir_all(&rem_dir).is_ok() {
                            let dst = video::free_path(&rem_dir, rf, |p| p.exists());
                            let _ = fs::rename(&src, &dst);
                        }
                    }
                }
            } else {
                for ext in ["jpg", "jpeg", "png", "webp"] {
                    let candidate = format!("shot-{slug}.{ext}");
                    if img_dir.join(&candidate).is_file() {
                        return respond_json(req, 200, json!({"file": candidate, "sub": video::SUBS[2], "cached": true}));
                    }
                }
            }
            let c = cfg.lock().unwrap().clone();
            if c.image_key.is_empty() {
                return respond_json(req, 400, json!({"error": "Set a Gemini image key in Settings (or use Google Flow) to auto-fill missing shot visuals."}));
            }
            let ref_slot = normalize_bible_slot(v["ref_slot"].as_str().unwrap_or("primary"));
            let raw_bible = load_visual_bible(&vdir);
            let combined_bible = raw_bible.as_ref().map(|b| build_ref_bible_for_shot(b, ref_slot));
            let hero_refs: Vec<(Vec<u8>, &'static str)> = if use_ref {
                let wanted: &[&str] = match ref_slot {
                    "both" => &["primary", "secondary"],
                    "secondary" => &["secondary"],
                    "environment" => &["environment"],
                    _ => &["primary"],
                };
                wanted
                    .iter()
                    .filter_map(|sl| {
                        find_hero_ref_slot(&vdir, sl).and_then(|(fname, mime)| {
                            fs::read(img_dir.join(&fname)).ok().map(|b| (b, mime))
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let final_prompt = build_documentary_shot_prompt(&prompt, topic, style, combined_bible.as_ref());
            let model = gemini::image_model(&c);
            let ref_slices: Vec<(&[u8], &str)> = hero_refs.iter().map(|(b, mime)| (b.as_slice(), *mime)).collect();
            let used_prov = if !ref_slices.is_empty() { "gemini-ref" } else { "gemini" };
            let made = gemini::image_with_refs(&c.image_key, &model, &final_prompt, &ref_slices);
            match made {
                Ok((bytes, ext)) => {
                    let fname = format!("shot-{slug}.{ext}");
                    match write_atomic(&img_dir.join(&fname), &bytes) {
                        Ok(()) => respond_json(req, 200, json!({"file": fname, "sub": video::SUBS[2], "provider": used_prov, "ref_locked": !hero_refs.is_empty(), "ref_count": hero_refs.len(), "ref_slot": ref_slot})),
                        Err(e) => respond_json(req, 500, json!({"error": format!("Could not save {fname}: {e}")})),
                    }
                }
                Err(e) => respond_json(req, 502, json!({"error": e, "model": model})),
            }
        }
        (Method::Post, "/api/edit/animate-shot") => {
            let v = match read_json(&mut req, 128 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let vdir = pack::root(dir).join(folder);
            let topic = v["topic"].as_str().unwrap_or("").trim();
            let style = v["style"].as_str().unwrap_or("").trim();
            let bible = load_visual_bible(&vdir);
            let build_motion = |raw_prompt: &str| {
                let base_prompt = if raw_prompt.trim().is_empty() {
                    format!("{topic} in natural habitat")
                } else {
                    raw_prompt.trim().to_string()
                };
                format!(
                    "Subtle cinematic paleontology wildlife documentary camera motion, natural breathing, atmospheric dust/mist drift, smooth slow tracking shot, zero morphing artifacts, zero text. {}",
                    build_documentary_shot_prompt(&base_prompt, topic, style, bible.as_ref())
                )
            };
            let mut flow_items: Vec<Value> = Vec::new();
            if let Some(arr) = v["items"].as_array() {
                for item in arr.iter().take(40) {
                    let s_id = item["shot"].as_str().unwrap_or("").trim();
                    let slug: String = s_id.replace('.', "-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                    if slug.is_empty() || slug.len() > 24 {
                        continue;
                    }
                    let motion_prompt = build_motion(item["prompt"].as_str().unwrap_or(""));
                    flow_items.push(json!({
                        "id": s_id,
                        "kind": "clip",
                        "label": format!("Shot {s_id} -> 04 Video clips"),
                        "prompt": motion_prompt,
                        "folder": folder,
                    }));
                }
            } else {
                let s_id = v["shot"].as_str().unwrap_or("").trim();
                let slug: String = s_id.replace('.', "-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                if slug.is_empty() || slug.len() > 24 {
                    return respond_json(req, 400, json!({"error": "Invalid shot number."}));
                }
                let motion_prompt = build_motion(v["prompt"].as_str().unwrap_or(""));
                flow_items.push(json!({
                    "id": s_id,
                    "kind": "clip",
                    "label": format!("Shot {s_id} -> 04 Video clips"),
                    "prompt": motion_prompt,
                    "folder": folder,
                }));
            }
            if flow_items.is_empty() {
                return respond_json(req, 400, json!({"error": "No valid shots to send to Google Flow."}));
            }
            let count = flow_items.len();
            match flow::send(dir, &json!({"kind": "clip", "folder": folder, "items": flow_items})) {
                Ok(st) => respond_json(req, 200, json!({"ok": true, "flow": true, "mode": "google-flow", "count": count, "status": st})),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/edit/send-missing-flow") => {
            let v = match read_json(&mut req, 256 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let kind = if v["kind"].as_str() == Some("clip") { "clip" } else { "image" };
            let vdir = pack::root(dir).join(folder);
            let topic = v["topic"].as_str().unwrap_or("").trim();
            let style = v["style"].as_str().unwrap_or("").trim();
            let raw_bible = load_visual_bible(&vdir);
            let mut flow_items: Vec<Value> = Vec::new();
            if let Some(arr) = v["items"].as_array() {
                for item in arr.iter().take(80) {
                    let s_id = item["shot"].as_str().unwrap_or("").trim();
                    let slug: String = s_id.replace('.', "-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                    if slug.is_empty() || slug.len() > 24 {
                        continue;
                    }
                    let ref_slot = normalize_bible_slot(item["ref_slot"].as_str().unwrap_or("primary"));
                    let combined_bible = raw_bible.as_ref().map(|b| build_ref_bible_for_shot(b, ref_slot));
                    let raw_prompt = item["prompt"].as_str().unwrap_or("").trim();
                    let base_prompt = if raw_prompt.is_empty() {
                        format!("{topic} in natural habitat")
                    } else {
                        raw_prompt.to_string()
                    };
                    let doc_prompt = build_documentary_shot_prompt(&base_prompt, topic, style, combined_bible.as_ref());
                    let final_prompt = if kind == "clip" {
                        format!("Subtle cinematic paleontology wildlife documentary camera motion, natural breathing, atmospheric dust/mist drift, smooth slow tracking shot, zero morphing artifacts, zero text. {doc_prompt}")
                    } else {
                        doc_prompt
                    };
                    let dest_label = if kind == "clip" { "04 Video clips" } else { "03 Images" };
                    flow_items.push(json!({
                        "id": s_id,
                        "kind": kind,
                        "label": format!("Shot {s_id} -> {dest_label}"),
                        "prompt": final_prompt,
                        "folder": folder,
                    }));
                }
            }
            if flow_items.is_empty() {
                return respond_json(req, 400, json!({"error": "No missing shots to send to Google Flow."}));
            }
            let count = flow_items.len();
            match flow::send(dir, &json!({"kind": kind, "folder": folder, "items": flow_items})) {
                Ok(st) => respond_json(req, 200, json!({"ok": true, "flow": true, "kind": kind, "count": count, "status": st})),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Get, "/api/bible-library") => {
            respond_json(req, 200, json!({"items": load_bible_lib(dir)}))
        }
        (Method::Get, p) if p.starts_with("/api/bible-library/img/") => {
            let fname = percent_decode(&p["/api/bible-library/img/".len()..]);
            if !video::valid_file(&fname) {
                return respond_json(req, 400, json!({"error": "Invalid image name."}));
            }
            let path = bible_lib_dir(dir).join(&fname);
            match fs::read(&path) {
                Ok(bytes) => {
                    let mime = if fname.to_ascii_lowercase().ends_with(".jpg") || fname.to_ascii_lowercase().ends_with(".jpeg") {
                        "image/jpeg"
                    } else if fname.to_ascii_lowercase().ends_with(".webp") {
                        "image/webp"
                    } else {
                        "image/png"
                    };
                    respond(req, 200, mime, bytes)
                }
                Err(_) => respond_json(req, 404, json!({"error": "Image not found."})),
            }
        }
        (Method::Post, "/api/bible-library/save") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match save_bible_lib_entry(dir, &v) {
                Ok((entry, all)) => respond_json(req, 200, json!({"ok": true, "item": entry, "items": all})),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/bible-library/apply") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match apply_bible_lib_entry(dir, &v) {
                Ok(out) => respond_json(req, 200, out),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/bible-library/delete") => {
            let v = match read_json(&mut req, 16 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let id = v["id"].as_str().unwrap_or("").trim();
            match delete_bible_lib_entry(dir, id) {
                Ok(all) => respond_json(req, 200, json!({"ok": true, "items": all})),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/thumb/critique") => {
            let v = match read_json(&mut req, 16 * 1024 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let title = v["title"].as_str().unwrap_or("").trim();
            // The no-text thumbnail style: having no words is the design, not something to fix.
            let no_text = v["no_text"].as_bool() == Some(true);
            let thumb_text = if no_text { "none, by design (do not suggest adding text)" } else { v["thumb_text"].as_str().unwrap_or("").trim() };
            let topic = v["topic"].as_str().unwrap_or("").trim();
            let img_bytes = if let Some(durl) = v["image_data_url"].as_str().filter(|s| !s.is_empty()) {
                facebook::decode_data_url_image(durl).map(|(b, _, _)| b)
            } else {
                let folder = v["folder"].as_str().unwrap_or("");
                let file = v["file"].as_str().unwrap_or("");
                if video::valid_name(folder) && video::valid_file(file) {
                    fs::read(pack::root(dir).join(folder).join(video::SUBS[5]).join(file)).map_err(|e| format!("Could not read thumbnail: {e}"))
                } else {
                    Err("Provide a rendered thumbnail preview or pick a saved thumbnail file.".into())
                }
            };
            let Ok(bytes) = img_bytes else {
                return respond_json(req, 400, json!({"error": img_bytes.unwrap_err()}));
            };
            let (w, h, ext) = inspect_image_geometry(&bytes);
            let mime = match ext {
                "png" => "image/png",
                "webp" => "image/webp",
                _ => "image/jpeg",
            };
            let mut warnings: Vec<String> = Vec::new();
            let words = if no_text { 0 } else { thumb_text.split_whitespace().count() };
            if w > 0 && w < 1280 {
                warnings.push(format!("Low resolution ({w}x{h}px). Aim for 1280x720 or higher."));
            }
            if w > 0 && h > 0 {
                let ratio = w as f64 / h as f64;
                if (ratio - 16.0 / 9.0).abs() > 0.12 {
                    warnings.push(format!("Aspect ratio is {:.2}:1 (YouTube expects 16:9).", ratio));
                }
            }
            if words > 4 {
                warnings.push(format!("Thumbnail text has {words} words. Keep it to 4 words or fewer for phone legibility."));
            }
            if title.chars().count() > 60 {
                warnings.push(format!("Title is {} chars. Trim under 60 chars to avoid truncation.", title.chars().count()));
            }
            let c = cfg.lock().unwrap().clone();
            let vision_key = if !c.gemini_key.is_empty() {
                c.gemini_key.as_str()
            } else if !c.image_key.is_empty() {
                c.image_key.as_str()
            } else {
                ""
            };
            let mut ai_error = None;
            if !vision_key.is_empty() {
                let asked = gemini::vision_model(vision_key, &c.gemini_model)
                    .and_then(|m| gemini::critique_thumbnail(vision_key, &m, &bytes, mime, title, thumb_text, topic));
                if let Err(e) = &asked {
                    ai_error = Some(e.clone());
                }
                if let Ok(ai) = asked {
                    let score = ai["score"].as_i64().unwrap_or(7).clamp(1, 10);
                    let mut fixes: Vec<String> = ai["fixes"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    for wn in &warnings {
                        if !fixes.contains(wn) {
                            fixes.push(wn.clone());
                        }
                    }
                    return respond_json(req, 200, json!({
                        "ok": true,
                        "mode": "ai+geometry",
                        "width": w,
                        "height": h,
                        "score": score,
                        "readability_168px": ai["readability_168px"].as_str().unwrap_or(if words <= 4 { "Pass" } else { "Borderline" }),
                        "contrast": ai["contrast"].as_str().unwrap_or(""),
                        "curiosity_gap": ai["curiosity_gap"].as_str().unwrap_or(""),
                        "fixes": fixes,
                        "warnings": warnings,
                    }));
                }
            }
            let base_score = (10i64 - (warnings.len() as i64) * 2).clamp(3, 9);
            respond_json(req, 200, json!({
                "ok": true,
                "mode": "geometry",
                "width": w,
                "height": h,
                "score": base_score,
                "readability_168px": if words <= 4 { "Pass" } else { "Borderline" },
                "contrast": "Add a Gemini API key in Settings for full visual contrast & focal-point scoring.",
                "curiosity_gap": if no_text { "No text by design: check that the image alone raises a question the title answers." } else if !thumb_text.is_empty() && !title.is_empty() { "Check that text complements (does not repeat) your title." } else { "Add a concise 2-4 word thumbnail hook." },
                "fixes": warnings.clone(),
                "warnings": warnings,
                "ai_error": ai_error,
            }))
        }
        (Method::Post, "/api/edit/hero-ref") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let action = v["action"].as_str().unwrap_or("generate");
            let vdir = pack::root(dir).join(folder);
            let img_dir = vdir.join(video::SUBS[2]);
            if let Err(e) = fs::create_dir_all(&img_dir) {
                return respond_json(req, 500, json!({"error": format!("Could not open 03 Images: {}", video::why(&e))}));
            }
            let slot = normalize_bible_slot(v["slot"].as_str().unwrap_or("primary"));
            let stem = hero_ref_slot_stem(slot);
            let save_bible = |v: &Value, file: &str| {
                let entry = json!({
                    "species": v["species"].as_str().unwrap_or("").trim().chars().take(120).collect::<String>(),
                    "appearance": v["appearance"].as_str().unwrap_or("").trim().chars().take(800).collect::<String>(),
                    "lighting": v["lighting"].as_str().unwrap_or("").trim().chars().take(400).collect::<String>(),
                    "palette": v["palette"].as_str().unwrap_or("").trim().chars().take(240).collect::<String>(),
                    "file": file,
                    "updated_at": now(),
                });
                let bible = merge_visual_bible_slot(&vdir, slot, entry);
                let _ = write_atomic(&img_dir.join("_visual-bible.json"), bible.to_string().as_bytes());
                bible
            };
            match action {
                "clear" => {
                    let removed = archive_hero_ref_slot(&vdir, slot);
                    respond_json(req, 200, json!({"ok": true, "slot": slot, "removed": removed}))
                }
                "save_bible" => {
                    let existing = find_hero_ref_slot(&vdir, slot).map(|(f, _)| f).unwrap_or_default();
                    let bible = save_bible(&v, &existing);
                    respond_json(req, 200, json!({"ok": true, "slot": slot, "file": existing, "bible": bible}))
                }
                "promote" => {
                    let sub = v["sub"].as_str().unwrap_or("");
                    let file = v["file"].as_str().unwrap_or("");
                    if !video::valid_file(file) || ![video::SUBS[2], video::SUBS[3]].contains(&sub) {
                        return respond_json(req, 400, json!({"error": "Pick an existing image file to lock as Hero Reference."}));
                    }
                    let src = vdir.join(sub).join(file);
                    let Ok(bytes) = fs::read(&src) else {
                        return respond_json(req, 404, json!({"error": format!("{file} could not be read.")}));
                    };
                    let (_, _, det_ext) = inspect_image_geometry(&bytes);
                    let ext = if det_ext == "bin" { "png" } else { det_ext };
                    archive_hero_ref_slot(&vdir, slot);
                    let dst_name = format!("{stem}.{ext}");
                    if let Err(e) = write_atomic(&img_dir.join(&dst_name), &bytes) {
                        return respond_json(req, 500, json!({"error": format!("Could not save {dst_name}: {e}")}));
                    }
                    let prev_slot = load_visual_bible(&vdir)
                        .and_then(|b| b["slots"][slot].clone().as_object().cloned())
                        .unwrap_or_default();
                    let sp = v["species"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| prev_slot.get("species").and_then(|x| x.as_str()).unwrap_or(""));
                    let app = prev_slot.get("appearance").and_then(|x| x.as_str()).unwrap_or("");
                    let lt = v["lighting"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| prev_slot.get("lighting").and_then(|x| x.as_str()).unwrap_or(""));
                    let entry = json!({
                        "species": sp.trim(),
                        "appearance": app.trim(),
                        "lighting": lt.trim(),
                        "palette": prev_slot.get("palette").and_then(|x| x.as_str()).unwrap_or(""),
                        "file": dst_name,
                        "updated_at": now(),
                    });
                    let bible = merge_visual_bible_slot(&vdir, slot, entry);
                    let _ = write_atomic(&img_dir.join("_visual-bible.json"), bible.to_string().as_bytes());
                    respond_json(req, 200, json!({"ok": true, "slot": slot, "file": dst_name, "sub": video::SUBS[2], "bible": bible}))
                }
                _ => {
                    let species = v["species"].as_str().unwrap_or("").trim();
                    let appearance = v["appearance"].as_str().unwrap_or("").trim();
                    let lighting = v["lighting"].as_str().unwrap_or("").trim();
                    let palette = v["palette"].as_str().unwrap_or("").trim();
                    if species.is_empty() && appearance.is_empty() {
                        return respond_json(req, 400, json!({"error": "Enter a species or visual description for the Hero Reference."}));
                    }
                    let c = cfg.lock().unwrap().clone();
                    if c.image_key.is_empty() {
                        return respond_json(req, 400, json!({"error": "Set a Gemini image key in Settings (or upload a reference image) to generate a Hero Reference."}));
                    }
                    let prompt = if slot == "environment" {
                        format!(
                            "16:9 widescreen paleontology establishing biome plate (Prehistoric Planet / BBC Earth realism), atmospheric wide vista of {species}. Terrain & flora details: {appearance}. Visual look: {lighting}. Color palette: {palette}. Zero animals in foreground, zero text, zero watermark.",
                            species = if species.is_empty() { "ancient prehistoric landscape" } else { species },
                            appearance = if appearance.is_empty() { "scientifically plausible prehistoric terrain, rivers, rocks, and vegetation" } else { appearance },
                            lighting = if lighting.is_empty() { "cinematic natural documentary daylight, sharp detail" } else { lighting },
                            palette = if palette.is_empty() { "earthy natural documentary tones" } else { palette },
                        )
                    } else {
                        format!(
                            "16:9 widescreen paleontology character reference plate (Prehistoric Planet / BBC Earth realism), crystal-clear neutral daylight study showing full body profile and distinctive anatomy of {species}. Traits: {appearance}. Visual look: {lighting}. Color palette: {palette}. Clean natural habitat backdrop, zero text, zero labels, zero watermark.",
                            species = if species.is_empty() { "prehistoric animal" } else { species },
                            appearance = if appearance.is_empty() { "scientifically accurate musculoskeletal anatomy and natural skin/fur texture" } else { appearance },
                            lighting = if lighting.is_empty() { "cinematic natural documentary daylight, sharp detail" } else { lighting },
                            palette = if palette.is_empty() { "earthy natural documentary tones" } else { palette },
                        )
                    };
                    let made = gemini::image(&c.image_key, &gemini::image_model(&c), &prompt);
                    match made {
                        Ok((bytes, ext)) => {
                            archive_hero_ref_slot(&vdir, slot);
                            let fname = format!("{stem}.{ext}");
                            match write_atomic(&img_dir.join(&fname), &bytes) {
                                Ok(()) => {
                                    let bible = save_bible(&v, &fname);
                                    respond_json(req, 200, json!({"ok": true, "slot": slot, "file": fname, "sub": video::SUBS[2], "bible": bible}))
                                }
                                Err(e) => respond_json(req, 500, json!({"error": format!("Could not save {fname}: {e}")})),
                            }
                        }
                        Err(e) => respond_json(req, 502, json!({"error": e})),
                    }
                }
            }
        }
        (Method::Post, "/api/edit/hero-ref-upload") => {
            let folder = query_param(req.url(), "folder").unwrap_or_default();
            if !video::valid_name(&folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let slot_q = query_param(req.url(), "slot").unwrap_or_else(|| "primary".into());
            let slot = normalize_bible_slot(&slot_q);
            let stem = hero_ref_slot_stem(slot);
            let species = query_param(req.url(), "species").unwrap_or_default();
            let lighting = query_param(req.url(), "lighting").unwrap_or_default();
            let mut bytes = Vec::new();
            const MAX_REF: u64 = 20 * 1024 * 1024;
            if let Err(e) = req.as_reader().take(MAX_REF + 1).read_to_end(&mut bytes) {
                return respond_json(req, 400, json!({"error": format!("Could not read image upload: {e}")}));
            }
            if bytes.is_empty() || bytes.len() as u64 > MAX_REF {
                return respond_json(req, 400, json!({"error": "Image file is empty or larger than 20 MB."}));
            }
            let (w, h, det_ext) = inspect_image_geometry(&bytes);
            if !matches!(det_ext, "png" | "jpg" | "webp") {
                return respond_json(req, 400, json!({"error": "Unsupported image file. Upload a valid PNG, JPEG, or WebP file."}));
            }
            let vdir = pack::root(dir).join(&folder);
            let img_dir = vdir.join(video::SUBS[2]);
            if let Err(e) = fs::create_dir_all(&img_dir) {
                return respond_json(req, 500, json!({"error": format!("Could not open 03 Images: {}", video::why(&e))}));
            }
            archive_hero_ref_slot(&vdir, slot);
            let fname = format!("{stem}.{det_ext}");
            if let Err(e) = write_atomic(&img_dir.join(&fname), &bytes) {
                return respond_json(req, 500, json!({"error": format!("Could not save {fname}: {e}")}));
            }
            let prev_slot = load_visual_bible(&vdir)
                .and_then(|b| b["slots"][slot].clone().as_object().cloned())
                .unwrap_or_default();
            let sp = if !species.trim().is_empty() { species.trim().to_string() } else { prev_slot.get("species").and_then(|x| x.as_str()).unwrap_or("").to_string() };
            let lt = if !lighting.trim().is_empty() { lighting.trim().to_string() } else { prev_slot.get("lighting").and_then(|x| x.as_str()).unwrap_or("").to_string() };
            let entry = json!({
                "species": sp.chars().take(120).collect::<String>(),
                "appearance": prev_slot.get("appearance").and_then(|x| x.as_str()).unwrap_or(""),
                "lighting": lt.chars().take(400).collect::<String>(),
                "palette": prev_slot.get("palette").and_then(|x| x.as_str()).unwrap_or(""),
                "file": fname,
                "updated_at": now(),
            });
            let bible = merge_visual_bible_slot(&vdir, slot, entry);
            let _ = write_atomic(&img_dir.join("_visual-bible.json"), bible.to_string().as_bytes());
            respond_json(req, 200, json!({
                "ok": true,
                "slot": slot,
                "file": fname,
                "sub": video::SUBS[2],
                "width": w,
                "height": h,
                "bible": bible
            }))
        }
        (Method::Post, "/api/edit/audit-visuals") => {
            let v = match read_json(&mut req, 256 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let topic = v["topic"].as_str().unwrap_or("").trim();
            let use_ai = v["use_ai"].as_bool() != Some(false);
            let shots = v["shots"].as_array().cloned().unwrap_or_default();
            if shots.is_empty() || shots.len() > 80 {
                return respond_json(req, 400, json!({"error": "Provide between 1 and 80 placed shots to audit."}));
            }
            let vdir = pack::root(dir).join(folder);
            let c = cfg.lock().unwrap().clone();
            let vision_key = if !c.gemini_key.is_empty() {
                c.gemini_key.as_str()
            } else if !c.image_key.is_empty() {
                c.image_key.as_str()
            } else {
                ""
            };
            // Set when the AI check cannot run, so the result says so instead of looking like a full check.
            let mut ai_error = None;
            let mut vision_model = String::new();
            if use_ai && !vision_key.is_empty() {
                match gemini::vision_model(vision_key, &c.gemini_model) {
                    Ok(m) => vision_model = m,
                    Err(e) => ai_error = Some(e),
                }
            }
            let mut ai_fails = 0usize;

            let mut results = Vec::with_capacity(shots.len());
            let mut ai_calls = 0usize;
            let mut flagged = 0usize;
            for item in shots.iter().take(80) {
                let shot = item["shot"].as_str().unwrap_or("").to_string();
                let sub = item["sub"].as_str().unwrap_or(video::SUBS[2]);
                let file = item["file"].as_str().unwrap_or("");
                let prompt = item["prompt"].as_str().unwrap_or("");
                if !video::valid_file(file) || ![video::SUBS[2], video::SUBS[3]].contains(&sub) {
                    continue;
                }
                let path = vdir.join(sub).join(file);
                let lfile = file.to_ascii_lowercase();
                if lfile.ends_with(".mp4") || lfile.ends_with(".mov") || lfile.ends_with(".m4v") {
                    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    let ok = size >= 32 * 1024;
                    if !ok {
                        flagged += 1;
                    }
                    results.push(json!({
                        "shot": shot, "file": file, "sub": sub,
                        "width": 0, "height": 0, "score": if ok { 5 } else { 1 }, "ok": ok,
                        "issues": if ok { json!([]) } else { json!(["Video clip file is too small or empty (< 32 KB)."]) },
                        "fix": if ok { "" } else { "Replace or regenerate this shot clip." }
                    }));
                    continue;
                }
                let Ok(bytes) = fs::read(&path) else {
                    flagged += 1;
                    results.push(json!({
                        "shot": shot, "file": file, "sub": sub,
                        "width": 0, "height": 0, "score": 1, "ok": false,
                        "issues": ["File missing or unreadable."],
                        "fix": "Regenerate AI visual for this shot."
                    }));
                    continue;
                };
                let (w, h, ext) = inspect_image_geometry(&bytes);
                let mut issues: Vec<String> = Vec::new();
                if bytes.len() < 8 * 1024 {
                    issues.push("Image file is suspiciously small (< 8 KB).".into());
                }
                if w == 0 || h == 0 || ext == "bin" {
                    issues.push("Could not verify valid PNG/JPEG/WebP image dimensions.".into());
                } else {
                    if w < 1024 || h < 576 {
                        issues.push(format!("Low resolution ({w}x{h}); target at least 1280x720."));
                    }
                    let ratio = w as f64 / h.max(1) as f64;
                    if !(1.30..=2.25).contains(&ratio) {
                        issues.push(format!("Non-16:9 aspect ratio ({w}x{h})."));
                    }
                }
                let mut score: u64 = if issues.is_empty() { 4 } else { 1 };
                let mut fix = if issues.is_empty() { String::new() } else { "Regenerate AI image at 16:9 HD.".into() };
                if !vision_model.is_empty() && ai_fails < 2 && ai_calls < 20 && ext != "bin" && bytes.len() <= 8 * 1024 * 1024 {
                    let mime = match ext {
                        "jpg" => "image/jpeg",
                        "webp" => "image/webp",
                        _ => "image/png",
                    };
                    let asked = gemini::audit_image(vision_key, &vision_model, &bytes, mime, topic, prompt);
                    if let Err(e) = &asked {
                        ai_fails += 1;
                        ai_error = Some(e.clone());
                    }
                    if let Ok(ai_res) = asked {
                        ai_calls += 1;
                        let ai_score = ai_res["score"].as_u64().unwrap_or(4).clamp(1, 5);
                        score = if issues.is_empty() { ai_score } else { ai_score.min(2) };
                        if let Some(arr) = ai_res["issues"].as_array() {
                            for it in arr {
                                if let Some(s) = it.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                    issues.push(s.to_string());
                                }
                            }
                        }
                        if let Some(f) = ai_res["fix"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            fix = f.to_string();
                        }
                    }
                }
                let ok = issues.is_empty() && score >= 3;
                if !ok {
                    flagged += 1;
                }
                results.push(json!({
                    "shot": shot, "file": file, "sub": sub,
                    "width": w, "height": h, "score": score, "ok": ok,
                    "issues": issues, "fix": fix
                }));
            }
            respond_json(req, 200, json!({
                "ok": true,
                "mode": if ai_calls > 0 { "vision+geometry" } else { "geometry" },
                "ai_calls": ai_calls,
                "ai_error": ai_error,
                "checked": results.len(),
                "flagged": flagged,
                "results": results,
            }))
        }
        (Method::Post, "/api/edit/stock-search") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let prompt = v["prompt"].as_str().unwrap_or("").trim();
            let cls = stock::classify_shot(prompt);
            let q = v["query"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&cls.query).to_string();
            let media = v["media"].as_str().unwrap_or("all");
            let folder = v["folder"].as_str().unwrap_or("");
            let exclude = if video::valid_name(folder) {
                stock::load_used_ids(&pack::root(dir).join(folder))
            } else {
                std::collections::HashSet::new()
            };
            let px_key = cfg.lock().unwrap().pexels_key.clone();
            match stock::search(&px_key, &q, media, &exclude) {
                Ok(items) => respond_json(req, 200, json!({
                    "items": items,
                    "query": q,
                    "broll": cls.broll,
                    "reason": cls.reason,
                    "has_pexels": !px_key.is_empty(),
                })),
                Err(e) => respond_json(req, 502, json!({"error": e, "query": q, "has_pexels": !px_key.is_empty()})),
            }
        }
        (Method::Post, "/api/edit/stock-download") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let slug: String = v["shot"].as_str().unwrap_or("").trim().replace('.', "-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            if slug.is_empty() || slug.len() > 24 {
                return respond_json(req, 400, json!({"error": "Invalid shot number."}));
            }
            let item: stock::StockItem = match serde_json::from_value(v["item"].clone()) {
                Ok(it) => it,
                Err(e) => return respond_json(req, 400, json!({"error": format!("Invalid stock item: {e}")})),
            };
            match stock::download_for_shot(&pack::root(dir).join(folder), &slug, &item) {
                Ok(out) => respond_json(req, 200, out),
                Err(e) => respond_json(req, 502, json!({"error": e})),
            }
        }
        (Method::Post, "/api/edit/stock-autofill") => {
            let v = match read_json(&mut req, 32 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let folder = v["folder"].as_str().unwrap_or("");
            if !video::valid_name(folder) {
                return respond_json(req, 400, json!({"error": "Invalid video folder name."}));
            }
            let slug: String = v["shot"].as_str().unwrap_or("").trim().replace('.', "-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            if slug.is_empty() || slug.len() > 24 {
                return respond_json(req, 400, json!({"error": "Invalid shot number."}));
            }
            let vdir = pack::root(dir).join(folder);
            for sub in [video::SUBS[2], video::SUBS[3]] {
                for ext in ["jpg", "jpeg", "png", "webp", "mp4", "mov", "m4v"] {
                    let candidate = format!("shot-{slug}.{ext}");
                    if vdir.join(sub).join(&candidate).is_file() {
                        return respond_json(req, 200, json!({"file": candidate, "sub": sub, "cached": true}));
                    }
                }
            }
            let prompt = v["prompt"].as_str().unwrap_or("").trim();
            let force = v["force"].as_bool() == Some(true);
            let cls = stock::classify_shot(prompt);
            if !force && !cls.broll {
                return respond_json(req, 200, json!({"skipped": true, "query": cls.query, "reason": cls.reason}));
            }
            let exclude = stock::load_used_ids(&vdir);
            let px_key = cfg.lock().unwrap().pexels_key.clone();
            let items = match stock::search(&px_key, &cls.query, "all", &exclude) {
                Ok(list) => list,
                Err(e) => return respond_json(req, 502, json!({"error": e, "query": cls.query})),
            };
            let Some(top) = stock::pick_best_autofill(&items, &cls.query) else {
                return respond_json(req, 200, json!({"skipped": true, "query": cls.query, "reason": "no clean high-relevance stock match passed quality filter"}));
            };
            match stock::download_for_shot(&vdir, &slug, top) {
                Ok(out) => respond_json(req, 200, out),
                Err(e) => respond_json(req, 502, json!({"error": e, "query": cls.query})),
            }
        }
        (Method::Get, "/api/clip/status") => respond_json(req, 200, clip::status()),
        (Method::Post, "/api/clip/setup") => {
            clip::start_setup();
            respond_json(req, 200, clip::status())
        }
        (Method::Post, "/api/clip/render") => {
            let v = match read_json(&mut req, 256 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match clip::start(dir, &v) {
                Ok(id) => respond_json(req, 200, json!({"job": id})),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/clip/photo") => match read_body(&mut req, clip::MAX_PHOTO).and_then(|b| clip::add_photo(dir, &b)) {
            Ok(v) => respond_json(req, 200, v),
            Err(e) => respond_json(req, 400, json!({"error": e})),
        },
        (Method::Get, p) if p.starts_with("/api/clip/photo/") => match clip::photo(dir, &p["/api/clip/photo/".len()..]) {
            Some(f) => {
                let ct = video::image_type(&f.to_string_lossy()).unwrap_or("application/octet-stream");
                respond_media(req, &f, ct)
            }
            None => respond_json(req, 404, json!({"error": "This picture is gone. Add it again."})),
        },
        (Method::Get, p) if p.starts_with("/api/clip/file/") => match p["/api/clip/file/".len()..].parse().ok().and_then(clip::saved) {
            Some(f) if has_ext(&f.to_string_lossy(), &["mp4"]) => respond_media(req, &f, "video/mp4"),
            _ => respond_json(req, 404, json!({"error": "This video is gone."})),
        },
        (Method::Post, "/api/clip/open") => {
            let v = match read_json(&mut req, 16 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match clip::home(dir, v["folder"].as_str().unwrap_or("")) {
                Ok(d) => {
                    let _ = fs::create_dir_all(&d);
                    open_folder(&d);
                    respond_json(req, 200, json!({"ok": true}))
                }
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/tools/run") => {
            // Finish film sends its labels and captions as pictures.
            let v = match read_json(&mut req, 48 * 1024 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match clip::tool(dir, &cfg.lock().unwrap().clone(), &v) {
                Ok(id) => respond_json(req, 200, json!({"job": id})),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Get, p) if p.starts_with("/api/tools/thumb/") => match clip::thumb(&p["/api/tools/thumb/".len()..]) {
            Some(b) => respond(req, 200, "image/png", b),
            None => respond_json(req, 404, json!({"error": "No picture."})),
        },
        (Method::Get, p) if p.starts_with("/api/clip/job/") => match p["/api/clip/job/".len()..].parse().ok().and_then(clip::job) {
            Some(j) => respond_json(req, 200, j),
            None => respond_json(req, 404, json!({"error": "This clip job is gone. Make it again."})),
        },
        (Method::Get, p) if p.starts_with("/api/clip/still/") => match p["/api/clip/still/".len()..].parse().ok().and_then(clip::still) {
            Some(b) => respond(req, 200, "image/png", b),
            None => respond_json(req, 404, json!({"error": "This preview is gone."})),
        },
        (Method::Post, "/api/pack/voice") => {
            let v = match read_json(&mut req, 512 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            match pack::voice(&c, dir, &v) {
                Ok(out) => respond_json(req, 200, out),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/pack/patch-audio") => {
            let v = match read_json(&mut req, 256 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let c = cfg.lock().unwrap().clone();
            match pack::patch_audio(&c, dir, &v) {
                Ok(out) => respond_json(req, 200, out),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/pack/finish") => {
            let v = match read_json(&mut req, 4 * 1024 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match pack::finish(dir, &v) {
                Ok(out) => respond_json(req, 200, out),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Post, "/api/pack/open") => {
            let v = match read_json(&mut req, 64 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let d = match v["folder"].as_str().filter(|f| !f.is_empty()) {
                Some(f) => match video::dir(dir, f) {
                    Ok(d) => d,
                    Err((code, e)) => return respond_json(req, code, json!({"error": e})),
                },
                None => {
                    let Some(slug) = pack::slug(v["slug"].as_str().unwrap_or("")) else {
                        return respond_json(req, 400, json!({"error": "The folder name is not valid."}));
                    };
                    pack::root(dir).join(&slug)
                }
            };
            if !d.is_dir() {
                return respond_json(req, 404, json!({"error": "This edit pack folder does not exist yet."}));
            }
            open_folder(&d);
            respond_json(req, 200, json!({"ok": true, "dir": d.display().to_string()}))
        }
        // Backup: profile, settings (never the API key), Studio data, plans and AI results.
        (Method::Get, "/api/backup") => {
            let c = cfg.lock().unwrap().clone();
            let last = {
                let _guard = LAST_JSON_LOCK.lock().unwrap();
                store::read(dir, "last.json")
            };
            let last = match last {
                Ok(v) => v,
                Err(e) => return respond_json(req, 500, json!({"error": format!("No backup was made. {e}")})),
            };
            respond_json(req, 200, json!({
                "app": "terra-studio", "version": 2, "created": now(),
                "settings": {
                    "model": c.model, "effort": c.effort, "profile": c.profile,
                    "voice_provider": c.voice_provider, "eleven_model": c.eleven_model,
                    "gemini_tts_model": c.gemini_tts_model, "gemini_tts_style": c.gemini_tts_style,
                    "voicestudio_model": c.voicestudio_model, "pronunciations": c.pronunciations
                },
                "data": load_data(dir),
                "last": last,
            }))
        }
        (Method::Post, "/api/restore") => {
            let v = match read_json(&mut req, 4 * MAX_UPLOAD) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            if v["app"] != "terra-studio" {
                return respond_json(req, 400, json!({"error": "This file is not a Terra Studio backup."}));
            }
            let result = (|| -> Result<(), String> {
                {
                    let _l = LAST_JSON_LOCK.lock().unwrap();
                    let _d = DATA_JSON_LOCK.lock().unwrap();
                    store::copy_before_restore(dir)?;
                }
                if v["data"].is_object() {
                    let _g = DATA_JSON_LOCK.lock().unwrap();
                    write_atomic(&dir.join("data.json"), v["data"].to_string().as_bytes()).map_err(|e| e.to_string())?;
                }
                if v["last"].is_object() {
                    let _g = LAST_JSON_LOCK.lock().unwrap();
                    write_atomic(&dir.join("last.json"), v["last"].to_string().as_bytes()).map_err(|e| e.to_string())?;
                }
                let mut c = cfg.lock().unwrap();
                restore_settings(&mut c, &v["settings"]);
                save_config(dir, &c)
            })();
            match result {
                Ok(()) => respond_json(req, 200, json!({"ok": true})),
                Err(e) => respond_json(req, 500, json!({"error": format!("Could not restore the backup: {e}")})),
            }
        }
        // Last AI result per tool, so reopening the app does not cost a new call.
        (Method::Get, "/api/last") => {
            // Ideas that Claude Desktop sent (Terra Studio for Claude) are taken in here, once.
            let _guard = LAST_JSON_LOCK.lock().unwrap();
            match store::read(dir, "last.json") {
                Ok(mut all) => {
                    take_claude_inbox(dir, &mut all);
                    respond_json(req, 200, all)
                }
                Err(e) => respond_json(req, 500, json!({"error": e})),
            }
        }
        // Registers TerraMCP.exe (next to TerraStudio.exe) in Claude Desktop's config, keeping everything else in it.
        (Method::Post, "/api/claude/install") => match claude_register() {
            Ok(paths) => respond_json(req, 200, json!({"ok": true, "files": paths})),
            Err(e) => respond_json(req, 500, json!({"error": e})),
        },
        (Method::Get, "/api/mcp/status") => respond_json(req, 200, mcp_status()),
        (Method::Post, "/api/mcp/install") => {
            let v = match read_json(&mut req, 16 * 1024) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let target = v["target"].as_str().unwrap_or("all");
            if !["antigravity", "claude_code", "claude_desktop", "all"].contains(&target) {
                return respond_json(req, 400, json!({"error": "Unknown MCP target."}));
            }
            match mcp_register(target) {
                Ok(files) => respond_json(req, 200, json!({"ok": true, "target": target, "files": files, "status": mcp_status()})),
                Err(e) => respond_json(req, 500, json!({"error": e})),
            }
        }
        (Method::Post, "/api/last") => {
            let v = match read_json(&mut req, MAX_LAST) {
                Ok(v) => v,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let Some(key) = v["key"].as_str().filter(|k| k.len() <= 32) else {
                return respond_json(req, 400, json!({"error": "bad key"}));
            };
            let _guard = LAST_JSON_LOCK.lock().unwrap();
            let mut all = match store::read(dir, "last.json") {
                Ok(v) => v,
                Err(e) => return respond_json(req, 500, json!({"error": e})),
            };
            all[key] = v["value"].clone();
            match write_atomic(&dir.join("last.json"), all.to_string().as_bytes()) {
                Ok(()) => respond_json(req, 200, json!({"ok": true})),
                Err(e) => respond_json(req, 500, json!({"error": e.to_string()})),
            }
        }
        (Method::Delete, "/api/data") => {
            let _guard = DATA_JSON_LOCK.lock().unwrap();
            let _ = fs::remove_file(dir.join("data.json"));
            respond_json(req, 200, json!({"ok": true}))
        }
        (Method::Post, "/api/import") => {
            let name = header(&req, "X-Filename").map(|s| percent_decode(&s)).unwrap_or_default();
            let body = match read_body(&mut req, MAX_UPLOAD) {
                Ok(b) => b,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            match import(&body, &name, dir) {
                Ok(found) => respond_json(req, 200, json!({"found": found})),
                Err(e) => respond_json(req, 400, json!({"error": e})),
            }
        }
        (Method::Post, "/api/thumb") | (Method::Delete, "/api/thumb") => {
            let id = query_param(req.url(), "id").unwrap_or_default();
            let Some(stem) = thumb_stem(&id) else {
                return respond_json(req, 400, json!({"error": "invalid id"}));
            };
            let tdir = dir.join("thumbs");
            let clear = |keep: &str| {
                for ext in ["jpg", "png", "webp"].into_iter().filter(|e| *e != keep) {
                    let _ = fs::remove_file(tdir.join(format!("{stem}.{ext}")));
                }
            };
            if *req.method() == Method::Delete {
                clear("");
                return respond_json(req, 200, json!({"ok": true}));
            }
            let body = match read_body(&mut req, 8 * 1024 * 1024) {
                Ok(b) => b,
                Err(e) => return respond_json(req, 400, json!({"error": e})),
            };
            let ext = match body.get(..12) {
                Some([0xFF, 0xD8, 0xFF, ..]) => "jpg",
                Some(h) if h.starts_with(b"\x89PNG") => "png",
                Some(h) if h.starts_with(b"RIFF") && &h[8..12] == b"WEBP" => "webp",
                _ => return respond_json(req, 400, json!({"error": "Choose a JPG, PNG or WebP image."})),
            };
            let _ = fs::create_dir_all(&tdir);
            match write_atomic(&tdir.join(format!("{stem}.{ext}")), &body) {
                Ok(()) => {
                    clear(ext);
                    respond_json(req, 200, json!({"ok": true}))
                }
                Err(e) => respond_json(req, 500, json!({"error": format!("Could not save the image: {e}")})),
            }
        }
        (Method::Get, p) if p.starts_with("/api/thumb/") => {
            let id = percent_decode(&p["/api/thumb/".len()..]);
            let found = thumb_stem(&id).and_then(|stem| {
                [("jpg", "image/jpeg"), ("png", "image/png"), ("webp", "image/webp")]
                    .iter()
                    .find_map(|(ext, ct)| fs::read(dir.join("thumbs").join(format!("{stem}.{ext}"))).ok().map(|b| (b, *ct)))
            });
            match found {
                Some((bytes, ct)) => respond(req, 200, ct, bytes),
                None => respond_json(req, 404, json!({"error": "not found"})),
            }
        }
        // The window tells us its theme so the title bar can match it.
        (Method::Post, "/api/skin") => {
            let skin = query_param(req.url(), "skin").unwrap_or_default();
            #[cfg(windows)]
            native::tint_title(&skin);
            #[cfg(not(windows))]
            let _ = skin;
            respond_json(req, 200, json!({"ok": true}))
        }
        (Method::Post, "/api/show") => {
            #[cfg(windows)]
            let shown = native::show();
            #[cfg(not(windows))]
            let shown = false;
            respond_json(req, 200, json!({"shown": shown}));
        }
        (Method::Post, "/api/quit") => {
            respond_json(req, 200, json!({"ok": true}));
            std::thread::sleep(Duration::from_millis(300));
            quit();
        }
        // The images in a video's 06 Thumbnail: the list, newest first, and each file. Read only.
        (Method::Get, p) if p.starts_with("/api/vthumbs/") => {
            let name = percent_decode(&p["/api/vthumbs/".len()..]);
            match video::dir(dir, &name) {
                Ok(d) => respond_json(req, 200, video::thumbs(&d.join(video::SUBS[5]), &name)),
                Err((code, e)) => respond_json(req, code, json!({"error": e})),
            }
        }
        (Method::Get, p) if p.starts_with("/api/vthumb/") => {
            let found = vthumb_in(&eleven::out_dir(dir), &p["/api/vthumb/".len()..])
                .filter(|(f, _)| fs::symlink_metadata(f).is_ok_and(|m| m.is_file()))
                .and_then(|(f, ct)| fs::read(f).ok().map(|b| (b, ct)));
            match found {
                Some((bytes, ct)) => respond(req, 200, ct, bytes),
                None => respond_json(req, 404, json!({"error": "not found"})),
            }
        }
        (Method::Get, p) if p.starts_with("/api/audio/") => {
            match audio_path(dir, &p["/api/audio/".len()..]) {
                Some(f) => {
                    let ct = if f.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("wav")) {
                        "audio/wav"
                    } else {
                        "audio/mpeg"
                    };
                    respond_media(req, &f, ct)
                }
                None => respond_json(req, 404, json!({"error": "not found"})),
            }
        }
        (Method::Get, p) if p.starts_with("/api/vmedia/") => {
            match vmedia_path(&eleven::out_dir(dir), &p["/api/vmedia/".len()..]) {
                Some((f, ct)) => respond_media(req, &f, ct),
                None => respond_json(req, 404, json!({"error": "not found"})),
            }
        }
        _ => respond_json(req, 404, json!({"error": "not found"})),
    }
}

/// Letters, digits, "-" and "_": the shape of voice and model ids.
fn safe_id(x: &str) -> bool {
    x.len() < 80 && x.chars().all(|ch| ch.is_ascii_alphanumeric() || "-_".contains(ch))
}

/// Puts back the settings kept in a backup. Anything missing or odd stays as it is now.
fn restore_settings(c: &mut Config, st: &Value) {
    if let Some(m) = st["model"].as_str().map(current_model).filter(|m| MODELS.contains(m)) {
        c.model = m.to_string();
    }
    if let Some(e) = st["effort"].as_str().filter(|e| ["low", "medium", "high"].contains(e)) {
        c.effort = e.to_string();
    }
    if st["profile"].is_object() {
        c.profile = st["profile"].clone();
    }
    if let Some(p) = st["pronunciations"].as_str() {
        c.pronunciations = p.chars().take(32_000).collect();
    }
    if let Some(vp) = st["voice_provider"].as_str().filter(|p| ["eleven", "voicestudio", "gemini"].contains(p)) {
        c.voice_provider = vp.to_string();
    }
    if let Some(x) = st["gemini_tts_style"].as_str() {
        c.gemini_tts_style = x.trim().chars().take(240).collect();
    }
    if let Some(x) = st["eleven_model"].as_str().filter(|x| safe_id(x)) {
        c.eleven_model = x.to_string();
    }
    if let Some(x) = st["gemini_tts_model"].as_str().map(str::trim).filter(|x| safe_id(x)) {
        c.gemini_tts_model = x.to_string();
    }
    if let Some(x) = st["voicestudio_model"].as_str().map(str::trim).filter(|x| safe_id(x)) {
        c.voicestudio_model = x.to_string();
    }
}

/// "/api/audio/<file>" is an MP3/WAV loose in Downloads (before 2.5); "/api/audio/<video folder>/<file>"
/// is a take or act in that video's 02 Narration or its "older takes".
fn audio_path(app: &Path, rest: &str) -> Option<PathBuf> {
    audio_in(&eleven::out_dir(app), rest)
}

fn audio_in(downloads: &Path, rest: &str) -> Option<PathBuf> {
    let parts: Vec<String> = rest.split('/').map(percent_decode).collect();
    let ok_audio = |f: &str| {
        let l = f.to_ascii_lowercase();
        video::valid_file(f) && (l.ends_with(".mp3") || l.ends_with(".wav"))
    };
    match parts.as_slice() {
        [f] if ok_audio(f) => Some(downloads.join(f)),
        [folder, f] if ok_audio(f) && video::valid_name(folder) => {
            let narr = pack::root_in(downloads).join(folder).join(video::NARR);
            [narr.join(f), narr.join(video::OLDER).join(f)].into_iter().find(|p| p.is_file())
        }
        _ => None,
    }
}

/// Non-destructively moves any existing `shot-{slug}.*` files across `03 Images` / `04 Video clips` into `_removed/`.
fn archive_shot_files(vdir: &Path, slug: &str) -> Vec<String> {
    let mut moved = Vec::new();
    for sub in [video::SUBS[2], video::SUBS[3]] {
        let sdir = vdir.join(sub);
        for ext in ["jpg", "jpeg", "png", "webp", "mp4", "mov", "m4v"] {
            let fname = format!("shot-{slug}.{ext}");
            let src = sdir.join(&fname);
            if src.is_file() {
                let rem_dir = sdir.join("_removed");
                if fs::create_dir_all(&rem_dir).is_ok() {
                    let dst = video::free_path(&rem_dir, &fname, |p| p.exists());
                    if fs::rename(&src, &dst).is_ok() {
                        moved.push(format!("{sub}/{fname}"));
                    }
                }
            }
        }
    }
    moved
}

/// Saves a new file for a shot. The file it replaces is kept: a "shot-" one in _removed,
/// a Google Flow "clip-" one in _replaced. Nothing moves until the new file is on the disk.
fn replace_shot_file(vdir: &Path, slug: &str, dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let part = dest.with_extension("part");
    write_atomic(&part, bytes)?;
    archive_shot_files(vdir, slug);
    let cdir = vdir.join(video::SUBS[3]);
    for ext in ["mp4", "mov", "m4v"] {
        let name = format!("clip-{slug}.{ext}");
        let old = cdir.join(&name);
        if old.is_file() {
            let rep = cdir.join("_replaced");
            if fs::create_dir_all(&rep).is_ok() {
                let _ = fs::rename(&old, video::free_path(&rep, &name, |p| p.exists()));
            }
        }
    }
    fs::rename(&part, dest)
}

fn normalize_bible_slot(slot: &str) -> &'static str {
    match slot.trim() {
        "secondary" => "secondary",
        "environment" => "environment",
        "both" => "both",
        _ => "primary",
    }
}

fn hero_ref_slot_stem(slot: &str) -> &'static str {
    match slot.trim() {
        "secondary" => "_hero-ref-secondary",
        "environment" => "_hero-ref-environment",
        _ => "_hero-ref",
    }
}

/// Finds the episode's locked Hero Reference image for a Visual Bible slot (`primary`, `secondary`, `environment`).
fn find_hero_ref_slot(vdir: &Path, slot: &str) -> Option<(String, &'static str)> {
    let img_dir = vdir.join(video::SUBS[2]);
    let stem = hero_ref_slot_stem(slot);
    for (ext, mime) in [
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("jpeg", "image/jpeg"),
        ("webp", "image/webp"),
    ] {
        let name = format!("{stem}.{ext}");
        if img_dir.join(&name).is_file() {
            return Some((name, mime));
        }
    }
    None
}

fn load_visual_bible(vdir: &Path) -> Option<Value> {
    let p = vdir.join(video::SUBS[2]).join("_visual-bible.json");
    fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).filter(|v: &Value| v.is_object())
}

fn merge_visual_bible_slot(vdir: &Path, slot: &str, entry: Value) -> Value {
    let mut bible = load_visual_bible(vdir).unwrap_or_else(|| json!({}));
    let key = match slot {
        "secondary" => "secondary",
        "environment" => "environment",
        _ => "primary",
    };
    if let Some(obj) = bible.as_object_mut() {
        if !obj.get("slots").is_some_and(|v| v.is_object()) {
            obj.insert("slots".into(), json!({}));
        }
        if let Some(slots) = obj.get_mut("slots").and_then(|v| v.as_object_mut()) {
            slots.insert(key.into(), entry.clone());
        }
        if key == "primary" {
            for k in ["species", "appearance", "lighting", "palette", "file", "updated_at"] {
                if let Some(val) = entry.get(k) {
                    obj.insert(k.into(), val.clone());
                }
            }
        }
    }
    bible
}

fn build_ref_bible_for_shot(bible: &Value, ref_slot: &str) -> Value {
    let slot_val = |k: &str| -> Value {
        if let Some(s) = bible["slots"].get(k).filter(|x| x.is_object()) {
            s.clone()
        } else if k == "primary" {
            bible.clone()
        } else {
            Value::Null
        }
    };
    match ref_slot {
        "both" => {
            let p = slot_val("primary");
            let s = slot_val("secondary");
            let sp = [p["species"].as_str().unwrap_or(""), s["species"].as_str().unwrap_or("")]
                .into_iter()
                .filter(|x| !x.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" AND ");
            let app = [p["appearance"].as_str().unwrap_or(""), s["appearance"].as_str().unwrap_or("")]
                .into_iter()
                .filter(|x| !x.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" | Co-subject: ");
            json!({
                "species": sp,
                "appearance": app,
                "lighting": p["lighting"].as_str().or(s["lighting"].as_str()).unwrap_or(""),
                "palette": p["palette"].as_str().unwrap_or("")
            })
        }
        "secondary" => slot_val("secondary"),
        "environment" => slot_val("environment"),
        _ => slot_val("primary"),
    }
}

fn archive_hero_ref_slot(vdir: &Path, slot: &str) -> Vec<String> {
    let mut moved = Vec::new();
    let sdir = vdir.join(video::SUBS[2]);
    let stem = hero_ref_slot_stem(slot);
    for ext in ["png", "jpg", "jpeg", "webp"] {
        let fname = format!("{stem}.{ext}");
        let src = sdir.join(&fname);
        if src.is_file() {
            let rem_dir = sdir.join("_removed");
            if fs::create_dir_all(&rem_dir).is_ok() {
                let dst = video::free_path(&rem_dir, &fname, |p| p.exists());
                if fs::rename(&src, &dst).is_ok() {
                    moved.push(fname);
                }
            }
        }
    }
    moved
}

fn bible_lib_dir(dir: &Path) -> PathBuf {
    dir.join("bible_library")
}

fn load_bible_lib(dir: &Path) -> Vec<Value> {
    let p = bible_lib_dir(dir).join("index.json");
    fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

fn save_bible_lib(dir: &Path, items: &[Value]) -> Result<(), String> {
    let bdir = bible_lib_dir(dir);
    fs::create_dir_all(&bdir).map_err(|e| format!("Could not create bible_library: {e}"))?;
    write_atomic(&bdir.join("index.json"), Value::Array(items.to_vec()).to_string().as_bytes())
        .map_err(|e| format!("Could not save bible_library index: {e}"))
}

fn save_bible_lib_entry(dir: &Path, v: &Value) -> Result<(Value, Vec<Value>), (u16, String)> {
    let slot = normalize_bible_slot(v["slot"].as_str().unwrap_or("primary"));
    let species: String = v["species"].as_str().unwrap_or("").trim().chars().take(120).collect();
    let appearance: String = v["appearance"].as_str().unwrap_or("").trim().chars().take(800).collect();
    let lighting: String = v["lighting"].as_str().unwrap_or("").trim().chars().take(400).collect();
    let palette: String = v["palette"].as_str().unwrap_or("").trim().chars().take(240).collect();
    if species.is_empty() && appearance.is_empty() {
        return Err((400, "Enter a species, biome, or appearance description first.".into()));
    }
    let slug_src = if !species.is_empty() { species.as_str() } else { appearance.as_str() };
    let slug = pack::slug(slug_src).unwrap_or_else(|| "plate".into());
    let id = format!("{slot}-{slug}").chars().take(72).collect::<String>();
    let bdir = bible_lib_dir(dir);
    fs::create_dir_all(&bdir).map_err(|e| (500, format!("Could not create bible_library: {e}")))?;

    let mut items = load_bible_lib(dir);
    let mut img_file = items
        .iter()
        .find(|x| x["id"].as_str() == Some(id.as_str()))
        .and_then(|x| x["file"].as_str())
        .unwrap_or("")
        .to_string();

    if let Some(folder) = v["folder"].as_str().filter(|f| video::valid_name(f)) {
        let vdir = pack::root(dir).join(folder);
        if let Some((src_name, _mime)) = find_hero_ref_slot(&vdir, slot) {
            let src_path = vdir.join(video::SUBS[2]).join(&src_name);
            if let Ok(bytes) = fs::read(&src_path) {
                let (_, _, det_ext) = inspect_image_geometry(&bytes);
                let ext = if det_ext == "bin" { "png" } else { det_ext };
                let dst_name = format!("{id}.{ext}");
                for old_ext in ["png", "jpg", "jpeg", "webp"] {
                    let old_p = bdir.join(format!("{id}.{old_ext}"));
                    if old_p != bdir.join(&dst_name) && old_p.is_file() {
                        let _ = fs::remove_file(old_p);
                    }
                }
                write_atomic(&bdir.join(&dst_name), &bytes)
                    .map_err(|e| (500, format!("Could not save reference image: {e}")))?;
                img_file = dst_name;
            }
        }
    }

    let entry = json!({
        "id": id,
        "slot": slot,
        "species": species,
        "appearance": appearance,
        "lighting": lighting,
        "palette": palette,
        "file": img_file,
        "updated_at": now(),
    });
    if let Some(pos) = items.iter().position(|x| x["id"].as_str() == Some(id.as_str())) {
        items[pos] = entry.clone();
    } else {
        items.insert(0, entry.clone());
    }
    save_bible_lib(dir, &items).map_err(|e| (500, e))?;
    Ok((entry, items))
}

fn apply_bible_lib_entry(dir: &Path, v: &Value) -> Result<Value, (u16, String)> {
    let folder = v["folder"].as_str().unwrap_or("");
    if !video::valid_name(folder) {
        return Err((400, "Invalid video folder name.".into()));
    }
    let id = v["id"].as_str().unwrap_or("").trim();
    let items = load_bible_lib(dir);
    let Some(item) = items.into_iter().find(|x| x["id"].as_str() == Some(id)) else {
        return Err((404, "Bank entry not found.".into()));
    };
    let slot = normalize_bible_slot(v["slot"].as_str().unwrap_or_else(|| item["slot"].as_str().unwrap_or("primary")));
    let stem = hero_ref_slot_stem(slot);
    let vdir = pack::root(dir).join(folder);
    let img_dir = vdir.join(video::SUBS[2]);
    fs::create_dir_all(&img_dir).map_err(|e| (500, format!("Could not open 03 Images: {}", video::why(&e))))?;

    let mut copied_file = String::new();
    let src_file = item["file"].as_str().unwrap_or("");
    if !src_file.is_empty() && video::valid_file(src_file) {
        let src_path = bible_lib_dir(dir).join(src_file);
        if let Ok(bytes) = fs::read(&src_path) {
            let (_, _, det_ext) = inspect_image_geometry(&bytes);
            let ext = if det_ext == "bin" { "png" } else { det_ext };
            archive_hero_ref_slot(&vdir, slot);
            let dst_name = format!("{stem}.{ext}");
            write_atomic(&img_dir.join(&dst_name), &bytes)
                .map_err(|e| (500, format!("Could not copy bank image: {e}")))?;
            copied_file = dst_name;
        }
    }
    let entry = json!({
        "species": item["species"].as_str().unwrap_or(""),
        "appearance": item["appearance"].as_str().unwrap_or(""),
        "lighting": item["lighting"].as_str().unwrap_or(""),
        "palette": item["palette"].as_str().unwrap_or(""),
        "file": copied_file,
        "updated_at": now(),
    });
    let bible = merge_visual_bible_slot(&vdir, slot, entry.clone());
    write_atomic(&img_dir.join("_visual-bible.json"), bible.to_string().as_bytes())
        .map_err(|e| (500, format!("Could not update _visual-bible.json: {e}")))?;
    Ok(json!({"ok": true, "slot": slot, "file": copied_file, "bible": entry}))
}

fn delete_bible_lib_entry(dir: &Path, id: &str) -> Result<Vec<Value>, (u16, String)> {
    if id.is_empty() {
        return Err((400, "Missing bank entry id.".into()));
    }
    let mut items = load_bible_lib(dir);
    let Some(pos) = items.iter().position(|x| x["id"].as_str() == Some(id)) else {
        return Err((404, "Bank entry not found.".into()));
    };
    let removed = items.remove(pos);
    if let Some(f) = removed["file"].as_str().filter(|f| video::valid_file(f)) {
        let p = bible_lib_dir(dir).join(f);
        if p.is_file() {
            let _ = fs::remove_file(p);
        }
    }
    save_bible_lib(dir, &items).map_err(|e| (500, e))?;
    Ok(items)
}

/// Pure-Rust PNG/JPEG/WebP header geometry parser returning `(width, height, ext)`.
fn inspect_image_geometry(bytes: &[u8]) -> (u32, u32, &'static str) {
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w, h, "png");
    }
    if bytes.len() >= 30 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        if &bytes[12..16] == b"VP8X" && bytes.len() >= 30 {
            let w = 1 + (bytes[24] as u32 | ((bytes[25] as u32) << 8) | ((bytes[26] as u32) << 16));
            let h = 1 + (bytes[27] as u32 | ((bytes[28] as u32) << 8) | ((bytes[29] as u32) << 16));
            return (w, h, "webp");
        }
        return (1280, 720, "webp");
    }
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 8 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if marker == 0xD8 || marker == 0xD9 || marker == 0x00 || (0xD0..=0xD7).contains(&marker) {
                i += 2;
                continue;
            }
            if i + 4 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) && i + 9 <= bytes.len() {
                let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
                return (w, h, "jpg");
            }
            if seg_len < 2 {
                break;
            }
            i += 2 + seg_len;
        }
        return (0, 0, "jpg");
    }
    (0, 0, "bin")
}

/// Wraps raw shot text/prompt into consistent 16:9 paleontology wildlife documentary art direction,
/// anchoring creature traits and look from the episode's Visual Bible when present.
fn build_documentary_shot_prompt(raw: &str, topic: &str, style: &str, bible: Option<&Value>) -> String {
    let clean = raw.trim();
    let lower = clean.to_ascii_lowercase();
    let mut parts = Vec::new();
    if let Some(b) = bible {
        let sp = b["species"].as_str().unwrap_or("").trim();
        let app = b["appearance"].as_str().unwrap_or("").trim();
        let lt = b["lighting"].as_str().unwrap_or("").trim();
        let pal = b["palette"].as_str().unwrap_or("").trim();
        if !sp.is_empty() || !app.is_empty() {
            parts.push(format!(
                "Creature Visual Bible — Subject: {}. Consistent anatomy & markings: {}. Lighting & mood: {}. Palette: {}.",
                if sp.is_empty() { topic } else { sp },
                if app.is_empty() { "anatomically consistent paleontology reconstruction" } else { app },
                if lt.is_empty() { style } else { lt },
                if pal.is_empty() { "natural earth and documentary tones" } else { pal },
            ));
        }
    }
    if clean.len() > 220 && (lower.contains("16:9") || lower.contains("documentary") || lower.contains("cinematic")) {
        parts.push(clean.to_string());
        return parts.join(" ");
    }
    parts.push("Cinematic 16:9 widescreen paleontology wildlife documentary film still (Prehistoric Planet / BBC Earth realism), photorealistic natural lighting, atmospheric depth, sharp focus, zero text, zero watermark, no modern human objects.".to_string());
    if !topic.is_empty() {
        let short_topic: String = topic.chars().take(120).collect();
        parts.push(format!("Subject context: {short_topic}."));
    }
    if !style.is_empty() {
        let short_style: String = style.chars().take(240).collect();
        parts.push(format!("Visual look: {short_style}."));
    }
    parts.push(format!("Scene: {clean}"));
    parts.join(" ")
}

/// Read-only media preview path for the Editing Live Sequence Preview Player.
/// Accepts `<video folder>/<03 Images|04 Video clips|05 Infographics>/<file>`.
fn vmedia_path(downloads: &Path, rest: &str) -> Option<(PathBuf, &'static str)> {
    let parts: Vec<String> = rest.split('/').map(percent_decode).collect();
    match parts.as_slice() {
        [folder, sub, f]
            if video::valid_name(folder)
                && video::valid_file(f)
                && [video::SUBS[2], video::SUBS[3], video::SUBS[4]].contains(&sub.as_str()) =>
        {
            let l = f.to_ascii_lowercase();
            let ct = if let Some(img) = video::image_type(f) {
                img
            } else if l.ends_with(".mp4") || l.ends_with(".m4v") {
                "video/mp4"
            } else if l.ends_with(".mov") {
                "video/quicktime"
            } else {
                return None;
            };
            let p = pack::root_in(downloads).join(folder).join(sub).join(f);
            p.is_file().then_some((p, ct))
        }
        _ => None,
    }
}

/// "<video folder>/<file>": an image in that video's 06 Thumbnail, with its content type.
fn vthumb_in(downloads: &Path, rest: &str) -> Option<(PathBuf, &'static str)> {
    let parts: Vec<String> = rest.split('/').map(percent_decode).collect();
    match parts.as_slice() {
        [folder, f] if video::valid_name(folder) && video::valid_file(f) => {
            let ct = video::image_type(f)?;
            Some((pack::root_in(downloads).join(folder).join(video::SUBS[5]).join(f), ct))
        }
        _ => None,
    }
}

/// Claude Desktop keeps claude_desktop_config.json in %APPDATA%\\Claude, or, for the Microsoft Store build,
/// in %LOCALAPPDATA%\\Packages\\Claude_*\\LocalCache\\Roaming\\Claude. Every one that exists gets the entry.
fn claude_config_dirs() -> Vec<PathBuf> {
    let mut out = vec![];
    if let Some(a) = std::env::var_os("APPDATA") {
        out.push(PathBuf::from(a).join("Claude"));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        if let Ok(rd) = fs::read_dir(PathBuf::from(l).join("Packages")) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with("Claude_") {
                    out.push(e.path().join("LocalCache").join("Roaming").join("Claude"));
                }
            }
        }
    }
    out
}

fn claude_add_server(cfg: &Path, exe: &Path) -> Result<(), String> {
    let mut v: Value = match fs::read_to_string(cfg) {
        Ok(t) if !t.trim().is_empty() => serde_json::from_str(&t).map_err(|_| format!("{} could not be read, so it was left alone.", cfg.display()))?,
        _ => json!({}),
    };
    if !v.is_object() {
        return Err(format!("{} has an unexpected shape, so it was left alone.", cfg.display()));
    }
    if cfg.exists() {
        let _ = fs::copy(cfg, cfg.with_extension("json.terra-backup"));
    }
    if !v["mcpServers"].is_object() {
        v["mcpServers"] = json!({});
    }
    v["mcpServers"]["terra-studio"] = json!({"command": exe.display().to_string(), "args": []});
    if let Some(d) = cfg.parent() {
        let _ = fs::create_dir_all(d);
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    write_atomic(cfg, text.as_bytes()).map_err(|e| format!("Could not save {}: {e}", cfg.display()))
}

fn mcp_exe_path() -> Result<PathBuf, String> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("TerraMCP.exe")))
        .filter(|f| f.exists())
        .ok_or_else(|| "TerraMCP.exe is missing next to TerraStudio.exe. Run deploy-local.ps1 or the Terra Studio installer.".to_string())
}

fn user_home_dirs() -> Vec<PathBuf> {
    let mut homes = Vec::new();
    for var in ["USERPROFILE", "HOME"] {
        if let Some(p) = std::env::var_os(var).map(PathBuf::from) {
            if !homes.contains(&p) {
                homes.push(p);
            }
        }
    }
    homes
}

fn mcp_target_files(target: &str) -> Vec<(&'static str, PathBuf)> {
    let mut out = Vec::new();
    if target == "antigravity" || target == "all" {
        for h in user_home_dirs().into_iter().take(1) {
            out.push(("antigravity", h.join(".gemini").join("config").join("mcp_config.json")));
        }
    }
    if target == "claude_code" || target == "all" {
        for h in user_home_dirs().into_iter().take(1) {
            out.push(("claude_code", h.join(".claude.json")));
        }
    }
    if target == "claude_desktop" || target == "all" {
        for d in claude_config_dirs() {
            out.push(("claude_desktop", d.join("claude_desktop_config.json")));
        }
    }
    out
}

fn is_mcp_configured(cfg: &Path) -> bool {
    let Ok(txt) = fs::read_to_string(cfg) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<Value>(&txt) else {
        return false;
    };
    let cmd = v["mcpServers"]["terra-studio"]["command"].as_str().unwrap_or("");
    !cmd.is_empty() && Path::new(cmd).exists()
}

fn mcp_status() -> Value {
    let exe = mcp_exe_path().ok();
    let agy = mcp_target_files("antigravity");
    let cc = mcp_target_files("claude_code");
    let cd = mcp_target_files("claude_desktop");
    json!({
        "has_exe": exe.is_some(),
        "exe": exe.map(|p| p.display().to_string()).unwrap_or_default(),
        "antigravity": {
            "configured": agy.iter().any(|(_, p)| is_mcp_configured(p)),
            "path": agy.first().map(|(_, p)| p.display().to_string()).unwrap_or_default(),
        },
        "claude_code": {
            "configured": cc.iter().any(|(_, p)| is_mcp_configured(p)),
            "path": cc.first().map(|(_, p)| p.display().to_string()).unwrap_or_default(),
        },
        "claude_desktop": {
            "configured": cd.iter().any(|(_, p)| is_mcp_configured(p)),
            "paths": cd.into_iter().map(|(_, p)| p.display().to_string()).collect::<Vec<_>>(),
        },
    })
}

fn mcp_register(target: &str) -> Result<Vec<String>, String> {
    let exe = mcp_exe_path()?;
    let targets = mcp_target_files(target);
    if targets.is_empty() {
        return Err("Could not find config directories on this PC.".into());
    }
    let mut done = Vec::new();
    for (_, path) in targets {
        claude_add_server(&path, &exe)?;
        done.push(path.display().to_string());
    }
    Ok(done)
}

fn claude_register() -> Result<Vec<String>, String> {
    mcp_register("claude_desktop")
}

fn resolve_inbox_plan_id(
    all: &mut Value,
    requested: &str,
    prefer_id: Option<&str>,
    allow_new: bool,
    new_title: &str,
    new_date: &str,
    new_note: &str,
) -> Option<String> {
    if !all.is_object() {
        *all = json!({});
    }
    if !all["plans"].is_object() {
        all["plans"] = json!({"at": now() * 1000, "data": []});
    }
    if !all["plans"]["data"].is_array() {
        all["plans"]["data"] = json!([]);
    }
    let req = requested.trim();
    if allow_new && (req == "new" || all["plans"]["data"].as_array().map(|a| a.is_empty()).unwrap_or(true)) {
        let plans = all["plans"]["data"].as_array_mut().unwrap();
        // Several packages can arrive in the same second, and each needs its own video.
        let base = format!("mcp{}", now());
        let new_id = std::iter::once(base.clone())
            .chain((2..).map(|k| format!("{base}x{k}")))
            .find(|id| !plans.iter().any(|p| p["id"].as_str() == Some(id)))
            .unwrap();
        let date = if new_date.len() == 10 {
            new_date.to_string()
        } else {
            let today_secs = (now() + 7 * 86400) as i64;
            format_utc_ymd(today_secs)
        };
        plans.push(json!({
            "id": new_id,
            "title": if new_title.is_empty() { "New Documentary" } else { new_title },
            "date": date,
            "type": "video",
            "status": "naskah",
            "note": new_note,
        }));
        all["plans"]["at"] = json!(now() * 1000);
        return Some(new_id);
    }
    let plans = all["plans"]["data"].as_array().unwrap();
    // An id that matches nothing is refused, so that work never lands on another video.
    if !matches!(req, "" | "active" | "new") {
        return plans.iter().any(|p| p["id"].as_str() == Some(req)).then(|| req.to_string());
    }
    if let Some(pid) = prefer_id {
        if !pid.is_empty() && plans.iter().any(|p| p["id"].as_str() == Some(pid)) {
            return Some(pid.to_string());
        }
    }
    plans
        .iter()
        .find(|p| matches!(p["status"].as_str(), Some("edit") | Some("rekam") | Some("naskah") | Some("siap")))
        .or_else(|| plans.first())
        .and_then(|p| p["id"].as_str())
        .map(String::from)
}

fn format_utc_ymd(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let yr = y + if m <= 2 { 1 } else { 0 };
    format!("{yr:04}-{m:02}-{d:02}")
}

/// Moves ideas, packages, outlines, scripts, SEO packs, and infographic briefs from `claude-inbox.json`
/// (written by `TerraMCP`) into Terra Studio state and saves `last.json`. Returns how many items were applied.
/// The taken file is deleted only after the save, so nothing is lost if saving fails or the app stops midway.
fn take_claude_inbox(dir: &Path, all: &mut Value) -> usize {
    let taking = dir.join("claude-inbox.taking");
    let mut total = 0;
    // A file left over from a take that did not finish goes first, then the current inbox.
    for _ in 0..2 {
        if !taking.exists() && fs::rename(dir.join("claude-inbox.json"), &taking).is_err() {
            break;
        }
        let n = apply_claude_inbox(&load_json(&taking), all);
        if n > 0 && write_atomic(&dir.join("last.json"), all.to_string().as_bytes()).is_err() {
            break;
        }
        let _ = fs::remove_file(&taking);
        total += n;
    }
    total
}

fn apply_claude_inbox(got: &Value, all: &mut Value) -> usize {
    let new: Vec<Value> = got["ideas"].as_array().cloned().unwrap_or_default();
    if !all.is_object() {
        *all = json!({});
    }
    let old = all["ideas"]["data"].clone();
    let mut list: Vec<Value> = old["ideas"].as_array().cloned().unwrap_or_default();
    let mut want = old["want"].as_u64().unwrap_or(list.len() as u64);
    let mut n = 0;
    for x in new.into_iter().rev() {
        let t = x["title"].as_str().unwrap_or("").trim().to_lowercase();
        if t.is_empty() || list.iter().any(|y| y["title"].as_str().unwrap_or("").trim().to_lowercase() == t) {
            continue;
        }
        list.insert(0, x);
        want += 1;
        n += 1;
    }
    if n > 0 {
        all["ideas"] = json!({"at": now() * 1000, "data": {"ideas": list, "want": want}});
    }

    let ts = now() * 1000;
    let mut created_id: Option<String> = None;

    // 1. Apply full video packages (topic, titles, pick, thumb, hook)
    for pkg in got["packages"].as_array().cloned().unwrap_or_default() {
        let req_vid = pkg["video_id"].as_str().unwrap_or("active");
        let pick = pkg["pick"].as_str().unwrap_or("");
        let date = pkg["date"].as_str().unwrap_or("");
        let why = pkg["why"].as_str().unwrap_or("");
        if let Some(id) = resolve_inbox_plan_id(all, req_vid, None, true, pick, date, why) {
            if req_vid == "new" {
                created_id = Some(id.clone());
            }
            if !all["work"].is_object() {
                all["work"] = json!({"at": ts, "data": {}});
            }
            if !all["work"]["data"].is_object() {
                all["work"]["data"] = json!({});
            }
            let wmap = all["work"]["data"].as_object_mut().unwrap();
            let entry = wmap.entry(id.clone()).or_insert_with(|| json!({}));
            if let Some(tp) = pkg["topic"].as_str().filter(|s| !s.is_empty()) {
                entry["topic"] = json!(tp);
            }
            if pkg["titles"].is_array() {
                entry["titles"] = pkg["titles"].clone();
            }
            if !pick.is_empty() {
                entry["pick"] = json!(pick);
            }
            if let Some(th) = pkg["thumb"].as_str().filter(|s| !s.is_empty()) {
                entry["thumb"] = json!(th);
            }
            if let Some(hk) = pkg["hook"].as_str().filter(|s| !s.is_empty()) {
                entry["hook"] = json!(hk);
            }
            if !entry["at"].is_object() {
                entry["at"] = json!({});
            }
            entry["at"]["topic"] = json!(ts);
            entry["at"]["titles"] = json!(ts);
            entry["at"]["hook"] = json!(ts);
            all["work"]["at"] = json!(ts);
            if !pick.is_empty() {
                if let Some(plans) = all["plans"]["data"].as_array_mut() {
                    if let Some(p) = plans.iter_mut().find(|p| p["id"].as_str() == Some(id.as_str())) {
                        p["title"] = json!(pick);
                        if p["status"].as_str() == Some("ide") {
                            p["status"] = json!("naskah");
                        }
                    }
                }
                all["plans"]["at"] = json!(ts);
            }
            n += 1;
        }
    }

    // 2. Apply outlines (o:{id})
    for out in got["outlines"].as_array().cloned().unwrap_or_default() {
        let req_vid = out["video_id"].as_str().unwrap_or("active");
        if let Some(id) = resolve_inbox_plan_id(all, req_vid, created_id.as_deref(), false, "", "", "") {
            let mut data = out.clone();
            if let Some(obj) = data.as_object_mut() {
                obj.remove("video_id");
                obj.remove("from");
            }
            all[format!("o:{id}")] = json!({"at": ts, "data": data});
            n += 1;
        }
    }

    // 3. Apply full narration scripts (n:{id})
    for scr in got["scripts"].as_array().cloned().unwrap_or_default() {
        let req_vid = scr["video_id"].as_str().unwrap_or("active");
        if let Some(id) = resolve_inbox_plan_id(all, req_vid, created_id.as_deref(), false, "", "", "") {
            let mut data = scr.clone();
            if let Some(obj) = data.as_object_mut() {
                obj.remove("video_id");
                obj.remove("from");
                obj.insert("planId".into(), json!(id));
            }
            all[format!("n:{id}")] = json!({"at": ts, "data": data});
            if let Some(plans) = all["plans"]["data"].as_array_mut() {
                if let Some(p) = plans.iter_mut().find(|p| p["id"].as_str() == Some(id.as_str())) {
                    if matches!(p["status"].as_str(), Some("ide") | Some("naskah")) {
                        p["status"] = json!("rekam");
                    }
                }
                all["plans"]["at"] = json!(ts);
            }
            n += 1;
        }
    }

    // 4. Apply YouTube SEO packs (work.data[id].seo)
    for seo in got["seos"].as_array().cloned().unwrap_or_default() {
        let req_vid = seo["video_id"].as_str().unwrap_or("active");
        if let Some(id) = resolve_inbox_plan_id(all, req_vid, created_id.as_deref(), false, "", "", "") {
            let mut data = seo.clone();
            if let Some(obj) = data.as_object_mut() {
                obj.remove("video_id");
                obj.remove("from");
                obj.insert("at".into(), json!(ts));
            }
            if !all["work"].is_object() {
                all["work"] = json!({"at": ts, "data": {}});
            }
            if !all["work"]["data"].is_object() {
                all["work"]["data"] = json!({});
            }
            let wmap = all["work"]["data"].as_object_mut().unwrap();
            let entry = wmap.entry(id).or_insert_with(|| json!({}));
            entry["seo"] = data;
            all["work"]["at"] = json!(ts);
            n += 1;
        }
    }

    // 5. Infographics that Claude made and saved (the page keeps the newest 24)
    let made: Vec<Value> = got["graphics"].as_array().into_iter().flatten().filter(|g| g["code"].is_string() && g["title"].is_string()).cloned().collect();
    if !made.is_empty() {
        let mut list: Vec<Value> = all["graphics"]["data"].as_array().cloned().unwrap_or_default();
        for (i, mut g) in made.into_iter().enumerate() {
            g["id"] = json!(format!("gc{ts}x{i}"));
            g["at"] = json!(ts);
            g["photos"] = json!([]);
            g["thumb"] = json!("");
            g["script"] = json!(false);
            list.insert(0, g);
            n += 1;
        }
        list.truncate(24);
        all["graphics"] = json!({"at": ts, "data": list});
    }

    // 6. Apply infographic briefs
    let new_briefs: Vec<Value> = got["briefs"].as_array().cloned().unwrap_or_default();
    if !new_briefs.is_empty() {
        if let Some(id) = resolve_inbox_plan_id(all, "active", created_id.as_deref(), false, "", "", "") {
            if !all["work"].is_object() {
                all["work"] = json!({});
            }
            if !all["work"]["data"].is_object() {
                all["work"]["data"] = json!({});
            }
            let work_map = all["work"]["data"].as_object_mut().unwrap();
            let entry = work_map.entry(id).or_insert_with(|| json!({}));
            if !entry["briefs"].is_object() {
                entry["briefs"] = json!({"at": ts, "list": []});
            }
            if !entry["briefs"]["list"].is_array() {
                entry["briefs"]["list"] = json!([]);
            }
            let blist = entry["briefs"]["list"].as_array_mut().unwrap();
            let mut added_b = 0;
            for b in new_briefs {
                let kind = b["kind"].as_str().unwrap_or("quote").trim().to_lowercase();
                if !["size", "number", "map", "timeline", "chart", "quote"].contains(&kind.as_str()) {
                    continue;
                }
                let title = b["title"].as_str().unwrap_or("").trim().to_string();
                let quote = b["quote"].as_str().unwrap_or("").trim().to_string();
                if title.is_empty() || quote.is_empty() {
                    continue;
                }
                if blist.iter().any(|x| x["title"].as_str().unwrap_or("").trim().eq_ignore_ascii_case(&title)) {
                    continue;
                }
                let secs = b["seconds"].as_u64().unwrap_or(6).clamp(4, 12);
                let detail = b["detail"].as_str().unwrap_or("").trim().to_string();
                let mut item = json!({
                    "kind": kind,
                    "title": title,
                    "detail": detail,
                    "seconds": secs,
                    "quote": quote,
                    "from": "claude",
                });
                if item["kind"] == "quote" {
                    item["tpl"] = json!({"kicker": "", "lead": "", "emphasis": item["title"], "tail": detail});
                }
                blist.push(item);
                added_b += 1;
                n += 1;
            }
            if added_b > 0 {
                entry["briefs"]["at"] = json!(ts);
                all["work"]["at"] = json!(ts);
            }
        }
    }
    n
}

fn open_folder(d: &Path) {
    #[cfg(windows)]
    let _ = Command::new("explorer.exe").arg(d).spawn();
    #[cfg(not(windows))]
    let _ = Command::new("xdg-open").arg(d).spawn();
}

/// Plan ids become file names, so only short alphanumeric ids are accepted.
fn thumb_stem(id: &str) -> Option<String> {
    (!id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| id.to_string())
}

/// "<title> thumbnail 2" -> "<title slug>-thumbnail-2": the title is cut, never the number.
fn thumb_file_stem(name: &str) -> String {
    let name = name.trim();
    let (head, n) = match name.rsplit_once(' ') {
        Some((h, d)) if !d.is_empty() && d.len() <= 3 && d.bytes().all(|b| b.is_ascii_digit()) => (h.trim_end(), Some(d)),
        _ => (name, None),
    };
    let head = head.strip_suffix("thumbnail").unwrap_or(head);
    let title = file_slug(head, "video");
    format!("{title}-thumbnail{}", n.map(|d| format!("-{d}")).unwrap_or_default())
}

/// True when the name ends in one of these extensions, in any letter case.
fn has_ext(name: &str, exts: &[&str]) -> bool {
    Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Lowercase words joined by dashes, safe as a Windows file name.
fn file_slug(s: &str, fallback: &str) -> String {
    let slug = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|w| !w.is_empty())
        .take(10)
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() { fallback.to_string() } else { slug }
}

/// Standard and URL-safe base64; whitespace and padding are skipped.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u8);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn base64_encode(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TBL[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TBL[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn query_param(url: &str, key: &str) -> Option<String> {
    url.split_once('?')?.1.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// Claude API

/// How this PC reaches Claude: the choice in Settings when that is Claude, else the Claude Code login, else the API key.
fn claude_via(c: &Config) -> &'static str {
    match active_provider(c) {
        "claude" if !c.api_key.is_empty() => "claude",
        _ if cli_ai::find_claude_cli().is_some() => "claude_cli",
        _ if !c.api_key.is_empty() => "claude",
        _ => "",
    }
}

/// Asks the AI about one JPEG picture and reads its JSON answer. `dir` holds only that picture, as `name`.
fn see(c: &Config, dir: &Path, name: &str, prompt: &str) -> Result<Value, String> {
    let first = match claude_via(c) {
        "" if cli_ai::find_antigravity_cli().is_some() => "antigravity_cli",
        "" if !c.gemini_key.is_empty() => "gemini",
        p => p,
    };
    in_turn(first, stand_in(c, first), |p| see_with(c, p, dir, name, prompt)).map(|x| x.0)
}

fn see_with(c: &Config, provider: &str, dir: &Path, name: &str, prompt: &str) -> Result<Value, String> {
    let bytes = || fs::read(dir.join(name)).map_err(|e| e.to_string());
    let text = match provider {
        "claude_cli" => cli_ai::look_claude(&c.claude_cli_model, dir, &format!("Read the picture {name} in the current folder with the Read tool, then answer this.\n\n{prompt}"), c.claude_router)?,
        "antigravity_cli" => cli_ai::look_antigravity(&c.antigravity_cli_model, dir, &format!("Open the picture {} with your file viewing tool and look at it, then answer this. Do not run commands and do not create files.\n\n{prompt}", dir.join(name).display()))?,
        "claude" => {
            let model = if MODELS.contains(&c.model.as_str()) { c.model.as_str() } else { MODELS[1] };
            let body = json!({"model": model, "max_tokens": 16_000, "output_config": {"effort": "low"}, "messages": [{"role": "user", "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": base64_encode(&bytes()?)}}, {"type": "text", "text": prompt}]}]});
            let v = call_claude(&c.api_key, &body, false).map_err(|(code, e)| claude_error(code, &e))?;
            v["content"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect()
        }
        "gemini" => return gemini::vision_json(&c.gemini_key, &gemini::vision_model(&c.gemini_key, &c.gemini_model)?, &bytes()?, "image/jpeg", prompt, 0.2),
        _ => return Err("No AI that can look at pictures is connected. Connect Claude, Antigravity or Gemini in Settings.".into()),
    };
    let json = text.find('{').zip(text.rfind('}')).filter(|(a, b)| a < b).and_then(|(a, b)| serde_json::from_str(&text[a..=b]).ok());
    json.ok_or_else(|| "The AI's answer about the pictures could not be read.".into())
}

/// The provider used for generation: an explicit choice wins, otherwise
/// whichever key is saved (Claude first). Empty means copy-paste mode.
fn active_provider(c: &Config) -> &'static str {
    match c.provider.as_str() {
        "manual" => "",
        "antigravity_cli" => "antigravity_cli",
        "claude_cli" => "claude_cli",
        "gemini_cli" => "gemini_cli",
        "claude" if !c.api_key.is_empty() => "claude",
        "gemini" if !c.gemini_key.is_empty() => "gemini",
        _ if !c.api_key.is_empty() => "claude",
        _ if !c.gemini_key.is_empty() => "gemini",
        _ => "",
    }
}

/// Claude and Antigravity both run through a login on this PC and cost nothing extra, so one can take over from the other.
/// Nothing else takes over: that could cost money, or send work to a service the user did not choose for it.
fn stand_in(c: &Config, first: &str) -> Option<&'static str> {
    match first {
        _ if c.no_stand_in => None,
        "claude_cli" => cli_ai::find_antigravity_cli().map(|_| "antigravity_cli"),
        "antigravity_cli" => cli_ai::find_claude_cli().map(|_| "claude_cli"),
        _ => None,
    }
}

/// AIs that just failed, when, and why. With a stand-in at hand they are left alone for a while, so that one that takes
/// minutes to fail does not hold up every button.
static REST: Mutex<Vec<(&'static str, std::time::Instant, String)>> = Mutex::new(Vec::new());
const REST_FOR: Duration = Duration::from_secs(10 * 60);

/// Runs `go` with the first AI and, when that fails, with the second. Also gives why the first did not do it, if so.
fn in_turn<T>(first: &'static str, second: Option<&'static str>, go: impl Fn(&str) -> Result<T, String>) -> Result<(T, String), String> {
    let Some(second) = second else { return go(first).map(|t| (t, String::new())) };
    let name = |p: &str| if p == "claude_cli" { "Claude" } else { "Antigravity" };
    let try_one = |p: &'static str| {
        let r = go(p);
        let mut rest = REST.lock().unwrap();
        rest.retain(|x| x.0 != p);
        if let Err(e) = &r {
            rest.push((p, std::time::Instant::now(), e.clone()));
        }
        r
    };
    let resting = REST.lock().unwrap().iter().find(|x| x.0 == first && x.1.elapsed() < REST_FOR).map(|x| x.2.clone());
    let skipped = resting.is_some();
    let why = match resting {
        Some(why) => why,
        None => match try_one(first) {
            Ok(t) => return Ok((t, String::new())),
            Err(e) => e,
        },
    };
    try_one(second).map(|t| (t, why.clone())).or_else(|e| {
        // Skipped only because it failed a while ago: now it is the last chance.
        let why = if skipped { match try_one(first) { Ok(t) => return Ok((t, String::new())), Err(e) => e } } else { why };
        Err(format!("{}: {why} {}: {e}", name(first), name(second)))
    })
}

/// Room for one answer, thinking included. Only what is used is billed.
const MAX_ANSWER_TOKENS: u32 = 32_000;
/// Half an answer is never valid JSON, so say what happened instead of handing it over.
const CUT_OFF: &str = "The answer was too long and was cut off before the end, so nothing was changed. Try again, ask for a shorter result, or lower Thinking depth in Settings.";

fn generate(c: &Config, prompt: &str, test: bool, tier: &str) -> (u16, Value) {
    let first = active_provider(c);
    // A connection test is about the one that is tested.
    let Some(second) = stand_in(c, first).filter(|_| !test && !prompt.trim().is_empty()) else {
        return generate_with(c, first, prompt, test, tier);
    };
    let one = |p: &str| match generate_with(c, p, prompt, test, tier) {
        (200, v) => Ok(v),
        (_, v) => Err(v["error"].as_str().unwrap_or("No answer.").to_string()),
    };
    match in_turn(first, Some(second), one) {
        Ok((mut v, why)) => {
            if !why.is_empty() {
                v["instead"] = json!(why);
            }
            (200, v)
        }
        Err(e) => (502, json!({"error": e})),
    }
}

fn generate_with(c: &Config, provider: &str, prompt: &str, test: bool, tier: &str) -> (u16, Value) {
    match provider {
        "antigravity_cli" => {
            let m = cli_ai::pick_antigravity_model(&c.antigravity_cli_model, &c.antigravity_cli_fast_model, tier, test);
            return cli_ai::generate_antigravity(m, prompt, test);
        }
        "claude_cli" => return cli_ai::generate_claude(&c.claude_cli_model, prompt, test, c.claude_router),
        "gemini_cli" => return cli_ai::generate_gemini(&c.gemini_cli_model, prompt, test),
        "gemini" => return gemini::generate(c, prompt, test),
        _ => {}
    }
    if c.api_key.is_empty() {
        return (400, json!({"error": "The API key is empty. Open Settings and paste your Anthropic API key."}));
    }
    if prompt.trim().is_empty() {
        return (400, json!({"error": "The request is empty."}));
    }
    let model = if MODELS.contains(&c.model.as_str()) { c.model.as_str() } else { MODELS[1] };
    let effort = if test { "low" } else if ["low", "medium", "high"].contains(&c.effort.as_str()) { c.effort.as_str() } else { "medium" };
    let mut body = json!({
        "model": model,
        "max_tokens": if test { 1024 } else { MAX_ANSWER_TOKENS },
        "output_config": {"effort": effort},
        "messages": [{"role": "user", "content": prompt}],
    });
    // Server-side fallback reroutes a safety refusal to another model instead
    // of failing. Haiku has no fallback, so it is sent only for Opus/Sonnet.
    let use_fallback = model != "claude-haiku-5-5";
    if use_fallback {
        body["fallbacks"] = json!("default");
    }

    let mut result = call_claude(&c.api_key, &body, use_fallback);
    if let Err((400, ref msg)) = result {
        if msg.contains("fallback") {
            if let Some(obj) = body.as_object_mut() {
                obj.remove("fallbacks");
            }
            result = call_claude(&c.api_key, &body, false);
        }
    }

    match result {
        Ok(resp) => {
            let stop = resp["stop_reason"].as_str().unwrap_or("");
            if stop == "refusal" {
                return (422, json!({"error": "Claude declined this request. Change the topic or the wording, then try again.", "model": resp["model"], "usage": usage(&resp)}));
            }
            let text: String = resp["content"]
                .as_array()
                .map(|blocks| {
                    blocks
                        .iter()
                        .filter(|b| b["type"] == "text")
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default();
            if text.trim().is_empty() {
                let why = if stop == "max_tokens" { CUT_OFF } else { "Claude sent no answer. Try again." };
                return (502, json!({"error": why, "model": resp["model"], "usage": usage(&resp)}));
            }
            if stop == "max_tokens" && !test {
                return (502, json!({"error": CUT_OFF, "model": resp["model"], "usage": usage(&resp)}));
            }
            (
                200,
                json!({
                    "text": text,
                    "model": resp["model"],
                    "stop_reason": stop,
                    "usage": usage(&resp),
                }),
            )
        }
        Err((code, msg)) => (502, json!({"error": claude_error(code, &msg)})),
    }
}

/// Token counts for cost display. With fallbacks, every attempt is billed, so
/// the per-attempt list is summed when present.
fn usage(resp: &Value) -> Value {
    let sum = |key: &str| -> u64 {
        match resp["usage"]["iterations"].as_array() {
            Some(list) if !list.is_empty() => list.iter().map(|it| it[key].as_u64().unwrap_or(0)).sum(),
            _ => resp["usage"][key].as_u64().unwrap_or(0),
        }
    };
    json!({"input_tokens": sum("input_tokens"), "output_tokens": sum("output_tokens")})
}

/// What a failed call to Anthropic means, in plain words.
fn claude_error(code: u16, msg: &str) -> String {
    let api_msg = serde_json::from_str::<Value>(msg)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| msg.to_string());
    let lower = api_msg.to_lowercase();
    match code {
        0 => format!("Could not reach api.anthropic.com. Check your internet connection. ({api_msg})"),
        401 => "The API key was rejected. Check the key in Settings.".to_string(),
        403 => format!("Anthropic denied access. Original message: {api_msg}"),
        _ if lower.contains("credit") || lower.contains("billing") => {
            "The API credit has run out. Add credit at console.anthropic.com, under Billing.".to_string()
        }
        429 => "Usage limit reached. Wait a moment, then try again.".to_string(),
        500..=599 => "Claude's servers are busy. Try again in a little while.".to_string(),
        _ => format!("The request failed (code {code}). Original message: {api_msg}"),
    }
}

fn call_claude(key: &str, body: &Value, fallback: bool) -> Result<Value, (u16, String)> {
    // Native certificate store, so antivirus HTTPS scanning or a company proxy
    // whose root certificate is installed in Windows still works.
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(600))
        .build();
    let mut r = agent
        .post(API_URL)
        .set("x-api-key", key)
        .set("anthropic-version", API_VERSION)
        .set("content-type", "application/json");
    if fallback {
        r = r.set("anthropic-beta", "server-side-fallback-2026-07-01");
    }
    match r.send_json(body.clone()) {
        Ok(resp) => resp.into_json::<Value>().map_err(|e| (0, e.to_string())),
        Err(ureq::Error::Status(code, resp)) => Err((code, resp.into_string().unwrap_or_default())),
        Err(e) => Err((0, e.to_string())),
    }
}

// Gemini API

mod gemini {
    use super::*;
    const BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

    fn agent() -> ureq::Agent {
        ureq::AgentBuilder::new()
            .try_proxy_from_env(true)
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(600))
            .build()
    }

    pub fn friendly(code: u16, body: &str) -> String {
        let msg = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(String::from))
            .unwrap_or_else(|| body.chars().take(300).collect());
        let lower = msg.to_lowercase();
        match code {
            0 => format!("Could not reach Google Gemini. Check your internet connection. ({msg})"),
            400 if lower.contains("api key") || lower.contains("api_key") => {
                "The Gemini API key was rejected. Check the key in Settings.".into()
            }
            401 | 403 => format!("Gemini denied access. Original message: {msg}"),
            404 => "That Gemini model is not available. Choose another model in Settings.".into(),
            429 => "The free Gemini quota is used up. Wait a while (or until tomorrow), then try again.".into(),
            500..=599 => "Gemini's servers are busy. Try again in a little while.".into(),
            _ => format!("The Gemini request failed (code {code}). Original message: {msg}"),
        }
    }

    /// Text models the key can use, newest first.
    pub fn models(key: &str) -> Result<Vec<String>, (u16, String)> {
        let resp = agent()
            .get(&format!("{BASE}/models?pageSize=200"))
            .set("x-goog-api-key", key)
            .call();
        let v: Value = match resp {
            Ok(r) => r.into_json().map_err(|_| (502, "Gemini sent a reply this app could not read. Try again.".to_string()))?,
            Err(ureq::Error::Status(code, r)) => return Err((code, r.into_string().unwrap_or_default())),
            Err(e) => return Err((0, e.to_string())),
        };
        let mut out: Vec<String> = v["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| {
                m["supportedGenerationMethods"].as_array().is_some_and(|a| a.iter().any(|x| x == "generateContent"))
            })
            .filter_map(|m| m["name"].as_str().map(|n| n.trim_start_matches("models/").to_string()))
            .filter(|n| n.starts_with("gemini") && !["tts", "image", "live", "audio", "embedding", "robotics", "computer"].iter().any(|x| n.contains(x)))
            .collect();
        out.sort_by(|a, b| version_key(b).partial_cmp(&version_key(a)).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b)));
        Ok(out)
    }

    /// Sort key: version number, then stable before preview/experimental.
    fn version_key(name: &str) -> (f64, u8) {
        let ver = name
            .split('-')
            .nth(1)
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let stable = !(name.contains("preview") || name.contains("exp"));
        (ver, stable as u8)
    }

    /// Newest stable Flash (not Lite), else newest Flash, else the first model.
    pub fn pick_default(list: &[String]) -> Option<String> {
        let flash = |n: &&String| n.contains("flash") && !n.contains("lite");
        list.iter()
            .filter(flash)
            .find(|n| !(n.contains("preview") || n.contains("exp")))
            .or_else(|| list.iter().find(flash))
            .or_else(|| list.first())
            .cloned()
    }

    pub const IMAGE_DEFAULT: &str = "gemini-3.1-flash-image";

    /// Development builds can point image calls at a local stand-in server.
    fn api_root() -> String {
        #[cfg(debug_assertions)]
        if let Ok(b) = std::env::var("TERRA_GEMINI_BASE") {
            return b;
        }
        "https://generativelanguage.googleapis.com".to_string()
    }

    pub fn safe_model(m: &str) -> bool {
        !m.is_empty() && m.len() < 80 && m.chars().all(|ch| ch.is_ascii_alphanumeric() || "-._".contains(ch))
    }

    pub fn image_model(c: &Config) -> String {
        if c.image_model.is_empty() { IMAGE_DEFAULT.to_string() } else { c.image_model.clone() }
    }

    /// Image errors are mostly about billing, which the text errors above do not explain.
    pub fn friendly_image(code: u16, body: &str) -> String {
        let msg = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(String::from))
            .unwrap_or_else(|| body.chars().take(300).collect());
        let lower = msg.to_lowercase();
        match code {
            402 => "The Gemini prepaid credit has run out. Top up in Google AI Studio, under Billing, then try again.".into(),
            429 if lower.contains("free_tier") || lower.contains("free tier") || lower.contains("limit: 0") => {
                "This key is on the free tier, and images are only available on the paid tier. In Google AI Studio click Set up billing for this key's project.".into()
            }
            429 => format!("Gemini usage limit reached. Wait a moment, then try again. Original message: {msg}"),
            403 if lower.contains("billing") => {
                "Billing is not active for this key. In Google AI Studio click Set up billing, then try again.".into()
            }
            404 => "That image model is not available for this key. Choose another model in Settings.".into(),
            _ => friendly(code, body),
        }
    }

    /// Image models the key can use.
    pub fn image_models(key: &str) -> Result<Vec<String>, (u16, String)> {
        let resp = agent().get(&format!("{BASE}/models?pageSize=200")).set("x-goog-api-key", key).call();
        let v: Value = match resp {
            Ok(r) => r.into_json().map_err(|e| (0, e.to_string()))?,
            Err(ureq::Error::Status(code, r)) => return Err((code, r.into_string().unwrap_or_default())),
            Err(e) => return Err((0, e.to_string())),
        };
        let mut out: Vec<String> = v["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|a| a.iter().any(|x| x == "generateContent")))
            .filter_map(|m| m["name"].as_str().map(|n| n.trim_start_matches("models/").to_string()))
            .filter(|n| n.starts_with("gemini") && (n.contains("image") || n.contains("banana")))
            .collect();
        out.sort();
        Ok(out)
    }

    /// The final image of a generateContent reply, with its file extension.
    /// Draft images the model marks as "thought" are skipped.
    pub fn image_part(v: &Value) -> Option<(Vec<u8>, &'static str)> {
        v["candidates"][0]["content"]["parts"].as_array()?.iter().rev().filter(|p| p["thought"].as_bool() != Some(true)).find_map(|p| {
            let d = if p["inlineData"].is_object() { &p["inlineData"] } else { &p["inline_data"] };
            let mime = d["mimeType"].as_str().or_else(|| d["mime_type"].as_str()).unwrap_or("image/png");
            let ext = match mime {
                "image/jpeg" => "jpg",
                "image/webp" => "webp",
                _ => "png",
            };
            let bytes = base64_decode(d["data"].as_str()?)?;
            (!bytes.is_empty()).then_some((bytes, ext))
        })
    }

    /// One 16:9 image, optionally guided by 1-3 Hero Reference images for multi-subject creature continuity.
    pub fn image_with_refs(key: &str, model: &str, prompt: &str, refs: &[(&[u8], &str)]) -> Result<(Vec<u8>, &'static str), String> {
        let mut parts = Vec::new();
        let final_text = if !refs.is_empty() {
            for (bytes, mime) in refs.iter().take(3) {
                parts.push(json!({"inlineData": {"mimeType": mime, "data": base64_encode(bytes)}}));
            }
            if refs.len() == 1 {
                format!("{prompt}\n\nCONTINUITY INSTRUCTION: Match the exact creature anatomy, fur/skin coloration, markings, proportions, and documentary realism of the subject shown in the attached hero reference image.")
            } else {
                format!("{prompt}\n\nCONTINUITY INSTRUCTION: Match the exact anatomy, markings, proportions, and relative scale of EACH creature/environment shown across the attached reference plates.")
            }
        } else {
            prompt.to_string()
        };
        parts.push(json!({"text": final_text}));
        let contents = json!([{"role": "user", "parts": parts}]);
        let root = api_root();
        let shapes = [
            (format!("{root}/v1"), json!({"responseModalities": ["TEXT", "IMAGE"], "responseFormat": {"image": {"aspectRatio": "16:9", "imageSize": "1K"}}})),
            (format!("{root}/v1beta"), json!({"responseModalities": ["TEXT", "IMAGE"], "imageConfig": {"aspectRatio": "16:9", "imageSize": "1K"}})),
        ];
        let mut first_err = None;
        for (base, config) in shapes {
            let resp = agent()
                .post(&format!("{base}/models/{model}:generateContent"))
                .set("x-goog-api-key", key)
                .set("content-type", "application/json")
                .send_json(json!({"contents": contents, "generationConfig": config}));
            let v: Value = match resp {
                Ok(r) => r.into_json().map_err(|e| friendly(0, &e.to_string()))?,
                Err(ureq::Error::Status(code, r)) => {
                    let body = r.into_string().unwrap_or_default();
                    let lower = body.to_lowercase();
                    let key_problem = lower.contains("api key") || lower.contains("api_key");
                    if (code == 400 || code == 404) && !key_problem {
                        first_err.get_or_insert(friendly_image(code, &body));
                        continue;
                    }
                    return Err(friendly_image(code, &body));
                }
                Err(e) => return Err(friendly(0, &e.to_string())),
            };
            return image_part(&v).ok_or_else(|| {
                let finish = v["candidates"][0]["finishReason"].as_str().unwrap_or("");
                if finish.contains("SAFETY") || finish.contains("PROHIBITED") || v["promptFeedback"]["blockReason"].is_string() {
                    "Gemini declined to make this image. Click Redo, or change the concept.".to_string()
                } else {
                    "Gemini sent no image. Click Redo.".to_string()
                }
            });
        }
        Err(first_err.unwrap_or_else(|| "Gemini sent no image. Try again.".to_string()))
    }

    /// One 16:9 image without reference attachment.
    pub fn image(key: &str, model: &str, prompt: &str) -> Result<(Vec<u8>, &'static str), String> {
        image_with_refs(key, model, prompt, &[])
    }

    /// The model for looking at pictures: the one chosen in Settings, else the newest Flash this key can use.
    pub fn vision_model(key: &str, chosen: &str) -> Result<String, String> {
        if !chosen.is_empty() {
            return Ok(chosen.to_string());
        }
        let list = models(key).map_err(|(code, body)| friendly(code, &body))?;
        pick_default(&list).ok_or_else(|| "No Gemini model can be used with this key.".to_string())
    }

    /// Asks about one picture and reads the JSON answer. The token limit leaves room for the
    /// model's own thinking, which counts towards it.
    pub fn vision_json(key: &str, model: &str, bytes: &[u8], mime: &str, prompt: &str, temperature: f64) -> Result<Value, String> {
        let resp = agent()
            .post(&format!("{}/v1beta/models/{model}:generateContent", api_root()))
            .set("x-goog-api-key", key)
            .set("content-type", "application/json")
            .send_json(json!({
                "contents": [{"role": "user", "parts": [
                    {"inlineData": {"mimeType": mime, "data": base64_encode(bytes)}},
                    {"text": prompt}
                ]}],
                "generationConfig": {"responseMimeType": "application/json", "temperature": temperature, "maxOutputTokens": 8192}
            }));
        let v: Value = match resp {
            Ok(r) => r.into_json().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(code, r)) => return Err(friendly(code, &r.into_string().unwrap_or_default())),
            Err(e) => return Err(friendly(0, &e.to_string())),
        };
        read_vision(&v)
    }

    fn read_vision(v: &Value) -> Result<Value, String> {
        let cand = &v["candidates"][0];
        let txt: String = cand["content"]["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["thought"].as_bool() != Some(true))
            .filter_map(|p| p["text"].as_str())
            .collect();
        serde_json::from_str::<Value>(&txt).ok().filter(Value::is_object).ok_or_else(|| {
            match cand["finishReason"].as_str().unwrap_or("") {
                "MAX_TOKENS" => "Gemini's answer was cut off. Try again.",
                "SAFETY" | "PROHIBITED_CONTENT" => "Gemini declined to look at this picture.",
                _ => "Gemini's answer could not be read. Try again.",
            }
            .to_string()
        })
    }

    /// Multimodal CTR critic for YouTube documentary thumbnails at phone & desktop feed sizes.
    pub fn critique_thumbnail(key: &str, model: &str, bytes: &[u8], mime: &str, title: &str, thumb_text: &str, topic: &str) -> Result<Value, String> {
        let prompt = format!(
            "Critique this YouTube paleontology documentary thumbnail for Click-Through Rate (CTR) on both mobile (168px wide) and desktop feeds.\nTitle: {title}\nOverlay text: {thumb_text}\nSubject: {topic}\nEvaluate: (1) instant subject readability at 168px width, (2) figure-ground contrast, (3) curiosity gap vs title (no repetition), (4) bottom-right timestamp collision risk.\nReply ONLY with valid JSON: {{\"score\":1-10,\"readability_168px\":\"Pass\"|\"Borderline\"|\"Fail\",\"contrast\":\"short 1-sentence note\",\"curiosity_gap\":\"short 1-sentence note\",\"fixes\":[\"concrete fix max 12 words\"]}}."
        );
        vision_json(key, model, bytes, mime, &prompt, 0.2)
    }

    /// Audits an episode visual against its narration prompt & wildlife documentary standards.
    pub fn audit_image(key: &str, model: &str, bytes: &[u8], mime: &str, topic: &str, shot_prompt: &str) -> Result<Value, String> {
        let audit_prompt = format!(
            "Audit this paleontology documentary 16:9 visual.\nEpisode subject: {topic}\nIntended shot: {shot_prompt}\nCheck strictly for: (1) deformed anatomy (extra limbs, double heads), (2) leaked gibberish/watermarks/on-screen text, (3) irrelevant modern clutter (swans, city bridges, cars, zoo fences, park benches), (4) flat/cartoon look or clear mismatch with intended shot.\nReply ONLY with valid JSON: {{\"score\":1-5,\"ok\":true|false,\"issues\":[\"short issue max 10 words\"],\"fix\":\"short regeneration tip\"}}."
        );
        vision_json(key, model, bytes, mime, &audit_prompt, 0.1)
    }

    pub fn generate(c: &Config, prompt: &str, test: bool) -> (u16, Value) {
        if prompt.trim().is_empty() {
            return (400, json!({"error": "The request is empty."}));
        }
        let model = if c.gemini_model.is_empty() {
            match models(&c.gemini_key) {
                Ok(list) => match pick_default(&list) {
                    Some(m) => m,
                    None => return (502, json!({"error": "No Gemini model can be used with this key."})),
                },
                Err((code, body)) => return (502, json!({"error": friendly(code, &body)})),
            }
        } else {
            c.gemini_model.clone()
        };
        let mut config = json!({"maxOutputTokens": if test { 1024 } else { MAX_ANSWER_TOKENS }});
        if !test {
            config["responseMimeType"] = json!("application/json");
        }
        let body = json!({
            "contents": [{"role": "user", "parts": [{"text": prompt}]}],
            "generationConfig": config,
        });
        let resp = agent()
            .post(&format!("{BASE}/models/{model}:generateContent"))
            .set("x-goog-api-key", &c.gemini_key)
            .set("content-type", "application/json")
            .send_json(body);
        let v: Value = match resp {
            Ok(r) => match r.into_json() {
                Ok(v) => v,
                Err(e) => return (502, json!({"error": friendly(0, &e.to_string())})),
            },
            Err(ureq::Error::Status(code, r)) => {
                return (502, json!({"error": friendly(code, &r.into_string().unwrap_or_default())}))
            }
            Err(e) => return (502, json!({"error": friendly(0, &e.to_string())})),
        };
        let cand = &v["candidates"][0];
        let finish = cand["finishReason"].as_str().unwrap_or("");
        let text: String = cand["content"]["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["thought"].as_bool() != Some(true))
            .filter_map(|p| p["text"].as_str())
            .collect();
        let usage = json!({
            "input_tokens": v["usageMetadata"]["promptTokenCount"].as_u64().unwrap_or(0),
            "output_tokens": v["usageMetadata"]["candidatesTokenCount"].as_u64().unwrap_or(0),
        });
        if text.trim().is_empty() {
            let why = match finish {
                "MAX_TOKENS" => CUT_OFF.to_string(),
                "SAFETY" | "PROHIBITED_CONTENT" | "BLOCKLIST" | "RECITATION" => {
                    "Gemini declined this request. Change the topic or the wording, then try again.".to_string()
                }
                _ if v["promptFeedback"]["blockReason"].is_string() => {
                    "Gemini declined this request. Change the topic or the wording, then try again.".to_string()
                }
                _ => "Gemini sent no answer. Try again.".to_string(),
            };
            return (502, json!({"error": why, "provider": "gemini", "model": model, "usage": usage}));
        }
        if finish == "MAX_TOKENS" && !test {
            return (502, json!({"error": CUT_OFF, "provider": "gemini", "model": model, "usage": usage}));
        }
        (200, json!({"text": text, "provider": "gemini", "model": model, "stop_reason": finish, "usage": usage}))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn reads_image_part_in_both_spellings() {
            let a = json!({"candidates": [{"content": {"parts": [{"text": "ok"}, {"inlineData": {"mimeType": "image/jpeg", "data": "/9j/4A=="}}]}}]});
            assert_eq!(image_part(&a), Some((vec![0xFF, 0xD8, 0xFF, 0xE0], "jpg")));
            let b = json!({"candidates": [{"content": {"parts": [{"inline_data": {"mime_type": "image/png", "data": "iVBORw=="}}]}}]});
            assert_eq!(image_part(&b), Some((vec![0x89, b'P', b'N', b'G'], "png")));
            assert_eq!(image_part(&json!({"candidates": [{"content": {"parts": [{"text": "no"}]}}]})), None);
            let c = json!({"candidates": [{"content": {"parts": [{"thought": true, "inlineData": {"mimeType": "image/png", "data": "AAAA"}}, {"inlineData": {"mimeType": "image/webp", "data": "UklG"}}]}}]});
            assert_eq!(image_part(&c), Some((b"RIF".to_vec(), "webp")));
        }
        #[test]
        fn picture_answers_cut_off_are_reported() {
            let ok = json!({"candidates": [{"finishReason": "STOP", "content": {"parts": [{"thought": true, "text": "hm"}, {"text": "{\"score\":7}"}]}}]});
            assert_eq!(read_vision(&ok).unwrap()["score"], 7);
            let cut = json!({"candidates": [{"finishReason": "MAX_TOKENS", "content": {"parts": [{"text": "{\"sco"}]}}]});
            assert!(read_vision(&cut).unwrap_err().contains("cut off"));
        }

        #[test]
        fn billing_errors_are_explained() {
            let free = r#"{"error":{"message":"Quota exceeded for metric generate_content_free_tier_requests, limit: 0"}}"#;
            assert!(friendly_image(429, free).contains("Set up billing"));
            assert!(friendly_image(402, "{}").contains("prepaid credit"));
        }
        #[test]
        fn picks_newest_stable_flash() {
            let mut l: Vec<String> = ["gemini-2.5-flash", "gemini-3.0-flash-preview", "gemini-3.0-pro", "gemini-2.5-flash-lite", "gemini-3.0-flash"]
                .iter().map(|s| s.to_string()).collect();
            l.sort_by(|a, b| version_key(b).partial_cmp(&version_key(a)).unwrap().then(a.cmp(b)));
            assert_eq!(pick_default(&l).as_deref(), Some("gemini-3.0-flash"));
        }
    }
}

// ElevenLabs text to speech

mod eleven {
    use super::*;
    /// Development builds can point voice calls at a local stand-in server.
    fn base() -> String {
        #[cfg(debug_assertions)]
        if let Ok(b) = std::env::var("TERRA_ELEVEN_BASE") {
            return b;
        }
        "https://api.elevenlabs.io".to_string()
    }
    /// Characters per request; well under every model's limit, and short
    /// enough that one failed chunk is cheap to retry.
    const CHUNK: usize = 2400;
    pub const DEFAULT_MODEL: &str = "eleven_multilingual_v2";

    fn agent() -> ureq::Agent {
        ureq::AgentBuilder::new()
            .try_proxy_from_env(true)
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(300))
            .build()
    }

    fn friendly(code: u16, body: &str) -> String {
        let detail = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v["detail"]["message"].as_str().or(v["detail"].as_str()).map(String::from))
            .unwrap_or_else(|| body.chars().take(200).collect());
        let lower = detail.to_lowercase();
        match code {
            0 => format!("Could not reach ElevenLabs. Check your internet connection. ({detail})"),
            // ElevenLabs reports a used-up quota with code 401, the same code as a bad key.
            _ if code == 402 || lower.contains("quota") || lower.contains("credits") => {
                "The ElevenLabs character quota is used up for this period.".into()
            }
            401 => {
                if detail.is_empty() {
                    "The ElevenLabs API key was rejected or lacks this permission. Check the key in Settings.".into()
                } else {
                    format!("The ElevenLabs API key was rejected or lacks this permission. Check the key in Settings. ({detail})")
                }
            }
            403 => format!("ElevenLabs denied this request (your API key or plan may not include this feature): {detail}"),
            404 => "That ElevenLabs voice was not found. Choose another voice in Settings.".into(),
            429 => "ElevenLabs is busy or the request limit was reached. Try again shortly.".into(),
            _ => format!("ElevenLabs failed (code {code}): {detail}"),
        }
    }

    fn get(key: &str, path: &str) -> Result<Value, String> {
        match agent().get(&format!("{}{path}", base())).set("xi-api-key", key).call() {
            Ok(r) => r.into_json().map_err(|e| friendly(0, &e.to_string())),
            Err(ureq::Error::Status(code, r)) => Err(friendly(code, &r.into_string().unwrap_or_default())),
            Err(e) => Err(friendly(0, &e.to_string())),
        }
    }

    /// Generates a sound effect or ambience MP3 via ElevenLabs Sound Generation API.
    pub fn generate_sfx(c: &Config, prompt: &str, duration_seconds: Option<f64>, looping: bool) -> Result<Vec<u8>, String> {
        if c.eleven_key.is_empty() {
            return Err("Add your ElevenLabs API key in Settings > Voice over to generate SFX.".into());
        }
        let mut body = json!({ "text": prompt.trim() });
        if let Some(d) = duration_seconds {
            body["duration_seconds"] = json!(d.clamp(0.5, 30.0));
        }
        if looping {
            body["loop"] = json!(true);
        }
        match agent()
            .post(&format!("{}/v1/sound-generation", base()))
            .set("xi-api-key", &c.eleven_key)
            .set("content-type", "application/json")
            .send_json(body)
        {
            Ok(r) => {
                let mut buf = Vec::new();
                r.into_reader().take(25 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| friendly(0, &e.to_string()))?;
                if buf.is_empty() {
                    return Err("ElevenLabs returned empty SFX audio.".into());
                }
                Ok(buf)
            }
            Err(ureq::Error::Status(code, r)) => Err(friendly(code, &r.into_string().unwrap_or_default())),
            Err(e) => Err(friendly(0, &e.to_string())),
        }
    }

    /// Generates an instrumental or vocal background music MP3 via ElevenLabs Music API.
    pub fn generate_music(c: &Config, prompt: &str, duration_seconds: f64, instrumental: bool) -> Result<Vec<u8>, String> {
        if c.eleven_key.is_empty() {
            return Err("Add your ElevenLabs API key in Settings > Voice over to generate BGM.".into());
        }
        let length_ms = (duration_seconds.clamp(10.0, 300.0) * 1000.0).round() as u64;
        let body = json!({
            "prompt": prompt.trim(),
            "music_length_ms": length_ms,
            "force_instrumental": instrumental
        });
        match agent()
            .post(&format!("{}/v1/music?output_format=mp3_44100_128", base()))
            .set("xi-api-key", &c.eleven_key)
            .set("content-type", "application/json")
            .send_json(body)
        {
            Ok(r) => {
                let mut buf = Vec::new();
                r.into_reader().take(50 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| friendly(0, &e.to_string()))?;
                if buf.is_empty() {
                    return Err("ElevenLabs returned empty music audio.".into());
                }
                Ok(buf)
            }
            Err(ureq::Error::Status(code, r)) => Err(friendly(code, &r.into_string().unwrap_or_default())),
            Err(e) => Err(friendly(0, &e.to_string())),
        }
    }

    /// Remaining characters, voices and TTS models on this account.
    pub fn info(key: &str) -> Result<Value, String> {
        let sub = get(key, "/v1/user/subscription")?;
        let voices = get(key, "/v1/voices")?;
        let models = get(key, "/v1/models").unwrap_or(json!([]));
        let voices: Vec<Value> = voices["voices"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| {
                let labels: Vec<&str> = v["labels"].as_object().into_iter().flatten().filter_map(|(_, x)| x.as_str()).take(3).collect();
                json!({"id": v["voice_id"], "name": v["name"], "desc": labels.join(", "), "preview": v["preview_url"]})
            })
            .collect();
        let models: Vec<Value> = models
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["can_do_text_to_speech"].as_bool() != Some(false))
            .map(|m| json!({"id": m["model_id"], "name": m["name"]}))
            .collect();
        let used = sub["character_count"].as_u64().unwrap_or(0);
        let limit = sub["character_limit"].as_u64().unwrap_or(0);
        Ok(json!({"tier": sub["tier"], "used": used, "limit": limit, "left": limit.saturating_sub(used),
            "reset": sub["next_character_count_reset_unix"], "voices": voices, "models": models}))
    }

    /// Splits text at paragraph, then sentence, boundaries into pieces of at most CHUNK characters.
    pub fn chunks(parts: &[String]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut cur = String::new();
        let push = |piece: &str, cur: &mut String, out: &mut Vec<String>| {
            if !cur.is_empty() && cur.chars().count() + piece.chars().count() + 2 > CHUNK {
                out.push(std::mem::take(cur));
            }
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(piece);
        };
        for part in parts {
            for para in part.split("\n").map(str::trim).filter(|p| !p.is_empty()) {
                if para.chars().count() <= CHUNK {
                    push(para, &mut cur, &mut out);
                    continue;
                }
                let mut sentence = String::new();
                for ch in para.chars() {
                    sentence.push(ch);
                    if matches!(ch, '.' | '!' | '?') {
                        push(sentence.trim(), &mut cur, &mut out);
                        sentence.clear();
                    }
                }
                if !sentence.trim().is_empty() {
                    push(sentence.trim(), &mut cur, &mut out);
                }
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }

    pub fn out_dir(app: &Path) -> PathBuf {
        let base = std::env::var_os("USERPROFILE")
            .map(|h| PathBuf::from(h).join("Downloads"))
            .unwrap_or_else(|| app.join("audio"));
        let _ = fs::create_dir_all(&base);
        base
    }

    /// First eight words of the title, as used in voice over file names since 2.0.
    pub fn title_slug(title: &str) -> String {
        title
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect::<String>()
            .split('-')
            .filter(|s| !s.is_empty())
            .take(8)
            .collect::<Vec<_>>()
            .join("-")
    }

    fn file_name(title: &str) -> String {
        let slug = title_slug(title);
        let slug = if slug.is_empty() { "voice-over".to_string() } else { slug };
        format!("{slug}-{}.mp3", now())
    }

    pub struct Spoken {
        pub audio: Vec<u8>,
        pub chars: usize,
        pub chunks: usize,
    }

    /// The old behaviour: one MP3 loose in Downloads.
    pub fn save_flat(dir: &Path, title: &str, s: &Spoken) -> Result<Value, String> {
        let name = file_name(title);
        let path = out_dir(dir).join(&name);
        fs::write(&path, &s.audio).map_err(|e| format!("Could not save the MP3: {e}"))?;
        Ok(json!({"file": name, "path": path.display().to_string(), "chars": s.chars, "chunks": s.chunks, "bytes": s.audio.len(),
            "seconds": mp3_seconds(&s.audio), "at": now(), "folder": null,
            "url": format!("/api/audio/{}", video::enc(&name))}))
    }

    /// Applies line-based "term = spoken" pronunciation overrides (case-insensitive, whole-word)
    /// right before TTS synthesis so scientific/prehistoric names are pronounced accurately on take 1.
    pub fn apply_pronunciations(text: &str, dict: &str) -> String {
        if dict.trim().is_empty() || text.is_empty() {
            return text.to_string();
        }
        let mut rules: Vec<(&str, &str)> = dict
            .lines()
            .filter_map(|line| {
                let l = line.trim();
                if l.is_empty() || l.starts_with('#') {
                    return None;
                }
                let (k, v) = l.split_once("=>").or_else(|| l.split_once('='))?;
                let (k, v) = (k.trim(), v.trim());
                (!k.is_empty() && !v.is_empty()).then_some((k, v))
            })
            .collect();
        if rules.is_empty() {
            return text.to_string();
        }
        // Longest terms first so "Pachycrocuta brevirostris" matches before "Pachycrocuta".
        rules.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        let mut cur = text.to_string();
        for (term, spoken) in rules {
            let term_lc = term.to_ascii_lowercase();
            let cur_lc = cur.to_ascii_lowercase();
            if cur_lc.len() != cur.len() || !cur_lc.contains(&term_lc) {
                // Fallback for non-ASCII length mismatch: simple case-sensitive replace.
                if cur.contains(term) {
                    cur = cur.replace(term, spoken);
                }
                continue;
            }
            let bytes = cur.as_bytes();
            let mut out = String::with_capacity(cur.len());
            let mut pos = 0usize;
            while let Some(rel) = cur_lc[pos..].find(&term_lc) {
                let at = pos + rel;
                let end = at + term_lc.len();
                let left_ok = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
                let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
                if left_ok && right_ok {
                    out.push_str(&cur[pos..at]);
                    out.push_str(spoken);
                    pos = end;
                } else {
                    out.push_str(&cur[pos..at + 1]);
                    pos = at + 1;
                }
            }
            out.push_str(&cur[pos..]);
            cur = out;
        }
        cur
    }

    pub fn speak(c: &Config, parts: &[String], voice: &str) -> Result<Spoken, String> {
        if c.eleven_key.is_empty() {
            return Err("The ElevenLabs API key is empty. Open Settings, section Voice.".into());
        }
        if voice.is_empty() {
            return Err("Choose an ElevenLabs voice in Settings first.".into());
        }
        let spoken_parts: Vec<String> = parts.iter().map(|p| apply_pronunciations(p, &c.pronunciations)).collect();
        let pieces = chunks(&spoken_parts);
        if pieces.is_empty() {
            return Err("The script is empty.".into());
        }
        let model = if c.eleven_model.is_empty() { DEFAULT_MODEL } else { c.eleven_model.as_str() };
        let mut raw_chunks: Vec<Vec<u8>> = Vec::with_capacity(pieces.len());
        for (i, text) in pieces.iter().enumerate() {
            let mut body = json!({"text": text, "model_id": model});
            if i > 0 {
                body["previous_text"] = json!(pieces[i - 1].chars().rev().take(500).collect::<String>().chars().rev().collect::<String>());
            }
            if let Some(next) = pieces.get(i + 1) {
                body["next_text"] = json!(next.chars().take(500).collect::<String>());
            }
            let mut got = Vec::new();
            for attempt in 0..2 {
                let resp = agent()
                    .post(&format!("{}/v1/text-to-speech/{voice}?output_format=mp3_44100_128", base()))
                    .set("xi-api-key", &c.eleven_key)
                    .set("content-type", "application/json")
                    .send_json(body.clone());
                match resp {
                    Ok(r) => {
                        let mut buf = Vec::new();
                        r.into_reader().take(50 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| friendly(0, &e.to_string()))?;
                        let clean = strip_mp3_meta(&buf);
                        let secs = mp3_seconds(&clean).unwrap_or(0.0);
                        got = clean;
                        if attempt == 0 && is_truncated(text, secs) {
                            continue;
                        }
                        break;
                    }
                    Err(ureq::Error::Status(code, r)) => {
                        let msg = friendly(code, &r.into_string().unwrap_or_default());
                        return Err(if i == 0 { msg } else { format!("{msg} (stopped at part {} of {})", i + 1, pieces.len()) });
                    }
                    Err(e) => return Err(friendly(0, &e.to_string())),
                }
            }
            raw_chunks.push(got);
        }
        let audio = join_mp3(&raw_chunks);
        let chars: usize = pieces.iter().map(|p| p.chars().count()).sum();
        Ok(Spoken { audio, chars, chunks: pieces.len() })
    }

    /// Audio with the time of every character, for subtitles that match the voice.
    pub struct Timed {
        pub audio: Vec<u8>,
        pub chars: Vec<String>,
        pub starts: Vec<f64>,
        pub ends: Vec<f64>,
        pub seconds: f64,
        pub count: usize,
        pub chunks: usize,
    }

    /// Heuristic guard against TTS engines stopping mid-paragraph on a chunk.
    /// Normal narration is ~12-16 non-whitespace chars/sec; < 1/28s per char is clearly cut short.
    pub fn is_truncated(text: &str, seconds: f64) -> bool {
        let n = text.chars().filter(|c| !c.is_whitespace()).count();
        n >= 80 && seconds < (n as f64 / 28.0)
    }

    /// Strips ID3v2/ID3v1 tags and Xing/Info/VBRI header frames from an MP3 buffer so
    /// concatenated multi-chunk MP3s report their true full duration in every player and NLE.
    pub fn strip_mp3_meta(b: &[u8]) -> Vec<u8> {
        const V1_BR: [usize; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
        const V2_BR: [usize; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        const V1_SR: [usize; 3] = [44100, 48000, 32000];
        const V2_SR: [usize; 3] = [22050, 24000, 16000];
        const V25_SR: [usize; 3] = [11025, 12000, 8000];

        let mut start = 0usize;
        if b.len() > 10 && &b[..3] == b"ID3" {
            let sz = b[6..10].iter().fold(0usize, |n, x| (n << 7) | (*x & 0x7F) as usize);
            if 10 + sz < b.len() {
                start = 10 + sz;
            }
        }
        let mut end = b.len();
        if end >= start + 128 && &b[end - 128..end - 125] == b"TAG" {
            end -= 128;
        }
        let slice = &b[start..end];
        let mut out = Vec::with_capacity(slice.len());
        let mut i = 0usize;
        let mut parsed_any = false;
        while i + 4 <= slice.len() {
            if slice[i] == 0xFF && (slice[i + 1] & 0xE0) == 0xE0 {
                let version = (slice[i + 1] >> 3) & 3;
                let layer = (slice[i + 1] >> 1) & 3;
                let br_idx = (slice[i + 2] >> 4) as usize;
                let sr_idx = ((slice[i + 2] >> 2) & 3) as usize;
                let pad = ((slice[i + 2] >> 1) & 1) as usize;
                if layer == 1 && version != 1 && (1..15).contains(&br_idx) && sr_idx < 3 {
                    let br = if version == 3 { V1_BR[br_idx] } else { V2_BR[br_idx] } * 1000;
                    let sr = match version {
                        3 => V1_SR[sr_idx],
                        2 => V2_SR[sr_idx],
                        _ => V25_SR[sr_idx],
                    };
                    let coeff = if version == 3 { 144 } else { 72 };
                    let flen = coeff * br / sr + pad;
                    if flen >= 4 && i + flen <= slice.len() {
                        let frame = &slice[i..i + flen];
                        let probe = &frame[4..frame.len().min(56)];
                        let is_meta = probe.windows(4).any(|w| w == b"Xing" || w == b"Info" || w == b"VBRI");
                        if !is_meta {
                            out.extend_from_slice(frame);
                        }
                        parsed_any = true;
                        i += flen;
                        continue;
                    }
                }
            }
            i += 1;
        }
        if parsed_any && !out.is_empty() {
            out
        } else {
            slice.to_vec()
        }
    }

    pub fn join_mp3(chunks: &[Vec<u8>]) -> Vec<u8> {
        let total: usize = chunks.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(total);
        for c in chunks {
            out.extend_from_slice(&strip_mp3_meta(c));
        }
        out
    }

    fn parse_mp3_frame(b: &[u8], i: usize) -> Option<(u32, u32, u32, usize, usize)> {
        const V1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
        const V2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        const SR1: [u32; 3] = [44100, 48000, 32000];
        const SR2: [u32; 3] = [22050, 24000, 16000];
        const SR25: [u32; 3] = [11025, 12000, 8000];
        if i + 4 > b.len() || b[i] != 0xFF || (b[i + 1] & 0xE0) != 0xE0 {
            return None;
        }
        let version = (b[i + 1] >> 3) & 3;
        let layer = (b[i + 1] >> 1) & 3;
        let br_idx = (b[i + 2] >> 4) as usize;
        let sr_idx = ((b[i + 2] >> 2) & 3) as usize;
        if layer != 1 || version == 1 || !(1..15).contains(&br_idx) || sr_idx >= 3 {
            return None;
        }
        let kbps = if version == 3 { V1[br_idx] } else { V2[br_idx] };
        let sr = match version {
            3 => SR1[sr_idx],
            2 => SR2[sr_idx],
            _ => SR25[sr_idx],
        };
        let padding = ((b[i + 2] >> 1) & 1) as usize;
        let ch_mode = (b[i + 3] >> 6) & 3;
        let channels = if ch_mode == 3 { 1 } else { 2 };
        let spf = if version == 3 { 1152usize } else { 576usize };
        let frame_bytes = (if version == 3 { 144_000 } else { 72_000 }) * kbps as usize / sr as usize + padding;
        Some((kbps, sr, channels, spf, frame_bytes))
    }

    fn xing_or_vbri_seconds(b: &[u8], first: usize, version: u8, channels: u32, spf: usize, sr: u32) -> Option<f64> {
        let crc_off = if (b[first + 1] & 1) == 0 { 2 } else { 0 };
        let side = match (version, channels) {
            (3, 1) => 17,
            (3, _) => 32,
            (_, 1) => 9,
            (_, _) => 17,
        };
        let xing = first + 4 + crc_off + side;
        if xing + 12 <= b.len() && (&b[xing..xing + 4] == b"Xing" || &b[xing..xing + 4] == b"Info") {
            let flags = u32::from_be_bytes([b[xing + 4], b[xing + 5], b[xing + 6], b[xing + 7]]);
            if (flags & 0x01) != 0 {
                let frames = u32::from_be_bytes([b[xing + 8], b[xing + 9], b[xing + 10], b[xing + 11]]);
                if frames > 0 {
                    return Some(frames as f64 * spf as f64 / sr as f64);
                }
            }
        }
        let vbri = first + 36;
        if vbri + 18 <= b.len() && &b[vbri..vbri + 4] == b"VBRI" {
            let frames = u32::from_be_bytes([b[vbri + 14], b[vbri + 15], b[vbri + 16], b[vbri + 17]]);
            if frames > 0 {
                return Some(frames as f64 * spf as f64 / sr as f64);
            }
        }
        None
    }

    /// Length of an MP3 in seconds (frame-accurate for full buffers, Xing/VBRI aware, CBR fallback).
    pub fn mp3_seconds(b: &[u8]) -> Option<f64> {
        mp3_info(b).map(|(s, _, _)| s)
    }

    /// Duration, sample rate and channels from a complete in-memory MP3.
    pub fn mp3_info(b: &[u8]) -> Option<(f64, u32, u32)> {
        mp3_info_len(b, b.len())
    }

    /// Duration, sample rate and channels from the start of an MP3 and its full byte length.
    pub fn mp3_info_len(b: &[u8], total: usize) -> Option<(f64, u32, u32)> {
        let mut i = 0;
        if b.len() > 10 && &b[..3] == b"ID3" {
            i = 10 + b[6..10].iter().fold(0usize, |n, x| (n << 7) | (*x & 0x7F) as usize);
        }
        let mut end = b.len();
        if b.len() == total && end >= i + 128 && &b[end - 128..end - 125] == b"TAG" {
            end -= 128;
        }
        let stop = end.min(i + 65536);
        let mut first = None;
        while i + 4 <= stop {
            if let Some((kbps, sr, ch, spf, fbytes)) = parse_mp3_frame(&b[..end], i) {
                first = Some((i, (b[i + 1] >> 3) & 3, kbps, sr, ch, spf, fbytes));
                break;
            }
            i += 1;
        }
        let (fpos, fver, first_kbps, first_sr, first_ch, first_spf, _first_bytes) = first?;
        if b.len() == total {
            let mut pos = fpos;
            let mut frames = 0u64;
            let mut total_secs = 0.0f64;
            while pos + 4 <= end {
                if pos + 10 <= end && &b[pos..pos + 3] == b"ID3" {
                    let skip = 10 + b[pos + 6..pos + 10].iter().fold(0usize, |n, x| (n << 7) | (*x & 0x7F) as usize);
                    if skip >= 10 && pos + skip <= end {
                        pos += skip;
                        continue;
                    }
                }
                if let Some((_, sr, _, spf, fbytes)) = parse_mp3_frame(&b[..end], pos) {
                    if fbytes >= 24 && pos + fbytes <= end {
                        frames += 1;
                        total_secs += spf as f64 / sr as f64;
                        pos += fbytes;
                        continue;
                    }
                }
                break;
            }
            if frames >= 2 {
                return Some((total_secs, first_sr, first_ch));
            }
        }
        if let Some(secs) = xing_or_vbri_seconds(&b[..end], fpos, fver, first_ch, first_spf, first_sr) {
            return Some((secs, first_sr, first_ch));
        }
        let data_end = if b.len() == total { end } else { total.max(b.len()) };
        let secs = data_end.saturating_sub(fpos) as f64 * 8.0 / (first_kbps as f64 * 1000.0);
        Some((secs, first_sr, first_ch))
    }

    /// Same voice, model and chunking as speak(), through the endpoint that also returns timing.
    /// Each chunk's times start at zero, so they are shifted by the audio that came before.
    pub fn speak_timed(c: &Config, text: &str) -> Result<Timed, String> {
        if c.eleven_key.is_empty() {
            return Err("The ElevenLabs API key is empty. Open Settings, section Voice.".into());
        }
        if c.eleven_voice.is_empty() {
            return Err("Choose an ElevenLabs voice in Settings first.".into());
        }
        let spoken_text = apply_pronunciations(text, &c.pronunciations);
        let pieces = chunks(&[spoken_text]);
        if pieces.is_empty() {
            return Err("The script is empty.".into());
        }
        let model = if c.eleven_model.is_empty() { DEFAULT_MODEL } else { c.eleven_model.as_str() };
        let mut out = Timed { audio: Vec::new(), chars: Vec::new(), starts: Vec::new(), ends: Vec::new(), seconds: 0.0, count: 0, chunks: pieces.len() };
        for (i, text) in pieces.iter().enumerate() {
            let mut body = json!({"text": text, "model_id": model});
            if i > 0 {
                body["previous_text"] = json!(pieces[i - 1].chars().rev().take(500).collect::<String>().chars().rev().collect::<String>());
            }
            if let Some(next) = pieces.get(i + 1) {
                body["next_text"] = json!(next.chars().take(500).collect::<String>());
            }
            let mut chosen: Option<(Vec<u8>, Vec<String>, Vec<f64>, Vec<f64>, f64)> = None;
            for attempt in 0..2 {
                let resp = agent()
                    .post(&format!("{}/v1/text-to-speech/{}/with-timestamps?output_format=mp3_44100_128", base(), c.eleven_voice))
                    .set("xi-api-key", &c.eleven_key)
                    .set("content-type", "application/json")
                    .send_json(body.clone());
                let v: Value = match resp {
                    Ok(r) => r.into_json().map_err(|e| friendly(0, &e.to_string()))?,
                    Err(ureq::Error::Status(code, r)) => {
                        let msg = friendly(code, &r.into_string().unwrap_or_default());
                        return Err(if i == 0 { msg } else { format!("{msg} (stopped at part {} of {})", i + 1, pieces.len()) });
                    }
                    Err(e) => return Err(friendly(0, &e.to_string())),
                };
                let raw_audio = v["audio_base64"].as_str().and_then(base64_decode).filter(|a| !a.is_empty())
                    .ok_or_else(|| "ElevenLabs sent no audio. Try again.".to_string())?;
                let audio = strip_mp3_meta(&raw_audio);
                let al = if v["alignment"].is_object() { &v["alignment"] } else { &v["normalized_alignment"] };
                let times = |key: &str| -> Vec<f64> { al[key].as_array().into_iter().flatten().map(|x| x.as_f64().unwrap_or(0.0)).collect() };
                let (starts, ends) = (times("character_start_times_seconds"), times("character_end_times_seconds"));
                let chars: Vec<String> = al["characters"].as_array().into_iter().flatten().map(|x| x.as_str().unwrap_or("").to_string()).collect();
                let n = chars.len().min(starts.len()).min(ends.len());
                let spoken = ends.iter().take(n).cloned().fold(0.0, f64::max);
                let chunk_secs = mp3_seconds(&audio).unwrap_or(spoken).max(spoken);
                let non_ws_in = text.chars().filter(|c| !c.is_whitespace()).count();
                let non_ws_al = chars.iter().take(n).filter(|s| !s.trim().is_empty()).count();
                let short_align = non_ws_in >= 80 && n > 0 && (non_ws_al as f64) < (non_ws_in as f64 * 0.65);
                let better = chosen.as_ref().is_none_or(|prev| chunk_secs > prev.4);
                if better {
                    chosen = Some((audio, chars, starts, ends, chunk_secs));
                }
                if attempt == 0 && (is_truncated(text, chunk_secs) || short_align) {
                    continue;
                }
                break;
            }
            let (audio, chars, starts, ends, chunk_secs) = chosen.unwrap();
            let n = chars.len().min(starts.len()).min(ends.len());
            let offset = out.seconds;
            if i > 0 {
                // A chunk always starts a new paragraph, so the subtitle breaks there too.
                out.chars.push("\n".to_string());
                out.starts.push(offset);
                out.ends.push(offset);
            }
            out.chars.extend(chars.into_iter().take(n));
            out.starts.extend(starts.iter().take(n).map(|t| t + offset));
            out.ends.extend(ends.iter().take(n).map(|t| t + offset));
            out.seconds += chunk_secs;
            out.count += text.chars().count();
            out.audio.extend_from_slice(&audio);
        }
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn quota_is_not_reported_as_a_bad_key() {
            assert!(friendly(401, r#"{"detail":{"status":"quota_exceeded","message":"This request exceeds your quota."}}"#).contains("quota is used up"));
            assert!(friendly(401, r#"{"detail":{"status":"invalid_api_key","message":"Invalid API key"}}"#).contains("rejected"));
        }
        #[test]
        fn mp3_length_from_first_frame() {
            // MPEG-1 Layer III, 128 kbps, 44.1 kHz: 16,000 bytes per second.
            let mut b = vec![0xFF, 0xFB, 0x90, 0x00];
            b.resize(32_000, 0);
            assert_eq!(mp3_seconds(&b), Some(2.0));
            let mut tagged = b"ID3\x04\x00\x00\x00\x00\x00\x0A".to_vec();
            tagged.extend_from_slice(&[0u8; 10]);
            tagged.extend_from_slice(&b);
            assert_eq!(mp3_seconds(&tagged), Some(2.0));
            assert_eq!(mp3_seconds(b"not audio"), None);
        }
        #[test]
        fn chunks_respect_limit_and_keep_text() {
            let long = "This is a sentence. ".repeat(400);
            let parts = vec!["Short intro.".to_string(), long.clone(), "Outro.".to_string()];
            let c = chunks(&parts);
            assert!(c.len() > 2);
            assert!(c.iter().all(|x| x.chars().count() <= CHUNK));
            let joined: String = c.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(joined.starts_with("Short intro.") && joined.ends_with("Outro."));
            assert_eq!(joined.matches("sentence").count(), 400);
        }
        #[test]
        fn file_names_are_safe() {
            let n = file_name("Megistotherium: the Butcher / ../x");
            assert!(n.starts_with("megistotherium-the-butcher-x-") && n.ends_with(".mp3"));
        }
        #[test]
        fn mp3_info_measures_vbr_frames_and_strips_id3v1() {
            let make_frame = |hdr2: u8, len: usize| {
                let mut f = vec![0u8; len];
                f[0..4].copy_from_slice(&[0xFF, 0xFB, hdr2, 0x00]);
                f
            };
            // Mix 128 kbps (417B), 192 kbps (626B), 256 kbps (835B) stereo 44.1 kHz MPEG1 frames + ID3v1 TAG.
            let mut b = Vec::new();
            b.extend(make_frame(0x90, 417));
            b.extend(make_frame(0xB0, 626));
            b.extend(make_frame(0xD0, 835));
            b.extend_from_slice(b"TAG");
            b.resize(b.len() + 125, 0);
            let (secs, sr, ch) = mp3_info(&b).unwrap();
            let expected = 3.0 * 1152.0 / 44100.0;
            assert!((secs - expected).abs() < 1e-6, "got {secs}, expected {expected}");
            assert_eq!(sr, 44100);
            assert_eq!(ch, 2);
        }
        #[test]
        fn mp3_info_reads_xing_header_frame_count() {
            let mut f = vec![0u8; 417];
            f[0..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            f[36..40].copy_from_slice(b"Xing");
            f[40..44].copy_from_slice(&1u32.to_be_bytes());
            f[44..48].copy_from_slice(&100u32.to_be_bytes());
            let (secs, sr, ch) = mp3_info(&f).unwrap();
            let expected = 100.0 * 1152.0 / 44100.0;
            assert!((secs - expected).abs() < 1e-6, "got {secs}, expected {expected}");
            assert_eq!(sr, 44100);
            assert_eq!(ch, 2);
        }
        #[test]
        fn strip_mp3_meta_removes_id3_and_xing_frames() {
            // MPEG-1 Layer III, 128 kbps, 44.1 kHz, no padding => 144 * 128000 / 44100 = 417 bytes.
            let mut xing = vec![0u8; 417];
            xing[0..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            xing[36..40].copy_from_slice(b"Xing");
            let mut audio_frame = vec![0xAAu8; 417];
            audio_frame[0..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            let mut chunk = b"ID3\x04\x00\x00\x00\x00\x00\x0A".to_vec();
            chunk.extend_from_slice(&[0u8; 10]);
            chunk.extend_from_slice(&xing);
            chunk.extend_from_slice(&audio_frame);
            chunk.extend_from_slice(b"TAG");
            chunk.resize(chunk.len() + 125, 0);
            let joined = join_mp3(&[chunk.clone(), chunk]);
            assert_eq!(joined.len(), 417 * 2);
            assert!(!joined.windows(4).any(|w| w == b"Xing"));
        }
        #[test]
        fn truncation_guard_catches_cut_off_chunks() {
            let para = "The giant short-faced hyena Pachycrocuta brevirostris crushed bones that no modern predator could crack in prehistoric China.";
            assert!(is_truncated(para, 1.5));
            assert!(!is_truncated(para, 7.5));
            assert!(!is_truncated("Short line.", 0.2));
        }
        #[test]
        fn pronunciation_dictionary_replaces_whole_words_longest_first() {
            let dict = "# Prehistoric terms\nPachycrocuta = Packy-kro-kyoo-tah\nPachycrocuta brevirostris = Packy-kro-kyoo-tah brev-ih-ross-triss\ncat = kat\n";
            let out = apply_pronunciations("Pachycrocuta brevirostris and Pachycrocuta hunted near a caterpillar and a cat.", dict);
            assert_eq!(out, "Packy-kro-kyoo-tah brev-ih-ross-triss and Packy-kro-kyoo-tah hunted near a caterpillar and a kat.");
        }
        #[test]
        fn friendly_preserves_detail_for_permission_and_forbidden() {
            let msg401 = friendly(401, r#"{"detail":{"status":"missing_permissions","message":"Missing music_generation permission"}}"#);
            assert!(msg401.contains("rejected"));
            assert!(msg401.contains("music_generation"));
            let msg403 = friendly(403, r#"{"detail":{"message":"Music API requires a paid plan"}}"#);
            assert!(msg403.contains("denied"));
            assert!(msg403.contains("paid plan"));
        }
        #[test]
        fn generate_music_and_sfx_require_key() {
            let cfg = Config::default();
            let m = generate_music(&cfg, "dark documentary underscore", 30.0, true);
            assert!(m.unwrap_err().contains("Settings > Voice over"));
            let s = generate_sfx(&cfg, "cave wind", Some(10.0), true);
            assert!(s.unwrap_err().contains("Settings > Voice over"));
        }
    }
}

// Edit pack: one folder per video with voice over per act, subtitles, text files and the thumbnail

mod pack {
    use super::*;
    const CUE_CHARS: usize = 84;
    const CUE_SECS: f64 = 7.0;
    const LINE_CHARS: usize = 42;
    const TEXT_EXT: [&str; 5] = ["txt", "md", "json", "csv", "srt"];

    #[derive(Debug, Clone, PartialEq)]
    pub struct Cue {
        pub start: f64,
        pub end: f64,
        pub text: String,
    }

    type Fail = (u16, String);

    pub fn root(app: &Path) -> PathBuf {
        root_in(&eleven::out_dir(app))
    }

    pub fn root_in(downloads: &Path) -> PathBuf {
        downloads.join("Terra Studio")
    }

    /// Names Windows reserves for devices; a file or folder may not use them.
    pub fn reserved(stem: &str) -> bool {
        let s = stem.to_ascii_lowercase();
        ["con", "prn", "aux", "nul"].contains(&s.as_str())
            || (s.len() == 4 && (s.starts_with("com") || s.starts_with("lpt")) && s.as_bytes()[3].is_ascii_digit())
    }

    /// Folder name for one video: lowercase letters, digits and single hyphens.
    pub fn slug(s: &str) -> Option<String> {
        let mut out = String::new();
        for c in s.trim().chars() {
            if c.is_ascii_alphanumeric() {
                out.push(c.to_ascii_lowercase());
            } else if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            if out.len() >= 60 {
                break;
            }
        }
        let out = out.trim_end_matches('-').to_string();
        (!out.is_empty() && !reserved(&out)).then_some(out)
    }

    /// Accepts a file name only if it is already safe; nothing is rewritten.
    pub fn safe_file(name: &str) -> Option<String> {
        let ok = !name.is_empty()
            && name.len() <= 80
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
            && !name.contains("..")
            && !name.starts_with('.')
            && !name.ends_with('.')
            && !reserved(name.split('.').next().unwrap_or(""));
        ok.then(|| name.to_string())
    }

    fn round3(x: f64) -> f64 {
        (x * 1000.0).round() / 1000.0
    }

    /// Subtitle lines from per-character timing: a new cue at each sentence end,
    /// and earlier when a cue would pass CUE_CHARS characters or CUE_SECS seconds.
    pub fn build_cues(chars: &[String], starts: &[f64], ends: &[f64]) -> Vec<Cue> {
        struct Word {
            text: String,
            start: f64,
            end: f64,
            stop: bool,
        }
        let n = chars.len().min(starts.len()).min(ends.len());
        let mut words: Vec<Word> = Vec::new();
        let mut cur: Option<Word> = None;
        for i in 0..n {
            let ch = &chars[i];
            if ch.chars().all(char::is_whitespace) {
                if let Some(w) = cur.take() {
                    words.push(w);
                }
                if ch.contains('\n') {
                    if let Some(last) = words.last_mut() {
                        last.stop = true;
                    }
                }
                continue;
            }
            match cur.as_mut() {
                Some(w) => {
                    w.text.push_str(ch);
                    w.end = w.end.max(ends[i]);
                }
                None => cur = Some(Word { text: ch.clone(), start: starts[i], end: ends[i].max(starts[i]), stop: false }),
            }
        }
        words.extend(cur);
        let mut cues: Vec<Cue> = Vec::new();
        let mut text = String::new();
        let (mut s, mut e) = (0.0f64, 0.0f64);
        let flush = |text: &mut String, s: f64, e: f64, cues: &mut Vec<Cue>| {
            if text.is_empty() {
                return;
            }
            let start = round3(s.max(cues.last().map_or(0.0, |c| c.end)));
            cues.push(Cue { start, end: round3(e.max(start + 0.05)), text: std::mem::take(text) });
        };
        for w in words {
            let closes = w.stop || w.text.trim_end_matches(['"', '\'', ')', ']', '\u{201d}', '\u{2019}']).ends_with(['.', '!', '?', '\u{2026}']);
            if !text.is_empty() && (text.chars().count() + 1 + w.text.chars().count() > CUE_CHARS || w.end - s > CUE_SECS) {
                flush(&mut text, s, e, &mut cues);
            }
            if text.is_empty() {
                s = w.start;
            } else {
                text.push(' ');
            }
            text.push_str(&w.text);
            e = w.end;
            if closes {
                flush(&mut text, s, e, &mut cues);
            }
        }
        flush(&mut text, s, e, &mut cues);
        cues
    }

    fn stamp(t: f64) -> String {
        let ms = (t.max(0.0) * 1000.0).round() as u64;
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
    }

    /// At most two lines, split at the word gap that makes them most equal.
    fn two_lines(text: &str) -> String {
        let words: Vec<&str> = text.split_whitespace().collect();
        let joined = words.join(" ");
        let total = joined.chars().count();
        if total <= LINE_CHARS || words.len() < 2 {
            return joined;
        }
        let mut best = (usize::MAX, 1);
        let mut left = 0;
        for (i, w) in words.iter().enumerate().take(words.len() - 1) {
            left += w.chars().count() + usize::from(i > 0);
            let right = total - left - 1;
            let longest = left.max(right);
            if longest < best.0 {
                best = (longest, i + 1);
            }
        }
        format!("{}\r\n{}", words[..best.1].join(" "), words[best.1..].join(" "))
    }

    /// SubRip text. Empty cues are dropped and the rest are numbered from 1.
    pub fn srt(cues: &[Cue]) -> String {
        let mut out = String::new();
        let mut n = 0;
        for c in cues {
            let body = two_lines(&c.text);
            if body.is_empty() {
                continue;
            }
            n += 1;
            out.push_str(&format!("{n}\r\n{} --> {}\r\n{body}\r\n\r\n", stamp(c.start), stamp(c.end.max(c.start))));
        }
        out
    }

    /// Where pack files go: the video folder with its numbered subfolders, or the old flat slug folder.
    struct Dest {
        slug: String,
        dir: PathBuf,
        video: Option<String>,
    }

    impl Dest {
        fn sub(&self, s: &str) -> PathBuf {
            if self.video.is_some() { self.dir.join(s) } else { self.dir.clone() }
        }
        fn json(&self) -> Value {
            json!({"slug": self.slug, "folder": self.video, "dir": self.dir.display().to_string()})
        }
        fn files(&self) -> (Vec<String>, Vec<String>) {
            if self.video.is_none() {
                let l = listing(&self.dir);
                return (l.clone(), l);
            }
            let mut names = Vec::new();
            let mut paths = Vec::new();
            for s in video::SUBS {
                for f in video::files(&self.dir.join(s)) {
                    paths.push(format!("{s}/{f}"));
                    names.push(f);
                }
            }
            names.sort();
            names.dedup();
            (names, paths)
        }
    }

    fn folder(app: &Path, v: &Value) -> Result<Dest, Fail> {
        let s = slug(v["slug"].as_str().unwrap_or("")).or_else(|| slug(v["title"].as_str().unwrap_or("")));
        if let Some((name, d)) = video::from_req(app, v)? {
            return Ok(Dest { slug: s.unwrap_or_default(), dir: d, video: Some(name) });
        }
        let name = s.ok_or((400, "The folder name is not valid.".to_string()))?;
        let d = root(app).join(&name);
        fs::create_dir_all(&d).map_err(|e| (500, format!("Could not create the edit pack folder: {e}")))?;
        Ok(Dest { slug: name, dir: d, video: None })
    }

    /// Every file now in the folder, sorted by name.
    fn listing(d: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.ends_with(".tmp"))
            .collect();
        names.sort();
        names
    }

    /// Voice over for one act, with the subtitle lines that match it.
    pub fn voice(c: &Config, app: &Path, v: &Value) -> Result<Value, Fail> {
        let text = v["text"].as_str().unwrap_or("").trim();
        if text.is_empty() {
            return Err((400, "This act has no text.".into()));
        }
        if text.chars().count() > 60_000 {
            return Err((400, "This act is too long for one voice over.".into()));
        }
        let Some(index) = v["index"].as_u64().filter(|i| *i < 99) else {
            return Err((400, "The act number is not valid.".into()));
        };
        let dest = folder(app, v)?;
        let d = dest.sub(video::NARR);
        let n = index + 1;
        let prefix = format!("{n:02}-act-{n}");
        // The act name often starts with "Act 1" already, which the prefix repeats.
        let label = file_slug(v["name"].as_str().unwrap_or(""), "");
        let label = label.strip_prefix(&format!("act-{n}")).unwrap_or(&label).trim_matches('-');
        let label: String = label.chars().take(40).collect();
        let label = label.trim_matches('-');
        let (audio, seconds, count, chunks, cue_list, ext, cues_source) = if geminitts::is_active(c) {
            let style = v["style"].as_str().unwrap_or("");
            let (act, ext) = geminitts::speak_act(c, text, style).map_err(|e| (502, e))?;
            (act.audio, act.seconds, act.chars, act.chunks, act.cues, ext, act.cues_source)
        } else if voicestudio::is_active(c) {
            let act = voicestudio::speak_act(c, text).map_err(|e| (502, e))?;
            (act.audio, act.seconds, act.chars, act.chunks, act.cues, "mp3", act.cues_source)
        } else {
            let timed = eleven::speak_timed(c, text).map_err(|e| (502, e))?;
            let cues = build_cues(&timed.chars, &timed.starts, &timed.ends);
            (timed.audio, timed.seconds, timed.count, timed.chunks, cues, "mp3", "exact")
        };
        let file = if label.is_empty() { format!("{prefix}.{ext}") } else { format!("{prefix}-{label}.{ext}") };
        // A renamed act would otherwise leave two files for the same act.
        // In a video folder the replaced act goes to "older takes" instead of being deleted.
        let older = d.join(video::OLDER);
        for old in listing(&d) {
            let is_act_audio = (old.ends_with(".mp3") || old.ends_with(".wav"))
                && (old == format!("{prefix}.mp3") || old == format!("{prefix}.wav") || old.starts_with(&format!("{prefix}-")));
            if is_act_audio {
                if dest.video.is_some() {
                    let _ = fs::create_dir_all(&older);
                    let _ = fs::rename(d.join(&old), video::free_path(&older, &old, |p| p.exists()));
                } else {
                    let _ = fs::remove_file(d.join(old));
                }
            }
        }
        let path = d.join(&file);
        write_atomic(&path, &audio).map_err(|e| (500, format!("Could not save the MP3: {e}")))?;
        let disk_secs = edit::sound_info(&path).map(|(s, _, _)| s).unwrap_or(seconds);
        let cues: Vec<Value> = cue_list
            .into_iter()
            .map(|c| json!({"start": c.start, "end": c.end, "text": c.text}))
            .collect();
        let mut out = dest.json();
        for (k, x) in [("file", json!(file)), ("path", json!(path.display().to_string())), ("seconds", json!(round3(disk_secs))),
            ("chars", json!(count)), ("chunks", json!(chunks)), ("cues", json!(cues)), ("cues_source", json!(cues_source))] {
            out[k] = x;
        }
        Ok(out)
    }

    /// Re-voices a single sentence or paragraph and splices it into an existing act audio file
    /// at [start..end] seconds using FFmpeg, moving the previous take into "older takes".
    pub fn patch_audio(c: &Config, app: &Path, v: &Value) -> Result<Value, Fail> {
        let text = v["text"].as_str().unwrap_or("").trim();
        if text.is_empty() {
            return Err((400, "Enter the sentence or paragraph to re-voice.".into()));
        }
        if text.chars().count() > 6_000 {
            return Err((400, "Patch text is too long; re-voice the act instead.".into()));
        }
        let file = safe_file(v["file"].as_str().unwrap_or(""))
            .filter(|f| f.ends_with(".mp3") || f.ends_with(".wav"))
            .ok_or_else(|| (400, "Invalid act audio file name.".into()))?;
        let start = v["start"].as_f64().filter(|x| x.is_finite() && *x >= 0.0)
            .ok_or_else(|| (400, "Invalid start time.".into()))?;
        let end = v["end"].as_f64().filter(|x| x.is_finite() && *x > start)
            .ok_or_else(|| (400, "End time must be greater than start time.".into()))?;
        let dest = folder(app, v)?;
        let d = dest.sub(video::NARR);
        let orig_path = d.join(&file);
        if !orig_path.is_file() {
            return Err((404, format!("Act audio not found: {file}")));
        }
        let orig_secs = edit::sound_info(&orig_path).map(|(s, _, _)| s).unwrap_or(end);
        let start = start.min(orig_secs);
        let end = end.min(orig_secs);

        // Synthesize ONLY the short replacement text using the active TTS provider.
        let (patch_bytes, patch_secs, chars, patch_ext) = if geminitts::is_active(c) {
            let style = v["style"].as_str().unwrap_or("");
            let (act, ext) = geminitts::speak_act(c, text, style).map_err(|e| (502, e))?;
            (act.audio, act.seconds, act.chars, ext)
        } else if voicestudio::is_active(c) {
            let act = voicestudio::speak_act(c, text).map_err(|e| (502, e))?;
            (act.audio, act.seconds, act.chars, "mp3")
        } else {
            let timed = eleven::speak_timed(c, text).map_err(|e| (502, e))?;
            (timed.audio, timed.seconds, timed.count, "mp3")
        };

        let tmp = std::env::temp_dir().join(format!("terra-patch-{}", now()));
        fs::create_dir_all(&tmp).map_err(|e| (500, format!("Could not create temp dir: {e}")))?;
        let patch_path = tmp.join(format!("patch.{patch_ext}"));
        let out_ext = if file.ends_with(".wav") { "wav" } else { "mp3" };
        let out_path = tmp.join(format!("patched.{out_ext}"));
        fs::write(&patch_path, &patch_bytes).map_err(|e| (500, format!("Could not write patch audio: {e}")))?;

        let has_head = start > 0.05;
        let has_tail = orig_secs - end > 0.05;
        let mut fc = String::new();
        let mut concat_in = String::new();
        let mut nseg = 0usize;
        if has_head {
            fc.push_str(&format!("[0:a]atrim=0:{start:.3},asetpts=PTS-STARTPTS,aresample=44100,aformat=channel_layouts=stereo[s0];"));
            concat_in.push_str("[s0]");
            nseg += 1;
        }
        fc.push_str("[1:a]aresample=44100,aformat=channel_layouts=stereo,asetpts=PTS-STARTPTS[sp];");
        concat_in.push_str("[sp]");
        nseg += 1;
        if has_tail {
            fc.push_str(&format!("[0:a]atrim=start={end:.3},asetpts=PTS-STARTPTS,aresample=44100,aformat=channel_layouts=stereo[s2];"));
            concat_in.push_str("[s2]");
            nseg += 1;
        }
        fc.push_str(&format!("{concat_in}concat=n={nseg}:v=0:a=1[out]"));

        let mut cmd = clip::ffmpeg_cmd(app);
        cmd.arg("-y").arg("-i").arg(&orig_path).arg("-i").arg(&patch_path)
            .args(["-filter_complex", &fc, "-map", "[out]"]);
        if out_ext == "wav" {
            cmd.args(["-c:a", "pcm_s16le", "-ar", "44100"]);
        } else {
            cmd.args(["-c:a", "libmp3lame", "-b:a", "128k", "-ar", "44100"]);
        }
        cmd.arg(&out_path);
        let status = cmd.output().map_err(|e| (500, format!("FFmpeg is required to patch audio: {e}")))?;
        if !status.status.success() {
            let err = String::from_utf8_lossy(&status.stderr);
            let _ = fs::remove_dir_all(&tmp);
            return Err((500, format!("FFmpeg failed to splice audio: {}", err.chars().take(240).collect::<String>())));
        }
        let merged = fs::read(&out_path).map_err(|e| (500, format!("Could not read patched audio: {e}")))?;
        let _ = fs::remove_dir_all(&tmp);

        // Archive previous take in "older takes" before overwriting.
        if dest.video.is_some() {
            let older = d.join(video::OLDER);
            let _ = fs::create_dir_all(&older);
            let _ = fs::copy(&orig_path, video::free_path(&older, &file, |p| p.exists()));
        }
        write_atomic(&orig_path, &merged).map_err(|e| (500, format!("Could not save patched audio: {e}")))?;
        let new_secs = edit::sound_info(&orig_path).map(|(s, _, _)| s).unwrap_or((orig_secs - (end - start) + patch_secs).max(0.1));
        let delta = new_secs - orig_secs;
        Ok(json!({
            "file": file,
            "seconds": round3(new_secs),
            "patch_seconds": round3(patch_secs),
            "delta": round3(delta),
            "chars": chars
        }))
    }

    /// The plan thumbnail (by plan id) or a generated image (by its file name under gen/).
    fn thumb_source(app: &Path, id: &str) -> Option<(PathBuf, &'static str)> {
        if let Some(stem) = thumb_stem(id) {
            return ["jpg", "png", "webp"].into_iter().map(|ext| (app.join("thumbs").join(format!("{stem}.{ext}")), ext)).find(|(p, _)| p.is_file());
        }
        let (stem, ext) = id.rsplit_once('.')?;
        let ext = ["jpg", "png", "webp"].into_iter().find(|e| *e == ext)?;
        let ok = !stem.is_empty() && stem.len() <= 48 && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let p = app.join("gen").join(id);
        (ok && p.is_file()).then_some((p, ext))
    }

    /// Writes the text files, the subtitle file and the thumbnail into the pack folder.
    pub fn finish(app: &Path, v: &Value) -> Result<Value, Fail> {
        let empty = Vec::new();
        let files = v["files"].as_array().unwrap_or(&empty);
        if files.len() > 40 {
            return Err((400, "Too many files for one edit pack.".into()));
        }
        let mut texts: Vec<(String, &str)> = Vec::new();
        for f in files {
            let raw = f["name"].as_str().unwrap_or("");
            let name = safe_file(raw)
                .filter(|n| n.rsplit_once('.').is_some_and(|(_, ext)| TEXT_EXT.contains(&ext.to_ascii_lowercase().as_str())))
                .ok_or_else(|| (400, format!("The file name is not allowed: {}", raw.chars().take(80).collect::<String>())))?;
            texts.push((name, f["text"].as_str().unwrap_or("")));
        }
        let cues: Vec<Cue> = v["cues"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .take(20_000)
            .filter_map(|c| Some(Cue { start: c["start"].as_f64()?, end: c["end"].as_f64()?, text: c["text"].as_str()?.to_string() }))
            .collect();
        let dest = folder(app, v)?;
        let save = |sub: &str, file: &str, data: &[u8]| {
            write_atomic(&dest.sub(sub).join(file), data).map_err(|e| (500, format!("Could not save {file}: {e}")))
        };
        for (file, text) in &texts {
            save(video::sub_for(file).unwrap_or(video::SUBS[0]), file, text.as_bytes())?;
        }
        if !cues.is_empty() {
            save(video::NARR, "subtitle.srt", srt(&cues).as_bytes())?;
        }
        let mut thumbnail = Value::Null;
        if let Some(id) = v["thumb"].as_str().filter(|s| !s.is_empty()) {
            if let Some((src, ext)) = thumb_source(app, id) {
                // The picture keeps its real type; a PNG named .jpg confuses some editors.
                let bytes = fs::read(&src).map_err(|e| (500, format!("Could not read the thumbnail: {e}")))?;
                let td = dest.sub(video::SUBS[5]);
                let file = if dest.video.is_some() {
                    // 06 Thumbnail holds user-uploaded files too, so the pack only adds a picture there, never replaces one.
                    let p = video::save_new(&td, &format!("pack-thumbnail.{ext}"), &bytes)
                        .map_err(|e| (500, format!("Could not save the thumbnail: {}", video::why(&e))))?;
                    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                } else {
                    let file = format!("thumbnail.{ext}");
                    for old in ["jpg", "png", "webp"] {
                        let _ = fs::remove_file(td.join(format!("thumbnail.{old}")));
                    }
                    save(video::SUBS[5], &file, &bytes)?;
                    file
                };
                thumbnail = json!(file);
            }
        }
        let (files, paths) = dest.files();
        let mut out = dest.json();
        out["files"] = json!(files);
        out["paths"] = json!(paths);
        out["thumbnail"] = thumbnail;
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn slugs_and_file_names_cannot_leave_the_folder() {
            assert_eq!(slug("Smilodon populator: the cat!").as_deref(), Some("smilodon-populator-the-cat"));
            assert_eq!(slug("../../Windows/System32").as_deref(), Some("windows-system32"));
            assert_eq!(slug("..\\..\\x").as_deref(), Some("x"));
            assert_eq!(slug("  --  "), None);
            assert_eq!(slug(".."), None);
            assert_eq!(slug("CON"), None);
            assert_eq!(slug("com1"), None);
            assert!(slug(&"a".repeat(300)).unwrap().len() <= 60);
            assert!(slug("é/ü").is_none());
            for good in ["script.txt", "flow-prompts.txt", "01-act-1.mp3", "SEO.md"] {
                assert_eq!(safe_file(good).as_deref(), Some(good));
            }
            for bad in ["", ".", "..", "../x.txt", "a/b.txt", "a\\b.txt", "a..txt", ".hidden", "x.txt.", "a b.txt", "c:x.txt",
                "nul.txt", "COM1.txt", "é.txt", "x.txt\0", "x\n.txt"] {
                assert_eq!(safe_file(bad), None, "{bad:?}");
            }
            assert_eq!(safe_file(&format!("{}.txt", "a".repeat(90))), None);
        }

        fn timing(text: &str, per_char: f64) -> (Vec<String>, Vec<f64>, Vec<f64>) {
            let chars: Vec<String> = text.chars().map(String::from).collect();
            let starts: Vec<f64> = (0..chars.len()).map(|i| i as f64 * per_char).collect();
            let ends: Vec<f64> = starts.iter().map(|s| s + per_char).collect();
            (chars, starts, ends)
        }

        #[test]
        fn cues_break_at_sentences_and_stay_short() {
            let text = "The cat waited. It was patient! Was it hungry? Yes.";
            let (c, s, e) = timing(text, 0.05);
            let cues = build_cues(&c, &s, &e);
            let lines: Vec<&str> = cues.iter().map(|c| c.text.as_str()).collect();
            assert_eq!(lines, ["The cat waited.", "It was patient!", "Was it hungry?", "Yes."]);
            assert_eq!(cues[0].start, 0.0);
            assert_eq!(cues[0].end, 0.75);
            assert_eq!(cues[1].start, 0.8);

            let long = "word ".repeat(100) + "end.";
            let (c, s, e) = timing(&long, 0.01);
            let cues = build_cues(&c, &s, &e);
            assert!(cues.len() > 5);
            assert!(cues.iter().all(|c| c.text.chars().count() <= CUE_CHARS));
            assert_eq!(cues.iter().map(|c| c.text.split(' ').count()).sum::<usize>(), 101);
            assert!(cues.windows(2).all(|w| w[0].end <= w[1].start && w[0].start < w[0].end));

            // Slow speech: the seven second limit cuts before the character limit does.
            let (c, s, e) = timing("one two three four five six seven eight nine ten", 0.5);
            let cues = build_cues(&c, &s, &e);
            assert!(cues.len() >= 3);
            assert!(cues.iter().all(|c| c.end - c.start <= CUE_SECS + 0.001));

            // A line break ends a cue even without punctuation; quotes after a full stop still end it.
            let (c, s, e) = timing("Title line\nHe said \"run.\" They ran", 0.05);
            let lines: Vec<String> = build_cues(&c, &s, &e).into_iter().map(|c| c.text).collect();
            assert_eq!(lines, ["Title line", "He said \"run.\"", "They ran"]);
            assert!(build_cues(&[], &[], &[]).is_empty());
        }

        #[test]
        fn srt_is_numbered_timed_and_wrapped() {
            assert_eq!(stamp(0.0), "00:00:00,000");
            assert_eq!(stamp(3723.4567), "01:02:03,457");
            assert_eq!(stamp(59.9996), "00:01:00,000");
            let cues = vec![
                Cue { start: 0.0, end: 1.5, text: "Short line.".into() },
                Cue { start: 1.5, end: 1.6, text: "   ".into() },
                Cue { start: 2.0, end: 8.25, text: "This cue is long enough that it has to be split into two balanced lines here.".into() },
            ];
            let out = srt(&cues);
            assert!(out.starts_with("1\r\n00:00:00,000 --> 00:00:01,500\r\nShort line.\r\n\r\n2\r\n00:00:02,000 --> 00:00:08,250\r\n"));
            let block: Vec<&str> = out.split("\r\n\r\n").nth(1).unwrap().split("\r\n").collect();
            assert_eq!(block.len(), 4);
            assert!(block[2].chars().count() <= LINE_CHARS && block[3].chars().count() <= LINE_CHARS);
            assert_eq!(format!("{} {}", block[2], block[3]), cues[2].text);
            assert_eq!(two_lines("a  b\nc"), "a b c");
            assert_eq!(srt(&[]), "");
        }
    }
}

// One folder per video: Downloads\Terra Studio\<date title>\ with numbered subfolders.
// Files are only ever moved or copied here, never deleted.

mod video {
    use super::*;
    use std::collections::{HashMap, HashSet};

    pub const SUBS: [&str; 8] = ["01 Script", "02 Narration", "03 Images", "04 Video clips", "05 Infographics", "06 Thumbnail", "07 Upload", "08 Premiere"];
    pub const NARR: &str = "02 Narration";
    pub const OLDER: &str = "older takes";
    const MAX: usize = 80;
    const ILLEGAL: &str = "<>:\"/\\|?*";
    /// Moving takes and migrating run one at a time.
    pub static LOCK: Mutex<()> = Mutex::new(());

    type Fail = (u16, String);

    /// A Windows-safe folder name. Idempotent, so a name is valid exactly when sanitize leaves it unchanged.
    pub fn sanitize(raw: &str) -> String {
        let clean: String = raw.chars().map(|c| if c.is_control() || ILLEGAL.contains(c) { ' ' } else { c }).collect();
        let mut out: String = clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX).collect();
        out = out.trim_end_matches(['.', ' ']).to_string();
        if out.is_empty() {
            out = "Untitled video".into();
        }
        if pack::reserved(out.split('.').next().unwrap_or("").trim_end()) {
            if out.chars().count() >= MAX {
                out = out.chars().take(MAX - 1).collect::<String>().trim_end_matches(['.', ' ']).to_string();
            }
            out = format!("_{out}");
        }
        out
    }

    pub fn valid_name(name: &str) -> bool {
        !name.is_empty() && name.len() <= 4 * MAX && sanitize(name) == name
    }

    /// "<YYYY-MM-DD> <title>"; a missing or malformed date is left out.
    pub fn folder_name(date: &str, title: &str) -> String {
        let d = date.trim();
        let ok = d.len() == 10 && d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
        let t = sanitize(title);
        if ok { sanitize(&format!("{d} {t}")) } else { t }
    }

    /// The base name, or "<base> (2)", "(3)"... when a folder with that name already exists.
    pub fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
        if !taken(base) {
            return base.to_string();
        }
        (2..)
            .map(|n| {
                let tail = format!(" ({n})");
                let head: String = base.chars().take(MAX - tail.chars().count()).collect();
                sanitize(&format!("{}{tail}", head.trim_end()))
            })
            .find(|c| !taken(c))
            .unwrap()
    }

    /// A file name that is safe to join to a folder: one plain component, no stream or device names.
    pub fn valid_file(name: &str) -> bool {
        !name.is_empty()
            && name.chars().count() <= 160
            && !name.chars().any(|c| c.is_control() || ILLEGAL.contains(c))
            && !name.starts_with(['.', ' '])
            && !name.ends_with(['.', ' '])
            && !name.contains("..")
            && !pack::reserved(name.split('.').next().unwrap_or("").trim_end())
    }

    /// dir/file, or dir/"stem (2).ext", "(3)"... when the name is taken. Never overwrites.
    pub fn free_path(dir: &Path, file: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
        let first = dir.join(file);
        if !taken(&first) {
            return first;
        }
        let (stem, ext) = match file.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
            _ => (file, String::new()),
        };
        (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !taken(p)).unwrap()
    }

    /// Writes bytes as file, or "file (2)", "(3)"...; a file that already holds the same bytes is reused. Never overwrites.
    pub fn save_new(dir: &Path, file: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
        let same = |p: &Path| fs::metadata(p).is_ok_and(|m| m.len() == bytes.len() as u64) && fs::read(p).is_ok_and(|b| b == bytes);
        let p = free_path(dir, file, |p| p.exists() && !same(p));
        if !p.exists() {
            write_atomic(&p, bytes)?;
        }
        Ok(p)
    }

    /// Windows words its own error text in the system language, so the reason is said in English here.
    pub fn why(e: &std::io::Error) -> String {
        use std::io::ErrorKind as K;
        let what = match e.kind() {
            K::PermissionDenied => "Windows denied access. The file may be open in another program, or the folder is protected",
            K::NotFound => "the file or folder was not found",
            K::AlreadyExists => "a file with that name already exists",
            K::StorageFull => "the drive is full",
            K::ReadOnlyFilesystem => "the drive is read-only",
            K::InvalidFilename => "Windows does not accept this file name",
            _ => "Windows reported an error",
        };
        match e.raw_os_error() {
            Some(c) => format!("{what} (error {c})."),
            None => format!("{what}."),
        }
    }

    /// Which numbered subfolder a file belongs in; None leaves it in the video folder itself.
    pub fn sub_for(file: &str) -> Option<&'static str> {
        let f = file.to_lowercase();
        let ext = f.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        let has = |w: &str| f.contains(w);
        Some(match ext {
            "mp3" | "wav" | "m4a" | "srt" | "vtt" => SUBS[1],
            "mp4" | "mov" | "webm" | "mkv" => SUBS[3],
            "prproj" => SUBS[7],
            "jpg" | "jpeg" | "png" | "webp" if has("thumb") => SUBS[5],
            "jpg" | "jpeg" | "png" | "webp" => SUBS[2],
            _ if has("infographic") => SUBS[4],
            _ if has("flow") || has("prompt") => SUBS[2],
            _ if has("title") || has("description") || has("seo") || has("tags") || has("upload") => SUBS[6],
            "txt" | "md" | "json" | "csv" | "doc" | "docx" | "rtf" => SUBS[0],
            _ => return None,
        })
    }

    pub fn is_act(file: &str) -> bool {
        let b = file.as_bytes();
        b.len() > 7 && b[0].is_ascii_digit() && b[1].is_ascii_digit() && file[2..].starts_with("-act-")
    }

    /// A full voice over take: any MP3 in 02 Narration that is not one act of the edit pack.
    pub fn is_take(file: &str) -> bool {
        file.to_ascii_lowercase().ends_with(".mp3") && !is_act(file)
    }

    /// Unix time in names like "slug-1731480000.mp3" or "voice-over-1731480000 (2).mp3".
    pub fn stamp_of(file: &str) -> Option<u64> {
        let stem = file.strip_suffix(".mp3")?;
        let stem = match stem.rsplit_once(" (") {
            Some((s, n)) if n.strip_suffix(')').is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) => s,
            _ => stem,
        };
        let (_, digits) = stem.rsplit_once('-')?;
        ((9..=11).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok()).flatten()
    }

    /// A voice over that ElevenLabs saved loose in Downloads for this title: exactly "<slug>-<timestamp>.mp3".
    pub fn take_for(slug: &str, file: &str) -> Option<u64> {
        if slug.is_empty() {
            return None;
        }
        let digits = file.strip_prefix(slug)?.strip_prefix('-')?.strip_suffix(".mp3")?;
        ((9..=11).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok()).flatten()
    }

    pub fn enc(s: &str) -> String {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect()
    }

    pub fn audio_url(name: &str, file: &str) -> String {
        format!("/api/audio/{}/{}", enc(name), enc(file))
    }

    /// Regular files in a folder, sorted by name, without temp files and Windows/Mac clutter.
    pub fn files(d: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| {
                let l = n.to_ascii_lowercase();
                !l.ends_with(".tmp") && !["desktop.ini", "thumbs.db", ".ds_store"].contains(&l.as_str())
            })
            .collect();
        names.sort();
        names
    }

    pub fn dir(app: &Path, name: &str) -> Result<PathBuf, Fail> {
        if !valid_name(name) {
            return Err((400, "The video folder name is not valid.".into()));
        }
        Ok(pack::root(app).join(name))
    }

    pub fn ensure(app: &Path, name: &str) -> Result<PathBuf, Fail> {
        let d = dir(app, name)?;
        create(&d)?;
        Ok(d)
    }

    fn create(d: &Path) -> Result<(), Fail> {
        for s in SUBS {
            fs::create_dir_all(d.join(s)).map_err(|e| (500, format!("Could not create the video folder: {}", why(&e))))?;
        }
        fs::create_dir_all(d.join(NARR).join(OLDER)).map_err(|e| (500, format!("Could not create the video folder: {}", why(&e))))
    }

    /// The "folder" field of a writer's request: Ok(None) when absent, an error when present but not valid.
    pub fn from_req(app: &Path, v: &Value) -> Result<Option<(String, PathBuf)>, Fail> {
        match v.get("folder") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(n)) if n.is_empty() => Ok(None),
            Some(Value::String(n)) => ensure(app, n).map(|d| Some((n.clone(), d))),
            Some(_) => Err((400, "The video folder name is not valid.".into())),
        }
    }

    pub fn summary(d: &Path, name: &str) -> Value {
        let mut total = 0;
        let folders: Vec<Value> = SUBS
            .iter()
            .map(|s| {
                let list = files(&d.join(s));
                total += list.len();
                let mut o = json!({"name": s, "files": list.len(), "list": list.iter().take(5).collect::<Vec<_>>()});
                if *s == NARR {
                    let older = files(&d.join(NARR).join(OLDER)).len();
                    total += older;
                    o["older"] = json!(older);
                }
                o
            })
            .collect();
        json!({"name": name, "dir": d.display().to_string(), "exists": d.is_dir(), "total": total,
            "root_files": files(d).len(), "folders": folders})
    }

    pub fn image_type(file: &str) -> Option<&'static str> {
        match file.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Some("image/jpeg"),
            "png" => Some("image/png"),
            "webp" => Some("image/webp"),
            _ => None,
        }
    }

    /// The images in one 06 Thumbnail folder, newest first. A missing folder is an empty list.
    pub fn thumbs(d: &Path, name: &str) -> Value {
        let mut list: Vec<(u64, String)> = files(d).into_iter().filter(|f| image_type(f).is_some()).map(|f| (mtime(&d.join(&f)), f)).collect();
        list.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        let files: Vec<Value> = list
            .iter()
            .map(|(at, f)| json!({"file": f, "at": at, "url": format!("/api/vthumb/{}/{}", enc(name), enc(f))}))
            .collect();
        json!({"name": name, "files": files})
    }

    fn mtime(p: &Path) -> u64 {
        fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
    }

    fn seconds(p: &Path) -> Option<f64> {
        crate::edit::sound_info(p).map(|(s, _, _)| (s * 10.0).round() / 10.0)
    }

    /// Every take for a video, newest first. Only the newest take in 02 Narration counts as in use.
    pub fn takes(d: &Path, name: &str) -> Value {
        let narr = d.join(NARR);
        let mut list: Vec<(u64, Value)> = Vec::new();
        for (sub, here) in [(narr.clone(), true), (narr.join(OLDER), false)] {
            for f in files(&sub).into_iter().filter(|f| is_take(f)) {
                let p = sub.join(&f);
                let m = mtime(&p);
                let at = stamp_of(&f).unwrap_or(m);
                list.push((at, json!({"file": f, "in_use": here, "where": if here { "current" } else { "older" },
                    "size": fs::metadata(&p).map_or(0, |x| x.len()), "mtime": m, "at": at, "seconds": seconds(&p),
                    "url": audio_url(name, &f)})));
            }
        }
        list.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1["in_use"].as_bool().cmp(&a.1["in_use"].as_bool())));
        let mut inuse = Value::Null;
        for (_, t) in list.iter_mut() {
            if t["in_use"] == true {
                if inuse.is_null() { inuse = t["file"].clone() } else { t["in_use"] = json!(false) }
            }
        }
        json!({"folder": name, "dir": d.display().to_string(), "inuse": inuse, "count": list.len(),
            "takes": list.into_iter().map(|(_, t)| t).collect::<Vec<_>>()})
    }

    /// Moves every take except `keep` from 02 Narration into "older takes". Returns (moved, errors).
    fn retire(narr: &Path, keep: Option<&str>) -> (Vec<String>, Vec<String>) {
        let older = narr.join(OLDER);
        let _ = fs::create_dir_all(&older);
        let (mut moved, mut errors) = (Vec::new(), Vec::new());
        for f in files(narr).into_iter().filter(|f| is_take(f) && Some(f.as_str()) != keep) {
            let to = free_path(&older, &f, |p| p.exists());
            match fs::rename(narr.join(&f), &to) {
                Ok(()) => moved.push(to.file_name().and_then(|n| n.to_str()).unwrap_or(&f).to_string()),
                Err(e) => errors.push(format!("{f}: {}", why(&e))),
            }
        }
        (moved, errors)
    }

    /// Saves a new take as the one in use; the previous one moves to "older takes".
    pub fn save_take(d: &Path, name: &str, s: &eleven::Spoken) -> Result<Value, Fail> {
        let narr = d.join(NARR);
        let at = now();
        let path = free_path(&narr, &format!("voice-over-{at}.mp3"), |p| p.exists());
        let file = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        write_atomic(&path, &s.audio).map_err(|e| (500, format!("Could not save the MP3: {}", why(&e))))?;
        let (older, _) = retire(&narr, Some(&file));
        Ok(json!({"file": file, "path": path.display().to_string(), "folder": name, "dir": d.display().to_string(),
            "url": audio_url(name, &file), "chars": s.chars, "chunks": s.chunks, "bytes": s.audio.len(),
            "seconds": eleven::mp3_seconds(&s.audio), "at": at, "older": older}))
    }

    /// Makes one existing take the one in use. Nothing is deleted.
    pub fn use_take(d: &Path, file: &str) -> Result<(), Fail> {
        if !valid_file(file) || !is_take(file) {
            return Err((400, "This voice over take is not valid.".into()));
        }
        let narr = d.join(NARR);
        let older = narr.join(OLDER);
        let src = [narr.join(file), older.join(file)].into_iter().find(|p| p.is_file())
            .ok_or((404, "This voice over take was not found. It may have been moved or renamed in Explorer.".to_string()))?;
        let (_, errors) = retire(&narr, (src.parent() == Some(narr.as_path())).then_some(file));
        if !errors.is_empty() {
            return Err((500, format!("Could not move the other takes into \"older takes\": {}", errors.join("; "))));
        }
        if src.parent() == Some(older.as_path()) {
            fs::rename(&src, free_path(&narr, file, |p| p.exists())).map_err(|e| (500, format!("Could not move the take: {}", why(&e))))?;
        }
        Ok(())
    }

    pub struct Move {
        pub from: PathBuf,
        pub to: PathBuf,
        pub video: String,
        pub kind: &'static str,
    }

    impl Move {
        pub fn json(&self, root: &Path) -> Value {
            let vd = root.join(&self.video);
            let sub = self.to.parent().and_then(|p| p.strip_prefix(&vd).ok()).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let file = self.to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut o = json!({"from": self.from.display().to_string(), "to": self.to.display().to_string(), "video": self.video,
                "kind": self.kind, "sub": sub, "file": file,
                "name": self.from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()});
            if self.kind == "voice" {
                o["in_use"] = json!(sub == NARR);
                o["url"] = json!(audio_url(&self.video, &file));
            }
            o
        }
    }

    fn strings(v: &Value) -> Vec<String> {
        match v {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            _ => vec![],
        }
    }

    /// Proposed moves of older files into video folders. `root` is Downloads\Terra Studio, `downloads` is Downloads.
    pub fn plan(root: &Path, downloads: &Path, videos: &[Value]) -> (Vec<Move>, Vec<Value>) {
        let mut moves: Vec<Move> = Vec::new();
        let mut errors: Vec<Value> = Vec::new();
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        let mut planned: HashSet<String> = HashSet::new();
        let names: HashSet<&str> = videos.iter().filter_map(|v| v["name"].as_str()).collect();
        let loose = files(downloads);
        struct Acc<'a> {
            moves: &'a mut Vec<Move>,
            planned: &'a mut HashSet<String>,
            claimed: &'a mut HashSet<PathBuf>,
        }
        fn add(acc: &mut Acc, from: PathBuf, dest: PathBuf, video: &str, kind: &'static str) {
            let key = |p: &Path| p.to_string_lossy().to_lowercase();
            let file = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let to = free_path(&dest, &file, |p| p.exists() || acc.planned.contains(&key(p)));
            acc.planned.insert(key(&to));
            acc.claimed.insert(from.clone());
            acc.moves.push(Move { from, to, video: video.to_string(), kind });
        }
        // Titles that share their first words give identical file names, and two videos can send the same pack slug.
        // Such a file or folder could belong to either video, so it stays where it is and is reported.
        let mut owners: HashMap<String, HashSet<&str>> = HashMap::new();
        for v in videos {
            let name = v["name"].as_str().unwrap_or("");
            if valid_name(name) {
                let (slugs, voice, thumbs) = matches(v, &loose);
                for k in slugs.into_iter().map(|s| format!("/{s}")).chain(voice.into_iter().map(|(_, f)| f)).chain(thumbs) {
                    owners.entry(k).or_default().insert(name);
                }
            }
        }
        let shared = |k: &str| owners.get(k).is_some_and(|o| o.len() > 1);
        let mut told: HashSet<String> = HashSet::new();
        for (k, o) in &owners {
            if o.len() > 1 && told.insert(k.clone()) {
                let mut vs: Vec<&str> = o.iter().copied().collect();
                vs.sort();
                let what = match k.strip_prefix('/') {
                    Some(s) => format!("The old edit pack folder \"{s}\""),
                    None => format!("\"{k}\""),
                };
                errors.push(json!({"file": k.trim_start_matches('/'), "videos": vs,
                    "error": format!("{what} matches more than one video ({}), so it was left where it is. Move it by hand.", vs.join(", "))}));
            }
        }
        errors.sort_by(|a, b| a["file"].as_str().cmp(&b["file"].as_str()));
        for v in videos {
            let name = v["name"].as_str().unwrap_or("");
            if !valid_name(name) {
                errors.push(json!({"video": name, "id": v["id"], "error": "The video folder name is not valid."}));
                continue;
            }
            let vd = root.join(name);
            let (slugs, found, thumbs) = matches(v, &loose);
            // Old flat edit pack folder, by its slug. A slug that is another video's folder is left alone.
            for s in slugs {
                let src = root.join(&s);
                if (s != name && names.contains(s.as_str())) || !src.is_dir() || shared(&format!("/{s}")) {
                    continue;
                }
                for f in files(&src) {
                    let from = src.join(&f);
                    if claimed.contains(&from) {
                        continue;
                    }
                    let dest = sub_for(&f).map_or(vd.clone(), |x| vd.join(x));
                    add(&mut Acc { moves: &mut moves, planned: &mut planned, claimed: &mut claimed }, from, dest, name, "pack");
                }
            }
            // Voice overs ElevenLabs saved loose in Downloads: the newest becomes the take in use.
            let narr = vd.join(NARR);
            let mut has_take = files(&narr).iter().any(|f| is_take(f));
            let found: Vec<String> = found.into_iter().map(|(_, f)| f).filter(|f| !shared(f) && !claimed.contains(&downloads.join(f))).collect();
            for f in found {
                let dest = if has_take { narr.join(OLDER) } else { narr.clone() };
                has_take = true;
                add(&mut Acc { moves: &mut moves, planned: &mut planned, claimed: &mut claimed }, downloads.join(&f), dest, name, "voice");
            }
            for f in thumbs {
                let from = downloads.join(&f);
                if !shared(&f) && !claimed.contains(&from) {
                    add(&mut Acc { moves: &mut moves, planned: &mut planned, claimed: &mut claimed }, from, vd.join(SUBS[5]), name, "thumb");
                }
            }
        }
        (moves, errors)
    }

    /// What one video could claim: its pack slugs, loose voice overs (with their time, newest first) and loose thumbnails.
    fn matches(v: &Value, loose: &[String]) -> (Vec<String>, Vec<(u64, String)>, Vec<String>) {
        let mut slugs: Vec<String> = strings(&v["slug"]).into_iter().chain(strings(&v["slugs"])).filter_map(|s| pack::slug(&s)).collect();
        slugs.sort();
        slugs.dedup();
        let titles: Vec<String> = strings(&v["title"]).into_iter().chain(strings(&v["titles"])).filter(|t| !t.trim().is_empty()).collect();
        let tslugs: HashSet<String> = titles.iter().map(|t| eleven::title_slug(t)).filter(|s| !s.is_empty()).collect();
        let mut voice: Vec<(u64, String)> =
            loose.iter().filter_map(|f| tslugs.iter().find_map(|s| take_for(s, f)).map(|t| (t, f.clone()))).collect();
        voice.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        // Thumbnails saved to Downloads by "Pick this": "<title> thumbnail <n>.jpg" as a slug.
        let mut thumbs: Vec<String> = titles
            .iter()
            .flat_map(|t| (1..=3).map(move |n| format!("{}.jpg", file_slug(&format!("{t} thumbnail {n}"), "thumbnail"))))
            .filter(|f| loose.contains(f))
            .collect();
        thumbs.sort();
        thumbs.dedup();
        (slugs, voice, thumbs)
    }

    /// Carries out a plan: rename, or copy and keep the original when rename fails (another drive).
    pub fn run(root: &Path, moves: &[Move]) -> Value {
        let (mut moved, mut copied, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        let mut made: HashSet<String> = HashSet::new();
        for m in moves {
            if made.insert(m.video.clone()) {
                if let Err((_, e)) = create(&root.join(&m.video)) {
                    failed.push(json!({"from": m.from.display().to_string(), "video": m.video, "error": e}));
                    continue;
                }
            }
            if !m.from.is_file() {
                failed.push(json!({"from": m.from.display().to_string(), "video": m.video, "error": "The file is no longer there."}));
                continue;
            }
            let parent = m.to.parent().unwrap_or(root);
            let _ = fs::create_dir_all(parent);
            let file = m.to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let to = free_path(parent, &file, |p| p.exists());
            let done = Move { from: m.from.clone(), to: to.clone(), video: m.video.clone(), kind: m.kind };
            match fs::rename(&m.from, &to) {
                Ok(()) => moved.push(done.json(root)),
                Err(_) => match fs::copy(&m.from, &to) {
                    Ok(_) => copied.push(done.json(root)),
                    Err(e) => failed.push(json!({"from": m.from.display().to_string(), "video": m.video,
                        "error": format!("Could not move or copy this file: {}", why(&e))})),
                },
            }
        }
        json!({"dry": false, "moved": moved, "copied": copied, "failed": failed})
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn temp(tag: &str) -> PathBuf {
            let d = std::env::temp_dir().join(format!("terra-test-{tag}-{}-{}", std::process::id(), now()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            d
        }

        #[test]
        fn sanitizer_makes_windows_safe_names() {
            assert_eq!(sanitize("Smilodon: the <cat>?"), "Smilodon the cat");
            assert_eq!(sanitize("a/b\\c|d*e\"f"), "a b c d e f");
            assert_eq!(sanitize("  many   spaces\t\nand\u{0007}bell  "), "many spaces and bell");
            assert_eq!(sanitize("ends with dots..."), "ends with dots");
            assert_eq!(sanitize("dots . . ."), "dots");
            for empty in ["", "   ", ".", "..", "...", "???", "\u{0000}"] {
                assert_eq!(sanitize(empty), "Untitled video", "{empty:?}");
            }
            for r in ["CON", "con", "Nul", "aux.txt", "COM1", "lpt9", "PRN.", "con "] {
                let s = sanitize(r);
                assert!(s.starts_with('_'), "{r:?} -> {s:?}");
                assert!(valid_name(&s));
            }
            assert_eq!(sanitize("Conan the cave bear"), "Conan the cave bear");
            assert_eq!(sanitize("2026-11-20 CON"), "2026-11-20 CON");
            let long = sanitize(&"Megatherium ".repeat(20));
            assert!(long.chars().count() <= 80 && !long.ends_with(' '));
            let reserved_long = sanitize(&format!("CON.{}", "x".repeat(100)));
            assert!(reserved_long.chars().count() <= 80 && reserved_long.starts_with("_CON."));
            assert_eq!(sanitize("Mammut – Ära der Riesen 🦣"), "Mammut – Ära der Riesen 🦣");
            let uni = sanitize(&"é".repeat(200));
            assert_eq!(uni.chars().count(), 80);
            for s in ["Smilodon: the <cat>?", "CON", "CON.xx.", &"Megatherium ".repeat(20), &format!("CON.{}", "x".repeat(100)), "..", "a\u{3000}b"] {
                let once = sanitize(s);
                assert_eq!(sanitize(&once), once, "not idempotent for {s:?}");
            }
            assert_eq!(folder_name("2026-11-20", "Smilodon: The Cat"), "2026-11-20 Smilodon The Cat");
            assert_eq!(folder_name("", "Smilodon"), "Smilodon");
            assert_eq!(folder_name("20/11/2026", "Smilodon"), "Smilodon");
            assert_eq!(folder_name("2026-11-20", ""), "2026-11-20 Untitled video");
            assert!(folder_name("2026-11-20", &"word ".repeat(40)).chars().count() <= 80);
        }

        #[test]
        fn names_with_traversal_or_separators_are_rejected() {
            for bad in ["", ".", "..", "../x", "..\\x", "a/b", "a\\b", "C:", "C:\\Windows", "x:y", " lead", "trail ", "trail.", "CON",
                "nul", "a\u{0000}b", "a\nb", "two  spaces", "%2e%2e/x"] {
                assert!(!valid_name(bad), "{bad:?}");
            }
            for good in ["2026-11-20 Smilodon the cat", "Untitled video", "_CON", "Ära 🦣", "x (2)"] {
                assert!(valid_name(good), "{good:?}");
            }
            for bad in ["", ".", "..", "../a.mp3", "a/b.mp3", "a\\b.mp3", "x.mp3:evil", "c:a.mp3", ".hidden.mp3", "a..mp3", "nul.mp3",
                "COM1.mp3", "a\u{0000}.mp3", "a.mp3 ", "a.mp3."] {
                assert!(!valid_file(bad), "{bad:?}");
            }
            for good in ["voice-over-1731480000.mp3", "voice-over-1731480000 (2).mp3", "01-act-1-the-hunt.mp3", "Mammut äre.mp3"] {
                assert!(valid_file(good), "{good:?}");
            }
            // Only invalid names here, so nothing is created on disk.
            let app = Path::new("/nonexistent-terra-app");
            assert!(dir(app, "../../etc").is_err());
            assert!(dir(app, "..").is_err());
            assert!(from_req(app, &json!({"folder": "../x"})).is_err());
            assert!(from_req(app, &json!({"folder": 5})).is_err());
            assert!(matches!(from_req(app, &json!({"slug": "x"})), Ok(None)));
            assert!(matches!(from_req(app, &json!({"folder": ""})), Ok(None)));
        }

        #[test]
        fn clashes_get_a_number_and_nothing_is_overwritten() {
            let d = Path::new("/v");
            let taken: HashSet<PathBuf> = ["/v/a.mp3", "/v/a (2).mp3", "/v/README", "/v/.env"].iter().map(PathBuf::from).collect();
            let t = |p: &Path| taken.contains(p);
            assert_eq!(free_path(d, "b.mp3", t), PathBuf::from("/v/b.mp3"));
            assert_eq!(free_path(d, "a.mp3", t), PathBuf::from("/v/a (3).mp3"));
            assert_eq!(free_path(d, "README", t), PathBuf::from("/v/README (2)"));
            assert_eq!(free_path(d, ".env", t), PathBuf::from("/v/.env (2)"));
            assert_eq!(free_path(d, "x.tar.gz", |p| p == Path::new("/v/x.tar.gz")), PathBuf::from("/v/x.tar (2).gz"));
            assert_eq!(unique_name("2026-11-20 Smilodon", |n| n == "2026-11-20 Smilodon"), "2026-11-20 Smilodon (2)");
            assert_eq!(unique_name("x", |n| n == "x" || n == "x (2)"), "x (3)");
            let long = sanitize(&"y".repeat(100));
            let u = unique_name(&long, |n| n == long);
            assert!(u.ends_with(" (2)") && u.chars().count() <= 80 && valid_name(&u));
            assert_eq!(stamp_of("voice-over-1731480000.mp3"), Some(1731480000));
            assert_eq!(stamp_of("voice-over-1731480000 (2).mp3"), Some(1731480000));
            assert_eq!(stamp_of("smilodon-the-cat-1731480000.mp3"), Some(1731480000));
            assert_eq!(stamp_of("my narration.mp3"), None);
        }

        #[test]
        fn saving_never_replaces_an_existing_file() {
            let d = temp("save");
            fs::write(d.join("thumbnail.png"), "his own").unwrap();
            let p1 = save_new(&d, "pack-thumbnail.jpg", b"one").unwrap();
            assert_eq!(p1, d.join("pack-thumbnail.jpg"));
            assert_eq!(save_new(&d, "pack-thumbnail.jpg", b"one").unwrap(), p1);
            let p2 = save_new(&d, "pack-thumbnail.jpg", b"two").unwrap();
            assert_eq!(p2, d.join("pack-thumbnail (2).jpg"));
            assert_eq!(save_new(&d, "pack-thumbnail.jpg", b"two").unwrap(), p2);
            assert_eq!(fs::read(&p1).unwrap(), b"one");
            assert_eq!(fs::read_to_string(d.join("thumbnail.png")).unwrap(), "his own");
            let e = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
            assert!(why(&e).starts_with("Windows denied access"));
            assert!(why(&std::io::Error::from_raw_os_error(2)).is_ascii());
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn files_that_match_two_videos_stay_where_they_are() {
            let base = temp("ambiguous");
            let (dl, root) = (base.join("Downloads"), base.join("Downloads").join("Terra Studio"));
            fs::create_dir_all(root.join("smilodon")).unwrap();
            fs::write(root.join("smilodon").join("01-act-1.mp3"), "a").unwrap();
            let shared = "what-happened-when-the-asteroid-hit-the-earth";
            for f in [format!("{shared}-1731000000.mp3"), format!("{shared}-1731480000.mp3"), "mammut-1731480000.mp3".into()] {
                fs::write(dl.join(f), "x").unwrap();
            }
            let (a, b, c) = ("2026-11-20 Day 1", "2026-11-27 Day 2", "2026-12-04 Mammut");
            let videos = vec![
                json!({"name": a, "title": "What Happened When the Asteroid Hit the Earth? Day 1", "slug": "smilodon"}),
                json!({"name": b, "title": "What Happened When the Asteroid Hit the Earth? Day 2", "slug": ["smilodon"]}),
                json!({"name": c, "title": "Mammut"}),
            ];
            let (moves, errors) = plan(&root, &dl, &videos);
            assert_eq!(moves.len(), 1, "only the Mammut take is certain");
            assert_eq!(moves[0].video, c);
            assert_eq!(errors.len(), 3, "{errors:?}");
            assert!(errors.iter().all(|e| e["videos"] == json!([a, b])));
            let _ = fs::remove_dir_all(&base);
        }

        #[test]
        fn files_go_to_the_right_subfolder() {
            assert_eq!(sub_for("00-script.txt"), Some("01 Script"));
            assert_eq!(sub_for("outline.txt"), Some("01 Script"));
            assert_eq!(sub_for("script-check.txt"), Some("01 Script"));
            assert_eq!(sub_for("01-act-1-the-hunt.mp3"), Some("02 Narration"));
            assert_eq!(sub_for("subtitle.srt"), Some("02 Narration"));
            assert_eq!(sub_for("flow-prompts.txt"), Some("03 Images"));
            assert_eq!(sub_for("clip-1-2.mp4"), Some("04 Video clips"));
            assert_eq!(sub_for("infographics.txt"), Some("05 Infographics"));
            assert_eq!(sub_for("thumbnail.png"), Some("06 Thumbnail"));
            assert_eq!(sub_for("title-and-description.txt"), Some("07 Upload"));
            assert_eq!(sub_for("Edit.prproj"), Some("08 Premiere"));
            assert_eq!(sub_for("notes.bin"), None);
            assert!(is_act("01-act-1-the-hunt.mp3") && is_act("12-act-12.mp3"));
            assert!(!is_act("voice-over-1731480000.mp3") && !is_act("1-act-1.mp3"));
            assert!(is_take("voice-over-1731480000.mp3") && is_take("old.MP3") && !is_take("01-act-1.mp3") && !is_take("subtitle.srt"));
        }

        #[test]
        fn migration_matches_only_the_full_slug_with_a_timestamp() {
            assert_eq!(take_for("smilodon", "smilodon-1731480000.mp3"), Some(1731480000));
            assert_eq!(take_for("smilodon", "smilodon-the-cat-1731480000.mp3"), None);
            assert_eq!(take_for("smilodon", "smilodon-1731480000.mp3.part"), None);
            assert_eq!(take_for("smilodon", "smilodon-12.mp3"), None);
            assert_eq!(take_for("smilodon", "smilodons-1731480000.mp3"), None);
            assert_eq!(take_for("", "-1731480000.mp3"), None);

            let base = temp("migrate");
            let (dl, root) = (base.join("Downloads"), base.join("Downloads").join("Terra Studio"));
            fs::create_dir_all(root.join("smilodon")).unwrap();
            for (f, body) in [("00-script.txt", "s"), ("01-act-1-hunt.mp3", "a"), ("subtitle.srt", "x"), ("flow-prompts.txt", "f"),
                ("clip-1-1.mp4", "c"), ("infographics.txt", "i"), ("thumbnail.jpg", "t"), ("title-and-description.txt", "d")] {
                fs::write(root.join("smilodon").join(f), body).unwrap();
            }
            for f in ["smilodon-1731000000.mp3", "smilodon-1731480000.mp3", "smilodon-the-cat-1731490000.mp3",
                "smilodon-thumbnail-1.jpg", "unrelated.mp3"] {
                fs::write(dl.join(f), f).unwrap();
            }
            let a = "2026-11-20 Smilodon";
            let b = "2026-11-27 Smilodon the cat";
            let videos = vec![
                json!({"name": a, "title": "Smilodon", "slug": "smilodon", "id": "p1"}),
                json!({"name": b, "title": "Smilodon the cat", "slug": "smilodon-the-cat", "id": "p2"}),
                json!({"name": "../evil", "title": "x", "id": "p3"}),
            ];
            let (moves, errors) = plan(&root, &dl, &videos);
            assert_eq!(errors.len(), 1);
            let to = |from: &str| moves.iter().find(|m| m.from.ends_with(from)).map(|m| m.to.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"));
            assert_eq!(to("00-script.txt").as_deref(), Some("2026-11-20 Smilodon/01 Script/00-script.txt"));
            assert_eq!(to("01-act-1-hunt.mp3").as_deref(), Some("2026-11-20 Smilodon/02 Narration/01-act-1-hunt.mp3"));
            assert_eq!(to("clip-1-1.mp4").as_deref(), Some("2026-11-20 Smilodon/04 Video clips/clip-1-1.mp4"));
            assert_eq!(to("title-and-description.txt").as_deref(), Some("2026-11-20 Smilodon/07 Upload/title-and-description.txt"));
            assert_eq!(to("smilodon-1731480000.mp3").as_deref(), Some("2026-11-20 Smilodon/02 Narration/smilodon-1731480000.mp3"));
            assert_eq!(to("smilodon-1731000000.mp3").as_deref(), Some("2026-11-20 Smilodon/02 Narration/older takes/smilodon-1731000000.mp3"));
            assert_eq!(to("smilodon-the-cat-1731490000.mp3").as_deref(), Some("2026-11-27 Smilodon the cat/02 Narration/smilodon-the-cat-1731490000.mp3"));
            assert_eq!(to("smilodon-thumbnail-1.jpg").as_deref(), Some("2026-11-20 Smilodon/06 Thumbnail/smilodon-thumbnail-1.jpg"));
            assert_eq!(to("unrelated.mp3"), None);
            assert_eq!(moves.len(), 12);
            // A dry run changes nothing.
            assert!(dl.join("smilodon-1731480000.mp3").is_file() && !root.join(a).exists());

            fs::create_dir_all(root.join(a).join("01 Script")).unwrap();
            fs::write(root.join(a).join("01 Script").join("00-script.txt"), "already here").unwrap();
            let out = run(&root, &moves);
            assert_eq!(out["failed"].as_array().unwrap().len(), 0, "{out}");
            assert_eq!(out["moved"].as_array().unwrap().len(), 12);
            assert_eq!(fs::read_to_string(root.join(a).join("01 Script").join("00-script.txt")).unwrap(), "already here");
            assert_eq!(fs::read_to_string(root.join(a).join("01 Script").join("00-script (2).txt")).unwrap(), "s");
            assert!(root.join("smilodon").is_dir() && dl.join("unrelated.mp3").is_file());
            for s in SUBS {
                assert!(root.join(a).join(s).is_dir());
            }
            let t = takes(&root.join(a), a);
            assert_eq!(t["inuse"], "smilodon-1731480000.mp3");
            assert_eq!(t["count"], 2);
            assert_eq!(t["takes"][1]["where"], "older");
            assert_eq!(t["takes"][0]["url"], "/api/audio/2026-11-20%20Smilodon/smilodon-1731480000.mp3");

            use_take(&root.join(a), "smilodon-1731000000.mp3").unwrap();
            let t = takes(&root.join(a), a);
            assert_eq!(t["inuse"], "smilodon-1731000000.mp3");
            assert!(root.join(a).join(NARR).join(OLDER).join("smilodon-1731480000.mp3").is_file());
            assert!(use_take(&root.join(a), "../smilodon-1731480000.mp3").is_err());
            assert!(use_take(&root.join(a), "01-act-1-hunt.mp3").is_err());
            assert_eq!(use_take(&root.join(a), "missing-1731480000.mp3").unwrap_err().0, 404);
            let _ = fs::remove_dir_all(&base);
        }
    }
}

// YouTube Studio data

/// First start on a PC: pick up files shipped next to the exe, so the user does not
/// have to paste the profile or import the Studio export by hand.
/// - profil-*.json fills an empty channel profile.
/// - *.zip / *.csv from a YouTube Studio export are imported when no data exists yet.
// Send to Premiere: the page works out every time; this checks the files it names and writes them
// into the video's 08 Premiere as an FCP7 XML sequence plus text files. Nothing is overwritten.
mod edit {
    use super::*;

    pub const FPS: i64 = 30;
    pub const LIB: &str = "Sound library";
    pub const GUIDE: &str = "edit-guide.xml";
    const TEXTS: [&str; 5] = ["shots.srt", "subtitles-youtube.srt", "sound-list.txt", "chapters.txt", "edit-checklist.txt"];
    const SOURCES: [&str; 4] = ["02 Narration", "03 Images", "04 Video clips", "05 Infographics"];
    const VIDEO_EXT: [&str; 3] = ["mov", "mp4", "m4v"];
    const IMAGE_EXT: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
    const AUDIO_EXT: [&str; 2] = ["mp3", "wav"];
    const MAX_ITEMS: usize = 3000;
    const MAX_SECS: f64 = 6.0 * 3600.0;

    type Fail = (u16, String);

    pub fn frames(sec: f64) -> i64 {
        (sec.max(0.0) * FPS as f64).round() as i64
    }

    /// Text for XML: the five entities, and control characters XML 1.0 does not allow are dropped.
    pub fn esc(s: &str) -> String {
        let mut o = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '&' => o.push_str("&amp;"),
                '<' => o.push_str("&lt;"),
                '>' => o.push_str("&gt;"),
                '"' => o.push_str("&quot;"),
                '\'' => o.push_str("&apos;"),
                '\t' | '\n' | '\r' => o.push(c),
                c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
                c => o.push(c),
            }
        }
        o
    }

    /// The pathurl form Premiere writes on Windows: file://localhost/C%3a/Users/...%20...
    pub fn path_url(p: &str) -> String {
        let s = p.strip_prefix(r"\\?\").unwrap_or(p).replace('\\', "/");
        let b = s.as_bytes();
        let (drive, rest) = if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' { (Some(&s[..1]), &s[2..]) } else { (None, s.as_str()) };
        let enc: String = rest
            .bytes()
            .map(|c| if c.is_ascii_alphanumeric() || b"-_.~/".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") })
            .collect();
        match drive {
            Some(d) => format!("file://localhost/{}%3a{}", d.to_ascii_uppercase(), enc),
            None if enc.starts_with('/') => format!("file://localhost{enc}"),
            None => format!("file://localhost/{enc}"),
        }
    }

    pub enum Kind {
        Video,
        Audio { rate: u32, channels: u32 },
    }

    pub struct Media {
        pub name: String,
        pub url: String,
        pub frames: i64,
        pub kind: Kind,
    }

    pub struct Clip {
        pub media: usize,
        pub start: i64,
        pub end: i64,
        pub inp: i64,
    }

    pub struct Mark {
        pub name: String,
        pub comment: String,
        pub start: i64,
        pub end: Option<i64>,
    }

    pub struct Seq {
        pub name: String,
        pub frames: i64,
        pub media: Vec<Media>,
        pub video: Vec<Vec<Clip>>,
        pub audio: Vec<Vec<Clip>>,
        pub marks: Vec<Mark>,
    }

    fn rate() -> String {
        format!("<rate><timebase>{FPS}</timebase><ntsc>FALSE</ntsc></rate>")
    }

    fn video_chars() -> String {
        format!("<samplecharacteristics>{}<width>1920</width><height>1080</height><anamorphic>FALSE</anamorphic><pixelaspectratio>square</pixelaspectratio><fielddominance>none</fielddominance><colordepth>24</colordepth></samplecharacteristics>", rate())
    }

    /// An FCP7 xmeml (version 4) sequence, laid out the way Premiere Pro exports one.
    #[cfg(test)]
    pub fn xml(s: &Seq) -> String {
        xml_with_broll(s, &[])
    }

    pub fn xml_with_broll(s: &Seq, extras: &[PathBuf]) -> String {
        let mut len: Vec<i64> = s.media.iter().map(|m| m.frames.max(1)).collect();
        for c in s.video.iter().chain(s.audio.iter()).flatten() {
            len[c.media] = len[c.media].max(c.inp + c.end - c.start);
        }
        let mut written = vec![false; s.media.len()];
        let mut item = 0;
        let mut o = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE xmeml>\n<xmeml version=\"4\">\n");
        o += "\t<sequence id=\"sequence-1\">\n";
        o += &format!("\t\t<duration>{}</duration>\n\t\t{}\n\t\t<name>{}</name>\n\t\t<media>\n", s.frames.max(1), rate(), esc(&s.name));
        let mut clip = |o: &mut String, c: &Clip, audio: bool, gain: Option<&str>| {
            item += 1;
            let m = &s.media[c.media];
            *o += &format!("\t\t\t\t\t<clipitem id=\"clipitem-{item}\">\n");
            *o += &format!("\t\t\t\t\t\t<masterclipid>masterclip-{}</masterclipid>\n", c.media + 1);
            *o += &format!("\t\t\t\t\t\t<name>{}</name>\n\t\t\t\t\t\t<enabled>TRUE</enabled>\n", esc(&m.name));
            *o += &format!("\t\t\t\t\t\t<duration>{}</duration>\n\t\t\t\t\t\t{}\n", len[c.media], rate());
            *o += &format!("\t\t\t\t\t\t<start>{}</start>\n\t\t\t\t\t\t<end>{}</end>\n\t\t\t\t\t\t<in>{}</in>\n\t\t\t\t\t\t<out>{}</out>\n", c.start, c.end, c.inp, c.inp + c.end - c.start);
            if !audio {
                *o += "\t\t\t\t\t\t<pixelaspectratio>square</pixelaspectratio>\n\t\t\t\t\t\t<anamorphic>FALSE</anamorphic>\n";
            }
            if written[c.media] {
                *o += &format!("\t\t\t\t\t\t<file id=\"file-{}\"/>\n", c.media + 1);
            } else {
                written[c.media] = true;
                *o += &format!("\t\t\t\t\t\t<file id=\"file-{}\">\n", c.media + 1);
                *o += &format!("\t\t\t\t\t\t\t<name>{}</name>\n\t\t\t\t\t\t\t<pathurl>{}</pathurl>\n", esc(&m.name), esc(&m.url));
                *o += &format!("\t\t\t\t\t\t\t{}\n\t\t\t\t\t\t\t<duration>{}</duration>\n\t\t\t\t\t\t\t<media>\n", rate(), len[c.media]);
                match m.kind {
                    Kind::Video => *o += &format!("\t\t\t\t\t\t\t\t<video>{}</video>\n", video_chars()),
                    Kind::Audio { rate: r, channels } => {
                        *o += &format!("\t\t\t\t\t\t\t\t<audio><samplecharacteristics><depth>16</depth><samplerate>{r}</samplerate></samplecharacteristics><channelcount>{channels}</channelcount></audio>\n")
                    }
                }
                *o += "\t\t\t\t\t\t\t</media>\n\t\t\t\t\t\t</file>\n";
            }
            if audio {
                *o += "\t\t\t\t\t\t<sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>\n";
                if let Some(level) = gain {
                    *o += &format!("\t\t\t\t\t\t<filter><effect><name>Audio Levels</name><effectid>audiolevels</effectid><effectcategory>audiolevels</effectcategory><effecttype>audiolevels</effecttype><mediatype>audio</mediatype><parameter><parameterid>level</parameterid><name>Level</name><valuemin>0</valuemin><valuemax>3.98107</valuemax><value>{level}</value></parameter></effect></filter>\n");
                }
            }
            *o += "\t\t\t\t\t</clipitem>\n";
        };
        o += &format!("\t\t\t<video>\n\t\t\t\t<format>{}</format>\n", video_chars());
        for t in &s.video {
            o += "\t\t\t\t<track>\n";
            for c in t {
                clip(&mut o, c, false, None);
            }
            o += "\t\t\t\t\t<enabled>TRUE</enabled>\n\t\t\t\t\t<locked>FALSE</locked>\n\t\t\t\t</track>\n";
        }
        o += "\t\t\t</video>\n\t\t\t<audio>\n\t\t\t\t<numOutputChannels>2</numOutputChannels>\n";
        o += "\t\t\t\t<format><samplecharacteristics><depth>16</depth><samplerate>48000</samplerate></samplecharacteristics></format>\n";
        o += "\t\t\t\t<outputs>";
        for i in 1..=2 {
            o += &format!("<group><index>{i}</index><numchannels>1</numchannels><downmix>0</downmix><channel><index>{i}</index></channel></group>");
        }
        o += "</outputs>\n";
        for (ti, t) in s.audio.iter().enumerate() {
            // A3 Ambience -> ~ -24 dB (0.0631), A4 Music -> ~ -20 dB (0.1) so dialogue stays clear on A1.
            let gain = match ti {
                2 => Some("0.0631"),
                3 => Some("0.1"),
                _ => None,
            };
            o += "\t\t\t\t<track>\n";
            for c in t {
                clip(&mut o, c, true, gain);
            }
            o += "\t\t\t\t\t<enabled>TRUE</enabled>\n\t\t\t\t\t<locked>FALSE</locked>\n\t\t\t\t</track>\n";
        }
        o += "\t\t\t</audio>\n\t\t</media>\n";
        o += &format!("\t\t<timecode>\n\t\t\t{}\n\t\t\t<string>00:00:00:00</string>\n\t\t\t<frame>0</frame>\n\t\t\t<displayformat>NDF</displayformat>\n\t\t</timecode>\n", rate());
        for m in &s.marks {
            o += &format!(
                "\t\t<marker>\n\t\t\t<comment>{}</comment>\n\t\t\t<name>{}</name>\n\t\t\t<in>{}</in>\n\t\t\t<out>{}</out>\n\t\t</marker>\n",
                esc(&m.comment),
                esc(&m.name),
                m.start,
                m.end.filter(|e| *e > m.start).unwrap_or(-1)
            );
        }
        o += "\t</sequence>\n";
        if !extras.is_empty() {
            o += "\t<bin>\n\t\t<name>Extra B-Roll &amp; Images</name>\n\t\t<children>\n";
            for (i, p) in extras.iter().enumerate() {
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("media");
                let id_n = i + 1;
                let url = path_url(&p.display().to_string());
                let dur = if VIDEO_EXT.contains(&ext(fname).as_str()) {
                    frames(video_seconds(p).unwrap_or(5.0)).max(1)
                } else {
                    150
                };
                o += &format!(
                    "\t\t\t<clip id=\"broll-clip-{id_n}\"><name>{}</name><duration>{dur}</duration>{}<media><video><track><clipitem id=\"broll-ci-{id_n}\"><name>{}</name><duration>{dur}</duration>{}<start>0</start><end>{dur}</end><in>0</in><out>{dur}</out><file id=\"broll-file-{id_n}\"><name>{}</name><pathurl>{}</pathurl>{}<duration>{dur}</duration><media><video>{}</video></media></file></clipitem></track></video></media></clip>\n",
                    esc(fname), rate(), esc(fname), rate(), esc(fname), esc(&url), rate(), video_chars()
                );
            }
            o += "\t\t</children>\n\t</bin>\n";
        }
        o += "</xmeml>\n";
        o
    }

    /// Scans 03 Images and 04 Video clips for all extra image/video files not already placed on timeline tracks.
    pub fn extra_broll(d: &Path, already: &[PathBuf]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for sub in [video::SUBS[2], video::SUBS[3]] {
            let dir = d.join(sub);
            for f in video::files(&dir) {
                let e = ext(&f);
                if !(IMAGE_EXT.contains(&e.as_str()) || VIDEO_EXT.contains(&e.as_str())) {
                    continue;
                }
                let p = dir.join(&f);
                if is_file(&p) && !already.iter().any(|x| x == &p) {
                    out.push(p);
                    if out.len() >= 200 {
                        return out;
                    }
                }
            }
        }
        out
    }

    /// Finds byte-identical duplicate `clip-*.mp4` files in `04 Video clips` (only hashing files that share a byte size).
    pub fn find_dup_clips(d: &Path) -> Vec<Vec<String>> {
        use sha2::{Digest as _, Sha256};
        let cd = d.join(video::SUBS[3]);
        let mut by_size: std::collections::HashMap<u64, Vec<String>> = std::collections::HashMap::new();
        for f in video::files(&cd) {
            if f.to_ascii_lowercase().starts_with("clip-") && VIDEO_EXT.contains(&ext(&f).as_str()) {
                if let Ok(m) = fs::metadata(cd.join(&f)) {
                    if m.len() > 0 {
                        by_size.entry(m.len()).or_default().push(f);
                    }
                }
            }
        }
        let mut groups = Vec::new();
        for (_, files) in by_size {
            if files.len() < 2 {
                continue;
            }
            let mut by_hash: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
            for f in files {
                if let Ok(mut fh) = fs::File::open(cd.join(&f)) {
                    let mut h = Sha256::new();
                    let mut buf = [0u8; 65536];
                    loop {
                        match fh.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => h.update(&buf[..n]),
                            Err(_) => break,
                        }
                    }
                    by_hash.entry(format!("{:x}", h.finalize())).or_default().push(f);
                }
            }
            for (_, mut g) in by_hash {
                if g.len() >= 2 {
                    g.sort();
                    groups.push(g);
                }
            }
        }
        groups.sort();
        groups
    }

    /// Safely moves duplicate `clip-*.mp4` copies into `04 Video clips\_duplicates`, keeping the first file in each group.
    pub fn dedup_clips(root: &Path, v: &Value) -> Result<Value, Fail> {
        let (_, d) = video_dir(root, v)?;
        let cd = d.join(video::SUBS[3]);
        let groups = find_dup_clips(&d);
        if groups.is_empty() {
            return Ok(json!({"ok": true, "moved": []}));
        }
        let dup_dir = cd.join("_duplicates");
        fs::create_dir_all(&dup_dir).map_err(|e| (500, format!("Could not create _duplicates folder: {}", video::why(&e))))?;
        let mut moved = Vec::new();
        for g in groups {
            for dup in g.into_iter().skip(1) {
                let src = cd.join(&dup);
                let dst = video::free_path(&dup_dir, &dup, |p| p.exists());
                fs::rename(&src, &dst).map_err(|e| (500, format!("Could not move {dup}: {}", video::why(&e))))?;
                moved.push(dup);
            }
        }
        Ok(json!({"ok": true, "moved": moved, "dir": dup_dir.display().to_string()}))
    }

    /// Sample rate and channels from a WAV header, with its length in seconds.
    pub fn wav_info(b: &[u8], total: u64) -> Option<(f64, u32, u32)> {
        if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
            return None;
        }
        let (mut i, mut fmt) = (12usize, None);
        while i + 8 <= b.len() {
            let id = &b[i..i + 4];
            let size = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as u64;
            if id == b"fmt " && i + 24 <= b.len() {
                let ch = u16::from_le_bytes([b[i + 10], b[i + 11]]) as u32;
                let rate = u32::from_le_bytes(b[i + 12..i + 16].try_into().ok()?);
                let bps = u32::from_le_bytes(b[i + 16..i + 20].try_into().ok()?);
                fmt = Some((ch, rate, bps));
            } else if id == b"data" {
                let (ch, rate, bps) = fmt?;
                if bps == 0 || ch == 0 {
                    return None;
                }
                let data = if size == 0xFFFF_FFFF || size == 0 { total.saturating_sub(i as u64 + 8) } else { size.min(total.saturating_sub(i as u64 + 8)) };
                return Some((data as f64 / bps as f64, rate, ch));
            }
            i += 8 + size as usize + (size as usize & 1);
        }
        None
    }

    /// Length, sample rate and channels of a sound file, read from its header or frames.
    pub fn sound_info(p: &Path) -> Option<(f64, u32, u32)> {
        let total = fs::metadata(p).ok()?.len();
        match ext(&p.to_string_lossy()).as_str() {
            "wav" => {
                let mut head = Vec::new();
                fs::File::open(p).ok()?.take(70_000).read_to_end(&mut head).ok()?;
                wav_info(&head, total)
            }
            "mp3" => {
                if total <= 64 * 1024 * 1024 {
                    let bytes = fs::read(p).ok()?;
                    eleven::mp3_info(&bytes)
                } else {
                    let mut head = Vec::new();
                    fs::File::open(p).ok()?.take(70_000).read_to_end(&mut head).ok()?;
                    eleven::mp3_info_len(&head, total as usize)
                }
            }
            _ => None,
        }
        .filter(|(s, _, _)| s.is_finite() && *s > 0.05)
    }

    fn ext(f: &str) -> String {
        f.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
    }

    fn is_file(p: &Path) -> bool {
        fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
    }

    /// Every function here takes the pack root (Downloads\Terra Studio), so tests never touch real folders.
    pub fn library(root: &Path) -> PathBuf {
        root.join(LIB)
    }

    /// Saves generated audio into Sound library; when overwriting, backs up any replaced file to `_replaced/`.
    pub fn save_library_audio(
        lib: &Path,
        slug: &str,
        bytes: &[u8],
        overwrite: bool,
        replace_file: Option<&str>,
    ) -> std::io::Result<PathBuf> {
        fs::create_dir_all(lib)?;
        if !overwrite {
            return video::save_new(lib, &format!("{slug}.mp3"), bytes);
        }
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(rf) = replace_file.filter(|s| video::valid_file(s)) {
            let p = lib.join(rf);
            if p.is_file() {
                candidates.push(p);
            }
        }
        for ext_name in ["mp3", "wav", "ogg", "m4a", "aac", "flac"] {
            let p = lib.join(format!("{slug}.{ext_name}"));
            if p.is_file() && !candidates.iter().any(|x| x == &p) {
                candidates.push(p);
            }
        }
        if !candidates.is_empty() {
            let backup = lib.join("_replaced");
            fs::create_dir_all(&backup)?;
            for old in candidates {
                let Some(fname) = old.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let dst = video::free_path(&backup, fname, |p| p.exists());
                if fs::rename(&old, &dst).is_err() {
                    fs::copy(&old, &dst)?;
                    fs::remove_file(&old)?;
                }
            }
        }
        let target = lib.join(format!("{slug}.mp3"));
        write_atomic(&target, bytes)?;
        Ok(target)
    }

    pub fn video_dir(root: &Path, v: &Value) -> Result<(String, PathBuf), Fail> {
        let name = v["folder"].as_str().unwrap_or("");
        if !video::valid_name(name) {
            return Err((400, "The video folder name is not valid.".into()));
        }
        let d = root.join(name);
        if !d.is_dir() {
            return Err((404, "The video folder was not found.".into()));
        }
        Ok((name.to_string(), d))
    }

    /// Reads duration in seconds from an MP4/MOV `mvhd` box (fast, pure Rust, no external process).
    pub fn video_seconds(p: &Path) -> Option<f64> {
        let mut buf = Vec::new();
        let meta = fs::metadata(p).ok()?;
        let file = fs::File::open(p).ok()?;
        // Most MP4/MOV files place moov near the start or at the end; check first 256 KB, else last 256 KB.
        let scan = |b: &[u8]| -> Option<f64> {
            let mut i = 0;
            while i + 28 < b.len() {
                if &b[i..i + 4] == b"mvhd" {
                    let ver = b[i + 4];
                    if ver == 0 && i + 24 < b.len() {
                        let scale = u32::from_be_bytes(b[i + 16..i + 20].try_into().ok()?) as f64;
                        let dur = u32::from_be_bytes(b[i + 20..i + 24].try_into().ok()?) as f64;
                        if scale > 0.0 && dur > 0.0 {
                            let s = dur / scale;
                            if s.is_finite() && s > 0.05 && s < MAX_SECS {
                                return Some(s);
                            }
                        }
                    } else if ver == 1 && i + 36 < b.len() {
                        let scale = u32::from_be_bytes(b[i + 24..i + 28].try_into().ok()?) as f64;
                        let dur = u64::from_be_bytes(b[i + 28..i + 36].try_into().ok()?) as f64;
                        if scale > 0.0 && dur > 0.0 {
                            let s = dur / scale;
                            if s.is_finite() && s > 0.05 && s < MAX_SECS {
                                return Some(s);
                            }
                        }
                    }
                }
                i += 1;
            }
            None
        };
        file.take(262_144).read_to_end(&mut buf).ok()?;
        if let Some(s) = scan(&buf) {
            return Some(s);
        }
        if meta.len() > 262_144 {
            use std::io::Seek;
            let mut f2 = fs::File::open(p).ok()?;
            f2.seek(std::io::SeekFrom::End(-262_144)).ok()?;
            buf.clear();
            f2.read_to_end(&mut buf).ok()?;
            return scan(&buf);
        }
        None
    }

    /// The files the Editing page matches against: sources in the video folder and the shared sound library.
    pub fn scan(root: &Path, v: &Value) -> Result<Value, Fail> {
        let (name, d) = video_dir(root, v)?;
        let list = |sub: &str| video::files(&d.join(sub));
        let narr_files = list(video::NARR);
        let clip_files = list(video::SUBS[3]);
        let ig_files = list(video::SUBS[4]);
        let mut narr_info = serde_json::Map::new();
        for f in &narr_files {
            if let Some((s, rate, ch)) = sound_info(&d.join(video::NARR).join(f)) {
                narr_info.insert(f.clone(), json!({"seconds": (s * 1000.0).round() / 1000.0, "rate": rate, "channels": ch}));
            }
        }
        let mut clip_durs = serde_json::Map::new();
        for (sub, files) in [(video::SUBS[3], &clip_files), (video::SUBS[4], &ig_files)] {
            for f in files {
                if VIDEO_EXT.contains(&ext(f).as_str()) {
                    if let Some(s) = video_seconds(&d.join(sub).join(f)) {
                        clip_durs.insert(f.clone(), json!((s * 1000.0).round() / 1000.0));
                    }
                }
            }
        }
        let lib = library(root);
        let sounds = library_sounds(&lib);
        let dups = find_dup_clips(&d);
        let all_imgs = list(video::SUBS[2]);
        let imgs: Vec<String> = all_imgs
            .into_iter()
            .filter(|f| !f.starts_with("_hero-ref") && f != "_visual-bible.json")
            .collect();
        let bible = load_visual_bible(&d).unwrap_or(Value::Null);
        let slot_obj = |slot: &str| {
            let file = find_hero_ref_slot(&d, slot).map(|(f, _)| f).unwrap_or_default();
            let sb = if let Some(v) = bible["slots"].get(slot).filter(|x| x.is_object()) {
                v.clone()
            } else if slot == "primary" {
                bible.clone()
            } else {
                Value::Null
            };
            json!({"file": file, "sub": video::SUBS[2], "bible": sb})
        };
        let hero_refs = json!({
            "primary": slot_obj("primary"),
            "secondary": slot_obj("secondary"),
            "environment": slot_obj("environment"),
        });
        let hero_file = hero_refs["primary"]["file"].as_str().unwrap_or("").to_string();
        Ok(json!({"folder": name, "dir": d.display().to_string(), "narration": narr_files, "narration_info": narr_info, "clips": clip_files,
            "infographics": ig_files, "clip_durations": clip_durs, "premiere": list(video::SUBS[7]), "images": imgs, "upload": list(video::SUBS[6]), "sounds": sounds,
            "hero_ref": {"file": hero_file, "sub": video::SUBS[2], "bible": bible},
            "hero_refs": hero_refs,
            "dup_clips": dups, "library": lib.display().to_string(), "library_exists": lib.is_dir()}))
    }

    fn library_sounds(lib: &Path) -> Vec<Value> {
        video::files(lib)
            .into_iter()
            .filter(|f| AUDIO_EXT.contains(&ext(f).as_str()))
            .take(400)
            .filter_map(|f| sound_info(&lib.join(&f)).map(|(s, _, _)| json!({"file": f, "seconds": (s * 1000.0).round() / 1000.0})))
            .collect()
    }

    /// Scans the shared Sound library folder without requiring an existing video folder.
    pub fn library_info(root: &Path) -> Value {
        let lib = library(root);
        json!({"sounds": library_sounds(&lib), "library": lib.display().to_string(), "library_exists": lib.is_dir()})
    }

    fn num(v: &Value, k: &str) -> Result<f64, Fail> {
        v[k].as_f64().filter(|x| x.is_finite() && *x >= 0.0 && *x <= MAX_SECS).ok_or((400, format!("A time in the edit guide is not valid ({k}).")))
    }

    fn text(v: &Value, k: &str, max: usize) -> String {
        v[k].as_str().unwrap_or("").chars().take(max).collect()
    }

    /// Builds the sequence from the page's timeline, refusing any file outside the allowed folders.
    #[cfg(test)]
    pub fn sequence(root: &Path, d: &Path, v: &Value) -> Result<Seq, Fail> {
        sequence_paths(root, d, v).map(|(s, _)| s)
    }

    pub fn sequence_paths(root: &Path, d: &Path, v: &Value) -> Result<(Seq, Vec<PathBuf>), Fail> {
        let mut media: Vec<Media> = Vec::new();
        let mut seen: Vec<PathBuf> = Vec::new();
        let mut count = 0;
        let mut track = |key: &str, video: bool| -> Result<Vec<Clip>, Fail> {
            let mut out = Vec::new();
            let empty = Vec::new();
            for it in v["tracks"][key].as_array().unwrap_or(&empty) {
                count += 1;
                if count > MAX_ITEMS {
                    return Err((400, "The edit guide has too many clips.".into()));
                }
                let file = it["file"].as_str().unwrap_or("");
                let sub = it["sub"].as_str().unwrap_or("");
                let is_img = video && [video::SUBS[2], video::SUBS[3]].contains(&sub) && IMAGE_EXT.contains(&ext(file).as_str());
                let ok_ext = if video {
                    VIDEO_EXT.contains(&ext(file).as_str()) || is_img
                } else {
                    AUDIO_EXT.contains(&ext(file).as_str())
                };
                if !video::valid_file(file) || !ok_ext {
                    return Err((400, format!("This file cannot go in the edit guide: {}", file.chars().take(80).collect::<String>())));
                }
                let (dir, place) = if it["lib"] == true {
                    (library(root), LIB.to_string())
                } else {
                    if !SOURCES.contains(&sub) {
                        return Err((400, "The edit guide names a folder it may not use.".into()));
                    }
                    (d.join(sub), sub.to_string())
                };
                let path = dir.join(file);
                if !is_file(&path) {
                    return Err((404, format!("{file} is not in {place}. Open the Editing tab again so it can look once more.")));
                }
                let (start, end, inp, secs) = (num(it, "start")?, num(it, "end")?, num(it, "in")?, num(it, "seconds")?);
                let (s, e) = (frames(start), frames(end));
                if e <= s {
                    continue;
                }
                let idx = match seen.iter().position(|p| *p == path) {
                    Some(i) => i,
                    None => {
                        let kind = if video {
                            Kind::Video
                        } else if place == video::NARR {
                            let (_, rate, channels) = sound_info(&path).unwrap_or((0.0, 44100, 1));
                            Kind::Audio { rate, channels }
                        } else {
                            let (_, rate, channels) = sound_info(&path).unwrap_or((0.0, 48000, 2));
                            Kind::Audio { rate, channels }
                        };
                        let real_secs = if is_img {
                            secs
                        } else if video {
                            video_seconds(&path).unwrap_or(secs)
                        } else {
                            sound_info(&path).map(|(s, _, _)| s).unwrap_or(secs)
                        };
                        seen.push(path.clone());
                        media.push(Media { name: file.to_string(), url: path_url(&path.display().to_string()), frames: frames(real_secs.max(secs)), kind });
                        media.len() - 1
                    }
                };
                out.push(Clip { media: idx, start: s, end: e, inp: frames(inp) });
            }
            out.sort_by_key(|c| c.start);
            for i in 0..out.len().saturating_sub(1) {
                if out[i].end > out[i + 1].start {
                    out[i].end = out[i + 1].start;
                }
            }
            out.retain(|c| c.end > c.start);
            Ok(out)
        };
        let video = vec![track("V1", true)?, track("V2", true)?, track("V3", true)?];
        let audio = vec![track("A1", false)?, track("A2", false)?, track("A3", false)?, track("A4", false)?];
        let empty = Vec::new();
        let marks_in = v["markers"].as_array().unwrap_or(&empty);
        if marks_in.len() > MAX_ITEMS {
            return Err((400, "The edit guide has too many markers.".into()));
        }
        let mut marks = Vec::new();
        for m in marks_in {
            let start = frames(num(m, "start")?);
            let end = if m["end"].is_null() { None } else { Some(frames(num(m, "end")?)) };
            marks.push(Mark { name: text(m, "name", 80), comment: text(m, "comment", 1500), start, end });
        }
        marks.sort_by_key(|m| m.start);
        let last = video.iter().chain(audio.iter()).flatten().map(|c| c.end).chain(marks.iter().map(|m| m.end.unwrap_or(m.start))).max().unwrap_or(0);
        Ok((Seq { name: text(v, "title", 200), frames: frames(num(v, "seconds")?).max(last), media, video, audio, marks }, seen))
    }

    /// Writes edit-guide.xml and the text files into 08 Premiere, each under a free name.
    pub fn premiere(root: &Path, v: &Value) -> Result<Value, Fail> {
        let (_, d) = video_dir(root, v)?;
        let mut texts: Vec<(&str, String)> = Vec::new();
        for t in TEXTS {
            if let Some(s) = v["files"][t].as_str() {
                texts.push((t, s.replace("\r\n", "\n").replace('\n', "\r\n")));
            }
        }
        let (seq, paths) = sequence_paths(root, &d, v)?;
        let extras = extra_broll(&d, &paths);
        let out_dir = d.join(video::SUBS[7]);
        fs::create_dir_all(&out_dir).map_err(|e| (500, format!("Could not open 08 Premiere: {}", video::why(&e))))?;
        let lib = library(root);
        let made_lib = !lib.is_dir() && fs::create_dir_all(&lib).is_ok();
        let jobs: Vec<(&str, String, PathBuf)> = std::iter::once((GUIDE, xml_with_broll(&seq, &extras))).chain(texts)
            .map(|(f, b)| { let p = video::free_path(&out_dir, f, |p| p.exists()); (f, b, p) }).collect();
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // The text files name "{edit-guide.xml}" etc.; they get the free name each file really gets.
        let names: Vec<(String, String)> = jobs.iter().map(|(f, _, p)| (format!("{{{f}}}"), name(p))).collect();
        let mut written = Vec::new();
        for (i, (file, mut body, p)) in jobs.into_iter().enumerate() {
            if i > 0 {
                for (k, n) in &names {
                    body = body.replace(k.as_str(), n);
                }
            }
            write_atomic(&p, body.as_bytes()).map_err(|e| (500, format!("Could not save {file}: {}", video::why(&e))))?;
            written.push(name(&p));
        }
        let clips: usize = seq.video.iter().chain(seq.audio.iter()).map(Vec::len).sum();
        Ok(json!({"dir": out_dir.display().to_string(), "files": written, "guide": written[0], "clips": clips, "markers": seq.marks.len(),
            "library": lib.display().to_string(), "library_made": made_lib}))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A small XML checker: balanced tags, quoted attributes, known entities, no stray '<' or '&'.
        fn well_formed(x: &str) -> Result<usize, String> {
            let b = x.as_bytes();
            let mut stack: Vec<String> = Vec::new();
            let (mut i, mut tags) = (0, 0);
            let entity_ok = |s: &str| {
                let e = s.split(';').next().unwrap_or("");
                s.contains(';') && (["amp", "lt", "gt", "quot", "apos"].contains(&e) || (e.starts_with('#') && e[1..].chars().all(|c| c.is_ascii_digit())))
            };
            while i < b.len() {
                if b[i] == b'<' {
                    let end = x[i..].find('>').ok_or("unclosed tag")? + i;
                    let tag = &x[i + 1..end];
                    i = end + 1;
                    if tag.starts_with('?') || tag.starts_with('!') {
                        continue;
                    }
                    tags += 1;
                    if let Some(name) = tag.strip_prefix('/') {
                        let open = stack.pop().ok_or(format!("close without open: {name}"))?;
                        if open != name {
                            return Err(format!("<{open}> closed by </{name}>"));
                        }
                        continue;
                    }
                    let self_close = tag.ends_with('/');
                    let body = tag.trim_end_matches('/');
                    let mut parts = body.splitn(2, char::is_whitespace);
                    let name = parts.next().unwrap_or("").to_string();
                    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                        return Err(format!("bad tag name {name:?}"));
                    }
                    let mut attrs = parts.next().unwrap_or("").trim();
                    while !attrs.is_empty() {
                        let (k, rest) = attrs.split_once('=').ok_or("attribute without value")?;
                        if !k.trim().chars().all(|c| c.is_ascii_alphanumeric()) || !rest.starts_with('"') {
                            return Err(format!("bad attribute in {name}"));
                        }
                        let close = rest[1..].find('"').ok_or("unquoted attribute")? + 1;
                        if rest[1..close].contains('<') {
                            return Err("'<' in attribute".into());
                        }
                        attrs = rest[close + 1..].trim();
                    }
                    if !self_close {
                        stack.push(name);
                    }
                } else {
                    if b[i] == b'&' && !entity_ok(&x[i + 1..x.len().min(i + 12)]) {
                        return Err(format!("bare & at {i}"));
                    }
                    if b[i] == b'>' {
                        return Err(format!("stray > at {i}"));
                    }
                    i += 1;
                }
            }
            if stack.is_empty() { Ok(tags) } else { Err(format!("unclosed: {stack:?}")) }
        }

        /// Text between the first <tag> and </tag> after position `from`.
        fn inner<'a>(x: &'a str, tag: &str, from: usize) -> Option<(&'a str, usize)> {
            let a = x[from..].find(&format!("<{tag}>"))? + from + tag.len() + 2;
            let b = x[a..].find(&format!("</{tag}>"))? + a;
            Some((&x[a..b], b))
        }

        #[test]
        fn frames_round_from_cumulative_seconds() {
            assert_eq!(frames(0.0), 0);
            assert_eq!(frames(1.0), 30);
            assert_eq!(frames(158.0161), 4740);
            assert_eq!(frames(159.0161), 4770);
            assert_eq!(frames(0.0166), 0);
            assert_eq!(frames(0.0167), 1);
            assert_eq!(frames(-3.0), 0);
            // Acts of 158.4 s and 172.7 s with 1 s pauses: each start comes from the running total, not from rounded lengths.
            let lens = [158.4, 172.7, 189.35, 174.05, 157.3];
            let (mut t, mut starts) = (0.0, vec![]);
            for l in lens {
                starts.push(frames(t));
                t += l + 1.0;
            }
            assert_eq!(starts, [0, 4782, 9993, 15704, 20955]);
        }

        #[test]
        fn path_urls_match_premiere_on_windows() {
            assert_eq!(
                path_url(r"C:\Users\Creator\Downloads\Terra Studio\2026-11-20 The Den\02 Narration\01-act-1-the-den.mp3"),
                "file://localhost/C%3a/Users/Creator/Downloads/Terra%20Studio/2026-11-20%20The%20Den/02%20Narration/01-act-1-the-den.mp3"
            );
            assert_eq!(path_url(r"d:\a b\c.mov"), "file://localhost/D%3a/a%20b/c.mov");
            assert_eq!(path_url(r"\\?\C:\x\y (2).mp4"), "file://localhost/C%3a/x/y%20%282%29.mp4");
            assert_eq!(path_url("C:\\Hy\u{e9}ne & 'Den'\\x.mp3"), "file://localhost/C%3a/Hy%C3%A9ne%20%26%20%27Den%27/x.mp3");
            assert_eq!(path_url("/home/a b/x.mp3"), "file://localhost/home/a%20b/x.mp3");
        }

        #[test]
        fn titles_are_escaped() {
            assert_eq!(esc(r#"Bone & Blood <Act 1> "Den" 'Gone'"#), "Bone &amp; Blood &lt;Act 1&gt; &quot;Den&quot; &apos;Gone&apos;");
            assert_eq!(esc("a\u{0}b\u{1b}c\td"), "abc\td");
        }

        fn sample() -> Seq {
            let a = |n: &str, f| Media { name: n.into(), url: path_url(&format!(r"C:\T S\{n}")), frames: f, kind: Kind::Audio { rate: 44100, channels: 1 } };
            Seq {
                name: r#"The Hyena & the "Cave" <Den> it's"#.into(),
                frames: frames(14.0 * 60.0 + 15.0),
                media: vec![
                    a("01-act-1.mp3", 4740),
                    a("02-act-2.mp3", 5190),
                    Media { name: "clip-1-1.mp4".into(), url: path_url(r"C:\T S\clip-1-1.mp4"), frames: 240, kind: Kind::Video },
                    Media { name: "01-size-comparison.mov".into(), url: path_url(r"C:\T S\01-size-comparison.mov"), frames: 180, kind: Kind::Video },
                    Media { name: "whoosh & co.wav".into(), url: path_url(r"C:\L\whoosh & co.wav"), frames: 20, kind: Kind::Audio { rate: 48000, channels: 2 } },
                ],
                video: vec![vec![Clip { media: 2, start: 0, end: 150, inp: 0 }], vec![Clip { media: 3, start: 1230, end: 1410, inp: 0 }], vec![]],
                audio: vec![
                    vec![Clip { media: 0, start: 0, end: 4740, inp: 0 }, Clip { media: 1, start: 4770, end: 9960, inp: 0 }],
                    vec![Clip { media: 4, start: 1226, end: 1246, inp: 0 }, Clip { media: 4, start: 4770, end: 4790, inp: 0 }],
                    vec![],
                    vec![],
                ],
                marks: vec![
                    Mark { name: "SFX".into(), comment: "Bone crack on \"snap\" / A2 / R9 & R13".into(), start: 2112, end: None },
                    Mark { name: "WEAK SPOT".into(), comment: "132 words <no number>".into(), start: 3000, end: Some(4530) },
                ],
            }
        }

        #[test]
        fn xml_is_well_formed_and_shaped_like_premiere_xmeml() {
            let x = xml(&sample());
            let tags = well_formed(&x).unwrap_or_else(|e| panic!("{e}\n{x}"));
            assert!(tags > 50);
            assert!(x.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE xmeml>\n<xmeml version=\"4\">"));
            assert!(x.contains("<name>The Hyena &amp; the &quot;Cave&quot; &lt;Den&gt; it&apos;s</name>"));
            assert_eq!(inner(&x, "duration", 0).unwrap().0, "25650");
            assert!(x.contains("<rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate>"));
            assert!(x.contains("<width>1920</width><height>1080</height>"));
            assert_eq!(x.matches("<track>").count(), 7, "V1-V3 and A1-A4");
            assert_eq!(x.matches("<clipitem ").count(), 6);
            // Every clipitem names its file and has start, end, in, out and a duration.
            for part in x.split("<clipitem ").skip(1) {
                let ci = &part[..part.find("</clipitem>").unwrap()];
                for t in ["<masterclipid>", "<duration>", "<start>", "<end>", "<in>", "<out>", "<file id=\"file-"] {
                    assert!(ci.contains(t), "{t} missing in {ci}");
                }
                let n = |t| inner(ci, t, 0).unwrap().0.parse::<i64>().unwrap();
                assert_eq!(n("out") - n("in"), n("end") - n("start"));
                assert!(n("out") <= n("duration"));
            }
            // A file is written once, then referenced by id like Premiere does.
            assert_eq!(x.matches("<file id=\"file-5\">").count(), 1);
            assert_eq!(x.matches("<file id=\"file-5\"/>").count(), 1);
            assert_eq!(x.matches("<pathurl>").count(), 5);
            assert!(x.contains("<pathurl>file://localhost/C%3a/T%20S/01-act-1.mp3</pathurl>"));
            assert!(x.contains("<pathurl>file://localhost/C%3a/L/whoosh%20%26%20co.wav</pathurl>"));
            assert!(x.contains("<channelcount>1</channelcount>"));
            assert!(x.contains("<sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>"));
            // A3 Ambience & A4 Music include Audio Levels ducking filters when clips exist on them.
            let mut ducked = sample();
            ducked.audio[2].push(Clip { media: 4, start: 0, end: 20, inp: 0 });
            ducked.audio[3].push(Clip { media: 4, start: 0, end: 20, inp: 0 });
            let xd = xml(&ducked);
            well_formed(&xd).unwrap();
            assert!(xd.contains("<value>0.0631</value>"));
            assert!(xd.contains("<value>0.1</value>"));
            // Video clips carry only a video stream, so their sound is not placed.
            let clip = &x[x.find("<name>clip-1-1.mp4</name>").unwrap()..];
            let clip = &clip[..clip.find("</clipitem>").unwrap()];
            assert!(clip.contains("<video>") && !clip.contains("<audio>"));
            assert_eq!(x.matches("<marker>").count(), 2);
            assert!(x.contains("<comment>Bone crack on &quot;snap&quot; / A2 / R9 &amp; R13</comment>"));
            assert!(x.contains("<in>2112</in>\n\t\t\t<out>-1</out>"));
            assert!(x.contains("<in>3000</in>\n\t\t\t<out>4530</out>"));
            assert!(x.find("</media>").unwrap() < x.find("<timecode>").unwrap() && x.find("<timecode>").unwrap() < x.find("<marker>").unwrap());
            assert!(well_formed("<a><b></a></b>").is_err() && well_formed("<a>x & y</a>").is_err() && well_formed("<a x=1></a>").is_err());
        }

        #[test]
        fn wav_headers_give_length_and_format() {
            let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
            w.extend(16u32.to_le_bytes());
            w.extend(1u16.to_le_bytes());
            w.extend(2u16.to_le_bytes());
            w.extend(48000u32.to_le_bytes());
            w.extend((48000u32 * 4).to_le_bytes());
            w.extend(4u16.to_le_bytes());
            w.extend(16u16.to_le_bytes());
            w.extend(b"data");
            w.extend((48000u32 * 4 * 3).to_le_bytes());
            let (s, rate, ch) = wav_info(&w, w.len() as u64 + 48000 * 12).unwrap();
            assert!((s - 3.0).abs() < 1e-9);
            assert_eq!((rate, ch), (48000, 2));
            assert!(wav_info(b"RIFF\0\0\0\0AVI ", 100).is_none());
        }

        #[test]
        fn premiere_files_stay_in_the_video_folder_and_never_overwrite() {
            let base = std::env::temp_dir().join(format!("terra-edit-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            let root = base.join("Terra Studio");
            let app = root.as_path();
            let name = "2026-11-20 Hyena & Den";
            let d = root.join(name);
            for s in video::SUBS {
                fs::create_dir_all(d.join(s)).unwrap();
            }
            fs::write(d.join("02 Narration").join("01-act-1-the-den.mp3"), [0xFF, 0xFB, 0x90, 0x00]).unwrap();
            fs::write(d.join("05 Infographics").join("01-size-comparison.mov"), b"x").unwrap();
            fs::write(d.join("08 Premiere").join("edit-guide.xml"), b"the owner's own file").unwrap();
            fs::write(d.join("08 Premiere").join("shots.srt"), b"keep").unwrap();
            let body = |tracks: Value| json!({"folder": name, "title": "Hyena & \"Den\"", "seconds": 20.0, "tracks": tracks,
                "markers": [{"name": "SFX", "comment": "snap / A2 / R9", "start": 3.2}, {"name": "END SCREEN", "comment": "x", "start": 0.0, "end": 20.0}],
                "files": {"shots.srt": "1\n00:00:00,000 --> 00:00:04,000\nShot\n", "chapters.txt": "00:00 The Den\n", "evil.txt": "no",
                    "edit-checklist.txt": "Import {edit-guide.xml}, upload {subtitles-youtube.srt}\n"}});
            let good = json!({"A1": [{"sub": "02 Narration", "file": "01-act-1-the-den.mp3", "start": 0.0, "end": 9.5, "in": 0.0, "seconds": 9.5}],
                "V2": [{"sub": "05 Infographics", "file": "01-size-comparison.mov", "start": 2.0, "end": 8.0, "in": 0.0, "seconds": 6.0}]});
            let out = premiere(app, &body(good.clone())).unwrap();
            assert_eq!(out["files"], json!(["edit-guide (2).xml", "shots (2).srt", "chapters.txt", "edit-checklist.txt"]));
            assert_eq!(fs::read_to_string(d.join("08 Premiere").join("edit-checklist.txt")).unwrap(), "Import edit-guide (2).xml, upload {subtitles-youtube.srt}\r\n");
            assert_eq!(fs::read(d.join("08 Premiere").join("edit-guide.xml")).unwrap(), b"the owner's own file");
            assert_eq!(fs::read(d.join("08 Premiere").join("shots.srt")).unwrap(), b"keep");
            assert!(!d.join("08 Premiere").join("evil.txt").exists());
            assert_eq!(fs::read_to_string(d.join("08 Premiere").join("chapters.txt")).unwrap(), "00:00 The Den\r\n");
            assert!(library(app).is_dir() && out["library_made"] == true);
            let x = fs::read_to_string(d.join("08 Premiere").join("edit-guide (2).xml")).unwrap();
            well_formed(&x).unwrap();
            assert!(x.contains("Hyena%20%26%20Den/02%20Narration/01-act-1-the-den.mp3</pathurl>"));
            assert!(x.contains("<start>60</start>") && x.contains("<end>240</end>"));
            assert_eq!(x.matches("<marker>").count(), 2);
            let again = premiere(app, &body(good)).unwrap();
            assert_eq!(again["guide"], "edit-guide (3).xml");
            assert!(fs::read_to_string(d.join("08 Premiere").join("edit-checklist (2).txt")).unwrap().starts_with("Import edit-guide (3).xml,"));
            assert_eq!(again["library_made"], false);

            // Paths, other folders, wrong types and missing files are refused before anything is written.
            let bad = [
                json!({"A1": [{"sub": "02 Narration", "file": "../../x.mp3", "start": 0.0, "end": 1.0, "in": 0.0, "seconds": 1.0}]}),
                json!({"A1": [{"sub": "08 Premiere", "file": "edit-guide.xml", "start": 0.0, "end": 1.0, "in": 0.0, "seconds": 1.0}]}),
                json!({"A1": [{"sub": "..", "file": "01-act-1-the-den.mp3", "start": 0.0, "end": 1.0, "in": 0.0, "seconds": 1.0}]}),
                json!({"V1": [{"sub": "02 Narration", "file": "01-act-1-the-den.mp3", "start": 0.0, "end": 1.0, "in": 0.0, "seconds": 1.0}]}),
                json!({"A1": [{"sub": "02 Narration", "file": "02-act-2.mp3", "start": 0.0, "end": 1.0, "in": 0.0, "seconds": 1.0}]}),
                json!({"A2": [{"lib": true, "file": "growl.wav", "start": 0.0, "end": 1.0, "in": 0.0, "seconds": 1.0}]}),
                json!({"A1": [{"sub": "02 Narration", "file": "01-act-1-the-den.mp3", "start": f64::NAN, "end": 1.0, "in": 0.0, "seconds": 1.0}]}),
            ];
            let before = video::files(&d.join("08 Premiere")).len();
            for t in bad {
                assert!(premiere(app, &body(t.clone())).is_err(), "{t}");
            }
            assert_eq!(video::files(&d.join("08 Premiere")).len(), before);
            assert!(premiere(app, &json!({"folder": "../x", "seconds": 1.0})).is_err());
            assert!(premiere(app, &json!({"folder": "2026-01-01 Missing", "seconds": 1.0})).is_err());

            // A file from the sound library is placed with its real format.
            let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
            for x in [16u32.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), 2u16.to_le_bytes().to_vec(), 48000u32.to_le_bytes().to_vec(),
                192000u32.to_le_bytes().to_vec(), 4u16.to_le_bytes().to_vec(), 16u16.to_le_bytes().to_vec(), b"data".to_vec(), 192000u32.to_le_bytes().to_vec()] {
                w.extend(x);
            }
            w.extend(vec![0u8; 192000]);
            fs::write(library(app).join("low growl.wav"), &w).unwrap();
            let s = scan(app, &json!({"folder": name})).unwrap();
            assert_eq!(s["sounds"], json!([{"file": "low growl.wav", "seconds": 1.0}]));
            assert_eq!(s["infographics"], json!(["01-size-comparison.mov"]));
            let lib = json!({"A2": [{"lib": true, "file": "low growl.wav", "start": 4.0, "end": 5.0, "in": 0.0, "seconds": 1.0}]});
            let out = premiere(app, &body(lib)).unwrap();
            let x = fs::read_to_string(d.join("08 Premiere").join(out["guide"].as_str().unwrap())).unwrap();
            assert!(x.contains("Sound%20library/low%20growl.wav</pathurl>") && x.contains("<samplerate>48000</samplerate></samplecharacteristics><channelcount>2</channelcount>"));
            let _ = fs::remove_dir_all(&base);
        }

        #[test]
        fn sequence_accepts_images_from_03_images_on_v1() {
            let root = std::env::temp_dir().join(format!("terra-img-seq-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let vd = root.join("2026-11-30 Test");
            fs::create_dir_all(vd.join("03 Images")).unwrap();
            fs::write(vd.join("03 Images").join("shot-1-1.png"), b"PNG").unwrap();
            let v = json!({
                "folder": "2026-11-30 Test",
                "title": "Test",
                "seconds": 10.0,
                "tracks": {
                    "V1": [{"sub": "03 Images", "file": "shot-1-1.png", "start": 0.0, "end": 5.0, "in": 0.0, "seconds": 5.0}],
                    "V2": [], "V3": [], "A1": [], "A2": [], "A3": [], "A4": []
                },
                "markers": []
            });
            let seq = sequence(&root, &vd, &v).unwrap();
            assert_eq!(seq.video[0].len(), 1);
            assert_eq!(seq.media[0].frames, 150);
            let x = xml(&seq);
            well_formed(&x).unwrap();
            assert!(x.contains("03%20Images/shot-1-1.png"));
            // Also accept shot-*.jpg stored inside 04 Video clips.
            fs::write(vd.join("04 Video clips").join("shot-2-1.jpg"), b"JPG").ok();
            let _ = fs::create_dir_all(vd.join("04 Video clips"));
            fs::write(vd.join("04 Video clips").join("shot-2-1.jpg"), b"JPG").unwrap();
            let v2 = json!({
                "folder": "2026-11-30 Test", "title": "Test2", "seconds": 10.0,
                "tracks": { "V1": [{"sub": "04 Video clips", "file": "shot-2-1.jpg", "start": 0.0, "end": 4.0, "in": 0.0, "seconds": 4.0}],
                    "V2": [], "V3": [], "A1": [], "A2": [], "A3": [], "A4": [] }, "markers": []
            });
            assert_eq!(sequence(&root, &vd, &v2).unwrap().video[0].len(), 1);
            // Extra B-Roll XML bin is well-formed and duplicate clips are detected & moved safely.
            let x = xml_with_broll(&sample(), &[PathBuf::from(r"C:\T S\extra_river.mp4")]);
            assert!(well_formed(&x).is_ok());
            assert!(x.contains("<name>Extra B-Roll &amp; Images</name>"));
            assert!(x.contains("extra_river.mp4"));
            let cd = vd.join(video::SUBS[3]);
            fs::write(cd.join("clip-1-1.mp4"), b"same-bytes-video").unwrap();
            fs::write(cd.join("clip-1-2.mp4"), b"same-bytes-video").unwrap();
            let dups = find_dup_clips(&vd);
            assert_eq!(dups, vec![vec!["clip-1-1.mp4".to_string(), "clip-1-2.mp4".to_string()]]);
            let moved = dedup_clips(&root, &json!({"folder": "2026-11-30 Test"})).unwrap();
            assert_eq!(moved["moved"], json!(["clip-1-2.mp4"]));
            assert!(cd.join("clip-1-1.mp4").is_file());
            assert!(!cd.join("clip-1-2.mp4").is_file());
            assert!(cd.join("_duplicates").join("clip-1-2.mp4").is_file());
            let _ = fs::remove_dir_all(&root);
        }

        #[test]
        fn sequence_paths_clamps_overlapping_v1_clips() {
            let root = std::env::temp_dir().join(format!("terra-clamp-seq-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let vd = root.join("2026-11-30 Clamp");
            fs::create_dir_all(vd.join("03 Images")).unwrap();
            fs::write(vd.join("03 Images").join("shot-a.png"), b"PNG").unwrap();
            fs::write(vd.join("03 Images").join("shot-b.png"), b"PNG").unwrap();
            let v = json!({
                "folder": "2026-11-30 Clamp",
                "title": "Clamp",
                "seconds": 10.0,
                "tracks": {
                    "V1": [
                        {"sub": "03 Images", "file": "shot-a.png", "start": 0.0, "end": 5.0, "in": 0.0, "seconds": 5.0},
                        {"sub": "03 Images", "file": "shot-b.png", "start": 3.0, "end": 7.0, "in": 0.0, "seconds": 4.0}
                    ],
                    "V2": [], "V3": [], "A1": [], "A2": [], "A3": [], "A4": []
                },
                "markers": []
            });
            let seq = sequence(&root, &vd, &v).unwrap();
            assert_eq!(seq.video[0].len(), 2);
            assert_eq!(seq.video[0][0].start, 0);
            assert_eq!(seq.video[0][0].end, 90);
            assert_eq!(seq.video[0][1].start, 90);
            assert_eq!(seq.video[0][1].end, 210);
            let _ = fs::remove_dir_all(&root);
        }

        #[test]
        fn save_library_audio_backs_up_replaced_files_on_overwrite() {
            let root = std::env::temp_dir().join(format!("terra-lib-audio-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let lib = library(&root);
            fs::create_dir_all(&lib).unwrap();
            let old_wav = lib.join("whoosh-transition.wav");
            fs::write(&old_wav, b"OLD_WAV_BYTES").unwrap();

            let saved = save_library_audio(
                &lib,
                "whoosh-transition",
                b"NEW_MP3_BYTES",
                true,
                Some("whoosh-transition.wav"),
            )
            .unwrap();
            assert_eq!(saved.file_name().and_then(|n| n.to_str()), Some("whoosh-transition.mp3"));
            assert_eq!(fs::read(&saved).unwrap(), b"NEW_MP3_BYTES");
            assert!(!old_wav.exists());
            let backed_up = lib.join("_replaced").join("whoosh-transition.wav");
            assert_eq!(fs::read(&backed_up).unwrap(), b"OLD_WAV_BYTES");
            let _ = fs::remove_dir_all(&root);
        }

        #[test]
        fn library_info_lists_audio_without_video_folder() {
            let root = std::env::temp_dir().join(format!("terra-lib-info-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let lib = library(&root);
            fs::create_dir_all(&lib).unwrap();
            // Minimal valid 1-second 8kHz mono PCM WAV header + silence.
            let mut wav = Vec::with_capacity(44 + 8000);
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36u32 + 8000).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            wav.extend_from_slice(&16u32.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&8000u32.to_le_bytes());
            wav.extend_from_slice(&8000u32.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&8u16.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&8000u32.to_le_bytes());
            wav.resize(44 + 8000, 0);
            fs::write(lib.join("test-growl.wav"), &wav).unwrap();

            let info = library_info(&root);
            assert_eq!(info["library_exists"], json!(true));
            let sounds = info["sounds"].as_array().unwrap();
            assert_eq!(sounds.len(), 1);
            assert_eq!(sounds[0]["file"], json!("test-growl.wav"));
            let _ = fs::remove_dir_all(&root);
        }
    }
}

/// Native FilmCraft editor bridge: builds `.fcproj` timelines, launches `filmcraft.exe --control`,
/// syncs media/caption updates two-way over `--bridge`, and exports final renders back into the video folder.
mod filmcraft {
    use super::*;
    use sha2::{Digest as _, Sha256};
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    use std::io::Write as _;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};

    #[cfg(windows)]
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const TICKS_PER_FRAME: i64 = 254_016_000_000 / edit::FPS;

    struct BridgeState {
        child: Child,
        port: u16,
        token: String,
        project: PathBuf,
    }

    static BRIDGE: Mutex<Option<BridgeState>> = Mutex::new(None);
    static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

    pub fn find_bins() -> Option<(PathBuf, PathBuf)> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(p) = exe.parent() {
                dirs.push(p.to_path_buf());
                dirs.push(p.join("filmcraft"));
            }
        }
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            let base = PathBuf::from(la).join("Programs").join("FilmCraft");
            dirs.push(base.clone());
            if let Ok(rd) = fs::read_dir(&base) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if p.is_dir() {
                        dirs.push(p);
                    }
                }
            }
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            dirs.push(PathBuf::from(pf).join("FilmCraft"));
        }
        let gui_name = if cfg!(windows) { "filmcraft.exe" } else { "filmcraft" };
        let cli_name = if cfg!(windows) { "filmcraft-cli.exe" } else { "filmcraft-cli" };
        for d in dirs {
            let g = d.join(gui_name);
            let c = d.join(cli_name);
            if g.is_file() && c.is_file() {
                return Some((g, c));
            }
        }
        if let Ok(path_env) = std::env::var("PATH") {
            for d in std::env::split_paths(&path_env) {
                let g = d.join(gui_name);
                let c = d.join(cli_name);
                if g.is_file() && c.is_file() {
                    return Some((g, c));
                }
            }
        }
        None
    }

    fn live_bridge() -> Option<(u16, String, PathBuf)> {
        let mut guard = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = guard.as_mut() {
            match st.child.try_wait() {
                Ok(None) => return Some((st.port, st.token.clone(), st.project.clone())),
                _ => {
                    *guard = None;
                }
            }
        }
        None
    }

    fn gen_token() -> String {
        let mut h = Sha256::new();
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
        h.update(format!("{nanos}:{}:{seq}", std::process::id()).as_bytes());
        format!("{:x}", h.finalize())
    }

    fn run_cli(cli: &Path, args: &[String], token: Option<&str>, stdin_jsonl: Option<&str>) -> Result<Vec<Value>, (u16, String)> {
        let mut cmd = Command::new(cli);
        cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
        if stdin_jsonl.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        if let Some(tok) = token {
            cmd.env("FILMCRAFT_CONTROL_TOKEN", tok);
        }
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd.spawn().map_err(|e| (500, format!("Could not run filmcraft-cli: {}", video::why(&e))))?;
        if let Some(input) = stdin_jsonl {
            if let Some(mut sin) = child.stdin.take() {
                let _ = sin.write_all(input.as_bytes());
            }
        }
        let out = child.wait_with_output().map_err(|e| (500, format!("FilmCraft CLI failed: {}", video::why(&e))))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            let msg = stderr.trim();
            let fallback = stdout.trim();
            return Err((502, format!("FilmCraft error: {}", if !msg.is_empty() { msg } else { fallback })));
        }
        let mut lines = Vec::new();
        for l in stdout.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if let Ok(v) = serde_json::from_str::<Value>(l) {
                lines.push(v);
            }
        }
        Ok(lines)
    }

    fn bridge_jsonl(cli: &Path, port: u16, token: &str, script: &str) -> Result<Vec<Value>, (u16, String)> {
        let args = vec!["--bridge".into(), format!("127.0.0.1:{port}"), "--compact".into(), "run".into(), "-".into()];
        let mut last_err = (502, "Could not connect to FilmCraft bridge.".to_string());
        for _ in 0..8 {
            match run_cli(cli, &args, Some(token), Some(script)) {
                Ok(v) => return Ok(v),
                Err(e) => {
                    last_err = e;
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
        Err(last_err)
    }

    fn clip_cmds(seq: &edit::Seq, item_ids: &[i64], _srt_path: Option<&Path>) -> Vec<Value> {
        let mut cmds = Vec::new();
        let secs = |f: i64| (f as f64 / edit::FPS as f64 * 1000.0).round() / 1000.0;
        let v_names = ["Footage", "Infographics", "Callouts"];
        let a_names = ["Narration", "SFX", "Ambience", "Music"];
        for (ti, clips) in seq.video.iter().enumerate() {
            let track = format!("V{}", ti + 1);
            if let Some(&tname) = v_names.get(ti) {
                cmds.push(json!({"id": "timeline.setTrack", "params": {"track": track, "name": tname}}));
            }
            for c in clips {
                if let Some(&item) = item_ids.get(c.media) {
                    cmds.push(json!({
                        "id": "timeline.place",
                        "params": {
                            "item": item, "track": track, "seconds": secs(c.start), "insert": false,
                            "sourceIn": {"seconds": secs(c.inp)},
                            "duration": {"seconds": secs((c.end - c.start).max(1))},
                            "video": true, "audio": false
                        }
                    }));
                }
            }
        }
        for (ti, clips) in seq.audio.iter().enumerate() {
            let track = format!("A{}", ti + 1);
            let vol_db = match ti {
                0 => 0.0,
                1 => -6.0,
                2 => -16.0,
                _ => -18.0,
            };
            let tname = a_names.get(ti).copied().unwrap_or("Audio");
            if ti > 0 && !clips.is_empty() {
                cmds.push(json!({"id": "timeline.setTrack", "params": {"track": track, "name": tname, "volumeDb": vol_db}}));
            } else {
                cmds.push(json!({"id": "timeline.setTrack", "params": {"track": track, "name": tname}}));
            }
            for c in clips {
                if let Some(&item) = item_ids.get(c.media) {
                    cmds.push(json!({
                        "id": "timeline.place",
                        "params": {
                            "item": item, "track": track, "seconds": secs(c.start), "insert": false,
                            "sourceIn": {"seconds": secs(c.inp)},
                            "duration": {"seconds": secs((c.end - c.start).max(1))},
                            "video": false, "audio": true
                        }
                    }));
                }
            }
        }
        for m in &seq.marks {
            cmds.push(json!({
                "id": "markers.add",
                "params": {"target": "program", "time": m.start * TICKS_PER_FRAME, "name": m.name, "comment": m.comment}
            }));
        }
        cmds
    }

    fn write_srt(out_dir: &Path, v: &Value) -> Option<PathBuf> {
        let s = v["files"]["subtitles-youtube.srt"].as_str()?;
        if s.trim().is_empty() {
            return None;
        }
        let p = out_dir.join("subtitles-youtube.srt");
        let norm = s.replace("\r\n", "\n").replace('\n', "\r\n");
        write_atomic(&p, norm.as_bytes()).ok()?;
        Some(p)
    }

    fn build_project(cli: &Path, seq: &edit::Seq, paths: &[PathBuf], extras: &[PathBuf], srt: Option<&Path>, proj: &Path) -> Result<(usize, usize), (u16, String)> {
        if proj.is_file() {
            let _ = fs::copy(proj, proj.with_extension("prev.fcproj"));
            let _ = fs::remove_file(proj);
        }
        let path_strs: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
        let mut step1_cmds = vec![
            json!({"id": "file.newSequence", "params": {"name": seq.name, "width": 1920, "height": 1080, "fps": 30, "sampleRate": 48000, "video": 3, "audio": 4}}),
            json!({"id": "file.import", "params": {"paths": path_strs}}),
        ];
        if !extras.is_empty() {
            step1_cmds.push(json!({"id": "file.newBin", "params": {"name": "Extra B-Roll & Images"}}));
        }
        let step1 = step1_cmds.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n");
        let args1 = vec!["--compact".into(), "--save-as".into(), proj.display().to_string(), "run".into(), "-".into()];
        let res1 = run_cli(cli, &args1, None, Some(&step1))?;
        let item_ids: Vec<i64> = res1
            .get(1)
            .and_then(|v| v["result"]["items"].as_array())
            .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
            .unwrap_or_default();
        let extra_bin = res1.get(2).and_then(|v| v["result"]["bin"].as_i64());
        let mut cmds = clip_cmds(seq, &item_ids, srt);
        let placed = cmds.len();
        let extra_count = extras.len();
        if !extras.is_empty() {
            let extra_strs: Vec<String> = extras.iter().map(|p| p.display().to_string()).collect();
            let mut imp = json!({"paths": extra_strs});
            if let Some(bid) = extra_bin {
                imp["bin"] = json!(bid);
            }
            cmds.push(json!({"id": "file.import", "params": imp}));
        }
        cmds.push(json!({"id": "file.save", "params": {"path": proj.display().to_string()}}));
        let step2 = cmds.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n");
        let args2 = vec!["--project".into(), proj.display().to_string(), "--save".into(), "--compact".into(), "run".into(), "-".into()];
        let _ = run_cli(cli, &args2, None, Some(&step2))?;
        Ok((placed, extra_count))
    }

    pub fn status() -> Value {
        let bins = find_bins();
        let bridge = live_bridge();
        json!({
            "installed": bins.is_some(),
            "dir": bins.as_ref().and_then(|(g, _)| g.parent()).map(|p| p.display().to_string()),
            "running": bridge.is_some(),
            "port": bridge.as_ref().map(|(p, _, _)| *p),
            "project": bridge.as_ref().map(|(_, _, pr)| pr.display().to_string()),
        })
    }

    pub fn open(root: &Path, v: &Value) -> Result<Value, (u16, String)> {
        let (gui, cli) = find_bins().ok_or((404, "FilmCraft is not installed. Put FilmCraft in LocalAppData\\Programs\\FilmCraft.".into()))?;
        let (_, d) = edit::video_dir(root, v)?;
        let (seq, paths) = edit::sequence_paths(root, &d, v)?;
        let extras = edit::extra_broll(&d, &paths);
        let out_dir = d.join(video::SUBS[7]);
        fs::create_dir_all(&out_dir).map_err(|e| (500, format!("Could not open 08 Premiere: {}", video::why(&e))))?;
        let srt = write_srt(&out_dir, v);
        let proj = out_dir.join("project.fcproj");
        let (placed, extra_imported) = build_project(&cli, &seq, &paths, &extras, srt.as_deref(), &proj)?;
        let proj_str = proj.display().to_string();
        if let Some((port, token, _)) = live_bridge() {
            let script = json!({"id": "file.open", "params": {"path": proj_str}}).to_string();
            let _ = bridge_jsonl(&cli, port, &token, &script)?;
            if let Ok(mut guard) = BRIDGE.lock() {
                if let Some(st) = guard.as_mut() {
                    st.project = proj.clone();
                }
            }
            return Ok(json!({"ok": true, "running": true, "port": port, "project": proj_str, "placed": placed, "extra_imported": extra_imported, "reused": true}));
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| (500, format!("Could not allocate bridge port: {}", video::why(&e))))?;
        let port = listener.local_addr().map_err(|e| (500, video::why(&e)))?.port();
        drop(listener);
        let token = gen_token();
        let child = Command::new(&gui)
            .arg("--control").arg(port.to_string())
            .arg("--no-recover")
            .arg(&proj)
            .env("FILMCRAFT_CONTROL_PORT", port.to_string())
            .env("FILMCRAFT_CONTROL_TOKEN", &token)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn()
            .map_err(|e| (500, format!("Could not launch FilmCraft: {}", video::why(&e))))?;
        if let Ok(mut guard) = BRIDGE.lock() {
            *guard = Some(BridgeState { child, port, token, project: proj.clone() });
        }
        Ok(json!({"ok": true, "running": true, "port": port, "project": proj_str, "placed": placed, "extra_imported": extra_imported, "reused": false}))
    }

    fn collect_items(node: &Value, map: &mut std::collections::HashMap<String, i64>) {
        if let (Some(name), Some(id)) = (node["name"].as_str(), node["item"].as_i64()) {
            map.insert(name.to_string(), id);
        }
        if let Some(arr) = node["children"].as_array() {
            for ch in arr {
                collect_items(ch, map);
            }
        }
    }

    pub fn sync(root: &Path, v: &Value) -> Result<Value, (u16, String)> {
        let (_, cli) = find_bins().ok_or((404, "FilmCraft is not installed.".into()))?;
        let (port, token, proj) = live_bridge().ok_or((409, "FilmCraft live bridge is not running. Click Open in FilmCraft first.".into()))?;
        let (_, d) = edit::video_dir(root, v)?;
        let (seq, paths) = edit::sequence_paths(root, &d, v)?;
        let out_dir = d.join(video::SUBS[7]);
        let srt = write_srt(&out_dir, v);

        // Inspect live project bins so we hot-replace existing items and only place newly added media.
        let insp_args = vec!["--bridge".into(), format!("127.0.0.1:{port}"), "--compact".into(), "inspect".into(), "project".into()];
        let insp = run_cli(&cli, &insp_args, Some(&token), None)?;
        let mut existing = std::collections::HashMap::new();
        if let Some(tree) = insp.first() {
            collect_items(&tree["root"], &mut existing);
        }
        let mut replace_paths = Vec::new();
        let mut new_indices = Vec::new();
        for (idx, p) in paths.iter().enumerate() {
            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if existing.contains_key(fname) {
                replace_paths.push(p.display().to_string());
            } else {
                new_indices.push(idx);
            }
        }
        let mut replaced = 0usize;
        if !replace_paths.is_empty() {
            replaced = replace_paths.len();
            let cmd = json!({"id": "file.import", "params": {"paths": replace_paths, "replace": true}}).to_string();
            let _ = bridge_jsonl(&cli, port, &token, &cmd)?;
        }
        let mut added = 0usize;
        if !new_indices.is_empty() {
            let new_paths: Vec<String> = new_indices.iter().map(|&i| paths[i].display().to_string()).collect();
            let imp_cmd = json!({"id": "file.import", "params": {"paths": new_paths}}).to_string();
            let imp_res = bridge_jsonl(&cli, port, &token, &imp_cmd)?;
            let ids: Vec<i64> = imp_res.first().and_then(|v| v["result"]["items"].as_array()).map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
            let mut item_by_idx = vec![0i64; paths.len()];
            for (pos, &orig_idx) in new_indices.iter().enumerate() {
                if let Some(&id) = ids.get(pos) {
                    item_by_idx[orig_idx] = id;
                }
            }
            let new_set: std::collections::HashSet<usize> = new_indices.into_iter().collect();
            let mut place_cmds = Vec::new();
            let secs = |f: i64| (f as f64 / edit::FPS as f64 * 1000.0).round() / 1000.0;
            for (ti, clips) in seq.video.iter().enumerate() {
                let track = format!("V{}", ti + 1);
                for c in clips.iter().filter(|c| new_set.contains(&c.media)) {
                    place_cmds.push(json!({"id": "timeline.place", "params": {"item": item_by_idx[c.media], "track": track, "seconds": secs(c.start), "insert": false, "sourceIn": {"seconds": secs(c.inp)}, "duration": {"seconds": secs((c.end - c.start).max(1))}, "video": true, "audio": false}}));
                }
            }
            for (ti, clips) in seq.audio.iter().enumerate() {
                let track = format!("A{}", ti + 1);
                for c in clips.iter().filter(|c| new_set.contains(&c.media)) {
                    place_cmds.push(json!({"id": "timeline.place", "params": {"item": item_by_idx[c.media], "track": track, "seconds": secs(c.start), "insert": false, "sourceIn": {"seconds": secs(c.inp)}, "duration": {"seconds": secs((c.end - c.start).max(1))}, "video": false, "audio": true}}));
                }
            }
            if !place_cmds.is_empty() {
                added = place_cmds.len();
                let script = place_cmds.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n");
                let _ = bridge_jsonl(&cli, port, &token, &script)?;
            }
        }
        let extras: Vec<String> = edit::extra_broll(&d, &paths)
            .into_iter()
            .filter(|p| !existing.contains_key(p.file_name().and_then(|n| n.to_str()).unwrap_or("")))
            .map(|p| p.display().to_string())
            .collect();
        let extra_added = extras.len();
        if !extras.is_empty() {
            let imp = json!({"id": "file.import", "params": {"paths": extras}}).to_string();
            let _ = bridge_jsonl(&cli, port, &token, &imp);
        }
        let _ = srt;
        let hide_cmd = json!({"id": "captions.hideAll", "params": {}}).to_string();
        let _ = bridge_jsonl(&cli, port, &token, &hide_cmd);
        let save_cmd = json!({"id": "file.save", "params": {"path": proj.display().to_string()}}).to_string();
        let _ = bridge_jsonl(&cli, port, &token, &save_cmd)?;
        Ok(json!({"ok": true, "replaced": replaced, "added": added, "extra_added": extra_added, "project": proj.display().to_string()}))
    }

    pub fn export(root: &Path, v: &Value) -> Result<Value, (u16, String)> {
        let (_, cli) = find_bins().ok_or((404, "FilmCraft is not installed.".into()))?;
        let (_, d) = edit::video_dir(root, v)?;
        let out_dir = d.join(video::SUBS[7]);
        fs::create_dir_all(&out_dir).map_err(|e| (500, format!("Could not open 08 Premiere: {}", video::why(&e))))?;
        let proj = out_dir.join("project.fcproj");
        if !proj.is_file() {
            return Err((404, "No project.fcproj found yet. Click Open in FilmCraft first.".into()));
        }
        let out_mp4 = video::free_path(&out_dir, "filmcraft-final.mp4", |p| p.exists());
        let fname = out_mp4.file_name().and_then(|n| n.to_str()).unwrap_or("filmcraft-final.mp4").to_string();
        if let Some((port, token, _)) = live_bridge() {
            let cmd = json!({"id": "file.exportMedia", "params": {"path": out_mp4.display().to_string(), "format": "h264", "hardwareEncoding": "auto", "wait": true}}).to_string();
            let _ = bridge_jsonl(&cli, port, &token, &cmd)?;
        } else {
            let args = vec![
                "--project".into(), proj.display().to_string(),
                "--compact".into(),
                "export".into(), out_mp4.display().to_string(),
                "--format".into(), "h264".into(),
            ];
            let _ = run_cli(&cli, &args, None, None)?;
        }
        Ok(json!({"ok": true, "file": fname, "path": out_mp4.display().to_string(), "dir": out_dir.display().to_string()}))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn token_is_64_hex_chars_and_cmds_map_tracks() {
            let tok = gen_token();
            assert_eq!(tok.len(), 64);
            assert!(tok.chars().all(|c| c.is_ascii_hexdigit()));
            let seq = edit::Seq {
                name: "Test".into(),
                frames: 300,
                media: vec![
                    edit::Media { name: "a.mp4".into(), url: "".into(), frames: 150, kind: edit::Kind::Video },
                    edit::Media { name: "b.mp3".into(), url: "".into(), frames: 150, kind: edit::Kind::Audio { rate: 48000, channels: 2 } },
                ],
                video: vec![vec![edit::Clip { media: 0, start: 0, end: 90, inp: 0 }], vec![], vec![]],
                audio: vec![vec![edit::Clip { media: 1, start: 0, end: 90, inp: 0 }]],
                marks: vec![edit::Mark { name: "ACT 1".into(), comment: "Intro".into(), start: 30, end: None }],
            };
            let cmds = clip_cmds(&seq, &[10, 11], None);
            let places: Vec<&Value> = cmds.iter().filter(|c| c["id"] == "timeline.place").collect();
            let tracks: Vec<&Value> = cmds.iter().filter(|c| c["id"] == "timeline.setTrack").collect();
            let marks: Vec<&Value> = cmds.iter().filter(|c| c["id"] == "markers.add").collect();
            assert_eq!(tracks.len(), 4);
            assert_eq!(tracks[0]["params"]["name"], "Footage");
            assert_eq!(places.len(), 2);
            assert_eq!(places[0]["params"]["track"], "V1");
            assert_eq!(places[1]["params"]["track"], "A1");
            assert_eq!(marks.len(), 1);
            assert_eq!(marks[0]["params"]["time"], 30 * TICKS_PER_FRAME);
        }
    }
}

fn first_run_setup(dir: &Path, c: &mut Config) {
    let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) else { return };
    let Ok(entries) = fs::read_dir(&exe_dir) else { return };
    let files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    let name_of = |p: &PathBuf| p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
    let profile_empty = c.profile["name"].as_str().is_none_or(|n| n.trim().is_empty());
    if profile_empty {
        if let Some(p) = files.iter().find(|p| { let n = name_of(p); n.starts_with("profil") && n.ends_with(".json") }) {
            if let Some(v) = fs::read(p).ok().filter(|b| b.len() < 64 * 1024).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object) {
                c.profile = v;
                let _ = save_config(dir, c);
            }
        }
    }
    if !dir.join("data.json").exists() {
        for p in files.iter().filter(|p| { let n = name_of(p); n.starts_with("content_") && (n.ends_with(".zip") || n.ends_with(".csv")) }) {
            if let Ok(b) = fs::read(p) {
                let _ = import(&b, &name_of(p), dir);
            }
        }
    }
}

fn import(bytes: &[u8], filename: &str, dir: &Path) -> Result<Vec<String>, String> {
    let _guard = DATA_JSON_LOCK.lock().unwrap();
    let mut data = load_data(dir);
    if !data.is_object() {
        data = json!({});
    }
    let mut found = Vec::new();
    if bytes.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| "The .zip file could not be opened.".to_string())?;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
            if !f.name().to_lowercase().ends_with(".csv") {
                continue;
            }
            let mut raw = Vec::new();
            (&mut f).take(MAX_CSV + 1).read_to_end(&mut raw).map_err(|e| e.to_string())?;
            if raw.len() as u64 > MAX_CSV {
                return Err("The contents of the .zip file are too large.".into());
            }
            if let Some(label) = parse_csv(&String::from_utf8_lossy(&raw), &mut data) {
                found.push(label);
            }
        }
    } else if let Some(label) = parse_csv(&String::from_utf8_lossy(bytes), &mut data) {
        found.push(label);
    }
    if found.is_empty() {
        return Ok(found);
    }
    if let Some(range) = date_range(filename) {
        data["range"] = json!(range);
    }
    data["imported_at"] = json!(now() * 1000);
    let bytes = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("data.json"), &bytes).map_err(|e| format!("Could not save the data: {e}"))?;
    Ok(found)
}

/// "Content 2024-08-25_2026-11-07 Channel.zip" -> "2024-08-25 to 2026-11-07"
fn date_range(name: &str) -> Option<String> {
    let b = name.as_bytes();
    let is_date = |s: &[u8]| {
        s.len() == 10
            && s.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
    };
    (0..b.len().saturating_sub(20)).find_map(|i| {
        let (a, sep, c) = (&b[i..i + 10], b[i + 10], &b[i + 11..i + 21]);
        (is_date(a) && sep == b'_' && is_date(c)).then(|| {
            format!("{} to {}", String::from_utf8_lossy(a), String::from_utf8_lossy(c))
        })
    })
}

fn num(s: &str) -> f64 {
    s.trim().replace(',', "").trim_end_matches('%').parse::<f64>().unwrap_or(0.0)
}

fn opt_num(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() { None } else { t.replace(',', "").trim_end_matches('%').parse::<f64>().ok() }
}

/// "Mar 14, 2026" -> "2026-03-14"; ISO dates pass through.
fn iso_date(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 10 && s.as_bytes()[4] == b'-' {
        return s.get(..10).unwrap_or("").to_string();
    }
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let parts: Vec<&str> = s.split([' ', ',']).filter(|p| !p.is_empty()).collect();
    if parts.len() == 3 {
        let m = MONTHS.iter().position(|m| parts[0].to_lowercase().starts_with(m));
        if let (Some(m), Ok(d), Ok(y)) = (m, parts[1].parse::<u32>(), parts[2].parse::<u32>()) {
            return format!("{y:04}-{:02}-{d:02}", m + 1);
        }
    }
    String::new()
}

fn parse_csv(text: &str, data: &mut Value) -> Option<String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut rdr = csv::ReaderBuilder::new().flexible(true).from_reader(text.as_bytes());
    let headers: Vec<String> = rdr.headers().ok()?.iter().map(|h| h.trim().to_string()).collect();
    let rows: Vec<Vec<String>> = rdr
        .records()
        .filter_map(|r| r.ok())
        .map(|r| r.iter().map(|c| c.to_string()).collect())
        .collect();
    let lower: Vec<String> = headers.iter().map(|h| h.to_lowercase()).collect();
    let find = |pred: &dyn Fn(&str) -> bool| lower.iter().position(|h| pred(h));
    fn cell(row: &[String], idx: Option<usize>) -> &str {
        idx.and_then(|i| row.get(i)).map(|s| s.as_str()).unwrap_or("")
    }

    let views = find(&|h| h == "views");
    let hours = find(&|h| h.starts_with("watch time"));
    let subs = find(&|h| h == "subscribers");
    let revenue = find(&|h| h.starts_with("estimated revenue"));
    let impressions = find(&|h| h.contains("impressions") && !h.contains("click"));
    let ctr = find(&|h| h.contains("click-through"));
    let first = lower.first()?.as_str();

    match first {
        "content" => {
            let title = find(&|h| h == "video title");
            let published = find(&|h| h.starts_with("video publish"));
            let duration = find(&|h| h == "duration");
            let mut videos = Vec::new();
            for row in &rows {
                let id = cell(row, Some(0));
                let rec = json!({
                    "t": cell(row, title).lines().next().unwrap_or("").trim().chars().take(140).collect::<String>(),
                    "d": iso_date(cell(row, published)),
                    "dur": num(cell(row, duration)),
                    "v": num(cell(row, views)),
                    "h": (num(cell(row, hours)) * 10.0).round() / 10.0,
                    "s": num(cell(row, subs)),
                    "rev": num(cell(row, revenue)),
                    "imp": num(cell(row, impressions)),
                    "ctr": num(cell(row, ctr)),
                });
                if id.eq_ignore_ascii_case("total") {
                    let mut t = json!({"views": rec["v"], "hours": rec["h"], "subs": rec["s"], "imp": rec["imp"], "ctr": rec["ctr"]});
                    if revenue.is_some() {
                        t["revenue"] = rec["rev"].clone();
                    }
                    data["totals"] = t;
                } else if !id.is_empty() {
                    videos.push(rec);
                }
            }
            if let Some(i) = revenue {
                let h = &headers[i];
                // Only a short alphabetic code (IDR, USD) is kept, because the UI
                // inserts it into the page.
                let code: String = match (h.find('('), h.rfind(')')) {
                    (Some(a), Some(b)) if a < b => h[a + 1..b].trim().to_string(),
                    _ => String::new(),
                };
                if !code.is_empty() && code.len() <= 5 && code.chars().all(|c| c.is_ascii_alphabetic()) {
                    data["currency"] = json!(code.to_ascii_uppercase());
                }
            }
            let n = videos.len();
            data["videos"] = json!(videos);
            Some(format!("{n} video"))
        }
        "date" if headers.len() == 2 && views.is_some() => {
            let mut daily: Vec<(String, f64)> = rows
                .iter()
                .map(|r| (iso_date(cell(r, Some(0))), num(cell(r, views))))
                .filter(|(d, _)| !d.is_empty())
                .collect();
            daily.sort_by(|a, b| a.0.cmp(&b.0));
            let n = daily.len();
            data["daily"] = json!(daily.into_iter().map(|(d, v)| json!([d, v])).collect::<Vec<_>>());
            Some(format!("daily views ({n} days)"))
        }
        "traffic source" | "geography" => {
            let mut list: Vec<Value> = rows
                .iter()
                .filter(|r| !cell(r, Some(0)).eq_ignore_ascii_case("total") && !cell(r, Some(0)).is_empty())
                .map(|r| {
                    json!({
                        "name": cell(r, Some(0)),
                        "views": num(cell(r, views)),
                        "hours": num(cell(r, hours)),
                        "rev": num(cell(r, revenue)),
                        "imp": num(cell(r, impressions)),
                        "ctr": opt_num(cell(r, ctr)),
                    })
                })
                .collect();
            list.sort_by(|a, b| b["views"].as_f64().unwrap_or(0.0).total_cmp(&a["views"].as_f64().unwrap_or(0.0)));
            if first == "geography" {
                data["geo"] = json!(list);
                Some("geography".into())
            } else {
                data["traffic"] = json!(list);
                Some("traffic sources".into())
            }
        }
        f if f.starts_with("viewer age") || f.starts_with("viewer gender") => {
            data["age"] = json!({"headers": headers, "rows": rows});
            Some("age and gender".into())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A browser keeps its connections open, so a request that waits for one of them to close waits for minutes.
    #[test]
    fn connections_that_open_together_are_all_answered() {
        use std::io::Write;
        for _ in 0..20 {
            let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
            let at = server.server_addr().to_ip().unwrap();
            let s = server.clone();
            std::thread::spawn(move || s.incoming_requests().for_each(|r| { let _ = r.respond(Response::from_string("ok")); }));
            let mut open: Vec<_> = (0..10).map(|_| std::net::TcpStream::connect(at).unwrap()).collect();
            for c in &mut open {
                c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                c.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            }
            for c in &mut open {
                assert!(c.read(&mut [0; 64]).expect("a request was left waiting") > 0);
            }
            drop(open);
            server.unblock();
        }
    }

    #[test]
    fn the_second_ai_takes_over_and_the_first_is_left_alone_for_a_while() {
        use std::cell::RefCell;
        let calls = RefCell::new(Vec::new());
        let run = |up: &'static [&'static str]| {
            calls.borrow_mut().clear();
            in_turn("test_a", Some("test_b"), |p| {
                calls.borrow_mut().push(p.to_string());
                if up.contains(&p) { Ok(p.to_string()) } else { Err(format!("{p} is down.")) }
            })
        };
        assert_eq!(run(&["test_a", "test_b"]).unwrap(), ("test_a".into(), String::new()));
        assert_eq!(run(&["test_b"]).unwrap(), ("test_b".into(), "test_a is down.".into()));
        assert_eq!(*calls.borrow(), ["test_a", "test_b"]);
        // It failed just now, so it is not asked again, unless it is the last chance.
        assert_eq!(run(&["test_a", "test_b"]).unwrap().0, "test_b");
        assert_eq!(*calls.borrow(), ["test_b"]);
        assert_eq!(run(&["test_a"]).unwrap(), ("test_a".into(), String::new()));
        assert_eq!(*calls.borrow(), ["test_b", "test_a"]);
        let e = run(&[]).unwrap_err();
        assert!(e.contains("test_a is down.") && e.contains("test_b is down."), "{e}");
        assert_eq!(in_turn("test_a", None, |p| Err::<(), _>(p.to_string())).unwrap_err(), "test_a");
    }

    #[test]
    fn claude_config_keeps_other_servers() {
        let dir = std::env::temp_dir().join(format!("terra-ccfg-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let f = dir.join("claude_desktop_config.json");
        fs::write(&f, r#"{"mcpServers":{"other":{"command":"x"}},"globalShortcut":"Ctrl+Space"}"#).unwrap();
        claude_add_server(&f, Path::new("C:\\T\\TerraMCP.exe")).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"]["terra-studio"]["command"], "C:\\T\\TerraMCP.exe");
        assert_eq!(v["globalShortcut"], "Ctrl+Space");
        fs::write(&f, "{broken").unwrap();
        assert!(claude_add_server(&f, Path::new("x")).is_err());
        assert_eq!(fs::read_to_string(&f).unwrap(), "{broken");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_inbox_goes_to_front_of_ideas_once() {
        let dir = std::env::temp_dir().join(format!("terra-inbox-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("claude-inbox.json"), r#"{"ideas":[{"title":"Epicyon: Biggest Dog","subject":"Epicyon"},{"title":"Old one","subject":"X"}],"briefs":[{"kind":"quote","title":"Reaches Its Limit","detail":"and that is where the evidence reaches its limit","seconds":6,"quote":"And that is where the evidence reaches its limit."}]}"#).unwrap();
        let mut all = json!({
            "ideas":{"at":1,"data":{"ideas":[{"title":"Old one","subject":"X"}],"want":1}},
            "plans":{"data":[{"id":"v1","title":"Peking Man","status":"edit"}]}
        });
        assert_eq!(take_claude_inbox(&dir, &mut all), 2);
        assert_eq!(all["ideas"]["data"]["ideas"][0]["title"], "Epicyon: Biggest Dog");
        assert_eq!(all["ideas"]["data"]["want"], 2);
        assert_eq!(all["work"]["data"]["v1"]["briefs"]["list"].as_array().unwrap().len(), 1);
        assert_eq!(all["work"]["data"]["v1"]["briefs"]["list"][0]["kind"], "quote");
        assert!(!dir.join("claude-inbox.json").exists());
        assert_eq!(take_claude_inbox(&dir, &mut all), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("terra-main-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn claude_inbox_survives_a_failed_save_and_a_leftover_take() {
        let dir = tmp("inbox-keep");
        let two = r#"{"packages":[{"video_id":"new","pick":"One","topic":"a"},{"video_id":"new","pick":"Two","topic":"b"}]}"#;
        fs::write(dir.join("claude-inbox.json"), two).unwrap();
        // last.json cannot be written while a folder has its name.
        fs::create_dir_all(dir.join("last.json/x")).unwrap();
        take_claude_inbox(&dir, &mut json!({}));
        assert!(dir.join("claude-inbox.taking").exists());
        fs::remove_dir_all(dir.join("last.json")).unwrap();
        // Next time the leftover is applied and saved, together with what came in since.
        fs::write(dir.join("claude-inbox.json"), r#"{"ideas":[{"title":"Later"}]}"#).unwrap();
        let mut all = json!({});
        assert_eq!(take_claude_inbox(&dir, &mut all), 3);
        assert!(!dir.join("claude-inbox.taking").exists());
        let saved = store::read(&dir, "last.json").unwrap();
        assert_eq!(saved, all);
        // Two new videos in the same second stay two videos.
        let plans = saved["plans"]["data"].as_array().unwrap();
        assert_eq!(plans.len(), 2);
        assert_eq!(saved["work"]["data"].as_object().unwrap().len(), 2);
        assert!(plans.iter().all(|p| thumb_stem(p["id"].as_str().unwrap()).is_some()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn byte_ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some(Ok((0, 99))));
        assert_eq!(parse_range("bytes=10-19", 100), Some(Ok((10, 19))));
        assert_eq!(parse_range("bytes=90-500", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=-10", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=100-", 100), Some(Err(())));
        assert_eq!(parse_range("bytes=5-2", 100), Some(Err(())));
        assert_eq!(parse_range("bytes=0-", 0), Some(Err(())));
        assert_eq!(parse_range("items=0-1", 100), None);
        assert_eq!(parse_range("bytes=0-1,5-6", 100), None);
    }

    #[test]
    fn replacing_a_shot_keeps_the_old_files() {
        let d = tmp("shot");
        let (img, vid) = (d.join(video::SUBS[2]), d.join(video::SUBS[3]));
        fs::create_dir_all(&img).unwrap();
        fs::create_dir_all(&vid).unwrap();
        fs::write(img.join("shot-3.png"), "paid image").unwrap();
        fs::write(vid.join("clip-3.mp4"), "flow clip").unwrap();
        replace_shot_file(&d, "3", &vid.join("shot-3.mp4"), b"new").unwrap();
        assert_eq!(fs::read(vid.join("shot-3.mp4")).unwrap(), b"new");
        assert_eq!(fs::read(img.join("_removed/shot-3.png")).unwrap(), b"paid image");
        assert_eq!(fs::read(vid.join("_replaced/clip-3.mp4")).unwrap(), b"flow clip");
        assert!(!img.join("shot-3.png").exists() && !vid.join("clip-3.mp4").exists());
        // Same name again: the first attachment is kept too.
        replace_shot_file(&d, "3", &vid.join("shot-3.mp4"), b"newer").unwrap();
        assert_eq!(fs::read(vid.join("_removed/shot-3.mp4")).unwrap(), b"new");
        let _ = fs::remove_dir_all(&d);
    }

    /// Runs the real request handler on a free port, with its own data folder.
    fn serve(dir: &Path) -> String {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let (cfg, seen) = (Mutex::new(Config::default()), AtomicU64::new(0));
            for req in server.incoming_requests() {
                handle(req, port, &cfg, &dir, &seen);
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    fn call(method: &str, url: &str, body: &[u8]) -> (u16, Value) {
        let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
        let r = match agent.request(method, url).set("X-Terra", "1").send_bytes(body) {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(e) => panic!("{e}"),
        };
        (r.status(), r.into_json().unwrap_or(Value::Null))
    }

    #[test]
    fn restore_keeps_a_copy_and_brings_back_every_setting() {
        let dir = tmp("restore");
        let base = serve(&dir);
        let save = json!({"key": "work", "value": {"at": 1, "data": {"v1": {"topic": "now"}}}}).to_string();
        assert_eq!(call("POST", &format!("{base}/api/last"), save.as_bytes()).0, 200);
        let backup = json!({
            "app": "terra-studio", "version": 2,
            "settings": {"eleven_model": "eleven_v3", "gemini_tts_model": "gemini-tts-x", "voicestudio_model": "vs1", "effort": "high"},
            "last": {"work": {"at": 2, "data": {"v1": {"topic": "restored"}}}}
        });
        assert_eq!(call("POST", &format!("{base}/api/restore"), backup.to_string().as_bytes()).0, 200);
        assert_eq!(call("GET", &format!("{base}/api/last"), b"").1["work"]["data"]["v1"]["topic"], "restored");
        let set = call("GET", &format!("{base}/api/backup"), b"").1["settings"].clone();
        assert_eq!(set["eleven_model"], "eleven_v3");
        assert_eq!(set["gemini_tts_model"], "gemini-tts-x");
        assert_eq!(set["voicestudio_model"], "vs1");
        let old = fs::read_dir(store::backups_dir(&dir)).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("last-before-restore-")).unwrap();
        assert!(fs::read_to_string(old.path()).unwrap().contains("now"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_more_than_two_megabytes_works() {
        let dir = tmp("big");
        let base = serve(&dir);
        let big = json!({"key": "work", "value": {"at": 1, "data": {"v1": {"notes": "x".repeat(3 * 1024 * 1024)}}}}).to_string();
        assert_eq!(call("POST", &format!("{base}/api/last"), big.as_bytes()).0, 200);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refused_thumbnail_leaves_the_old_one() {
        let dir = tmp("thumb");
        let base = serve(&dir);
        let url = format!("{base}/api/thumb?id=v1");
        assert_eq!(call("POST", &url, b"\x89PNG\r\n\x1a\n0000").0, 200);
        assert_eq!(call("POST", &url, b"this is a text file").0, 400);
        assert!(dir.join("thumbs/v1.png").exists());
        assert_eq!(call("POST", &url, &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0, 0, 0, 0, 0]).0, 200);
        assert!(dir.join("thumbs/v1.jpg").exists() && !dir.join("thumbs/v1.png").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_is_sent_in_parts() {
        let dir = tmp("media");
        let f = dir.join("a.mp3");
        fs::write(&f, (0..=255u8).cycle().take(100_000).collect::<Vec<_>>()).unwrap();
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/", server.server_addr().to_ip().unwrap().port());
        let t = std::thread::spawn(move || {
            for _ in 0..2 {
                respond_media(server.recv().unwrap(), &f, "audio/mpeg");
            }
        });
        let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
        let r = agent.get(&url).set("Range", "bytes=99990-").call().unwrap();
        assert_eq!((r.status(), r.header("Content-Range")), (206, Some("bytes 99990-99999/100000")));
        let mut got = Vec::new();
        r.into_reader().read_to_end(&mut got).unwrap();
        assert_eq!(got, (0..=255u8).cycle().take(100_000).skip(99_990).collect::<Vec<_>>());
        let r = agent.get(&url).call().unwrap();
        assert_eq!((r.status(), r.header("Content-Length"), r.header("Accept-Ranges")), (200, Some("100000"), Some("bytes")));
        t.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn older_claude_choices_move_to_the_current_models() {
        assert_eq!(current_model("claude-opus-5-5"), "claude-opus-5-6");
        assert_eq!(current_model("claude-sonnet-5-5"), "claude-sonnet-5-6");
        assert!(MODELS.iter().all(|m| current_model(m) == *m));
        let mut c = Config::default();
        restore_settings(&mut c, &json!({"model": "claude-opus-5-5"}));
        assert_eq!(c.model, "claude-opus-5-6");
    }

    #[test]
    fn claude_inbox_applies_package_outline_script_and_seo() {
        let dir = std::env::temp_dir().join(format!("terra-inbox-full-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let payload = json!({
            "packages": [{
                "video_id": "new",
                "topic": "Amphicyon",
                "titles": ["Amphicyon: The 1,300 lb Bear-Dog Predator"],
                "pick": "Amphicyon: The 1,300 lb Bear-Dog Predator",
                "thumb": "BEAR-DOG GIANT",
                "hook": "Millions of years ago, Amphicyon ruled the Miocene plains.",
                "why": "High scale predator fit"
            }],
            "outlines": [{
                "video_id": "active",
                "title": "Amphicyon: The 1,300 lb Bear-Dog Predator",
                "cold_open": "Fog drifted across the Miocene savanna.",
                "flow_style": "BBC Earth natural light 16:9",
                "acts": [{"name": "Act 1", "words": 800, "beats": ["Fossil discovery"]}]
            }],
            "scripts": [{
                "video_id": "active",
                "title": "Amphicyon: The 1,300 lb Bear-Dog Predator",
                "narration": [{"act": "Act 1", "text": "Amphicyon weighed up to 1,300 pounds."}]
            }],
            "seos": [{
                "video_id": "active",
                "description": "00:00 Cold Open",
                "tags": ["amphicyon", "bear-dog"]
            }]
        });
        fs::write(dir.join("claude-inbox.json"), payload.to_string()).unwrap();
        let mut all = json!({});
        assert_eq!(take_claude_inbox(&dir, &mut all), 4);
        let pid = all["plans"]["data"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(all["plans"]["data"][0]["status"], "rekam");
        assert_eq!(all["work"]["data"][&pid]["topic"], "Amphicyon");
        assert_eq!(all["work"]["data"][&pid]["seo"]["description"], "00:00 Cold Open");
        assert_eq!(all[format!("o:{pid}")]["data"]["flow_style"], "BBC Earth natural light 16:9");
        assert_eq!(all[format!("n:{pid}")]["data"]["planId"], pid);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn currency_header_is_sanitised() {
        let csv = |h: &str| format!("Content,Video title,Views,{h}\nTotal,,10,5\nabc,Hi,10,5\n");
        let mut d = json!({});
        parse_csv(&csv("Estimated revenue (IDR)"), &mut d).unwrap();
        assert_eq!(d["currency"], "IDR");
        let mut d = json!({});
        parse_csv(&csv("Estimated revenue (<img src=x onerror=alert(1)>)"), &mut d).unwrap();
        assert!(d["currency"].is_null());
        let mut d = json!({});
        parse_csv(&csv("Estimated revenue) (USD"), &mut d).unwrap();
        assert!(d["currency"].is_null());
        assert_eq!(d["videos"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn hex_round_trip_and_plain_config() {
        assert_eq!(from_hex(&to_hex(&[0, 15, 255])), Some(vec![0, 15, 255]));
        assert_eq!(from_hex("abc"), None);
        let dir = std::env::temp_dir().join(format!("ts-test-{}", now()));
        fs::create_dir_all(&dir).unwrap();
        let c = Config { api_key: "sk-ant-x".into(), ..Default::default() };
        save_config(&dir, &c).unwrap();
        assert_eq!(load_config(&dir).api_key, "sk-ant-x");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retired_kie_provider_falls_back_to_a_working_choice() {
        let dir = std::env::temp_dir().join(format!("ts-kie-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let load = |extra: &str| {
            let old = format!(r#"{{"provider":"kie","image_provider":"kie","clip_provider":"kie","kie_key_dpapi":"abcd","kie_model":"claude-sonnet-5-5"{extra}}}"#);
            fs::write(dir.join("config.json"), old).unwrap();
            load_config(&dir)
        };

        // No other key: copy-paste mode, and Settings gets no value its menu lacks.
        let c = load("");
        assert_eq!((c.provider.as_str(), c.image_provider.as_str(), c.clip_provider.as_str()), ("", "", ""));
        assert_eq!(active_provider(&c), "");
        assert_eq!(flow::image_provider(&c), "gemini");
        assert_eq!(flow::clip_provider(&c), "flow");

        // Another saved key is kept and used.
        let c = load(r#","gemini_key":"AIza-x""#);
        assert_eq!(c.gemini_key, "AIza-x");
        assert_eq!(active_provider(&c), "gemini");

        // The next save drops every trace of KIE.ai from the file.
        save_config(&dir, &c).unwrap();
        assert!(!fs::read_to_string(dir.join("config.json")).unwrap().contains("kie"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn base64_decodes_audio_payloads() {
        assert_eq!(base64_decode("SUQzBAAA").as_deref(), Some(&b"ID3\x04\x00\x00"[..]));
        assert_eq!(base64_decode("//uQ").as_deref(), Some(&[0xFF, 0xFB, 0x90][..]));
        assert_eq!(base64_decode("TQ==").as_deref(), Some(&b"M"[..]));
        assert_eq!(base64_decode("TWE=").as_deref(), Some(&b"Ma"[..]));
        assert_eq!(base64_decode("TW\r\nFu").as_deref(), Some(&b"Man"[..]));
        assert_eq!(base64_decode("_-8").as_deref(), Some(&[0xFF, 0xEF][..]));
        assert_eq!(base64_decode("").as_deref(), Some(&b""[..]));
        assert_eq!(base64_decode("a*b"), None);
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert_eq!(base64_encode(b"Ma"), "TWE=");
    }

    #[test]
    fn inspect_image_geometry_reads_png_and_jpeg_dimensions() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        png.extend_from_slice(&1920u32.to_be_bytes());
        png.extend_from_slice(&1080u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        assert_eq!(inspect_image_geometry(&png), (1920, 1080, "png"));

        let jpg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 8, 0x02, 0xD0, 0x05, 0x00, 0x03, 0xFF, 0xD9];
        assert_eq!(inspect_image_geometry(&jpg), (1280, 720, "jpg"));
        assert_eq!(inspect_image_geometry(b"not-an-image"), (0, 0, "bin"));
    }

    #[test]
    fn build_documentary_shot_prompt_includes_visual_bible() {
        let bible = json!({
            "species": "Amphicyon ingens",
            "appearance": "massive bear-dog with slate-brown fur and scars",
            "lighting": "misty golden dusk light",
            "palette": "ochre and mossy slate"
        });
        let p = build_documentary_shot_prompt("Predator stalking across plains", "Amphicyon", "natural light", Some(&bible));
        assert!(p.contains("Amphicyon ingens"));
        assert!(p.contains("slate-brown fur and scars"));
        assert!(p.contains("Predator stalking across plains"));
    }

    #[test]
    fn hero_ref_slot_stem_and_combined_bible() {
        assert_eq!(hero_ref_slot_stem("primary"), "_hero-ref");
        assert_eq!(hero_ref_slot_stem("secondary"), "_hero-ref-secondary");
        assert_eq!(hero_ref_slot_stem("environment"), "_hero-ref-environment");
        assert_eq!(normalize_bible_slot("both"), "both");
        assert_eq!(normalize_bible_slot("unknown"), "primary");
        let b = json!({
            "slots": {
                "primary": {"species": "Enhydriodon", "appearance": "200kg otter", "lighting": "dawn mist"},
                "secondary": {"species": "Early hominin", "appearance": "upright hominid", "lighting": "dawn mist"}
            }
        });
        let combined = build_ref_bible_for_shot(&b, "both");
        assert!(combined["species"].as_str().unwrap_or("").contains("Enhydriodon"));
        assert!(combined["species"].as_str().unwrap_or("").contains("Early hominin"));
        assert!(combined["appearance"].as_str().unwrap_or("").contains("Co-subject"));
    }

    #[test]
    fn bible_library_save_apply_and_delete_roundtrip() {
        let base = std::env::temp_dir().join(format!("terra-test-bible-lib-{}-{}", now(), std::process::id()));
        let folder = "2026-12-20 Test Biome Episode";
        let vimg = pack::root(&base).join(folder).join(video::SUBS[2]);
        fs::create_dir_all(&vimg).unwrap();
        let png = b"\x89PNG\r\n\x1a\n".to_vec();
        fs::write(vimg.join("_hero-ref-environment.png"), &png).unwrap();

        let (entry, all) = save_bible_lib_entry(&base, &json!({
            "folder": folder,
            "slot": "environment",
            "species": "Pliocene Riverbank",
            "appearance": "foggy muddy reeds and dark basalt cliffs",
            "lighting": "overcast natural history daylight",
            "palette": "slate green and ochre"
        })).unwrap();
        assert_eq!(all.len(), 1);
        let id = entry["id"].as_str().unwrap();
        assert_eq!(id, "environment-pliocene-riverbank");
        assert!(bible_lib_dir(&base).join(entry["file"].as_str().unwrap()).is_file());

        let folder2 = "2026-12-27 Second Episode";
        let applied = apply_bible_lib_entry(&base, &json!({
            "folder": folder2,
            "slot": "environment",
            "id": id
        })).unwrap();
        assert_eq!(applied["file"].as_str().unwrap(), "_hero-ref-environment.png");
        assert!(pack::root(&base).join(folder2).join(video::SUBS[2]).join("_hero-ref-environment.png").is_file());

        let after = delete_bible_lib_entry(&base, id).unwrap();
        assert!(after.is_empty());
        assert!(!bible_lib_dir(&base).join(entry["file"].as_str().unwrap()).is_file());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn usage_sums_fallback_attempts() {
        let r = json!({"usage": {"input_tokens": 5, "output_tokens": 7,
            "iterations": [{"input_tokens": 100, "output_tokens": 0}, {"input_tokens": 5, "output_tokens": 7}]}});
        assert_eq!(usage(&r), json!({"input_tokens": 105, "output_tokens": 7}));
        assert_eq!(usage(&json!({"usage": {"input_tokens": 1, "output_tokens": 2}})), json!({"input_tokens": 1, "output_tokens": 2}));
    }

    #[test]
    fn audio_urls_cannot_leave_the_narration_folders() {
        let base = std::env::temp_dir().join(format!("terra-test-audio-{}", std::process::id()));
        let app = base.as_path();
        for bad in ["..%2F..%2Fsecret.mp3", "../x.mp3", "%2e%2e/x.mp3", "a/b/c.mp3", "x.exe", "2026-11-20%20Smilodon/..%2Fx.mp3",
            "..%5Cx.mp3", "2026-11-20%20Smilodon/x.mp3%3Aevil", "x.mp3%00", "", "/x.mp3"] {
            assert_eq!(audio_path(app, bad), None, "{bad:?}");
        }
        assert!(audio_path(app, "smilodon-1731480000.mp3").is_some_and(|p| p.ends_with("smilodon-1731480000.mp3")));
        assert!(audio_path(app, "smilodon-1731480000.wav").is_some_and(|p| p.ends_with("smilodon-1731480000.wav")));

        let dl = base.join("Downloads");
        let narr = pack::root_in(&dl).join("2026-11-20 Smilodon").join(video::NARR);
        fs::create_dir_all(narr.join(video::OLDER)).unwrap();
        fs::write(narr.join(video::OLDER).join("x-1731480000.mp3"), "old").unwrap();
        fs::write(narr.join("voice-over-1731490000.mp3"), "new").unwrap();
        assert_eq!(audio_in(&dl, "2026-11-20%20Smilodon/x-1731480000.mp3"), Some(narr.join(video::OLDER).join("x-1731480000.mp3")));
        assert_eq!(audio_in(&dl, "2026-11-20%20Smilodon/voice-over-1731490000.mp3"), Some(narr.join("voice-over-1731490000.mp3")));
        assert_eq!(audio_in(&dl, "2026-11-20%20Smilodon/missing-1731480000.mp3"), None);
        assert_eq!(audio_in(&dl, "2026-11-20%20Smilodon%2F..%2F..%2F/x-1731480000.mp3"), None);
        assert_eq!(audio_in(&dl, "smilodon-1731480000.mp3"), Some(dl.join("smilodon-1731480000.mp3")));

        let imgs = pack::root_in(&dl).join("2026-11-20 Smilodon").join(video::SUBS[2]);
        fs::create_dir_all(&imgs).unwrap();
        fs::write(imgs.join("shot-1-1.png"), b"PNG").unwrap();
        assert_eq!(vmedia_path(&dl, "2026-11-20%20Smilodon/03%20Images/shot-1-1.png").map(|x| x.1), Some("image/png"));
        assert!(vmedia_path(&dl, "2026-11-20%20Smilodon/01%20Script/secret.txt").is_none());
        assert!(vmedia_path(&dl, "2026-11-20%20Smilodon/03%20Images/..%2Fevil.png").is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn video_thumbnails_stay_in_their_folder() {
        let base = std::env::temp_dir().join(format!("terra-test-vthumb-{}", std::process::id()));
        let dl = base.join("Downloads");
        let tdir = pack::root_in(&dl).join("2026-11-20 Smilodon").join(video::SUBS[5]);
        for bad in ["..%2F..%2Fsecret.jpg", "../x.jpg", "%2e%2e/x.jpg", "2026-11-20%20Smilodon/..%2Fx.jpg", "2026-11-20%20Smilodon/..%5Cx.jpg",
            "2026-11-20%20Smilodon%2F..%2F..%2F/x.jpg", "2026-11-20%20Smilodon/x.jpg%3Aevil", "2026-11-20%20Smilodon/x.jpg%00",
            "2026-11-20%20Smilodon/notes.txt", "2026-11-20%20Smilodon/take.mp3", "2026-11-20%20Smilodon/x", "2026-11-20%20Smilodon/sub/x.jpg",
            "x.jpg", "", "/x.jpg", "..%2F2026-11-20%20Smilodon/x.jpg", "2026-11-20%20Smilodon/con.jpg", "2026-11-20%20Smilodon/.jpg"] {
            assert_eq!(vthumb_in(&dl, bad), None, "{bad:?}");
        }
        assert_eq!(vthumb_in(&dl, "2026-11-20%20Smilodon/smilodon-thumbnail-1.jpg"), Some((tdir.join("smilodon-thumbnail-1.jpg"), "image/jpeg")));
        assert_eq!(vthumb_in(&dl, "2026-11-20%20Smilodon/My%20pick%20(2).PNG"), Some((tdir.join("My pick (2).PNG"), "image/png")));
        assert_eq!(vthumb_in(&dl, "2026-11-20%20Smilodon/a.webp").map(|x| x.1), Some("image/webp"));

        assert_eq!(video::thumbs(&tdir, "2026-11-20 Smilodon")["files"], json!([]));
        fs::create_dir_all(&tdir).unwrap();
        fs::write(tdir.join("old.jpg"), "a").unwrap();
        fs::write(tdir.join("notes.txt"), "b").unwrap();
        fs::write(tdir.join("new.png"), "c").unwrap();
        let t = |f: &str, s: u64| fs::File::options().write(true).open(tdir.join(f)).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(s)).unwrap();
        t("old.jpg", 1_700_000_000);
        t("new.png", 1_800_000_000);
        let v = video::thumbs(&tdir, "2026-11-20 Smilodon");
        let names: Vec<&str> = v["files"].as_array().unwrap().iter().map(|f| f["file"].as_str().unwrap()).collect();
        assert_eq!(names, ["new.png", "old.jpg"]);
        assert_eq!(v["files"][0]["url"], "/api/vthumb/2026-11-20%20Smilodon/new.png");
        assert_eq!(v["files"][0]["at"], 1_800_000_000u64);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn thumbnail_names_keep_their_number() {
        let long = "What Really Happened When the Asteroid Hit the Earth Sixty Six Million Years Ago";
        let a = thumb_file_stem(&format!("{long} thumbnail 1"));
        let b = thumb_file_stem(&format!("{long} thumbnail 2"));
        assert!(a.ends_with("-thumbnail-1") && b.ends_with("-thumbnail-2"), "{a} {b}");
        assert_eq!(thumb_file_stem("Smilodon thumbnail 3"), "smilodon-thumbnail-3");
        assert_eq!(thumb_file_stem(" thumbnail 1"), "video-thumbnail-1");
        assert_eq!(thumb_file_stem("../.."), "video-thumbnail");
    }

    #[test]
    fn dates() {
        assert_eq!(iso_date("Mar 14, 2026"), "2026-03-14");
        assert_eq!(iso_date("2024-08-25"), "2024-08-25");
        assert_eq!(
            date_range("Content 2024-08-25_2026-11-07 My Channel.zip").as_deref(),
            Some("2024-08-25 to 2026-11-07")
        );
        assert_eq!(percent_decode("Content%202024.zip"), "Content 2024.zip");
        assert_eq!(iso_date("2024-08-2é"), "");
        assert_eq!(percent_decode("a%20"), "a ");
        assert_eq!(percent_decode("%e2%82"), "\u{fffd}");
        assert_eq!(percent_decode("x%%é"), "x%%é");
    }
}

/// YouTube Analytics through Google OAuth. The user creates an OAuth client of type
/// "Desktop app" in their own Google Cloud project; Google allows any loopback port
/// for that type, so the redirect lands on this app's own local server.
mod youtube {
    use super::*;
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};

    const SCOPES: &str = "https://www.googleapis.com/auth/youtube.readonly https://www.googleapis.com/auth/yt-analytics.readonly https://www.googleapis.com/auth/yt-analytics-monetary.readonly";
    static STATE: Mutex<String> = Mutex::new(String::new());

    fn agent() -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .try_proxy_from_env(true)
            .build()
    }

    fn random_hex() -> String {
        (0..2)
            .map(|i| {
                let mut h = RandomState::new().build_hasher();
                h.write_u64(now() ^ i);
                format!("{:016x}", h.finish())
            })
            .collect()
    }

    fn redirect(port: u16) -> String {
        format!("http://127.0.0.1:{port}/oauth/callback")
    }

    fn enc(s: &str) -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    }

    pub const EXPIRED: &str = "The YouTube permission expired.";

    fn friendly(code: u16, body: &str) -> String {
        let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let msg = v["error"]["message"].as_str().or(v["error_description"].as_str()).or(v["error"].as_str()).unwrap_or("").to_string();
        let low = msg.to_lowercase();
        match code {
            0 => format!("Could not reach Google. Check your internet connection. ({body})"),
            400 if low.contains("invalid_grant") || low.contains("expired") || low.contains("revoked") => {
                format!("{} Google ends it every 7 days while the Google app is in Testing. Click Connect again.", EXPIRED)
            }
            401 => "Google rejected the Client ID or Client secret. Check them in Settings.".into(),
            403 if low.contains("has not been used") || low.contains("disabled") => {
                "The YouTube APIs are not enabled in Google Cloud. Enable YouTube Data API v3 and YouTube Analytics API (step 2).".into()
            }
            403 => format!("Google denied access: {msg}"),
            _ => format!("Google failed (code {code}): {msg}"),
        }
    }

    fn post_form(url: &str, form: &[(&str, &str)]) -> Result<Value, String> {
        match agent().post(url).send_form(form) {
            Ok(r) => r.into_json().map_err(|e| friendly(0, &e.to_string())),
            Err(ureq::Error::Status(code, r)) => Err(friendly(code, &r.into_string().unwrap_or_default())),
            Err(e) => Err(friendly(0, &e.to_string())),
        }
    }

    fn get(token: &str, url: &str) -> Result<Value, (u16, String)> {
        match agent().get(url).set("Authorization", &format!("Bearer {token}")).call() {
            Ok(r) => r.into_json().map_err(|e| (0, friendly(0, &e.to_string()))),
            Err(ureq::Error::Status(code, r)) => Err((code, friendly(code, &r.into_string().unwrap_or_default()))),
            Err(e) => Err((0, friendly(0, &e.to_string()))),
        }
    }

    pub fn auth_url(c: &Config, port: u16) -> Result<String, String> {
        if c.yt_client_id.is_empty() || c.yt_secret.is_empty() {
            return Err("Fill in and save the Client ID and Client secret from Google Cloud first.".into());
        }
        let state = random_hex();
        *STATE.lock().unwrap() = state.clone();
        Ok(format!(
            "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&state={state}",
            enc(&c.yt_client_id),
            enc(&redirect(port)),
            enc(SCOPES)
        ))
    }

    /// Exchanges the one-time code for a long-lived refresh token.
    pub fn finish(c: &Config, port: u16, code: &str, state: &str) -> Result<String, String> {
        {
            let mut s = STATE.lock().unwrap();
            if s.is_empty() || *s != state {
                return Err("The login session does not match. Click Connect YouTube again from the app.".into());
            }
            s.clear();
        }
        let r = redirect(port);
        let v = post_form(
            "https://oauth2.googleapis.com/token",
            &[("code", code), ("client_id", &c.yt_client_id), ("client_secret", &c.yt_secret), ("redirect_uri", &r), ("grant_type", "authorization_code")],
        )?;
        v["refresh_token"].as_str().map(String::from).ok_or_else(|| "Google gave no long-term permission. Click Connect YouTube again.".into())
    }

    fn access_token(c: &Config) -> Result<String, String> {
        if c.yt_refresh.is_empty() {
            return Err("YouTube is not connected. Click Connect YouTube first.".into());
        }
        let v = post_form(
            "https://oauth2.googleapis.com/token",
            &[("refresh_token", &c.yt_refresh), ("client_id", &c.yt_client_id), ("client_secret", &c.yt_secret), ("grant_type", "refresh_token")],
        )?;
        v["access_token"].as_str().map(String::from).ok_or_else(|| "Google gave no access token.".into())
    }

    /// Days since 1970-01-01 -> "YYYY-MM-DD" (proleptic Gregorian).
    pub fn ymd(days: i64) -> String {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!("{y:04}-{m:02}-{d:02}")
    }

    /// ISO 8601 duration "PT1H2M3S" -> seconds.
    pub fn iso_secs(s: &str) -> u64 {
        let (mut total, mut n) = (0u64, 0u64);
        for ch in s.chars() {
            match ch {
                '0'..='9' => n = n * 10 + ch.to_digit(10).unwrap() as u64,
                'H' => { total += n * 3600; n = 0 }
                'M' => { total += n * 60; n = 0 }
                'S' => { total += n; n = 0 }
                'D' => { total += n * 86_400; n = 0 }
                _ => n = 0,
            }
        }
        total
    }

    const YTA: &str = "https://youtubeanalytics.googleapis.com/v2/reports?ids=channel%3D%3DMINE&currency=IDR";

    /// Runs a report with revenue; if the channel or token has no revenue access, runs it again without.
    fn report(token: &str, q: &str, with_rev: &str, without_rev: &str) -> Result<(Value, bool), String> {
        match get(token, &format!("{YTA}&{q}&metrics={}", enc(with_rev))) {
            Ok(v) => Ok((v, true)),
            Err((403, _)) => get(token, &format!("{YTA}&{q}&metrics={}", enc(without_rev))).map(|v| (v, false)).map_err(|e| e.1),
            Err(e) => Err(e.1),
        }
    }

    fn col(v: &Value, name: &str) -> Option<usize> {
        v["columnHeaders"].as_array()?.iter().position(|h| h["name"] == name)
    }

    const YTR: &str = "https://youtubereporting.googleapis.com/v1";
    const REACH: &str = "channel_reach_basic_a1";

    /// Reach per video from the daily CSV reports: (impressions, clicks, last date).
    #[derive(Default, Debug, Clone, PartialEq)]
    pub struct Reach {
        pub imp: f64,
        pub clicks: f64,
        pub last: String,
    }

    /// Adds one reach CSV to the per-video sums. The CTR column may be a fraction (0.05) or a percent (5);
    /// `frac` says which, decided over all files by `ctr_is_fraction`.
    pub fn reach_add(csv_text: &str, frac: bool, out: &mut std::collections::HashMap<String, Reach>) {
        let mut rd = csv::ReaderBuilder::new().flexible(true).from_reader(csv_text.as_bytes());
        let Ok(h) = rd.headers().cloned() else { return };
        let at = |n: &str| h.iter().position(|x| x.trim() == n);
        let (Some(iv), Some(ii), Some(ic)) = (at("video_id"), at("video_thumbnail_impressions"), at("video_thumbnail_impressions_ctr")) else { return };
        let id = at("date");
        for r in rd.records().flatten() {
            let vid = r.get(iv).unwrap_or("").trim();
            let imp: f64 = r.get(ii).and_then(|x| x.trim().parse().ok()).unwrap_or(0.0);
            let ctr: f64 = r.get(ic).and_then(|x| x.trim().parse().ok()).unwrap_or(0.0);
            if vid.is_empty() || imp <= 0.0 {
                continue;
            }
            let e = out.entry(vid.to_string()).or_default();
            e.imp += imp;
            e.clicks += imp * if frac { ctr } else { ctr / 100.0 };
            if let Some(d) = id.and_then(|i| r.get(i)) {
                if d > e.last.as_str() {
                    e.last = d.to_string();
                }
            }
        }
    }

    pub fn ctr_is_fraction(files: &[String]) -> bool {
        let mut max = 0.0f64;
        for t in files {
            let mut rd = csv::ReaderBuilder::new().flexible(true).from_reader(t.as_bytes());
            let Some(ic) = rd.headers().ok().and_then(|h| h.iter().position(|x| x.trim() == "video_thumbnail_impressions_ctr")) else { continue };
            for r in rd.records().flatten() {
                if let Some(v) = r.get(ic).and_then(|x| x.trim().parse::<f64>().ok()) {
                    max = max.max(v);
                }
            }
        }
        max <= 1.0
    }

    fn post_json(token: &str, url: &str, body: Value) -> Result<Value, (u16, String)> {
        match agent().post(url).set("Authorization", &format!("Bearer {token}")).send_json(body) {
            Ok(r) => r.into_json().map_err(|e| (0, e.to_string())),
            Err(ureq::Error::Status(code, r)) => Err((code, r.into_string().unwrap_or_default())),
            Err(e) => Err((0, e.to_string())),
        }
    }

    /// YouTube Reporting API: makes sure the reach job exists, then reads every daily report (cached in reach\).
    /// Never fails the data pull: the status goes into data.json "reach".
    fn reach(token: &str, dir: &Path) -> (Value, std::collections::HashMap<String, Reach>) {
        let mut sums = std::collections::HashMap::new();
        let jobs = match get(token, &format!("{YTR}/jobs")) {
            Ok(v) => v,
            Err((code, msg)) => {
                let off = code == 403 && (msg.contains("not been used") || msg.contains("disabled") || msg.contains("not enabled") || msg.contains("SERVICE_DISABLED") || msg.contains("are not enabled"));
                return (json!({"state": if off { "enable" } else { "error" }, "msg": msg}), sums);
            }
        };
        let job = jobs["jobs"].as_array().into_iter().flatten().find(|j| j["reportTypeId"] == REACH).cloned();
        let job = match job {
            Some(j) => j,
            None => match post_json(token, &format!("{YTR}/jobs"), json!({"reportTypeId": REACH, "name": "Terra Studio reach"})) {
                Ok(j) => return (json!({"state": "waiting", "since": j["createTime"]}), sums),
                Err((_, msg)) => return (json!({"state": "error", "msg": msg}), sums),
            },
        };
        let id = job["id"].as_str().unwrap_or("").to_string();
        let mut reports: Vec<Value> = vec![];
        let mut page = String::new();
        for _ in 0..20 {
            let url = format!("{YTR}/jobs/{id}/reports?pageSize=100{}", if page.is_empty() { String::new() } else { format!("&pageToken={}", enc(&page)) });
            let Ok(v) = get(token, &url) else { break };
            reports.extend(v["reports"].as_array().cloned().unwrap_or_default());
            match v["nextPageToken"].as_str() {
                Some(t) if !t.is_empty() => page = t.to_string(),
                _ => break,
            }
        }
        if reports.is_empty() {
            return (json!({"state": "waiting", "since": job["createTime"]}), sums);
        }
        // A day can be delivered again (backfill); keep the newest file per day.
        let mut by_day: std::collections::BTreeMap<String, Value> = Default::default();
        for r in reports {
            let k = r["startTime"].as_str().unwrap_or("").to_string();
            if by_day.get(&k).is_none_or(|o| o["createTime"].as_str().unwrap_or("") < r["createTime"].as_str().unwrap_or("")) {
                by_day.insert(k, r);
            }
        }
        let cache = dir.join("reach");
        let _ = fs::create_dir_all(&cache);
        let mut files = vec![];
        let mut keep = std::collections::HashSet::new();
        for r in by_day.values() {
            let rid: String = r["id"].as_str().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let Some(url) = r["downloadUrl"].as_str() else { continue };
            if rid.is_empty() {
                continue;
            }
            let f = cache.join(format!("{rid}.csv"));
            keep.insert(f.clone());
            if let Ok(t) = fs::read_to_string(&f) {
                files.push(t);
                continue;
            }
            if let Ok(resp) = agent().get(url).set("Authorization", &format!("Bearer {token}")).call() {
                if let Ok(t) = resp.into_string() {
                    let _ = fs::write(&f, &t);
                    files.push(t);
                }
            }
        }
        // Old cached days that YouTube no longer lists are removed so the folder does not grow forever.
        if let Ok(rd) = fs::read_dir(&cache) {
            for e in rd.flatten() {
                if !keep.contains(&e.path()) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        let frac = ctr_is_fraction(&files);
        for t in &files {
            reach_add(t, frac, &mut sums);
        }
        let through = sums.values().map(|r| r.last.clone()).max().unwrap_or_default();
        (json!({"state": "ok", "days": by_day.len(), "through": through, "from": by_day.keys().next()}), sums)
    }

    /// Pulls channel, daily views, totals and per-video stats into data.json.
    pub fn sync(c: &Config, dir: &Path) -> Result<(String, Value), String> {
        let token = access_token(c)?;
        let ch = get(&token, "https://www.googleapis.com/youtube/v3/channels?part=snippet,statistics&mine=true").map_err(|e| e.1)?;
        let ch = ch["items"].get(0).cloned().ok_or("This Google account has no YouTube channel. Sign in with the account that owns the channel.")?;
        let channel = ch["snippet"]["title"].as_str().unwrap_or("").to_string();
        let start = ch["snippet"]["publishedAt"].as_str().and_then(|s| s.get(..10)).unwrap_or("2015-01-01").to_string();
        let end = ymd((now() / 86_400) as i64 - 1);
        let range = format!("startDate={start}&endDate={end}");

        let (daily_rep, daily_has_rev) = report(
            &token,
            &format!("{range}&dimensions=day&sort=day"),
            "views,estimatedMinutesWatched,subscribersGained,subscribersLost,estimatedRevenue",
            "views,estimatedMinutesWatched,subscribersGained,subscribersLost",
        )?;
        let (dv, dm, dsg, dsl, dr) = (
            col(&daily_rep, "views"),
            col(&daily_rep, "estimatedMinutesWatched"),
            col(&daily_rep, "subscribersGained"),
            col(&daily_rep, "subscribersLost"),
            col(&daily_rep, "estimatedRevenue"),
        );
        let dnum = |r: &Value, i: Option<usize>| i.and_then(|k| r.get(k)).and_then(Value::as_f64).unwrap_or(0.0);
        let daily_rows = daily_rep["rows"].as_array().into_iter().flatten();
        let mut daily: Vec<Value> = Vec::new();
        let mut daily_full: Vec<Value> = Vec::new();
        for r in daily_rows {
            let Some(day) = r.get(0).and_then(Value::as_str) else { continue };
            let views = dnum(r, dv) as i64;
            let hrs = (dnum(r, dm) / 60.0 * 10.0).round() / 10.0;
            let subs = (dnum(r, dsg) - dnum(r, dsl)) as i64;
            let rev = if daily_has_rev && dr.is_some() { json!(dnum(r, dr)) } else { Value::Null };
            daily.push(json!([day, views]));
            daily_full.push(json!([day, views, hrs, subs, rev]));
        }

        let (tot, has_rev) = report(
            &token,
            &range,
            "views,estimatedMinutesWatched,subscribersGained,subscribersLost,estimatedRevenue",
            "views,estimatedMinutesWatched,subscribersGained,subscribersLost",
        )?;
        let t = tot["rows"].get(0).cloned().unwrap_or(json!([0, 0, 0, 0, 0]));
        let f = |i: usize| t.get(i).and_then(Value::as_f64).unwrap_or(0.0);

        let (vids, _) = report(
            &token,
            &format!("{range}&dimensions=video&sort=-views&maxResults=200"),
            "views,estimatedMinutesWatched,subscribersGained,estimatedRevenue",
            "views,estimatedMinutesWatched,subscribersGained",
        )?;
        let rows: Vec<Value> = vids["rows"].as_array().cloned().unwrap_or_default();
        let ids: Vec<String> = rows.iter().filter_map(|r| r[0].as_str().map(String::from)).collect();
        let mut meta: std::collections::HashMap<String, (String, String, u64)> = Default::default();
        for batch in ids.chunks(50) {
            let v = get(&token, &format!("https://www.googleapis.com/youtube/v3/videos?part=snippet,contentDetails&id={}", batch.join(","))).map_err(|e| e.1)?;
            for it in v["items"].as_array().into_iter().flatten() {
                meta.insert(
                    it["id"].as_str().unwrap_or("").into(),
                    (
                        it["snippet"]["title"].as_str().unwrap_or("").into(),
                        it["snippet"]["publishedAt"].as_str().and_then(|s| s.get(..10)).unwrap_or("").into(),
                        iso_secs(it["contentDetails"]["duration"].as_str().unwrap_or("")),
                    ),
                );
            }
        }

        let (reach_state, reach_sums) = reach(&token, dir);
        let _guard = DATA_JSON_LOCK.lock().unwrap();
        let old = load_data(dir);
        // The Analytics API has no impressions or CTR; keep them from the last Studio export.
        let old_by_title: std::collections::HashMap<String, Value> = old["videos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["t"].as_str().map(|t| (t.to_string(), v.clone())))
            .collect();
        let (iv, im, is, ir) = (col(&vids, "views"), col(&vids, "estimatedMinutesWatched"), col(&vids, "subscribersGained"), col(&vids, "estimatedRevenue"));
        let num_at = |r: &Value, i: Option<usize>| i.and_then(|i| r.get(i)).and_then(Value::as_f64).unwrap_or(0.0);
        let mut videos: Vec<Value> = rows
            .iter()
            .filter_map(|r| {
                let vid = r[0].as_str()?;
                let (title, date, dur) = meta.get(vid)?.clone();
                let mut v = json!({
                    "id": vid, "t": title, "d": date, "dur": dur,
                    "v": num_at(r, iv) as i64,
                    "h": (num_at(r, im) / 60.0 * 10.0).round() / 10.0,
                    "s": num_at(r, is) as i64,
                });
                if ir.is_some() {
                    v["rev"] = json!(num_at(r, ir));
                }
                // Reach from the Reporting API covers about the last 30 to 60 days ("rimp", "rctr");
                // for a new video that is its whole life, so the Dashboard uses it first.
                if let Some(x) = reach_sums.get(vid).filter(|x| x.imp > 0.0) {
                    v["rimp"] = json!(x.imp.round() as i64);
                    v["rctr"] = json!((x.clicks / x.imp * 10_000.0).round() / 100.0);
                }
                if let Some(o) = old_by_title.get(&title) {
                    for k in ["imp", "ctr", "ret30", "ret50", "curve", "open", "ret_at"] {
                        if !o[k].is_null() {
                            v[k] = o[k].clone();
                        }
                    }
                }
                Some(v)
            })
            .collect();

        // Where viewers leave: the 4 newest long videos every time, and the 6 most watched ones once a month,
        // so a new opening can be compared with the ones that worked.
        for idx in retention_due(&videos, now()) {
            let vid = videos[idx]["id"].as_str().unwrap_or("").to_string();
            let vdate = videos[idx]["d"].as_str().unwrap_or(&start).to_string();
            let dur = videos[idx]["dur"].as_u64().unwrap_or(0) as f64;
            let q = format!(
                "{YTA}&startDate={vdate}&endDate={end}&dimensions=elapsedVideoTimeRatio&filters={}&metrics=audienceWatchRatio",
                enc(&format!("video=={vid}"))
            );
            if let Ok(rep) = get(&token, &q) {
                if let Some((r30, r50, curve)) = parse_retention_curve(&rep, dur) {
                    videos[idx]["ret30"] = json!(r30);
                    videos[idx]["ret50"] = json!(r50);
                    videos[idx]["curve"] = json!(curve);
                    videos[idx]["open"] = json!(opening_curve(&rep, dur));
                    videos[idx]["ret_at"] = json!(now());
                }
            }
        }

        // Where the views came from: the last 90 days beside everything before that.
        let cut = (now() / 86_400) as i64 - 90;
        let sources = |from: &str, to: &str| -> Option<Value> {
            if from > to {
                return None;
            }
            let q = format!("{YTA}&startDate={from}&endDate={to}&dimensions=insightTrafficSourceType&sort=-views&metrics=views,estimatedMinutesWatched");
            let rep = get(&token, &q).ok()?;
            Some(json!({"from": from, "to": to, "rows": rep["rows"].as_array()?}))
        };
        let (recent, before) = (sources(ymd(cut).as_str().max(start.as_str()), &end), sources(&start, &ymd(cut - 1)));

        let mut totals = json!({
            "views": f(0) as i64,
            "hours": (f(1) / 60.0 * 10.0).round() / 10.0,
            "subs": (f(2) - f(3)) as i64,
        });
        if has_rev {
            totals["revenue"] = json!(f(4));
        }
        for k in ["imp", "ctr"] {
            if !old["totals"][k].is_null() {
                totals[k] = old["totals"][k].clone();
            }
        }
        let mut data = if old.is_object() { old } else { json!({}) };
        data["daily"] = json!(daily);
        data["daily_full"] = json!(daily_full);
        data["videos"] = json!(videos);
        data["totals"] = totals;
        data["currency"] = json!("IDR");
        data["range"] = json!(format!("{start} to {end}"));
        data["imported_at"] = json!(now() * 1000);
        data["source"] = json!("youtube-api");
        data["reach"] = reach_state;
        // A failed request keeps the numbers of the last pull.
        if recent.is_some() {
            data["sources"] = json!({"recent": recent, "before": before});
        }
        let bytes = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
        write_atomic(&dir.join("data.json"), &bytes).map_err(|e| format!("Could not save the data: {e}"))?;
        let summary = json!({"channel": channel, "videos": videos.len(), "days": daily.len(), "revenue": has_rev, "range": data["range"]});
        Ok((channel, summary))
    }

    /// Which videos need their retention pulled now: the 4 newest long ones, and the 6 most watched ones
    /// when they were never pulled or not in the last 30 days.
    pub fn retention_due(videos: &[Value], now: u64) -> Vec<usize> {
        let mut long: Vec<usize> = (0..videos.len())
            .filter(|&i| videos[i]["dur"].as_u64().unwrap_or(0) >= 120 && [&videos[i]["d"], &videos[i]["id"]].iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty())))
            .collect();
        long.sort_by(|&a, &b| videos[b]["d"].as_str().cmp(&videos[a]["d"].as_str()));
        let mut due: Vec<usize> = long.iter().copied().take(4).collect();
        long.sort_by_key(|&i| std::cmp::Reverse(videos[i]["v"].as_i64().unwrap_or(0)));
        for i in long.into_iter().take(6) {
            let old = !videos[i]["open"].is_array() || now.saturating_sub(videos[i]["ret_at"].as_u64().unwrap_or(0)) > 30 * 86_400;
            if old && !due.contains(&i) {
                due.push(i);
            }
        }
        due
    }

    /// The first 95 seconds of a retention report as [second, % still watching] pairs.
    pub fn opening_curve(rep: &Value, dur_secs: f64) -> Vec<[f64; 2]> {
        let mut pts: Vec<[f64; 2]> = rep["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| Some([(r[0].as_f64()? * dur_secs * 10.0).round() / 10.0, (r[1].as_f64()? * 1000.0).round() / 10.0]))
            .filter(|p| p[0] <= 95.0)
            .collect();
        pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
        pts
    }

    /// Extracts (30s hook %, 50% midpoint %, 10-bucket curve %) from YouTube Analytics audienceWatchRatio rows.
    pub fn parse_retention_curve(rep: &Value, dur_secs: f64) -> Option<(f64, f64, Vec<u8>)> {
        let rows = rep["rows"].as_array()?;
        let mut pts: Vec<(f64, f64)> = rows
            .iter()
            .filter_map(|r| {
                let x = r.get(0).and_then(Value::as_f64)?;
                let y = r.get(1).and_then(Value::as_f64)?;
                Some((x, (y * 100.0).clamp(0.0, 150.0)))
            })
            .collect();
        if pts.is_empty() || dur_secs <= 0.0 {
            return None;
        }
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let nearest = |target: f64| -> f64 {
            pts.iter()
                .min_by(|a, b| (a.0 - target).abs().total_cmp(&(b.0 - target).abs()))
                .map(|p| (p.1 * 10.0).round() / 10.0)
                .unwrap_or(0.0)
        };
        let r30 = nearest((30.0 / dur_secs).clamp(0.01, 0.99));
        let r50 = nearest(0.5);
        let curve = (1..=10)
            .map(|k| nearest(k as f64 / 10.0).round().clamp(0.0, 100.0) as u8)
            .collect();
        Some((r30, r50, curve))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn retention_covers_the_newest_and_the_best_videos() {
            let now = 100 * 86_400;
            let mut v: Vec<Value> = (0..12).map(|i| json!({"id": format!("v{i}"), "d": format!("2026-01-{:02}", i + 1), "dur": 600, "v": 1000 - i})).collect();
            v.push(json!({"id": "short", "d": "2026-02-01", "dur": 40, "v": 99_999}));
            assert_eq!(retention_due(&v, now), [11, 10, 9, 8, 0, 1, 2, 3, 4, 5]);
            // A best video that was pulled lately is left alone, a new one never is.
            for i in [0, 11] {
                v[i]["open"] = json!([[6.0, 90.0]]);
                v[i]["ret_at"] = json!(now - 86_400);
            }
            v[1]["open"] = json!([[6.0, 90.0]]);
            v[1]["ret_at"] = json!(now - 31 * 86_400);
            assert_eq!(retention_due(&v, now), [11, 10, 9, 8, 1, 2, 3, 4, 5]);
        }

        #[test]
        fn opening_curve_keeps_only_the_opening() {
            let rep = json!({"rows": [[0.02, 0.8], [0.01, 1.052], [0.15, 0.6], [0.16, 0.5]]});
            assert_eq!(opening_curve(&rep, 600.0), [[6.0, 105.2], [12.0, 80.0], [90.0, 60.0]]);
            assert!(opening_curve(&json!({}), 600.0).is_empty());
        }

        #[test]
        fn reach_csv_sums_clicks_per_video() {
            let a = "date,channel_id,video_id,video_thumbnail_impressions,video_thumbnail_impressions_ctr\n20261118,c,v1,1000,0.03\n20261118,c,v2,0,0\n".to_string();
            let b = "date,channel_id,video_id,video_thumbnail_impressions,video_thumbnail_impressions_ctr\n20261119,c,v1,3000,0.01\n".to_string();
            assert!(ctr_is_fraction(&[a.clone(), b.clone()]));
            let mut m = Default::default();
            reach_add(&a, true, &mut m);
            reach_add(&b, true, &mut m);
            let r = &m["v1"];
            assert_eq!(r.imp, 4000.0);
            assert!((r.clicks - 60.0).abs() < 1e-9);
            assert_eq!(r.last, "20261119");
            assert!(!m.contains_key("v2"));
            let p = "video_id,video_thumbnail_impressions,video_thumbnail_impressions_ctr\nv1,100,4.5\n".to_string();
            assert!(!ctr_is_fraction(std::slice::from_ref(&p)));
            let mut m = Default::default();
            reach_add(&p, false, &mut m);
            assert!((m["v1"].clicks - 4.5).abs() < 1e-9);
        }
        #[test]
        fn dates_and_durations() {
            assert_eq!(ymd(0), "1970-01-01");
            assert_eq!(ymd(20_765), "2026-11-08");
            assert_eq!(ymd(11_016), "2000-02-29");
            assert_eq!(iso_secs("PT8M36S"), 516);
            assert_eq!(iso_secs("PT1H0M5S"), 3605);
            assert_eq!(iso_secs("PT59S"), 59);
        }
        #[test]
        fn url_encoding() {
            assert_eq!(enc("http://127.0.0.1:47815/oauth/callback"), "http%3A%2F%2F127.0.0.1%3A47815%2Foauth%2Fcallback");
        }
        #[test]
        fn retention_curve_extracts_hook_and_deciles() {
            assert!(parse_retention_curve(&json!({"rows": []}), 600.0).is_none());
            assert!(parse_retention_curve(&json!({"rows": [[0.1, 0.5]]}), 0.0).is_none());
            let rep = json!({
                "rows": [
                    [0.50, 0.48], [0.05, 0.72], [0.10, 0.68], [0.20, 0.61], [0.30, 0.56], [0.40, 0.52],
                    [0.60, 0.45], [0.70, 0.41], [0.80, 0.37], [0.90, 0.33], [1.00, 0.25]
                ]
            });
            let (r30, r50, curve) = parse_retention_curve(&rep, 600.0).unwrap();
            assert_eq!(r30, 72.0);
            assert_eq!(r50, 48.0);
            assert_eq!(curve, vec![68, 61, 56, 52, 48, 45, 41, 37, 33, 25]);
        }
    }
}
