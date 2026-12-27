// Clip maker: renders infographic clips with Remotion on this PC.
// One-time setup puts a private Node.js and the clip kit in %LOCALAPPDATA%\TerraStudio\clipmaker.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::mpsc;

const NODE_VER: &str = "v22.14.0";
const NODE_SHA256: &str = "55b639295920b219bb2acbcfa00f90393a2789095b7323f79475c9f34795f217";
const NODE_MB: u64 = 32;

const KIT: &[(&str, &[u8])] = &[
    ("package.json", include_bytes!("../assets/clipkit/package.json")),
    ("package-lock.json", include_bytes!("../assets/clipkit/package-lock.json")),
    ("tsconfig.json", include_bytes!("../assets/clipkit/tsconfig.json")),
    ("public/oswald-latin-500-normal.woff2", include_bytes!("../assets/clipkit/public/oswald-latin-500-normal.woff2")),
    ("public/oswald-latin-700-normal.woff2", include_bytes!("../assets/clipkit/public/oswald-latin-700-normal.woff2")),
    ("src/index.ts", include_bytes!("../assets/clipkit/src/index.ts")),
    ("src/Root.tsx", include_bytes!("../assets/clipkit/src/Root.tsx")),
    ("src/kit.tsx", include_bytes!("../assets/clipkit/src/kit.tsx")),
    ("src/shapes.ts", include_bytes!("../assets/clipkit/src/shapes.ts")),
    ("src/BigNumber.tsx", include_bytes!("../assets/clipkit/src/BigNumber.tsx")),
    ("src/SizeCompare.tsx", include_bytes!("../assets/clipkit/src/SizeCompare.tsx")),
    ("src/MapRange.tsx", include_bytes!("../assets/clipkit/src/MapRange.tsx")),
    ("src/Globe3D.tsx", include_bytes!("../assets/clipkit/src/Globe3D.tsx")),
    ("src/Route3D.tsx", include_bytes!("../assets/clipkit/src/Route3D.tsx")),
    ("src/Strata3D.tsx", include_bytes!("../assets/clipkit/src/Strata3D.tsx")),
    ("src/Stat3D.tsx", include_bytes!("../assets/clipkit/src/Stat3D.tsx")),
    ("src/Timeline.tsx", include_bytes!("../assets/clipkit/src/Timeline.tsx")),
    ("src/BarChart.tsx", include_bytes!("../assets/clipkit/src/BarChart.tsx")),
    ("src/KineticText.tsx", include_bytes!("../assets/clipkit/src/KineticText.tsx")),
    ("src/HyperScene.tsx", include_bytes!("../assets/clipkit/src/HyperScene.tsx")),
    ("src/Still.tsx", include_bytes!("../assets/clipkit/src/Still.tsx")),
    ("src/Short.tsx", include_bytes!("../assets/clipkit/src/Short.tsx")),
    ("scripts/whisper.mjs", include_bytes!("../assets/clipkit/scripts/whisper.mjs")),
    (CUSTOM, include_bytes!("../assets/clipkit/src/custom/Custom.tsx")),
];
const CUSTOM: &str = "src/custom/Custom.tsx";
pub const TEMPLATES: [&str; 12] = ["BigNumber", "SizeCompare", "MapRange", "Globe3D", "Route3D", "Strata3D", "Stat3D", "Timeline", "BarChart", "KineticText", "HyperScene", "Custom"];

#[derive(Clone, Default)]
struct Setup {
    running: bool,
    step: String,
    pct: f64,
    error: String,
}

#[derive(Clone)]
struct Job {
    state: &'static str,
    pct: f64,
    msg: String,
    error: String,
    file: String,
    still: Option<PathBuf>,
    /// The finished file, so the page can play it.
    saved: Option<PathBuf>,
    at: u64,
    result: Value,
}

static SETUP: Mutex<Option<Setup>> = Mutex::new(None);
static JOBS: Mutex<Option<HashMap<u64, Job>>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);
/// One render at a time: they share the kit folder, and two at once would starve the PC.
static RENDER: Mutex<()> = Mutex::new(());

pub fn base() -> PathBuf {
    if let Some(d) = std::env::var_os("TERRA_CLIP_DIR") {
        return PathBuf::from(d);
    }
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("TerraStudio")).unwrap_or_else(app_dir).join("clipmaker")
}

fn node_dir(b: &Path) -> PathBuf {
    b.join("node")
}

fn node_exe(b: &Path) -> PathBuf {
    if let Some(n) = std::env::var_os("TERRA_NODE") {
        return PathBuf::from(n);
    }
    if cfg!(windows) { node_dir(b).join("node.exe") } else { node_dir(b).join("bin").join("node") }
}

fn npm_cli(b: &Path) -> PathBuf {
    let exe = node_exe(b);
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let win = dir.join("node_modules").join("npm").join("bin").join("npm-cli.js");
    if win.exists() { win } else { dir.join("..").join("lib").join("node_modules").join("npm").join("bin").join("npm-cli.js") }
}

fn kit(b: &Path) -> PathBuf {
    b.join("kit")
}

fn remotion_cli(b: &Path) -> PathBuf {
    kit(b).join("node_modules").join("@remotion").join("cli").join("remotion-cli.js")
}

pub(crate) fn fnv(parts: &[&[u8]]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.iter() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Changes when the package list changes, so a new app version reinstalls only when it must.
fn deps_id() -> String {
    format!("{NODE_VER}-{}", fnv(&[KIT[0].1, KIT[1].1]))
}

fn src_id() -> String {
    fnv(&KIT.iter().map(|(_, b)| *b).collect::<Vec<_>>())
}

pub fn ready(b: &Path) -> bool {
    node_exe(b).exists() && remotion_cli(b).exists() && fs::read_to_string(b.join("ready")).is_ok_and(|s| s.trim() == deps_id())
}

pub fn status() -> Value {
    let b = base();
    let s = SETUP.lock().unwrap().clone().unwrap_or_default();
    let mb = 400;
    json!({"ready": ready(&b), "update": !ready(&b) && node_exe(&b).exists(), "running": s.running, "step": s.step, "pct": s.pct, "error": s.error, "mb": mb, "dir": b.display().to_string()})
}

fn set_setup(f: impl FnOnce(&mut Setup)) {
    let mut g = SETUP.lock().unwrap();
    f(g.get_or_insert_with(Setup::default));
}

/// Starts the one-time setup in the background. Returns false when it is already running.
pub fn start_setup() -> bool {
    {
        let mut g = SETUP.lock().unwrap();
        let s = g.get_or_insert_with(Setup::default);
        if s.running {
            return false;
        }
        *s = Setup { running: true, step: "Starting".into(), pct: 0.0, error: String::new() };
    }
    std::thread::spawn(|| {
        let r = setup(&base());
        set_setup(|s| {
            s.running = false;
            match r {
                Ok(()) => {
                    s.step = "Ready".into();
                    s.pct = 100.0;
                }
                Err(e) => s.error = e,
            }
        });
    });
    true
}

fn setup(b: &Path) -> Result<(), String> {
    fs::create_dir_all(b).map_err(|e| format!("Could not make the clip maker folder {}: {}", b.display(), video::why(&e)))?;
    if !node_exe(b).exists() {
        get_node(b)?;
    }
    write_kit(b, true)?;
    let k = kit(b);
    if !remotion_cli(b).exists() || fs::read_to_string(b.join("ready")).map(|s| s.trim() != deps_id()).unwrap_or(true) {
        let _ = fs::remove_file(b.join("ready"));
        set_setup(|s| {
            s.step = "Installing the clip tools (about 150 MB, 2 to 5 minutes)".into();
            s.pct = -1.0;
        });
        let mut cmd = node_cmd(b);
        cmd.arg(npm_cli(b)).args(["ci", "--omit=dev", "--no-audit", "--no-fund", "--loglevel=error"]).current_dir(&k);
        run(cmd, 1800, |_| {}).map_err(|e| format!("Installing the clip tools failed. Check the internet connection and press Get clip maker again. {e}"))?;
    }
    if std::env::var_os("TERRA_CLIP_BROWSER").is_some() {
        return fs::write(b.join("ready"), deps_id()).map_err(|e| video::why(&e));
    }
    set_setup(|s| {
        s.step = "Downloading the render browser (about 100 MB)".into();
        s.pct = -1.0;
    });
    let mut cmd = node_cmd(b);
    cmd.arg(remotion_cli(b)).args(["browser", "ensure"]).current_dir(&k);
    run(cmd, 1800, |l| {
        if let Some(p) = percent_in(l) {
            set_setup(|s| s.pct = p);
        }
    })
    .map_err(|e| format!("Downloading the render browser failed. Check the internet connection and press Get clip maker again. {e}"))?;
    fs::write(b.join("ready"), deps_id()).map_err(|e| video::why(&e))?;
    Ok(())
}

fn get_node(b: &Path) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("The clip maker downloads Node.js for Windows only. Set TERRA_NODE to a node binary on other systems.".into());
    }
    let url = format!("https://nodejs.org/dist/{NODE_VER}/node-{NODE_VER}-win-x64.zip");
    set_setup(|s| {
        s.step = format!("Downloading Node.js (about {NODE_MB} MB)");
        s.pct = 0.0;
    });
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(true).timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(120)).build();
    let resp = agent.get(&url).call().map_err(|e| format!("Could not download Node.js. Check the internet connection. ({e})"))?;
    let total = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok()).unwrap_or(NODE_MB * 1024 * 1024);
    let mut rd = resp.into_reader().take(200 * 1024 * 1024);
    let mut data = Vec::with_capacity(total as usize);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = rd.read(&mut buf).map_err(|e| format!("The Node.js download stopped. Press Get clip maker again. ({e})"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        let p = (data.len() as f64 / total as f64 * 100.0).min(99.0);
        set_setup(|s| s.pct = p);
    }
    if to_hex(&Sha256::digest(&data)) != NODE_SHA256 {
        return Err("The Node.js download was damaged (checksum differs). Press Get clip maker again.".into());
    }
    set_setup(|s| {
        s.step = "Unpacking Node.js".into();
        s.pct = -1.0;
    });
    let tmp = b.join("node.part");
    let _ = fs::remove_dir_all(&tmp);
    unzip_strip(&data, &tmp)?;
    let _ = fs::remove_dir_all(node_dir(b));
    fs::rename(&tmp, node_dir(b)).map_err(|e| format!("Could not unpack Node.js: {}", video::why(&e)))
}

/// Unzips into dir, dropping the archive's single top folder.
fn unzip_strip(data: &[u8], dir: &Path) -> Result<(), String> {
    let mut z = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| format!("The Node.js download could not be opened: {e}"))?;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let Some(p) = f.enclosed_name() else { continue };
        let rel: PathBuf = p.components().skip(1).collect();
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = dir.join(rel);
        if f.is_dir() {
            fs::create_dir_all(&out).map_err(|e| video::why(&e))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| video::why(&e))?;
        }
        let mut w = fs::File::create(&out).map_err(|e| video::why(&e))?;
        std::io::copy(&mut f, &mut w).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Writes the embedded kit files. Without `force`, only when the app's copy changed.
