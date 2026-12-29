//! Finish film: draws the whole video on this PC and mixes its sound.
//!
//! The FFmpeg inside the clip maker is a small build: it reads and writes files, scales and crops, but has no
//! zoompan, fade, overlay, drawtext or sidechaincompress. So the camera moves, dissolves, labels and the sound
//! mix are done here, and FFmpeg only decodes the sources and encodes the result.
use crate::clip::{ext_of, ff, ff_run, place, say, VIDEO_EXT};
use crate::{base64_decode, video};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

const W: usize = 1920;
const H: usize = 1080;
/// The AI clips are 24 fps, so the film is too.
pub(crate) const FPS: usize = 24;
/// Frames one shot takes to melt into the next.
const MELT: usize = 9;
/// Stills are kept larger than the frame, so a slow zoom stays sharp.
const STILL: (usize, usize) = (2304, 1296);
/// Part of every stored shot's name: raise it when the drawing changes, so old shots are not reused.
const LOOK: &str = "1";
const RATE: usize = 48_000;

// Picture

/// One 4:2:0 picture, video range, BT.709. `a` is the see-through channel, empty when the picture is solid.
#[derive(Clone, Default)]
pub(crate) struct Pic {
    pub w: usize,
    pub h: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub a: Vec<u8>,
}

impl Pic {
    /// The near-black plate shown where no picture is set.
    pub fn dark(w: usize, h: usize) -> Pic {
        Pic { w, h, y: vec![24; w * h], u: vec![128; w * h / 4], v: vec![128; w * h / 4], a: Vec::new() }
    }

    fn read(from: &mut impl Read, w: usize, h: usize, alpha: bool) -> Option<Pic> {
        let mut p = Pic { w, h, y: vec![0; w * h], u: vec![0; w * h / 4], v: vec![0; w * h / 4], a: vec![0; if alpha { w * h } else { 0 }] };
        for part in [&mut p.y, &mut p.u, &mut p.v, &mut p.a] {
            from.read_exact(part).ok()?;
        }
        Some(p)
    }
}

/// Copies part of `src` into `dst` with straight-line sampling: `x`, `y` is the top left corner in source pixels.
fn sample(src: &[u8], sw: usize, sh: usize, dst: &mut [u8], dw: usize, x: f64, y: f64, step: f64) {
    let at = |i: usize, from: f64, max: usize| {
        let p = (from + (i as f64 + 0.5) * step - 0.5).clamp(0.0, (max - 1) as f64);
        let k = (p as usize).min(max - 2);
        (k, ((p - k as f64) * 256.0).round() as u32)
    };
    let cols: Vec<(usize, u32)> = (0..dw).map(|i| at(i, x, sw)).collect();
    let line = |row: usize, out: &mut [u16]| {
        let s = &src[row * sw..(row + 1) * sw];
        for (o, &(k, f)) in out.iter_mut().zip(&cols) {
            *o = (s[k] as u32 * (256 - f) + s[k + 1] as u32 * f) as u16;
        }
    };
    let (mut top, mut low, mut have) = (vec![0u16; dw], vec![0u16; dw], usize::MAX);
    for (j, out) in dst.chunks_exact_mut(dw).enumerate() {
        let (row, f) = at(j, y, sh);
        if have != row {
            if have != usize::MAX && have + 1 == row {
                std::mem::swap(&mut top, &mut low);
            } else {
                line(row, &mut top);
            }
            line(row + 1, &mut low);
            have = row;
        }
        for ((o, &a), &b) in out.iter_mut().zip(&top).zip(&low) {
            *o = ((a as u32 * (256 - f) + b as u32 * f + 32_768) >> 16) as u8;
        }
    }
}

/// A slow camera move: centre (0 to 1) and zoom at the start and at the end of the shot.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Move {
    from: (f64, f64, f64),
    to: (f64, f64, f64),
}

impl Move {
    /// Zooms in and out by turns and drifts a little. A picture shown again is framed tighter, on another part of it.
    fn pick(shot: usize, again: bool, clip: bool) -> Move {
        if clip {
            return Move { from: (0.5, 0.5, 1.0), to: (0.5, 0.5, 1.035) };
        }
        let side = [0.0, 0.03, -0.03, 0.02, -0.02][shot % 5];
        let (near, far) = if again { ((0.5 + if shot % 2 == 0 { 0.13 } else { -0.13 }, 0.44, 1.5), (0.5, 0.46, 1.36)) } else { ((0.5 + side, 0.47, 1.12), (0.5, 0.5, 1.02)) };
        if shot % 2 == 0 { Move { from: far, to: near } } else { Move { from: near, to: far } }
    }

    fn draw(&self, src: &Pic, dst: &mut Pic, t: f64) {
        let t = t.clamp(0.0, 1.0);
        let zoom = self.from.2 * (self.to.2 / self.from.2).powf(t);
        // The centre follows the zoom, so the picture seems to move at one speed.
        let q = if (self.to.2 - self.from.2).abs() < 1e-6 { t } else { (1.0 / self.from.2 - 1.0 / zoom) / (1.0 / self.from.2 - 1.0 / self.to.2) };
        let step = (src.w as f64 / W as f64).min(src.h as f64 / H as f64) / zoom;
        let (vw, vh) = (W as f64 * step, H as f64 * step);
        let x = ((self.from.0 + (self.to.0 - self.from.0) * q) * src.w as f64 - vw / 2.0).clamp(0.0, (src.w as f64 - vw).max(0.0));
        let y = ((self.from.1 + (self.to.1 - self.from.1) * q) * src.h as f64 - vh / 2.0).clamp(0.0, (src.h as f64 - vh).max(0.0));
        sample(&src.y, src.w, src.h, &mut dst.y, W, x, y, step);
        sample(&src.u, src.w / 2, src.h / 2, &mut dst.u, W / 2, x / 2.0, y / 2.0, step);
        sample(&src.v, src.w / 2, src.h / 2, &mut dst.v, W / 2, x / 2.0, y / 2.0, step);
    }
}

/// Darker corners, as 0 to 256 per pixel, for the full and the half size planes.
fn corners() -> (Vec<u16>, Vec<u16>) {
    let map = |w: usize, h: usize| {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f64 / w as f64 * 2.0 - 1.0, (i / w) as f64 / h as f64 * 2.0 - 1.0);
                (256.0 * (1.0 - 0.30 * ((x * x + y * y).sqrt() - 0.5).clamp(0.0, 1.0).powf(1.5))).round() as u16
            })
            .collect()
    };
    (map(W, H), map(W / 2, H / 2))
}

fn shade(p: &mut Pic, map: &(Vec<u16>, Vec<u16>)) {
    for (y, &m) in p.y.iter_mut().zip(&map.0) {
        *y = (16 + ((y.saturating_sub(16) as u32 * m as u32) >> 8)) as u8;
    }
    for c in [&mut p.u, &mut p.v] {
        for (c, &m) in c.iter_mut().zip(&map.1) {
            *c = (128 + (((*c as i32 - 128) * m as i32 + 128) >> 8)) as u8;
        }
    }
}

