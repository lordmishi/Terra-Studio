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

fn fnv(parts: &[&[u8]]) -> String {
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
const VIDEO_EXT: [&str; 3] = ["mp4", "mov", "m4v"];

fn ext_of(f: &str) -> String {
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

fn ff(b: &Path, tool: &str) -> Command {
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

fn ff_run(cmd: Command) -> Result<(), String> {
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
fn place(from: &Path, dir: &Path, name: &str) -> Result<String, String> {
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

/// Starts a tool job. `v.kind`: still, voice, check, names or short.
pub fn tool(app: &Path, v: &Value) -> Result<u64, (u16, String)> {
    let b = base();
    if !ready(&b) {
        return Err((409, "The clip maker is not set up yet. Press Get clip maker in the Infographics step first.".into()));
    }
    let kind = v["kind"].as_str().unwrap_or("").to_string();
    if !["still", "voice", "check", "names", "short", "ytshort", "cues", "roughcut"].contains(&kind.as_str()) {
        return Err((400, "Unknown tool.".into()));
    }
    let folder = v["folder"].as_str().unwrap_or("");
    let has_folder = !folder.trim().is_empty();
    let d = if kind == "ytshort" && !has_folder {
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
    let v = v.clone();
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
                "roughcut" => t_roughcut(&b, id, &d, &v),
                "ytshort" => t_ytshort(&b, id, &d, has_folder, &v),
                _ => t_short(&b, id, &d, &v),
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
    let af = if tighten {
        "silenceremove=stop_periods=-1:stop_duration=0.65:stop_threshold=-48dB:stop_silence=0.35,loudnorm=I=-16:TP=-1.5:LRA=11"
    } else {
        "loudnorm=I=-16:TP=-1.5:LRA=11"
    };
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
        let mut c = ff(b, "ffmpeg");
        c.arg("-y").arg("-i").arg(&src).args(["-af", af, "-ar", "44100", "-c:a", "libmp3lame", "-b:a", "192k"]).arg(&tmp);
        ff_run(c).map_err(|e| format!("Act {} could not be levelled. {e}", i + 1))?;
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
    Ok(v.as_array().map(|a| a.iter().map(|w| (w["text"].as_str().unwrap_or("").to_string(), w["start"].as_f64().unwrap_or(0.0), w["end"].as_f64().unwrap_or(0.0))).collect()).unwrap_or_default())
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

fn t_short(b: &Path, id: u64, d: &Path, v: &Value) -> Result<Value, String> {
    let file = v["file"].as_str().unwrap_or("");
    let src = input(d, video::SUBS[7], file, &VIDEO_EXT)?;
    let start = v["start"].as_f64().filter(|s| s.is_finite() && *s >= 0.0 && *s < 36_000.0).ok_or("The start time is not valid.")?;
    let secs = v["seconds"].as_f64().filter(|s| (10.0..=60.0).contains(s)).unwrap_or(45.0);
    let title: String = v["title"].as_str().unwrap_or("").chars().take(90).collect();
    let style = if v["style"].as_str() == Some("kinetic") { "kinetic" } else { "classic" };
    let tmp = kit(b).join("public").join("tmp");
    fs::create_dir_all(&tmp).map_err(|e| video::why(&e))?;
    let seg = tmp.join(format!("{id}.mp4"));
    update(id, |j| j.msg = "Cutting the part from your video".into());
    let mut c = ff(b, "ffmpeg");
    c.arg("-y").args(["-ss", &format!("{start:.3}")]).arg("-i").arg(&src).args(["-t", &format!("{secs:.3}"), "-vf", "scale=1920:-2", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "aac", "-b:a", "192k"]).arg(&seg);
    let cut = ff_run(c).map_err(|e| format!("That part of the video could not be cut. {e}"));
    if let Err(e) = cut {
        let _ = fs::remove_file(&seg);
        return Err(e);
    }
    if fs::metadata(&seg).map(|m| m.len()).unwrap_or(0) < 1024 || probe(b, &seg).is_none_or(|(s, _, _, _)| s < 0.5) {
        let _ = fs::remove_file(&seg);
        return Err("Start time is past the end of the video.".into());
    }
    // Captions are a bonus: without Whisper the Short is still made, just without them.
    let (words, note) = match listen(b, id, &seg, "the part for captions") {
        Ok(w) => (snap_words_to_script(w, v["script"].as_str().unwrap_or(""), v["vocab"].as_str().unwrap_or("")), String::new()),
        Err(e) => (Vec::new(), e),
    };
    let ws: Vec<Value> = words.iter().map(|(t, s, e)| json!({"text": t, "start": s, "end": e})).collect();
    let out = b.join("work").join(format!("short-{id}.mp4"));
    let variant = fnv(&[title.as_bytes(), &start.to_bits().to_le_bytes()]).bytes().fold(0usize, |a, c| a.wrapping_add(c as usize)) % 4;
    let r = remotion(b, id, "Short", &json!({"seconds": secs, "src": format!("tmp/{id}.mp4"), "words": ws, "title": title, "style": style, "variant": variant}), &out, "Drawing the Short");
    let _ = fs::remove_file(&seg);
    r?;
    let f = place(&out, &d.join(video::SUBS[6]), "short.mp4")?;
    Ok(json!({"file": f, "captions": !ws.is_empty(), "note": note}))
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

fn t_ytshort(b: &Path, id: u64, d: &Path, has_folder: bool, v: &Value) -> Result<Value, String> {
    let raw = v["video"].as_str().unwrap_or("");
    let vid = parse_yt_id(raw).ok_or("Enter a valid YouTube video ID or URL.")?;
    let start = v["start"].as_f64().filter(|s| s.is_finite() && *s >= 0.0 && *s < 36_000.0).ok_or("The start time is not valid.")?;
    let secs = v["seconds"].as_f64().filter(|s| (10.0..=60.0).contains(s)).unwrap_or(45.0);
    let title: String = v["title"].as_str().unwrap_or("").chars().take(90).collect();
    let style = if v["style"].as_str() == Some("classic") { "classic" } else { "kinetic" };

    let work = b.join("work");
    fs::create_dir_all(&work).map_err(|e| video::why(&e))?;
    let cached = work.join(format!("yt-{vid}.mp4"));
    if fs::metadata(&cached).map(|m| m.len()).unwrap_or(0) < 10_000 {
        let _ = fs::remove_file(&cached);
        let ytdlp = find_ytdlp().ok_or("yt-dlp is not installed yet. Run: winget install yt-dlp.yt-dlp")?;
        update(id, |j| {
            j.msg = format!("Downloading YouTube video {vid}");
            j.pct = 8.0;
        });
        let mut dc = Command::new(ytdlp);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            dc.creation_flags(0x0800_0000);
        }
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
        .args(["-t", &format!("{secs:.3}"), "-vf", "scale=1920:-2", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "aac", "-b:a", "192k"])
        .arg(&seg);
    if let Err(e) = ff_run(c) {
        let _ = fs::remove_file(&seg);
        return Err(format!("Could not cut YouTube segment: {e}"));
    }
    if fs::metadata(&seg).map(|m| m.len()).unwrap_or(0) < 1024 || probe(b, &seg).is_none_or(|(s, _, _, _)| s < 0.5) {
        let _ = fs::remove_file(&seg);
        return Err("Start time is past the end of the YouTube video.".into());
    }

    let (words, note) = match listen(b, id, &seg, "the YouTube clip for captions") {
        Ok(w) => (snap_words_to_script(w, v["script"].as_str().unwrap_or(""), v["vocab"].as_str().unwrap_or("")), String::new()),
        Err(e) => (Vec::new(), e),
    };
    let ws: Vec<Value> = words.iter().map(|(t, s, e)| json!({"text": t, "start": s, "end": e})).collect();
    let out = work.join(format!("ytshort-{id}.mp4"));
    let variant = fnv(&[vid.as_bytes(), &start.to_bits().to_le_bytes()]).bytes().fold(0usize, |a, c| a.wrapping_add(c as usize)) % 4;
    let r = remotion(b, id, "Short", &json!({"seconds": secs, "src": format!("tmp/{id}.mp4"), "words": ws, "title": title, "style": style, "variant": variant}), &out, "Rendering 9:16 Short");
    let _ = fs::remove_file(&seg);
    r?;

    let target_dir = if has_folder { d.join(video::SUBS[6]) } else { d.join("Shorts") };
    let fname = place(&out, &target_dir, &format!("yt-{vid}-{}s.mp4", start.round() as u64))?;
    Ok(json!({"file": fname, "dir": target_dir.display().to_string(), "captions": !ws.is_empty(), "note": note}))
}

#[derive(Debug, PartialEq, Eq)]
pub enum RoughOp {
    Gap(i64),
    Shot { index: usize, frames: i64 },
}

/// Converts fractional shot spans into exact cumulative integer video frames aligned to probed act audio durations.
pub fn plan_roughcut_frames(
    shots: &[(Option<usize>, f64, f64)],
    js_act_secs: &[f64],
    real_act_secs: &[f64],
    pause: f64,
    fps: i64,
) -> Vec<RoughOp> {
    let fps = fps.max(1);
    let n_acts = js_act_secs.len().min(real_act_secs.len());
    let mut js_start = Vec::with_capacity(n_acts);
    let mut real_start = Vec::with_capacity(n_acts);
    let (mut jt, mut rt) = (0.0f64, 0.0f64);
    for a in 0..n_acts {
        js_start.push(jt);
        real_start.push(rt);
        jt += js_act_secs[a].max(0.0) + pause;
        rt += real_act_secs[a].max(0.0) + pause;
    }
    let real_total = if n_acts > 0 { (rt - pause).max(0.0) } else { 0.0 };

    let mut ops = Vec::with_capacity(shots.len() + n_acts + 1);
    let mut cursor_f: i64 = 0;
    let mut cursor_s: f64 = 0.0;
    for (i, &(act_opt, raw_s, raw_e)) in shots.iter().enumerate() {
        let s = if raw_s.is_finite() { raw_s.max(0.0) } else { cursor_s };
        let e = if raw_e.is_finite() && raw_e > s { raw_e } else { s + 4.0 };
        cursor_s = e;
        let act = act_opt.filter(|&a| a < n_acts).or_else(|| {
            if n_acts == 0 {
                return None;
            }
            let mid = (s + e) * 0.5;
            let mut hit = n_acts - 1;
            for a in 0..n_acts {
                if mid <= js_start[a] + js_act_secs[a].max(0.0) + pause * 0.5 {
                    hit = a;
                    break;
                }
            }
            Some(hit)
        });
        let (real_s, real_e) = match act {
            Some(a) if js_act_secs[a] > 0.05 && real_act_secs[a] > 0.05 => {
                let scale = real_act_secs[a] / js_act_secs[a];
                let rs = real_start[a] + (s - js_start[a]).clamp(0.0, js_act_secs[a]) * scale;
                let re = real_start[a] + (e - js_start[a]).clamp(0.0, js_act_secs[a]) * scale;
                (rs, re.max(rs + 0.05))
            }
            _ => (s, e),
        };
        let sf = (real_s * fps as f64).round() as i64;
        let ef = (real_e * fps as f64).round() as i64;
        if sf > cursor_f {
            ops.push(RoughOp::Gap(sf - cursor_f));
            cursor_f = sf;
        }
        let shot_f = (ef - cursor_f).max(1);
        ops.push(RoughOp::Shot { index: i, frames: shot_f });
        cursor_f += shot_f;
    }
    if real_total > 0.0 {
        let total_f = (real_total * fps as f64).round() as i64;
        if total_f > cursor_f {
            ops.push(RoughOp::Gap(total_f - cursor_f));
        }
    }
    ops
}

fn png_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Builds a tiny valid 1x1 8-bit RGB PNG so blank filler segments work without FFmpeg's `color` lavfi filter.
pub fn make_solid_png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let push_chunk = |out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]| {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        let crc = png_crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    };
    let ihdr = [0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0];
    push_chunk(&mut out, b"IHDR", &ihdr);
    let raw = [0u8, r, g, b];
    let (mut s1, mut s2) = (1u32, 0u32);
    for &x in &raw {
        s1 = (s1 + x as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    let adler = (s2 << 16) | s1;
    let mut idat = vec![0x78, 0x01, 0x01, 0x04, 0x00, 0xFB, 0xFF];
    idat.extend_from_slice(&raw);
    idat.extend_from_slice(&adler.to_be_bytes());
    push_chunk(&mut out, b"IDAT", &idat);
    push_chunk(&mut out, b"IEND", &[]);
    out
}

/// Finds an installed bold sans-serif font path escaped for FFmpeg `drawtext`.
fn find_system_font() -> Option<String> {
    let candidates = [
        "C:/Windows/Fonts/arialbd.ttf",
        "C:/Windows/Fonts/segoeuib.ttf",
        "C:/Windows/Fonts/arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ];
    for c in candidates {
        if Path::new(c).is_file() {
            return Some(c.replace(':', "\\:"));
        }
    }
    None
}

fn esc_drawtext(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ':' => out.push_str("\\:"),
            '\'' => out.push('\u{2019}'),
            '%' => out.push_str("\\%"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\r' | '\n' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

/// Builds FFmpeg `drawbox` + `drawtext` chain for V3 documentary lower-thirds & Act title cards.
/// Each entry: `(title, subtitle, start_sec, end_sec, is_act_card)`.
fn build_v3_text_filter(overlays: &[(String, String, f64, f64, bool)], font_escaped: &str) -> String {
    let mut parts = Vec::new();
    for (title, sub, start, end, is_act) in overlays {
        let t_esc = esc_drawtext(title.trim());
        if t_esc.is_empty() {
            continue;
        }
        let s_esc = esc_drawtext(sub.trim());
        let en = format!("between(t\\,{start:.3}\\,{end:.3})");
        if *is_act {
            let h = if s_esc.is_empty() { 82 } else { 116 };
            let y = 956 - h;
            parts.push(format!("drawbox=x=72:y={y}:w=820:h={h}:color=black@0.72:t=fill:enable='{en}'"));
            parts.push(format!("drawbox=x=72:y={y}:w=6:h={h}:color=0xFFB413@0.95:t=fill:enable='{en}'"));
            parts.push(format!(
                "drawtext=fontfile='{font_escaped}':text='{t_esc}':x=98:y={}:fontsize=36:fontcolor=0xFAF2DE:enable='{en}'",
                y + 18
            ));
            if !s_esc.is_empty() {
                parts.push(format!(
                    "drawtext=fontfile='{font_escaped}':text='{s_esc}':x=98:y={}:fontsize=22:fontcolor=0xFFB413:enable='{en}'",
                    y + 68
                ));
            }
        } else {
            parts.push(format!("drawbox=x=72:y=876:w=660:h=74:color=black@0.76:t=fill:enable='{en}'"));
            parts.push(format!("drawbox=x=72:y=876:w=5:h=74:color=0xFFB413@0.95:t=fill:enable='{en}'"));
            parts.push(format!(
                "drawtext=fontfile='{font_escaped}':text='{t_esc}':x=94:y=896:fontsize=30:fontcolor=white:enable='{en}'"
            ));
        }
    }
    parts.join(",")
}

/// Builds a smooth alternating Ken Burns slow-zoom filter (100% <-> 107%, R4) for rough-cut still images,
/// optionally appending smooth act fade-in/fade-out transitions.
fn roughcut_image_vf(frames: i64, index: usize) -> String {
    let d = frames.max(1);
    let zoom_expr = if index % 2 == 0 {
        format!("1+0.07*on/{d}")
    } else {
        format!("1.07-0.07*on/{d}")
    };
    format!(
        "scale=2560:1440:force_original_aspect_ratio=increase,crop=2560:1440,zoompan=z='{zoom_expr}':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d={d}:s=1920x1080:fps=30,format=yuv420p"
    )
}

fn append_act_fades(base_vf: &str, frames: i64, act_start: bool, act_end: bool) -> String {
    if frames < 36 || (!act_start && !act_end) {
        return base_vf.to_string();
    }
    let mut out = base_vf.to_string();
    if act_start {
        out.push_str(",fade=t=in:st=0:d=0.35");
    }
    if act_end {
        let out_st = (frames as f64 / 30.0 - 0.35).max(0.0);
        out.push_str(&format!(",fade=t=out:st={out_st:.3}:d=0.35"));
    }
    out
}

/// Builds an FFmpeg filter_complex graph mixing joined narration (`[0:a]`) with placed A2/A3/A4 Sound library beds,
/// optional `sidechaincompress` BGM auto-ducking, and `-14 LUFS` `loudnorm`.
fn build_audio_mix_graph(beds: &[(&str, f64, f64, f64)], duck_bgm: bool) -> String {
    if beds.is_empty() {
        return "[0:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,loudnorm=I=-14:TP=-1.5:LRA=11[o]".into();
    }
    let has_a4 = duck_bgm && beds.iter().any(|(tr, _, _, _)| *tr == "A4");
    let mut graph = String::new();
    let mut other_labels = Vec::new();
    let mut bgm_labels = Vec::new();
    if has_a4 {
        graph.push_str("[0:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,asplit=2[narr][sc];");
        other_labels.push("[narr]".to_string());
    } else {
        graph.push_str("[0:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a0];");
        other_labels.push("[a0]".to_string());
    }
    for (idx, (track, start, end, in_s)) in beds.iter().enumerate() {
        let inp = idx + 1;
        let dur = (end - start).max(0.25);
        let in_off = in_s.max(0.0);
        let gain = match (*track, has_a4) {
            ("A2", _) => "-6dB",
            ("A3", _) => "-22dB",
            (_, true) => "-15dB",
            _ => "-18dB",
        };
        let fade = if *track == "A2" {
            (dur * 0.08).clamp(0.02, 0.04)
        } else {
            (dur * 0.15).clamp(0.08, 0.4)
        };
        let out_st = (dur - fade).max(0.0);
        let delay_ms = (start.max(0.0) * 1000.0).round() as u64;
        graph.push_str(&format!(
            "[{inp}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,atrim=start={in_off:.3}:duration={dur:.3},asetpts=PTS-STARTPTS,afade=t=in:st=0:d={fade:.3},afade=t=out:st={out_st:.3}:d={fade:.3},volume={gain}"
        ));
        if delay_ms > 0 {
            graph.push_str(&format!(",adelay={delay_ms}|{delay_ms}"));
        }
        let lbl = format!("[b{inp}]");
        graph.push_str(&format!("{lbl};"));
        if has_a4 && *track == "A4" {
            bgm_labels.push(lbl);
        } else {
            other_labels.push(lbl);
        }
    }
    if has_a4 && !bgm_labels.is_empty() {
        if bgm_labels.len() == 1 {
            graph.push_str(&format!(
                "{}[sc]sidechaincompress=threshold=0.03:ratio=4:attack=35:release=350[bgm_ducked];",
                bgm_labels[0]
            ));
        } else {
            let joined = bgm_labels.join("");
            let n_bgm = bgm_labels.len();
            graph.push_str(&format!(
                "{joined}amix=inputs={n_bgm}:duration=longest:dropout_transition=0:normalize=0[bgm_raw];[bgm_raw][sc]sidechaincompress=threshold=0.03:ratio=4:attack=35:release=350[bgm_ducked];"
            ));
        }
        other_labels.push("[bgm_ducked]".to_string());
    }
    let total_inputs = other_labels.len();
    graph.push_str(&format!(
        "{}amix=inputs={total_inputs}:duration=first:dropout_transition=0:normalize=0,loudnorm=I=-14:TP=-1.5:LRA=11[o]",
        other_labels.join("")
    ));
    graph
}

/// Parses an SRT timecode (`HH:MM:SS,mmm`) into seconds.
fn parse_srt_secs(tc: &str) -> Option<f64> {
    let t = tc.trim().replace(',', ".");
    let mut parts = t.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

fn fmt_ass_time(secs: f64) -> String {
    let total_cs = (secs.max(0.0) * 100.0).round() as u64;
    let cs = total_cs % 100;
    let s = (total_cs / 100) % 60;
    let m = (total_cs / 6000) % 60;
    let h = total_cs / 360000;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

/// Converts an SRT subtitle string into a clean 1920x1080 ASS documentary subtitle file.
/// When `hook_only` is true, keeps only cues starting inside the first 60s and styles them with subtle amber accent.
fn srt_to_documentary_ass(srt_text: &str, hook_only: bool) -> String {
    let (primary, font_size, margin_v) = if hook_only {
        ("&H0048C5FF", 56, 86)
    } else {
        ("&H00FFFFFF", 46, 68)
    };
    let mut out = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 0\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Doc,Arial,{font_size},{primary},&H000000FF,&H00121212,&H80000000,1,0,0,0,100,100,0,0,1,3,1,2,120,120,{margin_v},1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );
    let normalized = srt_text.replace("\r\n", "\n");
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let Some(t_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((a, b)) = lines[t_idx].split_once("-->") else {
            continue;
        };
        let (Some(st), Some(en)) = (parse_srt_secs(a), parse_srt_secs(b)) else {
            continue;
        };
        if en <= st + 0.05 || (hook_only && st >= 60.0) {
            continue;
        }
        let text = lines[t_idx + 1..]
            .join(" ")
            .replace(['{', '}'], "")
            .replace('\\', "/");
        if text.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "Dialogue: 0,{},{},Doc,,0,0,0,,{text}\n",
            fmt_ass_time(st),
            fmt_ass_time(en)
        ));
    }
    out
}

/// Renders a complete 1920x1080 final documentary MP4 directly into 08 Premiere using local FFmpeg.
/// Features alternating Ken Burns slow zoom, act fades, A1-A4 mix with BGM sidechain ducking at -14 LUFS,
/// V2 infographics overlays, and V3 lower-third title/label cards.
fn t_roughcut(b: &Path, id: u64, d: &Path, v: &Value) -> Result<Value, String> {
    let acts: Vec<String> = v["acts"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if acts.is_empty() || acts.len() > 40 {
        return Err("No act audio files were sent for the rough cut.".into());
    }
    let shots = v["shots"].as_array().cloned().unwrap_or_default();
    if shots.is_empty() || shots.len() > 800 {
        return Err("Rough cut needs between 1 and 800 shots.".into());
    }
    let pause = v["pause"].as_f64().filter(|p| (0.0..=5.0).contains(p)).unwrap_or(1.0);
    let want_duck = v["duck_bgm"].as_bool().unwrap_or(true);
    let burn_captions = v["burn_captions"].as_bool().unwrap_or(false);
    let hook_captions_only = v["hook_captions_only"].as_bool().unwrap_or(false);
    let work = b.join("work");
    fs::create_dir_all(&work).map_err(|e| video::why(&e))?;

    update(id, |j| {
        j.msg = "Joining narration audio".into();
        j.pct = 5.0;
    });
    let mut act_paths = Vec::with_capacity(acts.len());
    let mut real_act_secs = Vec::with_capacity(acts.len());
    for a in &acts {
        let p = input(d, video::NARR, a, &["mp3", "wav"])?;
        let s = probe(b, &p)
            .map(|(sec, _, _, _)| sec)
            .or_else(|| edit::sound_info(&p).map(|(sec, _, _)| sec))
            .unwrap_or(0.0);
        real_act_secs.push(s);
        act_paths.push(p);
    }
    let js_act_secs: Vec<f64> = v["act_secs"]
        .as_array()
        .filter(|a| a.len() == acts.len())
        .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect())
        .unwrap_or_else(|| real_act_secs.clone());
    // Remotion's FFmpeg supports `mp4` muxing (not `ipod`/`.m4a`), so store the joined AAC stream in an audio-only `.mp4`.
    let narr_out = work.join(format!("rc-narr-{id}.mp4"));
    let mut ac = ff(b, "ffmpeg");
    ac.arg("-y");
    for p in &act_paths {
        ac.arg("-i").arg(p);
    }
    let n = act_paths.len();
    let mut graph = String::new();
    for i in 0..n {
        if i + 1 < n && pause > 0.01 {
            graph.push_str(&format!("[{i}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,apad=pad_dur={pause}[a{i}];"));
        } else {
            graph.push_str(&format!("[{i}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a{i}];"));
        }
    }
    for i in 0..n {
        graph.push_str(&format!("[a{i}]"));
    }
    graph.push_str(&format!("concat=n={n}:v=0:a=1[o]"));
    ac.args(["-filter_complex", &graph, "-map", "[o]", "-vn", "-c:a", "aac", "-b:a", "192k"]).arg(&narr_out);
    ff_run(ac).map_err(|e| format!("Could not join rough-cut audio. {e}"))?;

    // Collect valid A2 (SFX), A3 (Ambience), A4 (Music) beds from Sound library and mix at -14 LUFS with optional sidechain ducking.
    let lib_dir = d.parent().map(|p| p.join("Sound library"));
    let mut valid_beds: Vec<(PathBuf, &'static str, f64, f64, f64)> = Vec::new();
    if let (Some(ldir), Some(arr)) = (lib_dir.as_ref().filter(|p| p.is_dir()), v["audio_beds"].as_array()) {
        for item in arr.iter().take(48) {
            let file = item["file"].as_str().unwrap_or("");
            let track_str = item["track"].as_str().unwrap_or("");
            let start = item["start"].as_f64().unwrap_or(-1.0);
            let end = item["end"].as_f64().unwrap_or(-1.0);
            let in_s = item["in"].as_f64().unwrap_or(0.0).max(0.0);
            let track: &'static str = match track_str {
                "A2" => "A2",
                "A3" => "A3",
                "A4" => "A4",
                _ => continue,
            };
            if !video::valid_file(file) || !start.is_finite() || !end.is_finite() || end - start < 0.25 {
                continue;
            }
            let p = ldir.join(file);
            if p.is_file() {
                valid_beds.push((p, track, start.max(0.0), end, in_s));
            }
        }
    }

    let mixed_out = work.join(format!("rc-audio-{id}.mp4"));
    let mut beds_mixed = 0usize;
    let mut used_ducking = false;
    let run_mix = |duck: bool| -> bool {
        let mut mc = ff(b, "ffmpeg");
        mc.arg("-y").arg("-i").arg(&narr_out);
        for (p, _, _, _, _) in &valid_beds {
            mc.arg("-i").arg(p);
        }
        let specs: Vec<(&str, f64, f64, f64)> = valid_beds.iter().map(|(_, tr, s, e, i)| (*tr, *s, *e, *i)).collect();
        let mix_graph = build_audio_mix_graph(&specs, duck);
        mc.args(["-filter_complex", &mix_graph, "-map", "[o]", "-vn", "-c:a", "aac", "-b:a", "192k"]).arg(&mixed_out);
        ff_run(mc).is_ok() && mixed_out.is_file()
    };
    let has_a4 = valid_beds.iter().any(|(_, tr, _, _, _)| *tr == "A4");
    let audio_out = if want_duck && has_a4 && run_mix(true) {
        beds_mixed = valid_beds.len();
        used_ducking = true;
        mixed_out.clone()
    } else {
        let _ = fs::remove_file(&mixed_out);
        if run_mix(false) {
            beds_mixed = valid_beds.len();
            mixed_out.clone()
        } else {
            let _ = fs::remove_file(&mixed_out);
            narr_out.clone()
        }
    };

    let blank_path = work.join(format!("rc-blank-{id}.png"));
    if let Err(e) = fs::write(&blank_path, make_solid_png(13, 11, 10)) {
        let _ = fs::remove_file(&narr_out);
        let _ = fs::remove_file(&mixed_out);
        return Err(video::why(&e));
    }

    let shot_specs: Vec<(Option<usize>, f64, f64)> = shots
        .iter()
        .map(|s| {
            (
                s["act"].as_u64().map(|x| x as usize),
                s["start"].as_f64().unwrap_or(f64::NAN),
                s["end"].as_f64().unwrap_or(f64::NAN),
            )
        })
        .collect();
    let ops = plan_roughcut_frames(&shot_specs, &js_act_secs, &real_act_secs, pause, 30);

    let mut segs = Vec::with_capacity(ops.len());
    // Shots shown as black: `empty` had no visual, `broken` had a file FFmpeg could not use.
    let mut empty = 0usize;
    let mut broken: Vec<String> = Vec::new();
    let total_shots = shots.len();
    let v1_out = work.join(format!("rough-cut-v1-{id}.mp4"));
    let cleanup = |narr: &Path, mixed: &Path, v1: &Path, list: &Path, blank: &Path, items: &[PathBuf]| {
        let _ = fs::remove_file(narr);
        let _ = fs::remove_file(mixed);
        let _ = fs::remove_file(v1);
        let _ = fs::remove_file(list);
        let _ = fs::remove_file(blank);
        for seg in items {
            let _ = fs::remove_file(seg);
        }
    };
    let render_blank = |out_seg: &Path, frames: i64| -> Result<(), String> {
        let mut bc = ff(b, "ffmpeg");
        bc.arg("-y")
            .args(["-loop", "1", "-i"])
            .arg(&blank_path)
            .args([
                "-frames:v",
                &frames.to_string(),
                "-r",
                "30",
                "-video_track_timescale",
                "30000",
                "-vf",
                "scale=1920:1080,format=yuv420p",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "26",
            ])
            .arg(out_seg);
        ff_run(bc)
    };
    let list_file = work.join(format!("rc-list-{id}.txt"));
    let ops_len = ops.len();
    for (op_i, op) in ops.iter().enumerate() {
        match *op {
            RoughOp::Gap(frames) => {
                let gap_seg = work.join(format!("rc-gap-{id}-{op_i}.mp4"));
                if let Err(e) = render_blank(&gap_seg, frames) {
                    cleanup(&narr_out, &mixed_out, &v1_out, &list_file, &blank_path, &segs);
                    return Err(format!("Rough cut pause segment {op_i} failed. {e}"));
                }
                segs.push(gap_seg);
            }
            RoughOp::Shot { index: i, frames } => {
                let act_start = i == 0 || op_i == 0 || matches!(ops.get(op_i.wrapping_sub(1)), Some(RoughOp::Gap(_)));
                let act_end = op_i + 1 >= ops_len || matches!(ops.get(op_i + 1), Some(RoughOp::Gap(_)));
                update(id, |j| {
                    j.msg = format!("Rendering shot {} of {}", i + 1, total_shots);
                    j.pct = 10.0 + (i as f64 / total_shots as f64) * 68.0;
                });
                let s = &shots[i];
                let seg = work.join(format!("rc-seg-{id}-{i}.mp4"));
                let sub = s["sub"].as_str().unwrap_or("");
                let file = s["file"].as_str().unwrap_or("");
                let src_opt = if !file.is_empty() && [video::SUBS[2], video::SUBS[3], video::SUBS[4]].contains(&sub) {
                    input(d, sub, file, &["mp4", "mov", "m4v", "jpg", "jpeg", "png", "webp"]).ok()
                } else {
                    None
                };
                let f_str = frames.to_string();
                let static_vf = append_act_fades(
                    "scale=1920:1080:force_original_aspect_ratio=increase,scale=max(1920\\,iw):max(1080\\,ih),crop=1920:1080,format=yuv420p",
                    frames,
                    act_start,
                    act_end,
                );
                let encoded = match src_opt {
                    Some(ref p) => {
                        let is_vid = VIDEO_EXT.contains(&ext_of(&p.to_string_lossy()).as_str());
                        if is_vid {
                            let mut vc = ff(b, "ffmpeg");
                            vc.arg("-y")
                                .args(["-stream_loop", "-1", "-i"])
                                .arg(p)
                                .args([
                                    "-frames:v",
                                    &f_str,
                                    "-r",
                                    "30",
                                    "-video_track_timescale",
                                    "30000",
                                    "-vf",
                                    &static_vf,
                                    "-an",
                                    "-c:v",
                                    "libx264",
                                    "-preset",
                                    "ultrafast",
                                    "-crf",
                                    "23",
                                ])
                                .arg(&seg);
                            match ff_run(vc) {
                                Ok(()) => Ok(()),
                                Err(_) => {
                                    let _ = fs::remove_file(&seg);
                                    broken.push(file.to_string());
                                    render_blank(&seg, frames)
                                }
                            }
                        } else {
                            // Still image: render with smooth alternating Ken Burns slow zoom (100% <-> 107%) + act fade transitions.
                            let kb_vf = append_act_fades(&roughcut_image_vf(frames, i), frames, act_start, act_end);
                            let mut kb = ff(b, "ffmpeg");
                            kb.arg("-y")
                                .arg("-i")
                                .arg(p)
                                .args([
                                    "-frames:v",
                                    &f_str,
                                    "-r",
                                    "30",
                                    "-video_track_timescale",
                                    "30000",
                                    "-vf",
                                    &kb_vf,
                                    "-an",
                                    "-c:v",
                                    "libx264",
                                    "-preset",
                                    "ultrafast",
                                    "-crf",
                                    "23",
                                ])
                                .arg(&seg);
                            match ff_run(kb) {
                                Ok(()) => Ok(()),
                                Err(_) => {
                                    let _ = fs::remove_file(&seg);
                                    let mut vc = ff(b, "ffmpeg");
                                    vc.arg("-y")
                                        .args(["-loop", "1", "-i"])
                                        .arg(p)
                                        .args([
                                            "-frames:v",
                                            &f_str,
                                            "-r",
                                            "30",
                                            "-video_track_timescale",
                                            "30000",
                                            "-vf",
                                            &static_vf,
                                            "-an",
                                            "-c:v",
                                            "libx264",
                                            "-preset",
                                            "ultrafast",
                                            "-crf",
                                            "23",
                                        ])
                                        .arg(&seg);
                                    match ff_run(vc) {
                                        Ok(()) => Ok(()),
                                        Err(_) => {
                                            let _ = fs::remove_file(&seg);
                                            broken.push(file.to_string());
                                            render_blank(&seg, frames)
                                        }
                                    }
                                }
                            }
                        }
                    }
                    None => {
                        if file.is_empty() {
                            empty += 1;
                        } else {
                            broken.push(file.to_string());
                        }
                        render_blank(&seg, frames)
                    }
                };
                if let Err(e) = encoded {
                    cleanup(&narr_out, &mixed_out, &v1_out, &list_file, &blank_path, &segs);
                    return Err(format!("Rough cut shot {} failed. {e}", i + 1));
                }
                segs.push(seg);
            }
        }
    }

    update(id, |j| {
        j.msg = "Assembling Final Documentary MP4".into();
        j.pct = 82.0;
    });
    let list_body = segs
        .iter()
        .map(|p| format!("file '{}'", p.display().to_string().replace('\\', "/").replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join("\n");
    if let Err(e) = fs::write(&list_file, list_body) {
        cleanup(&narr_out, &mixed_out, &v1_out, &list_file, &blank_path, &segs);
        return Err(video::why(&e));
    }
    let mut mc = ff(b, "ffmpeg");
    mc.args(["-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list_file)
        .arg("-i")
        .arg(&audio_out)
        .args(["-c:v", "copy", "-c:a", "copy", "-shortest", "-movflags", "+faststart"])
        .arg(&v1_out);
    if let Err(e) = ff_run(mc) {
        cleanup(&narr_out, &mixed_out, &v1_out, &list_file, &blank_path, &segs);
        return Err(format!("Could not assemble rough-cut.mp4. {e}"));
    }

    // Optional V2 Infographics overlay + V3 Lower-Third Title Cards (falls back cleanly to V1+Audio if either fails).
    let mut valid_overlays: Vec<(PathBuf, f64, f64, bool)> = Vec::new();
    if let Some(arr) = v["overlays"].as_array() {
        for item in arr.iter().take(24) {
            let file = item["file"].as_str().unwrap_or("");
            let start = item["start"].as_f64().unwrap_or(-1.0);
            let end = item["end"].as_f64().unwrap_or(-1.0);
            if file.is_empty() || !start.is_finite() || !end.is_finite() || end - start < 0.25 {
                continue;
            }
            if let Ok(p) = input(d, video::SUBS[4], file, &["mp4", "mov", "m4v", "png", "jpg", "jpeg", "webp"]) {
                let is_vid = VIDEO_EXT.contains(&ext_of(&p.to_string_lossy()).as_str());
                valid_overlays.push((p, start.max(0.0), end, is_vid));
            }
        }
    }
    let mut valid_labels: Vec<(String, String, f64, f64, bool)> = Vec::new();
    if let Some(arr) = v["text_overlays"].as_array() {
        for item in arr.iter().take(30) {
            let text = item["text"].as_str().unwrap_or("").trim().chars().take(72).collect::<String>();
            let subtitle = item["subtitle"].as_str().unwrap_or("").trim().chars().take(72).collect::<String>();
            let start = item["start"].as_f64().unwrap_or(-1.0);
            let end = item["end"].as_f64().unwrap_or(-1.0);
            let is_act = item["kind"].as_str() == Some("act");
            if text.is_empty() || !start.is_finite() || !end.is_finite() || end - start < 0.5 {
                continue;
            }
            valid_labels.push((text, subtitle, start.max(0.0), end, is_act));
        }
    }
    let v3_chain = if !valid_labels.is_empty() {
        find_system_font()
            .map(|fp| build_v3_text_filter(&valid_labels, &fp))
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let ass_path = work.join(format!("rc-subs-{id}.ass"));
    let ass_filter = if burn_captions {
        let srt_src = [
            d.join(video::SUBS[7]).join("subtitles-youtube.srt"),
            d.join(video::NARR).join("subtitle.srt"),
        ]
        .into_iter()
        .find(|p| p.is_file());
        srt_src
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|txt| srt_to_documentary_ass(&txt, hook_captions_only))
            .filter(|ass| ass.contains("Dialogue:"))
            .and_then(|ass| {
                fs::write(&ass_path, ass).ok()?;
                let esc = esc_drawtext(&ass_path.display().to_string().replace('\\', "/"));
                Some(format!("ass='{esc}'"))
            })
    } else {
        None
    };

    let out = work.join(format!("rough-cut-{id}.mp4"));
    let mut overlays_applied = 0usize;
    let mut labels_applied = 0usize;
    let mut captions_applied = false;
    let run_composite = |include_v3: bool, include_ass: bool| -> bool {
        let mut oc = ff(b, "ffmpeg");
        oc.arg("-y").arg("-i").arg(&v1_out);
        let mut ov_graph = String::from("[0:v]format=yuv420p[base0];");
        for (idx, (p, start, end, is_vid)) in valid_overlays.iter().enumerate() {
            let inp = idx + 1;
            if *is_vid {
                oc.args(["-itsoffset", &format!("{start:.3}"), "-i"]).arg(p);
            } else {
                oc.args(["-loop", "1", "-i"]).arg(p);
            }
            ov_graph.push_str(&format!(
                "[{inp}:v]scale=1920:1080:force_original_aspect_ratio=decrease,pad=1920:1080:(ow-iw)/2:(oh-ih)/2:color=black@0,format=yuva420p[ov{inp}];[base{idx}][ov{inp}]overlay=0:0:eof_action=pass:enable='between(t,{start:.3},{end:.3})'[base{inp}];"
            ));
        }
        let last_idx = valid_overlays.len();
        let mut chain_parts: Vec<String> = Vec::new();
        if include_v3 {
            if let Some(ref txt_f) = v3_chain {
                chain_parts.push(txt_f.clone());
            }
        }
        if include_ass {
            if let Some(ref af) = ass_filter {
                chain_parts.push(af.clone());
            }
        }
        chain_parts.push("format=yuv420p".into());
        ov_graph.push_str(&format!("[base{last_idx}]{}[vout]", chain_parts.join(",")));
        oc.args([
            "-filter_complex",
            &ov_graph,
            "-map",
            "[vout]",
            "-map",
            "0:a",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "21",
            "-c:a",
            "copy",
            "-shortest",
            "-movflags",
            "+faststart",
        ])
        .arg(&out);
        ff_run(oc).is_ok() && out.is_file()
    };

    let final_src = if !valid_overlays.is_empty() || v3_chain.is_some() || ass_filter.is_some() {
        update(id, |j| {
            j.msg = format!("Compositing V2/V3 layers ({} infographics, {} titles{})", valid_overlays.len(), valid_labels.len(), if ass_filter.is_some() { ", captions" } else { "" });
            j.pct = 92.0;
        });
        if (v3_chain.is_some() || ass_filter.is_some()) && run_composite(v3_chain.is_some(), ass_filter.is_some()) {
            overlays_applied = valid_overlays.len();
            labels_applied = valid_labels.len();
            captions_applied = ass_filter.is_some();
            &out
        } else {
            let _ = fs::remove_file(&out);
            if v3_chain.is_some() && run_composite(true, false) {
                overlays_applied = valid_overlays.len();
                labels_applied = valid_labels.len();
                &out
            } else {
                let _ = fs::remove_file(&out);
                if !valid_overlays.is_empty() && run_composite(false, false) {
                    overlays_applied = valid_overlays.len();
                    &out
                } else {
                    let _ = fs::remove_file(&out);
                    &v1_out
                }
            }
        }
    } else {
        &v1_out
    };

    let saved = place(final_src, &d.join(video::SUBS[7]), "rough-cut.mp4");
    cleanup(&narr_out, &mixed_out, &v1_out, &list_file, &blank_path, &segs);
    let _ = fs::remove_file(&out);
    let _ = fs::remove_file(&ass_path);
    let saved = saved?;
    Ok(json!({
        "file": saved,
        "shots": total_shots,
        "empty": empty,
        "broken": broken,
        "beds": beds_mixed,
        "ducked": used_ducking,
        "overlays": overlays_applied,
        "labels": labels_applied,
        "captions_burned": captions_applied,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn plan_roughcut_frames_has_zero_cumulative_drift() {
        // 3 acts with subtle JS vs FFprobe mismatch + 1.0s pauses, split into 99 fractional shots.
        let js_acts = [33.0, 33.0, 33.0];
        let real_acts = [33.333, 32.800, 33.867];
        let pause = 1.0;
        let mut shots = Vec::new();
        for a in 0..3usize {
            let base = a as f64 * (33.0 + pause);
            for k in 0..33usize {
                let s = base + (k as f64 / 33.0) * 33.0;
                let e = base + ((k + 1) as f64 / 33.0) * 33.0;
                shots.push((Some(a), s, e));
            }
        }
        let ops = plan_roughcut_frames(&shots, &js_acts, &real_acts, pause, 30);
        let total_frames: i64 = ops.iter().map(|op| match op {
            RoughOp::Gap(f) => *f,
            RoughOp::Shot { frames, .. } => *frames,
        }).sum();
        let expected_real_total = real_acts.iter().sum::<f64>() + 2.0 * pause;
        let expected_frames = (expected_real_total * 30.0).round() as i64;
        assert_eq!(total_frames, expected_frames);
        // Pauses between Act 1->2 and Act 2->3 should each produce a Gap op.
        let gaps: Vec<i64> = ops.iter().filter_map(|op| match op {
            RoughOp::Gap(f) => Some(*f),
            _ => None,
        }).collect();
        assert_eq!(gaps, vec![30, 30]);
    }

    #[test]
    fn make_solid_png_has_valid_signature_and_chunks() {
        let png = make_solid_png(13, 11, 10);
        assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
        assert!(png.windows(4).any(|w| w == b"IHDR"));
        assert!(png.windows(4).any(|w| w == b"IDAT"));
        assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
    }

    #[test]
    fn roughcut_ken_burns_alternates_direction() {
        let z_in = roughcut_image_vf(150, 0);
        assert!(z_in.contains("zoompan=z='1+0.07*on/150'"));
        assert!(z_in.contains(":d=150:s=1920x1080:fps=30"));
        let z_out = roughcut_image_vf(150, 1);
        assert!(z_out.contains("zoompan=z='1.07-0.07*on/150'"));
    }

    #[test]
    fn audio_mix_graph_scales_tracks_and_normalizes() {
        let empty = build_audio_mix_graph(&[], false);
        assert!(empty.contains("loudnorm=I=-14:TP=-1.5:LRA=11[o]"));

        let g = build_audio_mix_graph(
            &[
                ("A4", 0.0, 60.0, 0.0),
                ("A3", 5.0, 25.0, 0.0),
                ("A2", 12.5, 15.0, 0.0),
            ],
            false,
        );
        assert!(g.contains("volume=-18dB"));
        assert!(g.contains("volume=-22dB,adelay=5000|5000"));
        assert!(g.contains("volume=-6dB,adelay=12500|12500"));
        assert!(g.contains("amix=inputs=4:duration=first"));
        assert!(g.contains("loudnorm=I=-14:TP=-1.5:LRA=11[o]"));
    }

    #[test]
    fn audio_mix_graph_with_sidechain_ducking() {
        let g = build_audio_mix_graph(
            &[
                ("A4", 0.0, 60.0, 0.0),
                ("A3", 5.0, 25.0, 0.0),
            ],
            true,
        );
        assert!(g.contains("asplit=2[narr][sc]"));
        assert!(g.contains("sidechaincompress=threshold=0.03:ratio=4"));
        assert!(g.contains("[bgm_ducked]"));
        assert!(g.contains("loudnorm=I=-14:TP=-1.5:LRA=11[o]"));
    }

    #[test]
    fn v3_text_filter_escapes_colons_and_quotes() {
        let f = build_v3_text_filter(
            &[
                ("Act 1: Cold Open".into(), "Smilodon's Ambush".into(), 0.5, 5.0, true),
                ("Pleistocene · 12,000 YA".into(), String::new(), 18.0, 22.5, false),
            ],
            "C\\:/Windows/Fonts/arialbd.ttf",
        );
        assert!(f.contains("drawbox=x=72:y=840"));
        assert!(f.contains("Act 1\\: Cold Open"));
        assert!(f.contains("Smilodon\u{2019}s Ambush"));
        assert!(f.contains("12\\,000 YA"));
    }

    #[test]
    fn srt_to_documentary_ass_formats_full_and_hook_only() {
        let srt = "1\n00:00:02,500 --> 00:00:06,200\nInside the dark cave.\n\n2\n00:01:15,000 --> 00:01:19,500\nLater across the plain.\n";
        let full = srt_to_documentary_ass(srt, false);
        assert!(full.contains("Dialogue: 0,0:00:02.50,0:00:06.20,Doc,,0,0,0,,Inside the dark cave."));
        assert!(full.contains("Later across the plain."));
        let hook = srt_to_documentary_ass(srt, true);
        assert!(hook.contains("Inside the dark cave."));
        assert!(!hook.contains("Later across the plain."));
        assert!(hook.contains("&H0048C5FF"));
    }
}