fn write_kit(b: &Path, force: bool) -> Result<(), String> {
    let k = kit(b);
    let mark = k.join(".src-id");
    if !force && fs::read_to_string(&mark).is_ok_and(|s| s == src_id()) {
        return Ok(());
    }
    for (name, bytes) in KIT {
        let p = k.join(name);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).map_err(|e| video::why(&e))?;
        }
        if fs::read(&p).ok().as_deref() != Some(*bytes) {
            fs::write(&p, bytes).map_err(|e| format!("Could not write the clip kit: {}", video::why(&e)))?;
        }
    }
    fs::write(mark, src_id()).map_err(|e| video::why(&e))
}

fn node_cmd(b: &Path) -> Command {
    let exe = node_exe(b);
    let mut cmd = Command::new(&exe);
    // npm runs install scripts with "node", so the private Node goes first on PATH.
    if let Some(dir) = exe.parent() {
        let old = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![dir.to_path_buf()];
        paths.extend(std::env::split_paths(&old));
        if let Ok(p) = std::env::join_paths(paths) {
            cmd.env("PATH", p);
        }
    }
    cmd.env("NO_COLOR", "1").env("FORCE_COLOR", "0").env("npm_config_update_notifier", "false");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Runs a command, feeding each output line (split on CR and LF) to `line`. The error keeps the last lines.
fn run(mut cmd: Command, secs: u64, mut line: impl FnMut(&str)) -> Result<(), String> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("Could not start {}: {e}", cmd.get_program().to_string_lossy()))?;
    let (tx, rx) = mpsc::channel::<String>();
    let pump = |r: Box<dyn Read + Send>, tx: mpsc::Sender<String>| {
        std::thread::spawn(move || {
            let mut r = r;
            let mut buf = [0u8; 8192];
            let mut cur = Vec::new();
            loop {
                let n = match r.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                for &c in &buf[..n] {
                    if c == b'\n' || c == b'\r' {
                        if !cur.is_empty() {
                            let _ = tx.send(String::from_utf8_lossy(&cur).into_owned());
                            cur.clear();
                        }
                    } else {
                        cur.push(c);
                    }
                }
            }
            if !cur.is_empty() {
                let _ = tx.send(String::from_utf8_lossy(&cur).into_owned());
            }
        })
    };
    let t1 = pump(Box::new(child.stdout.take().unwrap()), tx.clone());
    let t2 = pump(Box::new(child.stderr.take().unwrap()), tx);
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    let mut tail: Vec<String> = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(l) => {
                let l = strip_ansi(&l);
                line(&l);
                if !l.trim().is_empty() && !l.contains("memory") {
                    tail.push(l);
                    if tail.len() > 30 {
                        tail.remove(0);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if std::time::Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("It took longer than {} minutes, so it was stopped.", secs / 60));
        }
    }
    let _ = t1.join();
    let _ = t2.join();
    let st = child.wait().map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err(error_lines(&tail))
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                for d in it.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The useful part of a failed run: lines from the first error on, else the last few lines.
fn error_lines(tail: &[String]) -> String {
    let keep: Vec<&String> = tail.iter().filter(|l| !l.starts_with("Rendered ") && !l.starts_with("Bundling ") && !l.trim_start().starts_with("at ")).collect();
    let from = keep.iter().position(|l| l.contains("Error") || l.contains("error")).unwrap_or(keep.len().saturating_sub(6));
    let s: Vec<&str> = keep[from..].iter().take(8).map(|l| l.trim()).collect();
    let s = s.join("\n");
    if s.is_empty() { "It stopped without a message.".into() } else { s.chars().take(1500).collect() }
}

fn percent_in(l: &str) -> Option<f64> {
    let i = l.find('%')?;
    let digits: String = l[..i].chars().rev().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<Vec<_>>().into_iter().rev().collect();
    digits.parse::<f64>().ok().filter(|p| (0.0..=100.0).contains(p))
}

/// "Rendered 45/180" or "Encoded 45/180" as a fraction.
fn frames_in(l: &str) -> Option<(&str, f64)> {
    let (word, rest) = l.split_once(' ')?;
    if word != "Rendered" && word != "Encoded" && word != "Stitched" {
        return None;
    }
    let nums = rest.split([',', ' ']).next()?;
    let (a, b) = nums.split_once('/')?;
    let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
    (b > 0.0).then_some((word, a / b))
}

/// AI-written clips may only use the kit and the packages it ships with, and no network or storage.
pub fn code_ok(code: &str) -> Result<(), String> {
    if code.len() > 60_000 {
        return Err("The clip code is too long.".into());
    }
    if !(code.contains("export const Custom") || code.contains("export function Custom")) {
        return Err("The clip code does not export a component named Custom.".into());
    }
    const BANNED: [&str; 18] = [
        "require(", "import(", "fetch(", "XMLHttpRequest", "WebSocket", "EventSource", "eval(", "Function(", "process.", "child_process",
        "localStorage", "sessionStorage", "indexedDB", "document.cookie", "window.open", "navigator.", "<iframe", "<script",
    ];
    if let Some(b) = BANNED.iter().find(|b| code.contains(*b)) {
        return Err(format!("The clip code uses {b}, which is not allowed."));
    }
    let lower = code.to_lowercase();
    let mut at = 0;
    while let Some(i) = lower[at..].find("://") {
        let start = at + i;
        let before = &lower[..start];
        let scheme_ok = before.ends_with("http") || before.ends_with("https");
        if scheme_ok && !lower[start..].starts_with("://www.w3.org/") {
            return Err("The clip code links to a web address, which is not allowed.".into());
        }
        at = start + 3;
    }
    for m in modules(code) {
        let ok = ["react", "remotion", "../kit", "../shapes", "d3-geo", "topojson-client", "three"].contains(&m.as_str())
            || m == "world-atlas/land-110m.json"
            || m == "world-atlas/countries-110m.json";
        if !ok {
            return Err(format!("The clip code imports \"{m}\", which the clip maker does not have."));
        }
    }
    Ok(())
}

/// Module names after `from` and bare `import`.
fn modules(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    for kw in ["from", "import"] {
        let mut at = 0;
        while let Some(i) = code[at..].find(kw) {
            let s = at + i + kw.len();
            at = s;
            let rest = code[s..].trim_start();
            let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else { continue };
            if let Some(end) = rest[1..].find(q) {
                out.push(rest[1..1 + end].to_string());
            }
        }
    }
    out
}

fn jobs<T>(f: impl FnOnce(&mut HashMap<u64, Job>) -> T) -> T {
    let mut g = JOBS.lock().unwrap();
    f(g.get_or_insert_with(HashMap::new))
}

/// What the page shows while a job runs.
pub(crate) fn say(id: u64, msg: String, pct: f64) {
    update(id, |j| {
        j.msg = msg;
        j.pct = pct;
    });
}

fn update(id: u64, f: impl FnOnce(&mut Job)) {
    jobs(|m| {
        if let Some(j) = m.get_mut(&id) {
            f(j)
        }
    });
}

pub fn job(id: u64) -> Option<Value> {
    jobs(|m| m.get(&id).cloned()).map(|j| {
        json!({"state": j.state, "pct": (j.pct * 10.0).round() / 10.0, "msg": j.msg, "error": j.error, "file": j.file,
            "still": j.still.as_ref().map(|_| format!("/api/clip/still/{id}")),
            "play": j.saved.as_ref().filter(|p| p.extension().is_some_and(|e| e == "mp4")).map(|_| format!("/api/clip/file/{id}")), "result": j.result})
    })
}

pub fn still(id: u64) -> Option<Vec<u8>> {
    jobs(|m| m.get(&id).and_then(|j| j.still.clone())).and_then(|p| fs::read(p).ok())
}

pub fn saved(id: u64) -> Option<PathBuf> {
    jobs(|m| m.get(&id).and_then(|j| j.saved.clone())).filter(|p| p.is_file())
}

/// Where finished infographics go: the video's 05 Infographics, or the shared Infographics folder when no video is chosen.
pub fn home(app: &Path, folder: &str) -> Result<PathBuf, (u16, String)> {
    if folder.is_empty() { Ok(pack::root(app).join("Infographics")) } else { Ok(video::dir(app, folder)?.join(video::SUBS[4])) }
}

pub const MAX_PHOTO: u64 = 25 * 1024 * 1024;
const MAX_PHOTOS: usize = 4;

/// Keeps a picture for infographics under a name made from its content, so the same picture is stored once.
pub fn add_photo(app: &Path, bytes: &[u8]) -> Result<Value, String> {
    let (w, h, ext) = inspect_image_geometry(bytes);
    if !IMAGE_EXT.contains(&ext) {
        return Err("Add a JPG, PNG or WebP picture.".into());
    }
    let name = format!("{}.{ext}", &to_hex(&Sha256::digest(bytes))[..24]);
    let d = app.join("infographic-photos");
    fs::create_dir_all(&d).map_err(|e| video::why(&e))?;
    if !d.join(&name).is_file() {
        write_atomic(&d.join(&name), bytes).map_err(|e| video::why(&e))?;
    }
    Ok(json!({"file": name, "w": w, "h": h}))
}

pub fn photo(app: &Path, name: &str) -> Option<PathBuf> {
    let safe = pack::safe_file(name).filter(|f| IMAGE_EXT.contains(&ext_of(f).as_str()))?;
    Some(app.join("infographic-photos").join(safe)).filter(|p| p.is_file())
}

/// Width and height for the shapes the Infographics page offers.
fn shape(name: &str) -> (u32, u32) {
    match name {
        "tall" => (1080, 1920),
        "post" => (1080, 1350),
        "square" => (1080, 1080),
        _ => (1920, 1080),
    }
}