/// `top` over `under` at `k` of 256.
fn melt(under: &[u8], top: &mut [u8], k: u32) {
    for (t, &u) in top.iter_mut().zip(under) {
        *t = ((*t as u32 * k + u as u32 * (256 - k) + 128) >> 8) as u8;
    }
}

/// Lays a picture on the frame with its corner at `x`, `y` (even numbers), at `k` of 256.
pub(crate) fn lay(frame: &mut Pic, top: &Pic, x: usize, y: usize, k: u32) {
    let (w, h) = (top.w.min(frame.w.saturating_sub(x)), top.h.min(frame.h.saturating_sub(y)));
    let alpha = |col: usize, row: usize| if top.a.is_empty() { k } else { (top.a[row * top.w + col] as u32 * k + 127) / 255 };
    for r in 0..h {
        let (d, s) = ((r + y) * frame.w + x, r * top.w);
        for c in 0..w {
            let a = alpha(c, r);
            if a > 0 {
                frame.y[d + c] = ((top.y[s + c] as u32 * a + frame.y[d + c] as u32 * (256 - a) + 128) >> 8) as u8;
            }
        }
    }
    for r in 0..h / 2 {
        let (d, s) = ((r + y / 2) * frame.w / 2 + x / 2, r * top.w / 2);
        for c in 0..w / 2 {
            let a = alpha(c * 2, r * 2);
            if a > 0 {
                frame.u[d + c] = ((top.u[s + c] as u32 * a + frame.u[d + c] as u32 * (256 - a) + 128) >> 8) as u8;
                frame.v[d + c] = ((top.v[s + c] as u32 * a + frame.v[d + c] as u32 * (256 - a) + 128) >> 8) as u8;
            }
        }
    }
}

/// Fades the whole frame towards black, `k` of 256 left.
fn dim(p: &mut Pic, k: u32) {
    p.y.iter_mut().for_each(|y| *y = (16 + ((y.saturating_sub(16) as u32 * k) >> 8)) as u8);
    for c in [&mut p.u, &mut p.v] {
        c.iter_mut().for_each(|c| *c = (128 + (((*c as i32 - 128) * k as i32 + 128) >> 8)) as u8);
    }
}

// Reading sources

pub(crate) struct Info {
    pub w: usize,
    pub h: usize,
    /// What FFmpeg must be told about the colours, for files that do not say it themselves.
    pub matrix: &'static str,
    alpha: bool,
}

pub(crate) fn info(b: &Path, f: &Path) -> Option<Info> {
    let mut cmd = ff(b, "ffprobe");
    cmd.args(["-select_streams", "v:0", "-show_entries", "stream=width,height,pix_fmt,color_space:stream_side_data=rotation", "-of", "json"]).arg(f);
    let out = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let s = &v["streams"][0];
    let (w, h) = (s["width"].as_u64()? as usize, s["height"].as_u64()? as usize);
    let turned = s["side_data_list"].as_array().is_some_and(|l| l.iter().any(|x| x["rotation"].as_f64().is_some_and(|r| (r.abs() as i64) % 180 == 90)));
    let (w, h) = if turned { (h, w) } else { (w, h) };
    let fmt = s["pix_fmt"].as_str().unwrap_or("");
    let is_video = VIDEO_EXT.contains(&ext_of(&f.to_string_lossy()).as_str());
    let said = s["color_space"].as_str().is_some_and(|c| c != "unknown");
    let matrix = if is_video && !said && !fmt.contains("rgb") && h >= 720 { ":in_color_matrix=bt709" } else { "" };
    let alpha = ["yuva", "rgba", "argb", "bgra", "abgr", "gbrap", "ya8", "ya16", "pal8"].iter().any(|a| fmt.starts_with(a));
    (w > 1 && h > 1).then_some(Info { w, h, matrix, alpha })
}

/// A running FFmpeg that hands over raw frames. It is stopped when this is dropped.
pub(crate) struct Frames {
    child: Child,
    out: ChildStdout,
    w: usize,
    h: usize,
    alpha: bool,
}

impl Frames {
    pub fn open(b: &Path, f: &Path, from: f64, vf: &str, size: (usize, usize), alpha: bool, still: bool) -> Option<Frames> {
        Frames::run(b, f, from, vf, size, alpha, if still { None } else { Some(FPS as usize) })
    }

    /// All pictures of a video at another speed than the film's.
    pub fn at_speed(b: &Path, f: &Path, vf: &str, size: (usize, usize), fps: usize) -> Option<Frames> {
        Frames::run(b, f, 0.0, vf, size, false, Some(fps))
    }

    /// Without `fps` it hands over one picture.
    fn run(b: &Path, f: &Path, from: f64, vf: &str, size: (usize, usize), alpha: bool, fps: Option<usize>) -> Option<Frames> {
        let mut cmd = ff(b, "ffmpeg");
        if from > 0.0 {
            cmd.args(["-ss", &format!("{from:.4}")]);
        }
        cmd.args(["-threads", "2", "-i"]).arg(f).args(["-an", "-sn", "-map", "0:v:0", "-vf", vf]);
        match fps {
            Some(n) => cmd.args(["-r", &n.to_string()]),
            None => cmd.args(["-frames:v", "1"]),
        };
        cmd.args(["-pix_fmt", if alpha { "yuva420p" } else { "yuv420p" }, "-c:v", "rawvideo", "-f", "image2pipe", "-"]);
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let out = child.stdout.take()?;
        Some(Frames { child, out, w: size.0, h: size.1, alpha })
    }