/// Starts a render. `v`: {template, props, code?, still?, folder?, file?, shape?, photos?}. A still is a preview PNG.
/// The file name decides the rest: .mov is see-through ProRes 4444, .mp4 and .png have a background.
/// The file goes to the video's 05 Infographics (or the shared folder), never over another file.
pub fn start(app: &Path, v: &Value) -> Result<u64, (u16, String)> {
    let b = base();
    if !ready(&b) {
        return Err((409, "The clip maker is not set up yet. Press Get clip maker first.".into()));
    }
    let tpl = v["template"].as_str().filter(|t| TEMPLATES.contains(t)).ok_or((400, "Unknown clip template.".to_string()))?.to_string();
    let mut props = v["props"].clone();
    if !props.is_object() || props.to_string().len() > 64 * 1024 {
        return Err((400, "The clip fields could not be read.".into()));
    }
    let code = if tpl == "Custom" {
        let c = v["code"].as_str().unwrap_or("").to_string();
        code_ok(&c).map_err(|e| (400, e))?;
        Some(c)
    } else {
        None
    };
    let is_still = v["still"] == true;
    let target = if is_still {
        None
    } else {
        let d = home(app, v["folder"].as_str().unwrap_or(""))?;
        let file = pack::safe_file(v["file"].as_str().unwrap_or("")).filter(|f| [".mov", ".mp4", ".png"].iter().any(|e| f.ends_with(e))).ok_or((400, "The clip file name is not valid.".to_string()))?;
        Some((d, file))
    };
    props["background"] = json!(!target.as_ref().is_some_and(|(_, f)| f.ends_with(".mov")));
    let mut photos = Vec::new();
    if tpl == "Custom" {
        let (w, h) = shape(v["shape"].as_str().unwrap_or(""));
        props["width"] = json!(w);
        props["height"] = json!(h);
        for n in v["photos"].as_array().into_iter().flatten().take(MAX_PHOTOS) {
            photos.push(photo(app, n.as_str().unwrap_or("")).ok_or((404, "One of the pictures is gone. Add it again.".to_string()))?);
        }
    }
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    jobs(|m| {
        // Old finished jobs go, with their preview pictures.
        let old: Vec<u64> = m.iter().filter(|(_, j)| j.state != "running" && j.state != "queued" && now() > j.at + 3600).map(|(k, _)| *k).collect();
        for k in old {
            if let Some(p) = m.remove(&k).and_then(|j| j.still) {
                let _ = fs::remove_file(p);
            }
        }
        m.insert(id, Job { state: "queued", pct: 0.0, msg: "Waiting for the clip before it".into(), error: String::new(), file: String::new(), still: None, saved: None, at: now(), result: Value::Null });
    });
    std::thread::spawn(move || {
        let r = render(&b, id, &tpl, props, code.as_deref(), &photos, target);
        update(id, |j| {
            j.at = now();
            match r {
                Ok(()) => {
                    j.state = "done";
                    j.pct = 100.0;
                    j.msg = "Done".into();
                }
                Err(e) => {
                    j.state = "error";
                    j.error = e;
                }
            }
        });
    });
    Ok(id)
}

/// Files that are deleted when the render ends, whichever way it ends.
struct Copies(Vec<PathBuf>);

impl Drop for Copies {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

fn render(b: &Path, id: u64, tpl: &str, mut props: Value, code: Option<&str>, photos: &[PathBuf], target: Option<(PathBuf, String)>) -> Result<(), String> {
    let _g = RENDER.lock().unwrap_or_else(|e| e.into_inner());
    update(id, |j| {
        j.state = "running";
        j.msg = "Preparing".into();
    });
    write_kit(b, false)?;
    let k = kit(b);
    let work = b.join("work");
    fs::create_dir_all(&work).map_err(|e| video::why(&e))?;
    // The render reads pictures from the kit's public folder; the copies go again afterwards.
    let tmp = k.join("public").join("tmp");
    let copies = Copies(photos.iter().enumerate().map(|(i, p)| tmp.join(format!("{id}-{i}.{}", ext_of(&p.to_string_lossy())))).collect());
    if !photos.is_empty() {
        fs::create_dir_all(&tmp).map_err(|e| video::why(&e))?;
        for (from, to) in photos.iter().zip(&copies.0) {
            fs::copy(from, to).map_err(|e| video::why(&e))?;
        }
        props["photos"] = copies.0.iter().filter_map(|p| p.file_name()).map(|n| json!(format!("tmp/{}", n.to_string_lossy()))).collect();
    }
    let pf = work.join(format!("props-{id}.json"));
    fs::write(&pf, props.to_string()).map_err(|e| video::why(&e))?;
    let custom = k.join(CUSTOM);
    if let Some(c) = code {
        fs::write(&custom, c).map_err(|e| video::why(&e))?;
    }
    let ext = target.as_ref().map(|(_, f)| ext_of(f)).unwrap_or_default();
    let is_h264 = tpl == "HyperScene" || ext == "mp4";
    let is_picture = target.is_none() || ext == "png";
    let out = work.join(if is_picture { format!("still-{id}.png") } else { format!("clip-{id}.{}", if is_h264 { "mp4" } else { "mov" }) });
    let mut cmd = node_cmd(b);
    cmd.arg(remotion_cli(b)).current_dir(&k);
    if !is_picture {
        if is_h264 {
            cmd.args(["render", "src/index.ts", tpl]).arg(&out).args(["--codec=h264", "--image-format=jpeg"]);
        } else {
            cmd.args(["render", "src/index.ts", tpl]).arg(&out).args(["--codec=prores", "--prores-profile=4444", "--pixel-format=yuva444p10le", "--image-format=png"]);
        }
    } else {
        cmd.args(["still", "src/index.ts", tpl]).arg(&out).arg("--frame=-1");
        // A saved picture has twice the pixels, so it stays sharp in 4K edits and posts.
        if target.is_some() {
            cmd.arg("--scale=2");
        }
    }
    cmd.arg(format!("--props={}", pf.display()));
    if let Some(br) = std::env::var_os("TERRA_CLIP_BROWSER") {
        cmd.arg(format!("--browser-executable={}", br.to_string_lossy()));
    }
    let r = run(cmd, 900, |l| {
        if let Some(p) = l.strip_prefix("Bundling ").and_then(percent_in) {
            update(id, |j| {
                j.msg = "Preparing".into();
                j.pct = p * 0.1;
            });
        } else if let Some((w, f)) = frames_in(l) {
            update(id, |j| {
                j.msg = if w == "Rendered" { "Drawing frames".into() } else { "Saving the video".into() };
                j.pct = if w == "Rendered" { 10.0 + f * 75.0 } else { 85.0 + f * 14.0 };
            });
        }
    });
    if code.is_some() {
        let _ = fs::write(&custom, KIT.iter().find(|(n, _)| *n == CUSTOM).unwrap().1);
    }
    let _ = fs::remove_file(&pf);
    r?;
    match target {
        None => {
            update(id, |j| j.still = Some(out));
            Ok(())
        }
        Some((dir, file)) => {
            fs::create_dir_all(&dir).map_err(|e| format!("Could not make the folder {}: {}", dir.display(), video::why(&e)))?;
            let _lk = video::LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let dest = video::free_path(&dir, &file, |p| p.exists());
            if fs::rename(&out, &dest).is_err() {
                fs::copy(&out, &dest).map_err(|e| format!("Could not save the clip: {}", video::why(&e)))?;
                let _ = fs::remove_file(&out);
            }
            let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            update(id, |j| {
                j.file = name;
                j.saved = Some(dest);
            });
            Ok(())
        }
    }
}

// ---- Tools on the clip maker: ffmpeg from Remotion's compositor, whisper.cpp, and the Still and Short compositions. ----

const IMAGE_EXT: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
pub(crate) const VIDEO_EXT: [&str; 3] = ["mp4", "mov", "m4v"];

pub(crate) fn ext_of(f: &str) -> String {
    f.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn compositor(b: &Path) -> PathBuf {
    let pkg = if cfg!(windows) { "compositor-win32-x64-msvc" } else if cfg!(target_os = "macos") { "compositor-darwin-arm64" } else { "compositor-linux-x64-gnu" };
    kit(b).join("node_modules").join("@remotion").join(pkg)
}

pub fn ffmpeg_cmd(_app: &Path) -> Command {
    let b = base();
    let dir = compositor(&b);
    let exe = dir.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    if exe.is_file() {
        return ff(&b, "ffmpeg");
    }
    let mut cmd = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    cmd
}

pub(crate) fn ff(b: &Path, tool: &str) -> Command {
    let dir = compositor(b);
    let mut cmd = Command::new(dir.join(if cfg!(windows) { format!("{tool}.exe") } else { tool.to_string() }));
    if !cfg!(windows) {
        cmd.env("LD_LIBRARY_PATH", &dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    cmd
}

pub(crate) fn ff_run(cmd: Command) -> Result<(), String> {
    run(cmd, 1800, |_| {})
}

/// Seconds, video size and whether there is sound, or None when ffprobe cannot read the file.
fn probe(b: &Path, f: &Path) -> Option<(f64, u64, u64, bool)> {
    let mut cmd = ff(b, "ffprobe");
    cmd.args(["-show_entries", "format=duration:stream=codec_type,width,height", "-of", "json"]).arg(f);
    let out = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let secs = v["format"]["duration"].as_str().and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
    let streams = v["streams"].as_array()?;
    let vid = streams.iter().find(|s| s["codec_type"] == "video");
    let audio = streams.iter().any(|s| s["codec_type"] == "audio");
    Some((secs, vid.and_then(|s| s["width"].as_u64()).unwrap_or(0), vid.and_then(|s| s["height"].as_u64()).unwrap_or(0), audio))
}

fn remotion(b: &Path, id: u64, comp: &str, props: &Value, out: &Path, msg: &str) -> Result<(), String> {
    let work = b.join("work");
    fs::create_dir_all(&work).map_err(|e| video::why(&e))?;
    let pf = work.join(format!("props-{id}.json"));
    fs::write(&pf, props.to_string()).map_err(|e| video::why(&e))?;
    let mut cmd = node_cmd(b);
    cmd.arg(remotion_cli(b)).current_dir(kit(b)).args(["render", "src/index.ts", comp]).arg(out).args(["--codec=h264", "--image-format=jpeg"]);
    cmd.arg(format!("--props={}", pf.display()));
    if let Some(br) = std::env::var_os("TERRA_CLIP_BROWSER") {
        cmd.arg(format!("--browser-executable={}", br.to_string_lossy()));
    }
    let msg = msg.to_string();
    let r = run(cmd, 1800, |l| {
        if let Some((w, f)) = frames_in(l) {
            update(id, |j| {
                j.msg = if w == "Rendered" { msg.clone() } else { "Saving the video".into() };
                j.pct = if w == "Rendered" { 10.0 + f * 75.0 } else { 85.0 + f * 14.0 };
            });
        }
    });
    let _ = fs::remove_file(&pf);
    r
}

/// Moves a finished file into dir under name, or "name (2)"…, never over another file.
pub(crate) fn place(from: &Path, dir: &Path, name: &str) -> Result<String, String> {
    fs::create_dir_all(dir).map_err(|e| video::why(&e))?;
    let _lk = video::LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dest = video::free_path(dir, name, |p| p.exists());
    if fs::rename(from, &dest).is_err() {
        fs::copy(from, &dest).map_err(|e| format!("Could not save the file: {}", video::why(&e)))?;
        let _ = fs::remove_file(from);
    }
    Ok(dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

fn input(d: &Path, sub: &str, file: &str, exts: &[&str]) -> Result<PathBuf, String> {
    if !video::valid_file(file) || !exts.contains(&ext_of(file).as_str()) {
        return Err("That file cannot be used here.".into());
    }
    let p = d.join(sub).join(file);
    if p.is_file() { Ok(p) } else { Err(format!("{file} is not in {sub} any more.")) }
}

fn stem_slug(file: &str) -> String {
    let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
    let s: String = file_slug(stem, "image").chars().take(40).collect();
    s.trim_matches('-').to_string()
}

/// Starts a tool job. `v.kind` is one of the names in the list below.
pub fn tool(app: &Path, c: &crate::Config, v: &Value) -> Result<u64, (u16, String)> {
    let b = base();
    if !ready(&b) {
        return Err((409, "The clip maker is not set up yet. Press Get clip maker in the Infographics step first.".into()));
    }
    let kind = v["kind"].as_str().unwrap_or("").to_string();
    if !["still", "voice", "check", "names", "short", "ytshort", "cues", "film", "look", "check-pics", "openings", "words"].contains(&kind.as_str()) {
        return Err((400, "Unknown tool.".into()));
    }
    let folder = v["folder"].as_str().unwrap_or("");
    let has_folder = !folder.trim().is_empty();
    let d = if kind == "openings" || kind == "words" || (kind == "ytshort" && !has_folder) {
        let root = crate::pack::root(app);
        let _ = fs::create_dir_all(&root);
        root
    } else {
        let d = video::dir(app, folder)?;
        if !d.is_dir() {
            return Err((404, "The video folder does not exist yet.".into()));
        }
        d
    };
    let (v, c) = (v.clone(), c.clone());
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    jobs(|m| {
        m.insert(id, Job { state: "queued", pct: 0.0, msg: "Waiting for the job before it".into(), error: String::new(), file: String::new(), still: None, saved: None, at: now(), result: Value::Null });
    });
    std::thread::spawn(move || {
        let r = {
            let _g = RENDER.lock().unwrap_or_else(|e| e.into_inner());
            update(id, |j| {
                j.state = "running";
                j.msg = "Starting".into();
            });
            write_kit(&b, false).and_then(|_| match kind.as_str() {
                "still" => t_still(&b, id, &d, &v),
                "voice" => t_voice(&b, id, &d, &v),
                "check" => t_check(&b, id, &d),
                "names" => t_names(&b, id, &d, &v),
                "cues" => t_cues(&b, id, &d, &v),
                "film" => crate::film::make(&b, id, &d, &v),
                "look" => crate::look::look(&b, id, &d, &v, &|dir, name, ask| crate::see(&c, dir, name, ask)),
                "check-pics" => crate::look::check(&b, id, &d, &v, &|dir, name, ask| crate::see(&c, dir, name, ask)),
                "openings" => t_openings(&b, id, &v),
                "words" => t_words(&b, id, &v),
                "ytshort" => t_ytshort(&b, id, &d, has_folder, &v, &|dir, name, ask| crate::see(&c, dir, name, ask)),
                _ => t_short(&b, id, &d, &v, &|dir, name, ask| crate::see(&c, dir, name, ask)),
            })
        };
        update(id, |j| {
            j.at = now();
            match r {
                Ok(res) => {
                    j.state = "done";
                    j.pct = 100.0;
                    j.msg = "Done".into();
                    if let Some(f) = res["file"].as_str() {
                        j.file = f.to_string();
                    }
                    j.result = res;
                }
                Err(e) => {
                    j.state = "error";
                    j.error = e;
                }
            }
        });
    });
    Ok(id)
}

fn t_still(b: &Path, id: u64, d: &Path, v: &Value) -> Result<Value, String> {
    let file = v["file"].as_str().unwrap_or("");
    let src = input(d, video::SUBS[2], file, &IMAGE_EXT)?;
    let mv = v["move"].as_str().filter(|m| ["in", "out", "left", "right"].contains(m)).unwrap_or("in");
    let tmp = kit(b).join("public").join("tmp");
    fs::create_dir_all(&tmp).map_err(|e| video::why(&e))?;
    let name = format!("{id}.{}", ext_of(file));
    fs::copy(&src, tmp.join(&name)).map_err(|e| video::why(&e))?;
    let out = b.join("work").join(format!("still-{id}.mp4"));
    let secs = v["seconds"].as_f64().filter(|s| (3.0..=20.0).contains(s)).unwrap_or(8.0);
    let r = remotion(b, id, "Still", &json!({"seconds": secs, "src": format!("tmp/{name}"), "move": mv}), &out, "Drawing the camera move");
    let _ = fs::remove_file(tmp.join(&name));
    r?;
    let f = place(&out, &d.join(video::SUBS[3]), &format!("still-{}.mp4", stem_slug(file)))?;
    Ok(json!({"file": f}))
}

fn t_voice(b: &Path, id: u64, d: &Path, v: &Value) -> Result<Value, String> {
    let acts: Vec<String> = v["acts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    if acts.is_empty() || acts.len() > 40 {
        return Err("No act MP3s were sent.".into());
    }
    let pause = v["pause"].as_f64().filter(|p| (0.0..=5.0).contains(p)).unwrap_or(1.0);
    let tighten = v["tighten"].as_bool().unwrap_or(false);
    let narr = d.join(video::NARR);
    let lev = narr.join("levelled");
    fs::create_dir_all(&lev).map_err(|e| video::why(&e))?;
    let work = b.join("work");
    fs::create_dir_all(&work).map_err(|e| video::why(&e))?;
    let mut done = Vec::new();
    for (i, a) in acts.iter().enumerate() {
        let src = input(d, video::NARR, a, &["mp3", "wav"])?;
        update(id, |j| {
            j.msg = format!("{} act {} of {}", if tighten { "Tightening & levelling" } else { "Levelling" }, i + 1, acts.len());
            j.pct = i as f64 / (acts.len() + 1) as f64 * 100.0;
        });
        let tmp = work.join(format!("lev-{id}-{i}.mp3"));
        // The clip maker's FFmpeg has no silenceremove, so the app shortens the pauses itself.
        let tight = work.join(format!("tight-{id}-{i}.wav"));
        if tighten {
            let x = crate::film::tighten(&crate::film::sound(b, &src)?);
            fs::File::create(&tight).and_then(|f| crate::film::wav(&mut std::io::BufWriter::new(f), &x)).map_err(|e| video::why(&e))?;
        }
        let mut c = ff(b, "ffmpeg");
        c.arg("-y").arg("-i").arg(if tighten { &tight } else { &src }).args(["-af", "loudnorm=I=-16:TP=-1.5:LRA=11", "-ar", "44100", "-c:a", "libmp3lame", "-b:a", "192k"]).arg(&tmp);
        let made = ff_run(c);
        let _ = fs::remove_file(&tight);
        made.map_err(|e| format!("Act {} could not be levelled. {e}", i + 1))?;
        done.push(tmp);
    }
    update(id, |j| {
        j.msg = "Joining the acts into one MP3".into();
        j.pct = 90.0;
    });
    let all = work.join(format!("all-{id}.mp3"));
    let mut c = ff(b, "ffmpeg");
    c.arg("-y");
    for f in &done {
        c.arg("-i").arg(f);
    }
    let n = done.len();
    let mut graph = String::new();
    for i in 0..n {
        if i + 1 < n {
            graph.push_str(&format!("[{i}:a]apad=pad_dur={pause}[a{i}];"));
        } else {
            graph.push_str(&format!("[{i}:a]anull[a{i}];"));
        }
    }
    for i in 0..n {
        graph.push_str(&format!("[a{i}]"));
    }
    graph.push_str(&format!("concat=n={n}:v=0:a=1[o]"));
    c.args(["-filter_complex", &graph, "-map", "[o]", "-c:a", "libmp3lame", "-b:a", "192k"]).arg(&all);
    ff_run(c).map_err(|e| format!("The acts could not be joined. {e}"))?;
    let mut files = Vec::new();
    for (f, a) in done.iter().zip(&acts) {
        files.push(place(f, &lev, a)?);
    }
    let joined = place(&all, &narr, "voice-all-acts.mp3")?;
    Ok(json!({"file": joined, "levelled": files, "tightened": tighten}))
}

fn thumb_name(f: &Path) -> String {
    let meta = fs::metadata(f).ok();
    let key = format!("{}|{}|{:?}", f.display(), meta.as_ref().map(|m| m.len()).unwrap_or(0), meta.and_then(|m| m.modified().ok()));
    format!("{}.png", fnv(&[key.as_bytes()]))
}

fn t_check(b: &Path, id: u64, d: &Path) -> Result<Value, String> {
    let thumbs = b.join("thumbs");
    fs::create_dir_all(&thumbs).map_err(|e| video::why(&e))?;
    let mut list = Vec::new();
    for sub in [video::SUBS[3], video::SUBS[4]] {
        for f in video::files(&d.join(sub)).into_iter().filter(|f| VIDEO_EXT.contains(&ext_of(f).as_str())) {
            list.push((sub, f));
        }
    }
    let total = list.len().max(1);
    let mut out = Vec::new();
    for (i, (sub, f)) in list.iter().enumerate() {
        update(id, |j| {
            j.msg = format!("Checking {f}");
            j.pct = i as f64 / total as f64 * 100.0;
        });
        let p = d.join(sub).join(f);
        let info = probe(b, &p);
        let (secs, w, h, audio) = info.unwrap_or((0.0, 0, 0, false));
        let problem = if info.is_none() || w == 0 {
            "Cannot be read; the file may be broken or still downloading."
        } else if secs < 1.0 {
            "Shorter than 1 second."
        } else {
            ""
        };
        let tn = thumb_name(&p);
        let tp = thumbs.join(&tn);
        if problem.is_empty() && !tp.exists() {
            let mut c = ff(b, "ffmpeg");
            c.arg("-y").args(["-ss", &format!("{:.2}", (secs / 2.0).min(2.0))]).arg("-i").arg(&p).args(["-frames:v", "1", "-vf", "scale=320:-2"]).arg(&tp);
            let _ = ff_run(c);
        }
        out.push(json!({"sub": sub, "file": f, "seconds": (secs * 10.0).round() / 10.0, "width": w, "height": h, "audio": audio,
            "problem": problem, "thumb": if tp.exists() { format!("/api/tools/thumb/{tn}") } else { String::new() }}));
    }
    Ok(json!({"clips": out}))
}

pub fn thumb(name: &str) -> Option<Vec<u8>> {
    let ok = name.len() == 20 && name.ends_with(".png") && name[..16].chars().all(|c| c.is_ascii_hexdigit());
    if !ok {
        return None;
    }
    fs::read(base().join("thumbs").join(name)).ok()
}

/// Whisper's words for a sound or video file, with times in seconds.
fn listen(b: &Path, id: u64, src: &Path, what: &str) -> Result<Vec<(String, f64, f64)>, String> {
    let work = b.join("work");
    fs::create_dir_all(&work).map_err(|e| video::why(&e))?;
    let wav = work.join(format!("w-{id}.wav"));
    let js = work.join(format!("w-{id}.json"));
    let mut c = ff(b, "ffmpeg");
    c.arg("-y").arg("-i").arg(src).args(["-vn", "-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"]).arg(&wav);
    ff_run(c).map_err(|e| format!("The sound could not be read. {e}"))?;
    let mut cmd = node_cmd(b);
    cmd.arg(kit(b).join("scripts").join("whisper.mjs")).arg(b.join("whisper")).arg(&wav).arg(&js).current_dir(kit(b));
    let what = what.to_string();
    let r = run(cmd, 3600, |l| {
        if let Ok(v) = serde_json::from_str::<Value>(l) {
            let step = v["step"].as_str().unwrap_or("").to_string();
            let pct = v["pct"].as_f64();
            update(id, |j| {
                j.msg = if step == "Listening" { format!("Listening to {what}") } else { step };
                if let Some(p) = pct {
                    j.pct = p.clamp(0.0, 100.0);
                }
            });
        }
    });
    let _ = fs::remove_file(&wav);
    r.map_err(|e| {
        if e.contains("MODEL_DOWNLOAD_FAILED") || e.contains("huggingface") {
            "Could not download the Whisper model (about 150 MB, from huggingface.co). Check the internet connection and try again.".to_string()
        } else if e.contains("whisper.cpp") || e.contains("installWhisperCpp") || e.contains("whisper-bin") {
            "Could not get Whisper (once, from GitHub). Check the internet connection and try again.".to_string()
        } else {
            format!("Whisper could not listen to this file. {}", e.lines().last().unwrap_or("").chars().take(300).collect::<String>())
        }
    })?;
    let v: Value = serde_json::from_slice(&fs::read(&js).map_err(|e| video::why(&e))?).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&js);
    Ok(whole_words(v.as_array().into_iter().flatten().map(|w| (w["text"].as_str().unwrap_or("").to_string(), w["start"].as_f64().unwrap_or(0.0), w["end"].as_f64().unwrap_or(0.0)))))
}

/// Whisper hands rare words over in pieces (" Mag", "ist", "ether", "ium"). Only a piece with a space in front starts a new word.
fn whole_words(pieces: impl Iterator<Item = (String, f64, f64)>) -> Vec<(String, f64, f64)> {
    let mut out: Vec<(String, f64, f64)> = Vec::new();
    for (text, start, end) in pieces {
        match out.last_mut() {
            Some(last) if !text.starts_with(char::is_whitespace) => {
                last.0.push_str(&text);
                last.2 = end.max(last.2);
            }
            _ => out.push((text, start, end)),
        }
    }
    out.retain_mut(|w| {
        w.0 = w.0.trim().to_string();
        !w.0.is_empty()
    });
    out
}

/// Gives the words of `say`, which are spelled right, the times at which Whisper heard them. None when too few of them were heard.
fn on_time(say: &str, heard: &[(String, f64, f64)]) -> Option<Vec<(String, f64, f64)>> {
    let want: Vec<&str> = say.split_whitespace().collect();
    let (n, m) = (want.len(), heard.len());
    if n == 0 || m == 0 || n > 600 || m > 600 {
        return None;
    }
    // The best way to lay the two texts side by side; skipping a word on either side costs a little.
    const SKIP: f64 = -0.35;
    let (a, b): (Vec<String>, Vec<String>) = (want.iter().map(|w| norm(w)).collect(), heard.iter().map(|w| norm(&w.0)).collect());
    let fit: Vec<Vec<f64>> = a.iter().map(|x| b.iter().map(|y| similar(x, y)).collect()).collect();
    let mut best = vec![vec![0.0; m + 1]; n + 1];
    for (i, row) in best.iter_mut().enumerate() {
        row[0] = SKIP * i as f64;
    }
    for j in 0..=m {
        best[0][j] = SKIP * j as f64;
    }
    for i in 1..=n {
        for j in 1..=m {
            best[i][j] = (best[i - 1][j - 1] + fit[i - 1][j - 1] * 1.6 - 0.6).max(best[i - 1][j] + SKIP).max(best[i][j - 1] + SKIP);
        }
    }
    let mut at: Vec<Option<(f64, f64)>> = vec![None; n];
    let (mut i, mut j, mut sure) = (n, m, 0);
    while i > 0 && j > 0 {
        if (best[i][j] - best[i - 1][j - 1] - fit[i - 1][j - 1] * 1.6 + 0.6).abs() < 1e-9 {
            at[i - 1] = Some((heard[j - 1].1, heard[j - 1].2));
            sure += usize::from(fit[i - 1][j - 1] >= 0.8);
            (i, j) = (i - 1, j - 1);
        } else if (best[i][j] - best[i - 1][j] - SKIP).abs() < 1e-9 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    if sure * 2 < n {
        return None;
    }
    // Words that were not heard share the time between their neighbours.
    let mut out: Vec<(String, f64, f64)> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        if let Some((s, e)) = at[i] {
            out.push((want[i].to_string(), s, e));
            i += 1;
            continue;
        }
        let k = (i..n).find(|&k| at[k].is_some()).unwrap_or(n);
        let from = out.last().map_or(heard[0].1, |w| w.2);
        let to = if k < n { at[k].unwrap().0.max(from) } else { heard[m - 1].2.max(from) };
        let step = (to - from) / (k - i) as f64;
        for (q, w) in want[i..k].iter().enumerate() {
            out.push((w.to_string(), from + step * q as f64, from + step * (q + 1) as f64));
        }
        i = k;
    }
    Some(out)
}

fn phonetic_norm(s: &str) -> String {
    norm(s)
        .replace("zh", "j")
        .replace("ph", "f")
        .replace("ch", "c")
        .replace("sh", "s")
        .replace("ou", "o")
        .replace("oo", "u")
        .replace("ee", "i")
        .replace(['q', 'c'], "k")
        .replace('y', "i")
}

/// Snaps split or misheard Whisper tokens (e.g. "Pac" "ic" "roc" "uda" -> "Pachycrocuta") back to exact script/vocab words.
pub fn snap_words_to_script(words: Vec<(String, f64, f64)>, script: &str, vocab: &str) -> Vec<(String, f64, f64)> {
    let mut dict: Vec<(String, String, bool)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for src in [script, vocab] {
        for raw in src.split_whitespace() {
            let clean = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'');
            let n = norm(clean);
            let proper = clean.chars().next().is_some_and(|c| c.is_uppercase());
            if n.len() >= 5 && seen.insert(n.clone()) {
                dict.push((clean.to_string(), n, proper));
            }
        }
    }
    if dict.is_empty() || words.is_empty() {
        return words;
    }
    let script_norm: String = script.split_whitespace().map(norm).collect::<Vec<_>>().join(" ");
    let mut out = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let mut matched: Option<(usize, String)> = None;
        let mut best_sim = 0.0_f64;
        for n in (1..=4).rev() {
            if i + n > words.len() {
                continue;
            }
            if n >= 2 && !script_norm.is_empty() {
                let last_tok = norm(&words[i + n - 1].0);
                if last_tok.len() >= 4 && dict.iter().any(|(_, dn, _)| *dn == last_tok) {
                    continue;
                }
                let phrase: String = words[i..i + n].iter().map(|w| norm(&w.0)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
                if !phrase.is_empty() && script_norm.contains(&phrase) {
                    continue;
                }
            }
            let joined: String = words[i..i + n].iter().map(|w| norm(&w.0)).collect();
            if joined.len() < 5 {
                continue;
            }
            for (orig, dn, proper) in &dict {
                if n == 1 && joined == *dn {
                    matched = None;
                    best_sim = 1.0;
                    break;
                }
                if n >= 2 && dn.len() < 8 && !*proper {
                    // Short lowercase words only merge when tokens are an exact split (e.g. "hy"+"ena" -> "hyena").
                    if joined != *dn {
                        continue;
                    }
                }
                if (dn.len() as isize - joined.len() as isize).abs() > 5 {
                    continue;
                }
                let min_sim = if n == 1 && !*proper {
                    0.82
                } else if *proper && dn.len() >= 7 {
                    0.56
                } else if dn.len() >= 8 {
                    0.72
                } else {
                    0.88
                };
                let sim = if *proper && dn.len() >= 7 {
                    similar(&joined, dn).max(similar(&phonetic_norm(&joined), &phonetic_norm(dn)))
                } else {
                    similar(&joined, dn)
                };
                if sim >= min_sim && sim > best_sim {
                    best_sim = sim;
                    matched = Some((n, orig.clone()));
                }
            }
            if best_sim >= 0.99 {
                break;
            }
        }
        if let Some((n, orig)) = matched {
            let start = words[i].1;
            let end = words[i + n - 1].2.max(start + 0.1);
            let trail = words[i + n - 1].0.trim().chars().last().filter(|c| ['.', ',', '!', '?'].contains(c));
            let text = if let Some(p) = trail {
                if orig.ends_with(['.', ',', '!', '?']) { orig } else { format!("{orig}{p}") }
            } else {
                orig
            };
            out.push((text, start, end));
            i += n;
        } else {
            out.push(words[i].clone());
            i += 1;
        }
    }
    out
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn similar(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    1.0 - prev[b.len()] as f64 / a.len().max(b.len()) as f64
}

/// For one name: Some((heard, at, exact)) for the closest run of 1 to 3 heard words.
fn closest(name: &str, words: &[(String, f64, f64)]) -> Option<(String, f64, f64)> {
    let want = norm(name);
    let mut best: Option<(String, f64, f64)> = None;
    for i in 0..words.len() {
        for n in 1..=3 {
            if i + n > words.len() {
                break;
            }
            let joined: String = words[i..i + n].iter().map(|w| norm(&w.0)).collect();
            let sim = similar(&want, &joined);
            if best.as_ref().is_none_or(|b| sim > b.2) {
                let text = words[i..i + n].iter().map(|w| w.0.trim()).collect::<Vec<_>>().join(" ");
                best = Some((text, words[i].1, sim));
            }
        }
    }
    best
}

/// Groups Whisper word tokens into documentary subtitle cues (breaking on silences >= 0.45s, sentence punctuation, or ~6.0 s) and attaches per-word timings (`wt`).
pub fn build_whisper_cues(words: &[(String, f64, f64)]) -> Vec<Value> {
    let r3 = |x: f64| (x * 1000.0).round() / 1000.0;
    let mut cues = Vec::new();
    let mut start = 0.0f64;
    let mut end = 0.0f64;
    let mut buf: Vec<(String, f64, f64)> = Vec::new();
    let flush = |cues: &mut Vec<Value>, buf: &mut Vec<(String, f64, f64)>, s: f64, e: f64| {
        if buf.is_empty() {
            return;
        }
        let mut tokens: Vec<&str> = Vec::new();
        let mut wt: Vec<[f64; 2]> = Vec::new();
        for (tok, ws, we) in buf.iter() {
            let parts: Vec<&str> = tok.split_whitespace().collect();
            if parts.len() <= 1 {
                if let Some(p) = parts.first() {
                    tokens.push(*p);
                    wt.push([r3(*ws), r3((*we).max(*ws))]);
                }
            } else {
                let dur = (*we - *ws).max(0.05);
                let step = dur / parts.len() as f64;
                for (pi, p) in parts.iter().enumerate() {
                    let ps = *ws + step * pi as f64;
                    let pe = *ws + step * (pi + 1) as f64;
                    tokens.push(*p);
                    wt.push([r3(ps), r3(pe.max(ps))]);
                }
            }
        }
        let text = tokens.join(" ");
        if !text.is_empty() {
            cues.push(json!({
                "start": r3(s),
                "end": r3(e.max(s + 0.1)),
                "text": text,
                "wt": wt
            }));
        }
        buf.clear();
    };
    for (raw, ws, we) in words {
        let w = raw.trim();
        if w.is_empty() {
            continue;
        }
        if !buf.is_empty() && *ws - end >= 0.45 && end - start >= 0.8 {
            flush(&mut cues, &mut buf, start, end);
        }
        if buf.is_empty() {
            start = *ws;
        }
        end = (*we).max(*ws);
        buf.push((w.to_string(), *ws, (*we).max(*ws)));
        let punct = w.ends_with(['.', '!', '?']);
        if (punct && end - start >= 1.2) || (end - start >= 6.0 && buf.len() >= 6) || buf.len() >= 18 {
            flush(&mut cues, &mut buf, start, end);
        }
    }
    flush(&mut cues, &mut buf, start, end);
    cues
}

fn t_cues(b: &Path, id: u64, d: &Path, v: &Value) -> Result<Value, String> {
    let acts: Vec<String> = v["acts"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if acts.is_empty() || acts.len() > 40 {
        return Err("No act audio files were sent.".into());
    }
    let scripts: Vec<String> = v["scripts"]
        .as_array()
        .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
        .unwrap_or_default();
    let vocab = v["vocab"].as_str().unwrap_or("");
    let mut out = Vec::with_capacity(acts.len());
    for (i, f) in acts.iter().enumerate() {
        let src = input(d, video::NARR, f, &["mp3", "wav"])?;
        let raw_words = listen(b, id, &src, &format!("act {} of {} for exact cues", i + 1, acts.len()))?;
        let act_script = scripts.get(i).map(|s| s.as_str()).unwrap_or("");
        let words = if !act_script.is_empty() || !vocab.is_empty() {
            snap_words_to_script(raw_words, act_script, vocab)
        } else {
            raw_words
        };
        let secs = probe(b, &src)
            .map(|(s, _, _, _)| (s * 1000.0).round() / 1000.0)
            .or_else(|| edit::sound_info(&src).map(|(s, _, _)| (s * 1000.0).round() / 1000.0))
            .unwrap_or_else(|| words.last().map(|w| w.2).unwrap_or(0.0));
        let cues = build_whisper_cues(&words);
        out.push(json!({"file": f, "seconds": secs, "cues": cues, "words": words.len(), "cues_source": "whisper"}));
    }
    Ok(json!({"acts": out}))
}

fn t_names(b: &Path, id: u64, d: &Path, v: &Value) -> Result<Value, String> {
    let acts = v["acts"].as_array().cloned().unwrap_or_default();
    if acts.is_empty() || acts.len() > 40 {
        return Err("No acts were sent.".into());
    }
    let mut out = Vec::new();
    for (i, a) in acts.iter().enumerate() {
        let file = a["file"].as_str().unwrap_or("");
        let src = input(d, video::NARR, file, &["mp3", "wav"])?;
        let words = listen(b, id, &src, &format!("act {} of {}", i + 1, acts.len()))?;
        let mut odd = Vec::new();
        for name in a["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str()).take(40) {
            match closest(name, &words) {
                Some((heard, at, sim)) if sim >= 0.8 => {
                    let _ = (heard, at);
                }
                Some((heard, at, sim)) if sim >= 0.45 => odd.push(json!({"name": name, "heard": heard, "at": (at * 10.0).round() / 10.0})),
                _ => odd.push(json!({"name": name, "heard": "", "at": Value::Null})),
            }
        }
        out.push(json!({"file": file, "odd": odd, "words": words.len()}));
    }
    Ok(json!({"acts": out}))
}

/// Draws the part in `seg` as an upright video with captions. Gives back the file, whether it has captions, and what went wrong on the way.
/// `known` are the words of the part with their times, and `say` is what is said in it, spelled right.
fn upright(b: &Path, id: u64, seg: &Path, secs: f64, v: &Value, variant: usize, known: Vec<(String, f64, f64)>, see: crate::look::See) -> Result<(PathBuf, bool, String), String> {
    let mut notes = Vec::new();
    let say = v["say"].as_str().unwrap_or("");
    let words = if known.is_empty() {
        // Captions are a bonus: without Whisper the Short is still made, just without them.
        match listen(b, id, seg, "the part for captions") {
            Ok(w) => on_time(say, &w).unwrap_or_else(|| snap_words_to_script(w, v["script"].as_str().unwrap_or(""), v["vocab"].as_str().unwrap_or(""))),
            Err(e) => {
                notes.push(format!("It has no captions: {e}"));
                Vec::new()
            }
        }
    } else {
        on_time(say, &known).unwrap_or(known)
    };
    let (shots, missed) = crate::look::aim(b, id, seg, secs, v["topic"].as_str().unwrap_or(""), see);
    if !missed.is_empty() {
        notes.push(format!("It shows the middle of the picture, because the AI could not look for the animal: {missed}"));
    }
    let title: String = v["title"].as_str().unwrap_or("").chars().take(90).collect();
    let end: String = v["end"].as_str().unwrap_or("").chars().take(70).collect();
    let style = if v["style"].as_str() == Some("classic") { "classic" } else { "kinetic" };
    let ws: Vec<Value> = words.iter().map(|(t, s, e)| json!({"text": t, "start": s, "end": e})).collect();
    let out = b.join("work").join(format!("short-{id}.mp4"));
    let props = json!({"seconds": secs, "src": format!("tmp/{id}.mp4"), "words": ws, "shots": shots, "title": title, "end": end, "style": style, "variant": variant});
    remotion(b, id, "Short", &props, &out, "Drawing the Short")?;
    Ok((out, !ws.is_empty(), notes.join(" ")))
}

fn t_short(b: &Path, id: u64, d: &Path, v: &Value, see: crate::look::See) -> Result<Value, String> {
    let file = v["file"].as_str().unwrap_or("");
    let src = input(d, video::SUBS[7], file, &VIDEO_EXT)?;
    let start = v["start"].as_f64().filter(|s| s.is_finite() && *s >= 0.0 && *s < 36_000.0).ok_or("The start time is not valid.")?;
    let secs = v["seconds"].as_f64().filter(|s| (10.0..=60.0).contains(s)).unwrap_or(45.0);
    let title: String = v["title"].as_str().unwrap_or("").chars().take(90).collect();
    let tmp = kit(b).join("public").join("tmp");
    fs::create_dir_all(&tmp).map_err(|e| video::why(&e))?;
    let seg = tmp.join(format!("{id}.mp4"));
    update(id, |j| j.msg = "Cutting the part from your video".into());
    let mut c = ff(b, "ffmpeg");
    c.arg("-y").args(["-ss", &format!("{start:.3}")]).arg("-i").arg(&src).args(["-t", &format!("{secs:.3}"), "-vf", "scale=1920:-2", "-r", &crate::look::SHORT_FPS.to_string(), "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "aac", "-b:a", "192k"]).arg(&seg);
    let cut = ff_run(c).map_err(|e| format!("That part of the video could not be cut. {e}"));
    if let Err(e) = cut {
        let _ = fs::remove_file(&seg);
        return Err(e);
    }
    if fs::metadata(&seg).map(|m| m.len()).unwrap_or(0) < 1024 || probe(b, &seg).is_none_or(|(s, _, _, _)| s < 0.5) {
        let _ = fs::remove_file(&seg);
        return Err("Start time is past the end of the video.".into());
    }
    let variant = fnv(&[title.as_bytes(), &start.to_bits().to_le_bytes()]).bytes().fold(0usize, |a, c| a.wrapping_add(c as usize)) % 4;
    let r = upright(b, id, &seg, secs, v, variant, Vec::new(), see);
    let _ = fs::remove_file(&seg);
    let (out, captions, note) = r?;
    let f = place(&out, &d.join(video::SUBS[6]), &short_name(v, "short.mp4".into()))?;
    Ok(json!({"file": f, "captions": captions, "note": note}))
}

pub fn parse_yt_id(raw: &str) -> Option<String> {
    let s = raw.trim();
    let valid = |id: &str| id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid(s) {
        return Some(s.to_string());
    }
    for marker in ["v=", "youtu.be/", "/shorts/", "/embed/", "/live/"] {
        if let Some(idx) = s.find(marker) {
            let rest = &s[idx + marker.len()..];
            let cand: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
            if valid(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// yt-dlp without a console window.
fn ytdlp() -> Result<Command, String> {
    #[allow(unused_mut)]
    let mut c = Command::new(find_ytdlp().ok_or("yt-dlp is not installed yet. Run: winget install yt-dlp.yt-dlp")?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    Ok(c)
}

/// The words of a YouTube json3 caption file that are spoken in the first `secs` seconds.
fn caption_words(v: &Value, secs: f64) -> String {
    let mut out = String::new();
    for e in v["events"].as_array().into_iter().flatten() {
        let from = e["tStartMs"].as_f64().unwrap_or(0.0);
        for s in e["segs"].as_array().into_iter().flatten() {
            if from + s["tOffsetMs"].as_f64().unwrap_or(0.0) < secs * 1000.0 {
                out.push_str(s["utf8"].as_str().unwrap_or(""));
                out.push(' ');
            }
        }
    }
    out.split_whitespace().filter(|w| !w.starts_with('[') && w.trim_matches('>') != "").collect::<Vec<_>>().join(" ")
}

/// Uploaded subtitles hold a whole line in one piece; YouTube's own captions have a time for every word.
fn by_line(v: &Value) -> bool {
    let long = |e: &Value| e["segs"].as_array().is_some_and(|s| s.len() == 1 && s[0]["utf8"].as_str().unwrap_or("").split_whitespace().count() > 1);
    let all = v["events"].as_array().map_or(&[][..], |a| a);
    all.iter().filter(|e| long(e)).count() * 2 > all.len()
}

/// Every word of a YouTube json3 caption file as [word, start, end] in seconds.
fn caption_times(v: &Value) -> Vec<(String, f64, f64)> {
    let mut out: Vec<(String, f64, f64)> = Vec::new();
    for e in v["events"].as_array().into_iter().flatten() {
        let (from, long) = (e["tStartMs"].as_f64().unwrap_or(0.0), e["dDurationMs"].as_f64().unwrap_or(0.0));
        let segs: Vec<(&str, f64)> = e["segs"].as_array().into_iter().flatten().map(|s| (s["utf8"].as_str().unwrap_or(""), s["tOffsetMs"].as_f64().unwrap_or(0.0))).collect();
        // Uploaded subtitles hold a whole line in one piece, so its words share the line's time.
        let one = segs.len() == 1 && segs[0].0.split_whitespace().count() > 1;
        for (text, at) in segs {
            let words: Vec<&str> = text.split_whitespace().filter(|w| !w.starts_with('[') && !w.ends_with(']') && w.trim_matches('>') != "").collect();
            let step = if one { long / words.len().max(1) as f64 } else { 0.0 };
            for (i, w) in words.iter().enumerate() {
                let t = (from + at + step * i as f64) / 1000.0;
                out.push((w.to_string(), t, t + 0.7));
            }
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    for i in 1..out.len() {
        out[i - 1].2 = out[i - 1].2.min(out[i].1.max(out[i - 1].1));
    }
    out
}

/// The English captions of one YouTube video, when `good` accepts them.
/// The error says whether to stop asking: yt-dlp is missing, or YouTube wants a pause.
fn captions(dir: &Path, vid: &str, good: &dyn Fn(&Value) -> bool) -> Result<Value, (String, bool)> {
    let mut error = String::new();
    // YouTube's own track first: "en" can be a machine translation, which YouTube soon refuses with "Too Many Requests".
    for langs in ["en-orig", "en,en-US,en-GB"] {
        let mut c = ytdlp().map_err(|e| (e, true))?;
        c.args(["--skip-download", "--no-playlist", "--write-subs", "--write-auto-subs", "--sub-langs", langs, "--sub-format", "json3", "-o"])
            .arg(dir.join("%(id)s.%(ext)s"))
            .arg(format!("https://www.youtube.com/watch?v={vid}"));
        let out = c.stdin(Stdio::null()).output().map_err(|e| (format!("Could not run yt-dlp: {e}"), true))?;
        let found = langs
            .split(',')
            .filter_map(|l| fs::read(dir.join(format!("{vid}.{l}.json3"))).ok())
            .filter_map(|x| serde_json::from_slice::<Value>(&x).ok())
            .find(|x| good(x));
        if let Some(x) = found {
            return Ok(x);
        }
        let err = String::from_utf8_lossy(&out.stderr);
        let failed = err.lines().rev().find(|l| l.contains("ERROR"));
        error = failed.unwrap_or("no English captions on YouTube").chars().take(200).collect();
        if error.contains("429") {
            return Err(("YouTube asks to wait a while before reading more captions. Try again in an hour.".into(), true));
        }
        if failed.is_some() {
            break;
        }
    }
    Err((error, false))
}

/// What is said in the first minute of the channel's own videos, from their English YouTube captions.
fn t_openings(b: &Path, id: u64, v: &Value) -> Result<Value, String> {
    let vids: Vec<String> = v["videos"].as_array().into_iter().flatten().filter_map(|x| parse_yt_id(x.as_str()?)).take(12).collect();
    let dir = b.join("work").join(format!("open-{id}"));
    fs::create_dir_all(&dir).map_err(|e| video::why(&e))?;
    let (mut texts, mut error) = (serde_json::Map::new(), String::new());
    for (n, vid) in vids.iter().enumerate() {
        update(id, |j| {
            j.msg = format!("Reading the opening of video {} of {}", n + 1, vids.len());
            j.pct = 100.0 * n as f64 / vids.len() as f64;
        });
        match captions(&dir, vid, &|x| caption_words(x, 60.0).split(' ').count() >= 20) {
            Ok(x) => {
                texts.insert(vid.clone(), json!(caption_words(&x, 60.0)));
            }
            Err((e, stop)) => {
                error = e;
                if stop {
                    break;
                }
            }
        }
    }
    let _ = fs::remove_dir_all(&dir);
    Ok(json!({"texts": texts, "error": error}))
}

/// Every spoken word of one published video with its time, to choose Shorts from.
fn t_words(b: &Path, id: u64, v: &Value) -> Result<Value, String> {
    let vid = parse_yt_id(v["video"].as_str().unwrap_or("")).ok_or("Enter a valid YouTube video ID or URL.")?;
    let dir = b.join("work").join(format!("words-{id}"));
    fs::create_dir_all(&dir).map_err(|e| video::why(&e))?;
    update(id, |j| j.msg = "Reading what is said in the video".into());
    let r = captions(&dir, &vid, &|x| caption_times(x).len() >= 50);
    let _ = fs::remove_dir_all(&dir);
    match r {
        Ok(x) => Ok(json!({"words": caption_times(&x).iter().map(|(w, s, e)| json!([w, (s * 100.0).round() / 100.0, (e * 100.0).round() / 100.0])).collect::<Vec<_>>()})),
        Err((e, _)) => Err(format!("The words of this video could not be read. {e}")),
    }
}

/// The file name for a finished Short: the one the page asks for, else `other`.
fn short_name(v: &Value, other: String) -> String {
    match v["name"].as_str().map(|n| file_slug(n, "short")) {
        Some(n) => format!("short-{}.mp4", n.chars().take(48).collect::<String>().trim_matches('-')),
        None => other,
    }
}

/// The words of a part of a published video, timed from the start of the part. Empty when its captions can't be read,
/// or when they are uploaded subtitles, which only have a time for each line: listening is more exact then.
fn part_words(b: &Path, id: u64, vid: &str, start: f64, secs: f64) -> Vec<(String, f64, f64)> {
    let dir = b.join("work").join(format!("words-{id}"));
    if fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    let r = captions(&dir, vid, &|x| caption_times(x).len() >= 50 && !by_line(x));
    let _ = fs::remove_dir_all(&dir);
    let all = r.map(|x| caption_times(&x)).unwrap_or_default();
    all.into_iter().filter(|w| w.1 >= start - 0.05 && w.1 < start + secs - 0.1).map(|(w, s, e)| (w, (s - start).max(0.0), e - start)).collect()
}

fn find_ytdlp() -> Option<PathBuf> {
    if let Ok(out) = Command::new("yt-dlp").arg("--version").output() {
        if out.status.success() {
            return Some(PathBuf::from("yt-dlp"));
        }
    }
    #[cfg(windows)]
    if let Some(la) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        let link = la.join(r"Microsoft\WinGet\Links\yt-dlp.exe");
        if link.is_file() {
            return Some(link);
        }
        let pkgs = la.join(r"Microsoft\WinGet\Packages");
        if let Ok(rd) = fs::read_dir(&pkgs) {
            for ent in rd.flatten() {
                if ent.file_name().to_string_lossy().starts_with("yt-dlp") {
                    let exe = ent.path().join("yt-dlp.exe");
                    if exe.is_file() {
                        return Some(exe);
                    }
                }
            }
        }
    }
    None
}

fn t_ytshort(b: &Path, id: u64, d: &Path, has_folder: bool, v: &Value, see: crate::look::See) -> Result<Value, String> {
    let raw = v["video"].as_str().unwrap_or("");
    let vid = parse_yt_id(raw).ok_or("Enter a valid YouTube video ID or URL.")?;
    let start = v["start"].as_f64().filter(|s| s.is_finite() && *s >= 0.0 && *s < 36_000.0).ok_or("The start time is not valid.")?;
    let secs = v["seconds"].as_f64().filter(|s| (10.0..=60.0).contains(s)).unwrap_or(45.0);

    let work = b.join("work");
    fs::create_dir_all(&work).map_err(|e| video::why(&e))?;
    let cached = work.join(format!("yt-{vid}.mp4"));
    if fs::metadata(&cached).map(|m| m.len()).unwrap_or(0) < 10_000 {
        let _ = fs::remove_file(&cached);
        let mut dc = ytdlp()?;
        update(id, |j| {
            j.msg = format!("Downloading YouTube video {vid}");
            j.pct = 8.0;
        });
        let ff_dir = b.join("ffmpeg");
        if ff_dir.is_dir() {
            dc.arg("--ffmpeg-location").arg(&ff_dir);
        }
        let url = format!("https://www.youtube.com/watch?v={vid}");
        dc.args(["--no-playlist", "-f", "bv*[height<=1080][ext=mp4]+ba[ext=m4a]/b[ext=mp4]/b", "--merge-output-format", "mp4", "-o"])
            .arg(&cached)
            .arg(&url);
        let out = dc.output().map_err(|e| format!("Could not run yt-dlp: {e}"))?;
        if !out.status.success() || fs::metadata(&cached).map(|m| m.len()).unwrap_or(0) < 10_000 {
            let _ = fs::remove_file(&cached);
            let err = String::from_utf8_lossy(&out.stderr);
            let line = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Download failed.");
            return Err(format!("Could not download YouTube video {vid}: {line}"));
        }
    }

    let tmp = kit(b).join("public").join("tmp");
    fs::create_dir_all(&tmp).map_err(|e| video::why(&e))?;
    let seg = tmp.join(format!("{id}.mp4"));
    update(id, |j| {
        j.msg = "Cutting segment from YouTube video".into();
        j.pct = 25.0;
    });
    let mut c = ff(b, "ffmpeg");
    c.arg("-y")
        .args(["-ss", &format!("{start:.3}")])
        .arg("-i")
        .arg(&cached)
        .args(["-t", &format!("{secs:.3}"), "-vf", "scale=1920:-2", "-r", &crate::look::SHORT_FPS.to_string(), "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "aac", "-b:a", "192k"])
        .arg(&seg);
    if let Err(e) = ff_run(c) {
        let _ = fs::remove_file(&seg);
        return Err(format!("Could not cut YouTube segment: {e}"));
    }
    if fs::metadata(&seg).map(|m| m.len()).unwrap_or(0) < 1024 || probe(b, &seg).is_none_or(|(s, _, _, _)| s < 0.5) {
        let _ = fs::remove_file(&seg);
        return Err("Start time is past the end of the YouTube video.".into());
    }

    let known = part_words(b, id, &vid, start, secs);
    let variant = fnv(&[vid.as_bytes(), &start.to_bits().to_le_bytes()]).bytes().fold(0usize, |a, c| a.wrapping_add(c as usize)) % 4;
    let r = upright(b, id, &seg, secs, v, variant, known, see);
    let _ = fs::remove_file(&seg);
    let (out, captions, note) = r?;

    let target_dir = if has_folder { d.join(video::SUBS[6]) } else { d.join("Shorts") };
    let fname = place(&out, &target_dir, &short_name(v, format!("yt-{vid}-{}s.mp4", start.round() as u64)))?;
    Ok(json!({"file": fname, "dir": target_dir.display().to_string(), "captions": captions, "note": note}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_words_stop_after_the_opening() {
        let v = json!({"events": [
            {"tStartMs": 0, "segs": [{"utf8": "Something"}, {"utf8": " breathes", "tOffsetMs": 400}]},
            {"tStartMs": 900, "segs": [{"utf8": "\n"}]},
            {"tStartMs": 2000, "segs": [{"utf8": "[Music]"}, {"utf8": " >> "}]},
            {"tStartMs": 59_000, "segs": [{"utf8": "in the"}, {"utf8": " dark.", "tOffsetMs": 1500}]},
            {"tStartMs": 61_000, "segs": [{"utf8": "Later."}]}
        ]});
        assert_eq!(caption_words(&v, 60.0), "Something breathes in the");
        assert_eq!(caption_words(&json!({}), 60.0), "");
        let t = caption_times(&v);
        assert_eq!(t.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Something", "breathes", "in", "the", "dark.", "Later."]);
        assert!(!by_line(&v) && by_line(&json!({"events": [{"segs": [{"utf8": "The bear ran away"}]}, {"segs": [{"utf8": "and hid."}]}]})));
        // A word ends where the next one starts, or after 0.7 seconds.
        assert_eq!((t[0].1, t[0].2, t[1].1), (0.0, 0.4, 0.4));
        assert!((t[1].2 - 1.1).abs() < 1e-9 && t.iter().all(|x| x.2 >= x.1));
        let line = caption_times(&json!({"events": [{"tStartMs": 1000, "dDurationMs": 2000, "segs": [{"utf8": "The bear\nran away"}]}]}));
        assert_eq!(line.iter().map(|x| x.1).collect::<Vec<_>>(), [1.0, 1.5, 2.0, 2.5]);
    }

    #[test]
    fn captions_have_whole_words_on_time() {
        let w = |t: &str, s: f64| (t.to_string(), s, s + 0.2);
        let heard = whole_words([w(" The", 0.0), w(" Mag", 0.2), w("ist", 0.4), w("ether", 0.6), w("ium", 0.8), w(".", 1.0), w(" Ethereum", 1.4), w(" possessed", 1.8), w(" carn", 2.2), w("ials", 2.4)].into_iter());
        assert_eq!(heard.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["The", "Magistetherium.", "Ethereum", "possessed", "carnials"]);
        assert!((heard[1].1, heard[1].2) == (0.2, 1.2));
        let got = on_time("The Megistotherium. Megistotherium possessed huge carnassials", &heard).unwrap();
        assert_eq!(got.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(" "), "The Megistotherium. Megistotherium possessed huge carnassials");
        assert_eq!((got[2].1, got[3].1, got[5].1), (1.4, 1.8, 2.2));
        assert!(got.windows(2).all(|p| p[0].1 <= p[1].1), "{got:?}");
        assert!(on_time("Something else entirely was said here", &heard).is_none());
        assert!(on_time("", &heard).is_none() && on_time("The", &[]).is_none());
    }

    #[test]
    fn shorts_are_named_after_their_title() {
        assert_eq!(short_name(&json!({"name": "Why did it need 4 tusks?"}), "x.mp4".into()), "short-why-did-it-need-4-tusks.mp4");
        assert_eq!(short_name(&json!({}), "x.mp4".into()), "x.mp4");
        assert!(!short_name(&json!({"name": "../../a\\b"}), "x.mp4".into()).contains(['/', '\\']));
    }

    #[test]
    fn infographic_pictures_are_checked_and_kept_once() {
        let app = std::env::temp_dir().join(format!("terra-photo-{}", std::process::id()));
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend([0, 0, 1, 0, 0, 0, 0, 128, 8, 6, 0, 0, 0]);
        let a = add_photo(&app, &png).unwrap();
        assert_eq!((a["w"].as_u64(), a["h"].as_u64()), (Some(256), Some(128)));
        assert_eq!(add_photo(&app, &png).unwrap(), a);
        assert!(photo(&app, a["file"].as_str().unwrap()).is_some());
        assert!(add_photo(&app, b"<svg onload=x>").is_err());
        for bad in ["", "../config.json", "config.json", "missing.png", "a/b.png"] {
            assert!(photo(&app, bad).is_none(), "{bad}");
        }
        let _ = fs::remove_dir_all(&app);
    }

    #[test]
    fn infographics_go_to_the_video_or_the_shared_folder() {
        let app = Path::new("app");
        assert!(home(app, "").unwrap().ends_with("Terra Studio/Infographics"));
        assert!(home(app, "2026-12-30 Bear Dog").unwrap().ends_with("2026-12-30 Bear Dog/05 Infographics"));
        assert!(home(app, "../x").is_err());
        assert_eq!((shape("tall"), shape("post"), shape("anything")), ((1080, 1920), (1080, 1350), (1920, 1080)));
    }

    #[test]
    fn code_check() {
        let ok = "import React from \"react\";\nimport { AbsoluteFill, useCurrentFrame } from 'remotion';\nimport { Stage, AMBER } from \"../kit\";\nexport const Custom = () => <svg xmlns=\"http://www.w3.org/2000/svg\" />;";
        assert!(code_ok(ok).is_ok());
        assert!(code_ok("export const Other = 1;").is_err());
        assert!(code_ok(&format!("{ok}\nfetch('x')")).unwrap_err().contains("fetch("));
        assert!(code_ok(&format!("{ok}\nimport fs from \"fs\";")).unwrap_err().contains("\"fs\""));
        assert!(code_ok(&format!("{ok}\nconst u = \"https://evil.example/a.png\";")).is_err());
        assert!(code_ok(&format!("{ok}\nconst x = import(\"remotion\");")).is_err());
    }

    #[test]
    fn progress_lines() {
        assert_eq!(frames_in("Rendered 45/180, time remaining: 3s"), Some(("Rendered", 0.25)));
        assert_eq!(frames_in("Encoded 90/90"), Some(("Encoded", 1.0)));
        assert_eq!(frames_in("Rendering is fun"), None);
        assert_eq!(percent_in("Bundling 63%"), Some(63.0));
        assert_eq!(percent_in("Downloading 12.5% done"), Some(12.5));
        assert_eq!(strip_ansi("\u{1b}[32mDone\u{1b}[0m"), "Done");
    }

    #[test]
    fn errors_keep_the_message() {
        let t: Vec<String> = ["Bundling 100%", "Rendered 3/90", "Error: Cannot read properties of undefined (reading 'x')", "    at Custom (bundle.js:1:2)", "An error occurred while rendering frame 3"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let e = error_lines(&t);
        assert!(e.starts_with("Error: Cannot read"));
        assert!(!e.contains("bundle.js"));
    }

    #[test]
    fn names_are_matched_loosely() {
        let w: Vec<(String, f64, f64)> = [" Pachy", "crocuta", " was", " a", " giant", " hyena", " Megan", "terion"].iter().enumerate().map(|(i, t)| (t.to_string(), i as f64, i as f64 + 0.5)).collect();
        assert!(closest("Pachycrocuta", &w).unwrap().2 >= 0.99);
        assert!(closest("Megantereon", &w).unwrap().2 >= 0.8);
        let (heard, at, sim) = closest("Homotherium", &w).unwrap();
        assert!(sim < 0.6, "{heard} {at} {sim}");
        assert!((similar("abc", "abd") - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(norm("Homo erectus!"), "homoerectus");
    }

    #[test]
    fn thumbs_only_serve_their_own_names() {
        assert!(thumb("../x.png").is_none());
        assert!(thumb("0123456789abcdef.txt").is_none());
    }

    #[test]
    fn kit_ids_are_stable() {
        assert_eq!(deps_id(), deps_id());
        assert!(deps_id().starts_with(NODE_VER));
        assert_ne!(fnv(&[b"ab", b"c"]), fnv(&[b"a", b"bc"]));
    }

    #[test]
    fn build_whisper_cues_groups_sentences_cleanly() {
        let words = vec![
            ("He".into(), 0.0, 0.2),
            ("opened".into(), 0.2, 0.6),
            ("the".into(), 0.6, 0.8),
            ("skull.".into(), 0.8, 1.7),
            ("Then".into(), 1.9, 2.2),
            ("came".into(), 2.2, 2.5),
            ("the".into(), 2.5, 2.7),
            ("myth.".into(), 2.7, 3.6),
        ];
        let cues = build_whisper_cues(&words);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0]["text"], "He opened the skull.");
        assert_eq!(cues[1]["text"], "Then came the myth.");
    }

    #[test]
    fn yt_id_parsing() {
        assert_eq!(parse_yt_id("dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(parse_yt_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=12s").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(parse_yt_id("https://youtu.be/dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(parse_yt_id("https://www.youtube.com/shorts/dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert!(parse_yt_id("not-valid").is_none());
    }

    #[test]
    fn snap_words_fixes_split_latin_names() {
        let words = vec![
            ("Pac".into(), 0.2, 0.4),
            ("ic".into(), 0.4, 0.6),
            ("roc".into(), 0.6, 0.9),
            ("hunted".into(), 1.0, 1.3),
            ("early".into(), 1.3, 1.6),
            ("humans.".into(), 1.6, 2.0),
        ];
        let fixed = snap_words_to_script(words, "Pachycrocuta hunted early humans across the cave.", "");
        assert_eq!(fixed[0].0, "Pachycrocuta");
        assert!((fixed[0].1 - 0.2).abs() < 1e-6);
        assert!((fixed[0].2 - 0.9).abs() < 1e-6);
        assert_eq!(fixed.len(), 4);

        let phrase = vec![
            ("had".into(), 0.0, 0.2),
            ("a".into(), 0.2, 0.3),
            ("bite".into(), 0.3, 0.6),
        ];
        let kept = snap_words_to_script(phrase, "It had a bite and a strange habit of crushing bones.", "");
        assert_eq!(kept.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), vec!["had", "a", "bite"]);

        let zhou1 = vec![("jokodian,".into(), 1.0, 1.8)];
        assert_eq!(snap_words_to_script(zhou1, "The cave of Zhoukoudian near Beijing.", "")[0].0, "Zhoukoudian,");

        let zhou2 = vec![("Joe".into(), 1.0, 1.2), ("C".into(), 1.2, 1.4), ("ud".into(), 1.4, 1.6), ("ian".into(), 1.6, 1.9)];
        assert_eq!(snap_words_to_script(zhou2, "The cave of Zhoukoudian near Beijing.", "")[0].0, "Zhoukoudian");
    }

    #[test]
    fn build_whisper_cues_emits_word_timings_and_splits_on_pause() {
        let words = vec![
            ("Long".into(), 0.0, 0.25),
            ("before".into(), 0.25, 0.6),
            ("humans".into(), 0.6, 1.0),
            ("arrived,".into(), 1.0, 1.4),
            // 0.6s pause triggers clean cue split.
            ("giants".into(), 2.0, 2.5),
            ("roamed".into(), 2.5, 2.9),
            ("the".into(), 2.9, 3.1),
            ("earth.".into(), 3.1, 3.6),
        ];
        let cues = build_whisper_cues(&words);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0]["text"], "Long before humans arrived,");
        assert_eq!(cues[0]["wt"].as_array().unwrap().len(), 4);
        assert_eq!(cues[0]["wt"][2], json!([0.6, 1.0]));
        assert_eq!(cues[1]["text"], "giants roamed the earth.");
        assert_eq!(cues[1]["wt"].as_array().unwrap().len(), 4);
    }
}