    pub fn next(&mut self) -> Option<Pic> {
        Pic::read(&mut self.out, self.w, self.h, self.alpha)
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Scales to fill `w` x `h`, keeping a little more of the top, where heads are.
/// The even size in between matters: the clip maker's FFmpeg can crash on a picture with an odd height or width.
pub(crate) fn fill(w: usize, h: usize, matrix: &str) -> String {
    format!("scale={w}:{h}:force_original_aspect_ratio=increase:force_divisible_by=2:flags=lanczos:out_color_matrix=bt709:out_range=tv{matrix},crop={w}:{h}:(iw-ow)/2:(ih-oh)*0.4")
}

/// A still at working size. A tall or square one stands in full on a soft, dark copy of itself.
fn still(b: &Path, f: &Path) -> Option<Pic> {
    let i = info(b, f)?;
    let (w, h) = STILL;
    if i.w as f64 / i.h as f64 >= 1.2 {
        return Frames::open(b, f, 0.0, &fill(w, h, i.matrix), STILL, false, true)?.next();
    }
    let small = Frames::open(b, f, 0.0, &fill(32, 18, i.matrix), (32, 18), false, true)?.next()?;
    let mut back = Pic::dark(w, h);
    let step = 32.0 / w as f64;
    sample(&small.y, 32, 18, &mut back.y, w, 0.0, 0.0, step);
    sample(&small.u, 16, 9, &mut back.u, w / 2, 0.0, 0.0, step);
    sample(&small.v, 16, 9, &mut back.v, w / 2, 0.0, 0.0, step);
    dim(&mut back, 110);
    let fit = ((i.w * h / i.h) / 2 * 2).clamp(2, w);
    let vf = format!("scale={fit}:{h}:flags=lanczos:out_color_matrix=bt709:out_range=tv{}", i.matrix);
    let front = Frames::open(b, f, 0.0, &vf, (fit, h), false, true)?.next()?;
    lay(&mut back, &front, (w - fit) / 4 * 2, 0, 256);
    Some(back)
}

// The plan

/// What is on screen from one frame to the next. No path means that nothing is set there.
#[derive(Clone, Debug)]
struct Shot {
    from: usize,
    to: usize,
    path: Option<PathBuf>,
    /// Seconds to skip at the start of a clip.
    skip: f64,
    again: bool,
}

/// A label, a caption or a see-through infographic on top of the shots.
#[derive(Clone, Debug)]
struct Top {
    from: usize,
    to: usize,
    path: PathBuf,
    x: usize,
    y: usize,
    fade: usize,
    /// Fills the frame, unlike a label, which is already at its own size.
    full: bool,
}

struct Plan {
    shots: Vec<Shot>,
    tops: Vec<Top>,
    frames: usize,
}

fn frame_at(v: &Value) -> Option<usize> {
    v.as_f64().filter(|s| s.is_finite() && *s >= 0.0 && *s < 4.0 * 3600.0).map(|s| (s * FPS as f64).round() as usize)
}

/// Reads the page's list. Shots follow each other with no hole, whatever the times say.
fn read_plan(v: &Value, find: &dyn Fn(&str, &str) -> Option<PathBuf>, art: &dyn Fn(usize, &str) -> Option<PathBuf>, broken: &mut Vec<String>) -> Result<Plan, String> {
    let frames = frame_at(&v["seconds"]).filter(|f| *f >= FPS).ok_or("The film has no length.")?;
    let list = v["shots"].as_array().filter(|a| !a.is_empty() && a.len() <= 1500).ok_or("The film needs between 1 and 1500 shots.")?;
    let mut shots: Vec<Shot> = Vec::with_capacity(list.len());
    for s in list {
        let from = if shots.is_empty() { 0 } else { frame_at(&s["start"]).ok_or("A shot has no start time.")? };
        if from >= frames || shots.last().is_some_and(|l| from <= l.from) {
            continue;
        }
        if let Some(l) = shots.last_mut() {
            l.to = from;
        }
        let file = s["file"].as_str().unwrap_or("");
        let path = if file.is_empty() { None } else { find(s["sub"].as_str().unwrap_or(""), file) };
        if path.is_none() && !file.is_empty() {
            broken.push(file.to_string());
        }
        shots.push(Shot { from, to: frames, path, skip: s["in"].as_f64().unwrap_or(0.0).clamp(0.0, 3600.0), again: s["again"] == true });
    }
    let mut tops = Vec::new();
    for (list, full) in [(&v["overlays"], true), (&v["labels"], false)] {
        for (n, o) in list.as_array().into_iter().flatten().take(1500).enumerate() {
            let (Some(from), Some(to)) = (frame_at(&o["start"]), frame_at(&o["end"])) else { continue };
            let to = to.min(frames);
            if to < from + 6 {
                continue;
            }
            let path = if full { o["file"].as_str().and_then(|f| find(o["sub"].as_str().unwrap_or(""), f)) } else { o["png"].as_str().and_then(|p| art(n, p)) };
            let Some(path) = path else {
                broken.push(o["file"].as_str().unwrap_or("a label").to_string());
                continue;
            };
            let even = |k: &str| o[k].as_u64().unwrap_or(0) as usize / 2 * 2;
            tops.push(Top { from, to, path, x: even("x"), y: even("y"), fade: if o["cut"] == true { 0 } else { 8.min((to - from) / 3) }, full });
        }
    }
    Ok(Plan { shots, tops, frames })
}

// Drawing

enum Source {
    Dark,
    Still(Pic, Move),
    Clip { run: Frames, last: Pic, at: usize, mv: Move },
}

/// A shot that is being drawn. Frames are asked for in order.
struct Live {
    src: Source,
    /// Length in frames, with the part that melts into the next shot.
    len: usize,
}

impl Live {
    fn open(b: &Path, plan: &Plan, k: usize, from: usize, broken: &Mutex<Vec<String>>) -> Live {
        let s = &plan.shots[k];
        let len = s.to - s.from + MELT;
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let src = match &s.path {
            None => Source::Dark,
            Some(p) => {
                let clip = VIDEO_EXT.contains(&ext_of(&p.to_string_lossy()).as_str());
                let made = if clip {
                    info(b, p).and_then(|i| {
                        let vf = fill(W, H, i.matrix);
                        let open = |at: f64| {
                            let mut run = Frames::open(b, p, at, &vf, (W, H), false, false)?;
                            let last = run.next()?;
                            Some((run, last))
                        };
                        // Past the end of the clip there is nothing to read, so read it through and keep its last frame.
                        let mut at = from;
                        let (mut run, mut last) = open(s.skip + from as f64 / FPS as f64).or_else(|| {
                            at = 0;
                            open(s.skip).or_else(|| open(0.0))
                        })?;
                        while at < from {
                            at += 1;
                            match run.next() {
                                Some(f) => last = f,
                                None => at = from,
                            }
                        }
                        Some(Source::Clip { run, last, at, mv: Move::pick(k, s.again, true) })
                    })
                } else {
                    still(b, p).map(|pic| Source::Still(pic, Move::pick(k, s.again, false)))
                };
                made.unwrap_or_else(|| {
                    broken.lock().unwrap().push(name(p));
                    Source::Dark
                })
            }
        };
        Live { src, len }
    }

    fn frame(&mut self, j: usize, out: &mut Pic, map: &(Vec<u16>, Vec<u16>)) {
        let t = j as f64 / self.len as f64;
        match &mut self.src {
            Source::Dark => *out = Pic::dark(W, H),
            Source::Still(p, mv) => mv.draw(p, out, t),
            Source::Clip { run, last, at, mv } => {
                while *at < j {
                    *at += 1;
                    match run.next() {
                        Some(f) => *last = f,
                        None => break,
                    }
                }
                *at = (*at).max(j);
                mv.draw(last, out, t)
            }
        }
        if !matches!(self.src, Source::Dark) {
            shade(out, map);
        }
    }
}

struct LiveTop {
    src: Option<(Option<Frames>, Pic)>,
    at: usize,
}

impl LiveTop {
    fn open(b: &Path, t: &Top, from: usize, broken: &Mutex<Vec<String>>) -> LiveTop {
        let clip = VIDEO_EXT.contains(&ext_of(&t.path.to_string_lossy()).as_str());
        let src = info(b, &t.path).and_then(|i| {
            let size = if t.full { (W, H) } else { (i.w / 2 * 2, i.h / 2 * 2) };
            let vf = format!("scale={}:{}:flags=lanczos:out_color_matrix=bt709:out_range=tv{}", size.0, size.1, i.matrix);
            let mut at = from as f64 / FPS as f64;
            loop {
                let mut run = Frames::open(b, &t.path, if clip { at } else { 0.0 }, &vf, size, i.alpha, !clip)?;
                if let Some(p) = run.next() {
                    return Some((clip.then_some(run), p));
                }
                // Past its end: step back until there is a frame to hold.
                if !clip || at <= 0.0 {
                    return None;
                }
                at = (at - 1.0).max(0.0);
            }
        });
        if src.is_none() {
            broken.lock().unwrap().push(t.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        }
        LiveTop { src, at: from }
    }
}

/// The start of an AVI with raw 4:2:0 frames, the one form of raw video this FFmpeg can read from a pipe.
pub(crate) fn avi_head(w: u32, h: u32, fps: u32) -> Vec<u8> {
    let frame = w * h * 3 / 2;
    let chunk = |id: &[u8; 4], body: &[u8]| [&id[..], &(body.len() as u32).to_le_bytes(), body].concat();
    let nums = |n: &[u32]| n.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let avih = chunk(b"avih", &nums(&[1_000_000 / fps, frame * fps, 0, 0, 0, 0, 1, frame, w, h, 0, 0, 0, 0]));
    let strh = chunk(b"strh", &[&b"vidsI420"[..], &nums(&[0, 0, 0, 1, fps, 0, 0, frame, u32::MAX, 0]), &[0; 4], &(w as u16).to_le_bytes(), &(h as u16).to_le_bytes()].concat());
    let strf = chunk(b"strf", &[&nums(&[40, w, h])[..], &1u16.to_le_bytes(), &12u16.to_le_bytes(), b"I420", &nums(&[frame, 0, 0, 0, 0])].concat());
    let strl = chunk(b"LIST", &[&b"strl"[..], &strh, &strf].concat());
    let hdrl = chunk(b"LIST", &[&b"hdrl"[..], &avih, &strl].concat());
    [&b"RIFF"[..], &0x7fff_ff00u32.to_le_bytes(), b"AVI ", &hdrl, b"LIST", &0x7fff_f000u32.to_le_bytes(), b"movi"].concat()
}

pub(crate) fn put(to: &mut impl Write, p: &Pic) -> std::io::Result<()> {
    to.write_all(b"00db")?;
    to.write_all(&((p.w * p.h * 3 / 2) as u32).to_le_bytes())?;
    [&p.y, &p.u, &p.v].iter().try_for_each(|x| to.write_all(x))
}

/// Draws one shot, with the melt from the shot before it and everything on top, into its own file.
fn draw(b: &Path, plan: &Plan, k: usize, threads: usize, map: &(Vec<u16>, Vec<u16>), out: &Path, broken: &Mutex<Vec<String>>) -> Result<(), String> {
    let s = &plan.shots[k];
    let mut cur = Live::open(b, plan, k, 0, broken);
    let mut old = (k > 0).then(|| (Live::open(b, plan, k - 1, s.from - plan.shots[k - 1].from, broken), Pic::dark(W, H)));
    let mut tops: Vec<(&Top, LiveTop)> = plan.tops.iter().filter(|t| t.from < s.to && t.to > s.from).map(|t| (t, LiveTop::open(b, t, s.from.saturating_sub(t.from), broken))).collect();
    let mut cmd = ff(b, "ffmpeg");
    cmd.args(["-y", "-f", "avi", "-i", "-", "-an", "-c:v", "libx264", "-preset", "veryfast", "-crf", "19", "-g", "48", "-threads", &threads.to_string(), "-pix_fmt", "yuv420p"]);
    cmd.args(["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-video_track_timescale", "24000"]).arg(out);
    let mut enc = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("The video encoder did not start: {e}"))?;
    let mut to = enc.stdin.take().ok_or("The video encoder did not start.")?;
    let mut frame = Pic::dark(W, H);
    let mut sent = to.write_all(&avi_head(W as u32, H as u32, FPS as u32));
    for i in s.from..s.to {
        if sent.is_err() {
            break;
        }
        let j = i - s.from;
        cur.frame(j, &mut frame, map);
        if j >= MELT {
            old = None;
        }
        if let Some((o, under)) = &mut old {
            let p = &plan.shots[k - 1];
            o.frame(i - p.from, under, map);
            let k = (256 * (j + 1) / (MELT + 1)) as u32;
            melt(&under.y, &mut frame.y, k);
            melt(&under.u, &mut frame.u, k);
            melt(&under.v, &mut frame.v, k);
        }
        for (t, live) in &mut tops {
            let Some((run, pic)) = live.src.as_mut().filter(|_| i >= t.from && i < t.to) else { continue };
            while live.at < i - t.from {
                live.at += 1;
                if let Some(p) = run.as_mut().and_then(Frames::next) {
                    *pic = p;
                }
            }
            let edge = (i - t.from + 1).min(t.to - i);
            lay(&mut frame, pic, t.x, t.y, if edge > t.fade { 256 } else { (256 * edge / (t.fade + 1)) as u32 });
        }
        // The film opens from black and closes to black.
        let left = plan.frames - i;
        if i < 16 || left <= 48 {
            dim(&mut frame, (256 * (i + 1) / 17).min(256 * (left - 1) / 48).min(256) as u32);
        }
        sent = put(&mut to, &frame);
    }
    drop(to);
    let ok = enc.wait().is_ok_and(|s| s.success());
    if sent.is_ok() && ok { Ok(()) } else { Err(format!("Shot {} could not be saved. Check that the disk has free space.", k + 1)) }
}

/// Everything that decides how a shot looks, so an unchanged shot is not drawn again.
fn key(plan: &Plan, k: usize) -> String {
    let stamp = |p: &Path| fs::metadata(p).map(|m| format!("{}-{:?}", m.len(), m.modified().ok())).unwrap_or_default();
    let shot = |s: &Shot| format!("{:?}{}", (&s.path, s.skip.to_bits(), s.again, s.to - s.from), s.path.as_deref().map(stamp).unwrap_or_default());
    let s = &plan.shots[k];
    let mut all = format!("{LOOK} {} {}", k % 10, shot(s));
    if k > 0 {
        all += &shot(&plan.shots[k - 1]);
    }
    for t in plan.tops.iter().filter(|t| t.from < s.to && t.to > s.from) {
        // A label's file is made again every time, so its content counts and not its date.
        let what = if t.full { format!("{:?}{}", t.path, stamp(&t.path)) } else { crate::clip::fnv(&[&fs::read(&t.path).unwrap_or_default()]) };
        all += &format!("{} {} {} {} {what}", t.from as i64 - s.from as i64, t.to as i64 - s.from as i64, t.x, t.y);
    }
    if s.from < 16 || plan.frames - s.to < 48 {
        all += &format!("{} {}", s.from, plan.frames - s.to);
    }
    crate::clip::fnv(&[all.as_bytes()])
}

// Sound

/// A sound file as 48 kHz stereo.
pub(crate) fn sound(b: &Path, f: &Path) -> Result<Vec<f32>, String> {
    let mut cmd = ff(b, "ffmpeg");
    cmd.arg("-i").arg(f).args(["-vn", "-ac", "2", "-ar", &RATE.to_string(), "-c:a", "pcm_s16le", "-f", "wav", "-"]);
    let out = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| e.to_string())?.stdout;
    let at = out.windows(4).take(4096).position(|w| w == b"data").ok_or_else(|| format!("{} could not be read.", f.file_name().unwrap_or_default().to_string_lossy()))? + 8;
    Ok(out.get(at..).unwrap_or_default().chunks_exact(4).flat_map(|c| [i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0, i16::from_le_bytes([c[2], c[3]]) as f32 / 32768.0]).collect())
}

/// Shortens every pause of 0.65 s or longer to 0.35 s. The cut is in the middle of the pause, so words keep their edges.
pub(crate) fn tighten(x: &[f32]) -> Vec<f32> {
    const HOP: usize = RATE / 100;
    let quiet: Vec<bool> = x.chunks(HOP * 2).map(|w| w.iter().all(|s| s.abs() < 0.004)).collect();
    let (mut out, mut i) = (Vec::with_capacity(x.len()), 0);
    while i < quiet.len() {
        let run = quiet[i..].iter().take_while(|q| **q == quiet[i]).count();
        let part = &x[i * HOP * 2..((i + run) * HOP * 2).min(x.len())];
        if quiet[i] && run >= 65 {
            out.extend_from_slice(&part[..17 * HOP * 2]);
            out.extend_from_slice(&part[part.len() - 18 * HOP * 2..]);
        } else {
            out.extend_from_slice(part);
        }
        i += run;
    }
    out
}

/// Writes 48 kHz stereo sound as a WAV file.
pub(crate) fn wav(to: &mut impl Write, all: &[f32]) -> std::io::Result<()> {
    let bytes = (all.len() * 2) as u32;
    let head = [&b"RIFF"[..], &(bytes + 36).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &2u16.to_le_bytes(), &(RATE as u32).to_le_bytes(), &(RATE as u32 * 4).to_le_bytes(), &4u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &bytes.to_le_bytes()].concat();
    to.write_all(&head)?;
    all.iter().try_for_each(|s| to.write_all(&((s * 32767.0).round() as i16).to_le_bytes()))?;
    to.flush()
}

/// Loudness in LUFS (ITU-R BS.1770): K-weighted, 400 ms blocks, quiet parts left out. None for silence.
fn loudness(x: &[f32]) -> Option<f64> {
    // The two filter stages for 48 kHz, from the standard.
    const STAGES: [[f64; 5]; 2] = [
        [1.53512485958697, -2.69169618940638, 1.19839281085285, -1.69065929318241, 0.73248077421585],
        [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621],
    ];
    let hop = RATE / 10;
    let mut parts = vec![0f64; x.len() / 2 / hop];
    for ch in 0..2 {
        let mut z = [[0f64; 2]; 2];
        for (i, s) in x.iter().skip(ch).step_by(2).enumerate() {
            let mut v = *s as f64;
            for (c, z) in STAGES.iter().zip(&mut z) {
                let y = c[0] * v + z[0];
                *z = [c[1] * v - c[3] * y + z[1], c[2] * v - c[4] * y];
                v = y;
            }
            if let Some(p) = parts.get_mut(i / hop) {
                *p += v * v / hop as f64;
            }
        }
    }
    let blocks: Vec<f64> = parts.windows(4).map(|w| w.iter().sum::<f64>() / 4.0).collect();
    let lufs = |p: f64| -0.691 + 10.0 * p.max(1e-12).log10();
    let mean = |over: f64| {
        let (n, sum) = blocks.iter().filter(|p| lufs(**p) > over).fold((0, 0.0), |(n, s), p| (n + 1, s + p));
        (n > 0).then(|| sum / n as f64)
    };
    mean(lufs(mean(-70.0)?) - 10.0).map(lufs)
}

/// How loud a short sound is at its loudest, on the same scale.
fn punch(x: &[f32]) -> Option<f64> {
    let mut long = x.to_vec();
    long.resize(long.len().max(RATE), 0.0);
    long.chunks(RATE * 2 / 5 * 2).filter_map(loudness).chain(loudness(&long)).reduce(f64::max)
}

fn gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// Adds a bed from `from` to `to`. A bed shorter than that repeats, each time over the end of the last one.
fn bed(mix: &mut [f32], src: &[f32], from: usize, to: usize, level: f32, fade_in: usize, fade_out: usize) {
    let (n, len) = (src.len() / 2, to.min(mix.len() / 2).saturating_sub(from));
    if n < RATE / 2 || len == 0 {
        return;
    }
    let cross = (4 * RATE).min(n / 4);
    let turn = |x: usize, of: usize| (x as f32 / of.max(1) as f32 * std::f32::consts::FRAC_PI_2).sin();
    let mut start = 0;
    while start < len {
        for i in 0..n.min(len - start) {
            let at = start + i;
            let mut g = level;
            if start > 0 && i < cross {
                g *= turn(i, cross);
            }
            // The end only fades when another round follows it.
            if i >= n - cross && start + n < len {
                g *= turn(n - i, cross);
            }
            g *= (at as f32 / fade_in.max(1) as f32).min(1.0) * ((len - at) as f32 / fade_out.max(1) as f32).min(1.0);
            mix[(from + at) * 2] += src[i * 2] * g;
            mix[(from + at) * 2 + 1] += src[i * 2 + 1] * g;
        }
        start += n - cross;
    }
}

/// Brings the mix to `goal` LUFS and holds every peak under `top`, turning down 5 ms ahead of each one.
fn master(x: &mut [f32], goal: f64, top: f32) {
    for _ in 0..2 {
        let Some(now) = loudness(x) else { return };
        let g = gain((goal - now).clamp(-30.0, 30.0));
        let n = x.len() / 2;
        let need = |x: &[f32], i: usize| if i < n { (top / (x[i * 2].abs().max(x[i * 2 + 1].abs()) * g).max(1e-9)).min(1.0) } else { 1.0 };
        let ahead = RATE / 200;
        let release = 1.0 - (-1.0 / (0.12 * RATE as f32)).exp();
        // The lowest gain needed in the next `ahead` samples, kept in a queue.
        let mut queue: std::collections::VecDeque<(usize, f32)> = Default::default();
        let mut held = 1f32;
        let mut recent: std::collections::VecDeque<f32> = std::iter::repeat_n(1.0, ahead).collect();
        let mut sum = ahead as f64;
        for i in 0..n + ahead {
            let k = need(x, i);
            while queue.back().is_some_and(|q| q.1 >= k) {
                queue.pop_back();
            }
            queue.push_back((i, k));
            while queue.front().is_some_and(|q| q.0 + ahead <= i) {
                queue.pop_front();
            }
            let low = queue.front().map_or(1.0, |q| q.1);
            held = if low < held { low } else { held + (low - held) * release };
            sum += (held - recent.pop_front().unwrap_or(1.0)) as f64;
            recent.push_back(held);
            if i + 1 >= ahead {
                let at = i + 1 - ahead;
                if at < n {
                    let k = g * (sum / ahead as f64) as f32;
                    x[at * 2] = (x[at * 2] * k).clamp(-top, top);
                    x[at * 2 + 1] = (x[at * 2 + 1] * k).clamp(-top, top);
                }
            }
        }
    }
}

/// Mixes the narration with the beds from the Sound library. Returns how many beds were used and which files failed.
fn mix(b: &Path, narr: &Path, lib: &Path, v: &Value, frames: usize, out: &Path) -> Result<(usize, Vec<String>), String> {
    let at = |s: &Value| s.as_f64().filter(|s| s.is_finite() && *s >= 0.0).map(|s| (s * RATE as f64).round() as usize);
    let total = frames * RATE / FPS;
    let mut all = vec![0f32; total * 2];
    let acts = v["acts"].as_array().filter(|a| !a.is_empty() && a.len() <= 40).ok_or("No act audio files were sent for the film.")?;
    let mut voices = Vec::new();
    for a in acts {
        let file = a["file"].as_str().filter(|f| video::valid_file(f)).ok_or("An act audio file name is not valid.")?;
        let s = sound(b, &narr.join(file))?;
        let loud = loudness(&s).ok_or_else(|| format!("{file} is silent."))?;
        voices.push((at(&a["start"]).unwrap_or(0), s, loud));
    }
    // Every act at the same level, so the voice does not jump between acts.
    let voice = voices.iter().map(|x| x.2).sum::<f64>() / voices.len() as f64;
    for (start, s, loud) in &voices {
        let g = gain((voice - loud).clamp(-8.0, 8.0));
        for (m, x) in all.iter_mut().skip(start * 2).zip(s) {
            *m += x * g;
        }
    }
    drop(voices);
    let mut used = 0;
    let mut failed = Vec::new();
    let mut have: std::collections::HashMap<String, Option<(Vec<f32>, f64)>> = Default::default();
    for x in v["beds"].as_array().into_iter().flatten().take(400) {
        let (file, track) = (x["file"].as_str().unwrap_or(""), x["track"].as_str().unwrap_or(""));
        let (Some(from), Some(to)) = (at(&x["start"]), at(&x["end"])) else { continue };
        if !video::valid_file(file) || to <= from || from >= total {
            continue;
        }
        let hit = track == "A2";
        let src = have.entry(format!("{hit}{file}")).or_insert_with(|| {
            let s = sound(b, &lib.join(file)).ok()?;
            let loud = if hit { punch(&s) } else { loudness(&s) }?;
            Some((s, loud))
        });
        let Some((s, loud)) = src else {
            if !failed.iter().any(|f| f == file) {
                failed.push(file.to_string());
            }
            continue;
        };
        // Below the voice: hits 13, music 23, ambience 29.
        let under = match track {
            "A2" => 13.0,
            "A4" => 23.0,
            _ => 29.0,
        };
        let g = gain((voice - under - *loud).clamp(-50.0, 12.0));
        if hit {
            let src = s.get(at(&x["in"]).unwrap_or(0) * 2..).unwrap_or_default();
            let n = ((to - from) * 2).min(src.len());
            let tail = (RATE / 20).min(n / 2).max(1);
            for (i, (m, y)) in all.iter_mut().skip(from * 2).zip(&src[..n]).enumerate() {
                *m += y * g * (((n - i) / 2) as f32 / tail as f32).min(1.0);
            }
        } else {
            let sec = |s: f64| (s * RATE as f64) as usize;
            let (fi, fo) = if track == "A4" { (sec(1.5), sec(3.5)) } else { (sec(2.0), sec(2.0)) };
            bed(&mut all, s, from, to, g, fi, fo);
        }
        used += 1;
    }
    let end = (2 * RATE).min(total);
    for i in 0..end {
        let g = i as f32 / end as f32;
        let k = (total - 1 - i) * 2;
        all[k] *= g;
        all[k + 1] *= g;
    }
    master(&mut all, -14.0, gain(-1.5));
    let mut cmd = ff(b, "ffmpeg");
    cmd.args(["-y", "-f", "wav", "-i", "-", "-c:a", "aac", "-b:a", "256k"]).arg(out);
    let mut enc = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("The sound encoder did not start: {e}"))?;
    let mut to = std::io::BufWriter::new(enc.stdin.take().ok_or("The sound encoder did not start.")?);
    let sent = wav(&mut to, &all);
    drop(to);
    if sent.is_ok() && enc.wait().is_ok_and(|s| s.success()) { Ok((used, failed)) } else { Err("The sound could not be saved. Check that the disk has free space.".into()) }
}

// Credits

/// The credit lines of the footage that is in the film, from the list that the stock search keeps.
fn credits(list: &str, used: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in list.lines() {
        let Some((slug, rest)) = line.strip_prefix("Shot ").and_then(|l| l.split_once(" | ")) else { continue };
        let slug = slug.trim().replace('.', "-").to_ascii_lowercase();
        // The number at the end is only for the app.
        let text = rest.rsplit_once(" [").map_or(rest, |x| x.0).trim().replace(" | ", ", ");
        let here = used.iter().any(|f| {
            let f = f.to_ascii_lowercase();
            ["shot-", "clip-"].iter().any(|p| f.strip_prefix(p).and_then(|f| f.strip_prefix(slug.as_str())).is_some_and(|r| r.starts_with(['.', ' '])))
        });
        if here && !text.is_empty() && !out.contains(&text) {
            out.push(text);
        }
    }
    if out.is_empty() { String::new() } else { format!("Footage and pictures:\n{}\n", out.join("\n")) }
}

// The job

/// Makes the finished film in 08 Premiere, with its captions, chapters and credits beside it.
pub fn make(b: &Path, id: u64, d: &Path, v: &Value) -> Result<Value, String> {
    let films = b.join("work").join("film");
    let home = films.join(crate::clip::fnv(&[d.to_string_lossy().as_bytes()]));
    // Only one film's shots are kept: they take a few hundred MB.
    for old in fs::read_dir(&films).into_iter().flatten().flatten().filter(|e| e.path() != home) {
        let _ = fs::remove_dir_all(old.path());
    }
    let art = home.join("labels");
    let _ = fs::remove_dir_all(&art);
    fs::create_dir_all(&art).map_err(|e| video::why(&e))?;

    let mut broken = Vec::new();
    let find = |sub: &str, file: &str| {
        let ok = [video::SUBS[2], video::SUBS[3], video::SUBS[4]].contains(&sub) && video::valid_file(file);
        Some(d.join(sub).join(file)).filter(|p| ok && p.is_file())
    };
    let label = |n: usize, png: &str| {
        let bytes = base64_decode(png).filter(|x| x.starts_with(b"\x89PNG"))?;
        let p = art.join(format!("{n}.png"));
        fs::write(&p, bytes).ok().map(|_| p)
    };
    let plan = read_plan(v, &find, &label, &mut broken)?;

    say(id, "Mixing the voice, music and sounds".into(), 2.0);
    let sound = home.join("sound.mp4");
    let lib = d.parent().map(|p| p.join("Sound library")).unwrap_or_default();
    let (beds, silent) = mix(b, &d.join(video::NARR), &lib, v, plan.frames, &sound)?;

    let names: Vec<PathBuf> = (0..plan.shots.len()).map(|k| home.join(format!("{}.mp4", key(&plan, k)))).collect();
    let todo: Vec<usize> = (0..names.len()).filter(|k| !names[*k].is_file()).collect();
    let (cores, map) = (std::thread::available_parallelism().map_or(4, |n| n.get()), corners());
    // One core stays free for the rest of the PC.
    let workers = (cores / 2).clamp(1, 6).min(todo.len().max(1));
    let threads = (cores.saturating_sub(1) / workers).clamp(1, 4);
    let (next, done, stop) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false));
    let (bad, error) = (Mutex::new(Vec::new()), Mutex::new(None));
    std::thread::scope(|s| {
        for w in 0..workers {
            let (plan, names, todo, map, next, done, stop, bad, error, home) = (&plan, &names, &todo, &map, &next, &done, &stop, &bad, &error, &home);
            s.spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let Some(&k) = todo.get(next.fetch_add(1, Ordering::SeqCst)) else { return };
                    // Under a working name first, so a shot that was cut short is never taken for a finished one.
                    let tmp = home.join(format!("part-{w}.mp4"));
                    let r = draw(b, plan, k, threads, map, &tmp, bad).and_then(|_| fs::rename(&tmp, &names[k]).map_err(|e| video::why(&e)));
                    if let Err(e) = r {
                        error.lock().unwrap().get_or_insert(e);
                        stop.store(true, Ordering::SeqCst);
                    }
                    let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                    say(id, format!("Drawing shot {n} of {}", todo.len()), 6.0 + 88.0 * n as f64 / todo.len() as f64);
                }
            });
        }
    });
    if let Some(e) = error.into_inner().unwrap() {
        return Err(e);
    }
    let mut unread = bad.into_inner().unwrap();
    unread.sort();
    unread.dedup();
    // A file that could not be read this time may be fine the next time, so its shots are not kept.
    let unsafe_to_keep = |k: usize| {
        let hit = |p: &Path| p.file_name().is_some_and(|n| unread.iter().any(|u| *u == n.to_string_lossy()));
        let s = &plan.shots[k];
        s.path.as_deref().is_some_and(hit) || k > 0 && plan.shots[k - 1].path.as_deref().is_some_and(hit) || plan.tops.iter().any(|t| t.from < s.to && t.to > s.from && hit(&t.path))
    };

    say(id, "Joining the shots and the sound".into(), 95.0);
    let list = home.join("list.txt");
    let quote = |p: &Path| format!("file '{}'\n", p.display().to_string().replace('\\', "/").replace('\'', "'\\''"));
    fs::write(&list, names.iter().map(|p| quote(p)).collect::<String>()).map_err(|e| video::why(&e))?;
    let whole = home.join("film.mp4");
    let mut cmd = ff(b, "ffmpeg");
    cmd.args(["-y", "-f", "concat", "-safe", "0", "-i"]).arg(&list).arg("-i").arg(&sound);
    cmd.args(["-map", "0:v:0", "-map", "1:a:0", "-c", "copy", "-movflags", "+faststart"]).arg(&whole);
    ff_run(cmd).map_err(|e| format!("The film could not be joined. {e}"))?;

    for (k, name) in names.iter().enumerate() {
        if unsafe_to_keep(k) {
            let _ = fs::remove_file(name);
        }
    }
    for f in fs::read_dir(&home).into_iter().flatten().flatten().map(|e| e.path()) {
        if f.is_file() && f != whole && !names.contains(&f) {
            let _ = fs::remove_file(f);
        }
    }
    let dir = d.join(video::SUBS[7]);
    let file = place(&whole, &dir, "film.mp4")?;
    let stem = file.trim_end_matches(".mp4");
    let used: Vec<String> = plan.shots.iter().filter_map(|s| s.path.as_ref()?.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
    let credit = credits(&fs::read_to_string(d.join(video::SUBS[6]).join("stock-credits.txt")).unwrap_or_default(), &used);
    let text = |k: &str| v["texts"][k].as_str().unwrap_or("").to_string();
    let mut texts = Vec::new();
    for (name, ext, t) in [("captions", "srt", text("captions")), ("chapters", "txt", text("chapters")), ("credits", "txt", credit.clone())] {
        if !t.trim().is_empty() {
            let f = format!("{stem} {name}.{ext}");
            crate::write_atomic(&dir.join(&f), t.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes()).map_err(|e| video::why(&e))?;
            texts.push(f);
        }
    }
    broken.extend(unread);
    broken.sort();
    broken.dedup();
    Ok(json!({
        "file": file, "texts": texts, "seconds": plan.frames as f64 / FPS as f64, "shots": plan.shots.len(), "drawn": todo.len(),
        "empty": plan.shots.iter().filter(|s| s.path.is_none()).count(), "broken": broken, "beds": beds, "silent": silent, "credits": credit,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f64, level: f32) -> Vec<f32> {
        let n = (secs * RATE as f64) as usize;
        (0..n).flat_map(|i| [(i as f32 * 997.0 * std::f32::consts::TAU / RATE as f32).sin() * level; 2]).collect()
    }

    #[test]
    fn tighten_shortens_long_pauses_only() {
        let part = |secs: f64, v: f32| vec![v; (secs * RATE as f64) as usize * 2];
        let x = [part(1.0, 0.5), part(2.0, 0.001), part(1.0, -0.5), part(0.5, 0.0), part(1.0, 0.5)].concat();
        let y = tighten(&x);
        // Two seconds become 0.35 s, half a second stays, and every spoken sample is kept.
        assert_eq!(y.len(), x.len() - part(1.65, 0.0).len());
        assert_eq!(y.iter().filter(|s| s.abs() > 0.4).count(), x.iter().filter(|s| s.abs() > 0.4).count());
        assert!(tighten(&[]).is_empty());
    }

    #[test]
    fn sampling_at_full_size_copies_the_picture() {
        let src: Vec<u8> = (0..64u8).collect();
        let mut out = vec![0; 64];
        sample(&src, 8, 8, &mut out, 8, 0.0, 0.0, 1.0);
        assert_eq!(out, src);
        // Half a pixel to the right is the middle of two neighbours.
        sample(&[0, 100, 200, 200, 0, 100, 200, 200], 4, 2, &mut out[..2], 2, 0.5, 0.0, 1.0);
        assert_eq!(out[..2], [50, 150]);
    }

    #[test]
    fn moves_stay_inside_the_picture() {
        for (w, h) in [STILL, (W, H)] {
            // A bright edge around the picture would show if a move read past it; a panic would close the app.
            let src = Pic::dark(w, h);
            let mut out = Pic::dark(W, H);
            for shot in 0..4 {
                for again in [false, true] {
                    for t in [0.0, 0.5, 1.0] {
                        Move::pick(shot, again, false).draw(&src, &mut out, t);
                    }
                }
            }
            Move { from: (0.5, 0.5, 1.0), to: (0.5, 0.5, 1.0) }.draw(&src, &mut out, 1.0);
            assert!(out.y.iter().all(|y| *y == 24) && out.u.iter().chain(&out.v).all(|c| *c == 128));
        }
    }

    #[test]
    fn labels_cover_only_where_they_are_solid() {
        let mut frame = Pic::dark(8, 8);
        let mut top = Pic { w: 4, h: 4, y: vec![200; 16], u: vec![60; 4], v: vec![70; 4], a: vec![0; 16] };
        for i in [0, 1, 4, 5] {
            top.a[i] = 255;
        }
        lay(&mut frame, &top, 6, 2, 256);
        assert_eq!((frame.y[2 * 8 + 6], frame.y[2 * 8 + 5], frame.y[4 * 8 + 6]), (200, 24, 24));
        assert_eq!((frame.u[4 + 3], frame.u[2 * 4 + 3]), (60, 128));
        lay(&mut frame, &top, 20, 20, 256);
    }

    #[test]
    fn the_plan_has_no_holes_and_names_missing_files() {
        let v = json!({"seconds": 10, "shots": [
            {"start": 0.5, "sub": "s", "file": "a.jpg"}, {"start": 4, "sub": "s", "file": "gone.jpg"},
            {"start": 4, "sub": "s", "file": "a.jpg"}, {"start": 7, "file": "", "again": true}, {"start": 12, "sub": "s", "file": "a.jpg"}],
            "overlays": [{"sub": "s", "file": "a.jpg", "start": 9, "end": 99}, {"sub": "s", "file": "a.jpg", "start": 1, "end": 1.1}],
            "labels": [{"png": "x", "x": 99, "y": 11, "start": 1, "end": 2, "cut": true}]});
        let mut broken = Vec::new();
        let p = read_plan(&v, &|_, f| (f == "a.jpg").then(|| f.into()), &|n, _| Some(format!("{n}.png").into()), &mut broken).unwrap();
        assert_eq!(p.shots.iter().map(|s| (s.from, s.to, s.path.is_some())).collect::<Vec<_>>(), [(0, 96, true), (96, 168, false), (168, 240, false)]);
        assert_eq!(p.tops.iter().map(|t| (t.from, t.to, t.x, t.y, t.fade)).collect::<Vec<_>>(), [(216, 240, 0, 0, 8), (24, 48, 98, 10, 0)]);
        assert_eq!(broken, ["gone.jpg"]);
        assert!(read_plan(&json!({"seconds": 5, "shots": []}), &|_, _| None, &|_, _| None, &mut broken).is_err());
    }

    #[test]
    fn credits_name_only_what_is_in_the_film() {
        let list = "Attribution\n====\nShot 1.1 | Skull (Wikimedia) by Jane Doe | CC BY 4.0 | https://x.org/a [wiki:1]\nShot 1.10 | Sea (Pexels) by Bo | Pexels | https://x.org/b [px:2]\nShot s3 | Skull (Wikimedia) by Jane Doe | CC BY 4.0 | https://x.org/a [wiki:1]\n";
        let used = |f: &[&str]| credits(list, &f.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(used(&["shot-1-1.jpg", "shot-s3.jpg"]), "Footage and pictures:\nSkull (Wikimedia) by Jane Doe, CC BY 4.0, https://x.org/a\n");
        assert!(used(&["clip-1-10.mp4"]).contains("Sea") && !used(&["clip-1-10.mp4"]).contains("Skull"));
        assert_eq!(used(&["shot-2-1.jpg"]), "");
    }

    #[test]
    fn loudness_matches_the_standard() {
        // A 997 Hz tone at full scale in one channel is -3.01 LUFS, so in both it is 0.
        assert!((loudness(&tone(3.0, 1.0)).unwrap() - 0.0).abs() < 0.1);
        assert!((loudness(&tone(3.0, 0.1)).unwrap() + 20.0).abs() < 0.1);
        assert!(loudness(&vec![0.0; RATE * 4]).is_none() && loudness(&[]).is_none());
        // Silence around a short hit does not make it count as quiet.
        let hit = [tone(0.5, 0.5), vec![0.0; RATE * 8]].concat();
        assert!(punch(&hit).unwrap() > -8.0);
    }

    #[test]
    fn a_short_bed_repeats_without_a_gap() {
        let mut out = vec![0f32; RATE * 2 * 10];
        bed(&mut out, &vec![0.5; RATE * 2 * 3], RATE, RATE * 9, 1.0, RATE / 2, RATE / 2);
        let at = |s: f64| out[(s * RATE as f64) as usize * 2];
        assert_eq!((at(0.9), at(9.1)), (0.0, 0.0));
        assert!((0..70).map(|i| at(1.6 + i as f64 * 0.1).abs()).all(|x| (0.45..0.75).contains(&x)));
    }

    #[test]
    fn the_master_is_loud_enough_and_never_over_the_top() {
        let top = gain(-1.5);
        let mut x = tone(6.0, 0.02);
        x[RATE * 4] = 0.9;
        x[RATE * 4 + 1] = -0.9;
        master(&mut x, -14.0, top);
        assert!((loudness(&x).unwrap() + 14.0).abs() < 0.5);
        assert!(x.iter().all(|s| s.abs() <= top));
    }
}
