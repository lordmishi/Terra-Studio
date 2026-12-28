//! Looks at a video's pictures: `look` describes them, so Finish film can put each one on the sentence it fits,
//! and `check` searches them for mistakes a viewer would notice.
//!
//! The pictures go to the AI as numbered sheets, which costs far less than sending them one by one.
use crate::clip::{ext_of, ff, say, VIDEO_EXT};
use crate::film::{avi_head, fill, info, lay, put, Frames, Pic};
use crate::video;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// One picture on a sheet that is only described, twelve to a sheet, with a strip above each for its number.
const CELL: (usize, usize) = (480, 270);
const STRIP: usize = 34;
const COLS: usize = 3;
const PER_SHEET: usize = 12;
/// A check needs to see paws, so its sheets hold four larger pictures, two in a row.
const BIG: (usize, usize) = (800, 450);
const PER_CHECK: usize = 4;
/// Handwriting on a card can only be read when the picture has a sheet of its own.
const READ: (usize, usize) = (1600, 900);
/// The place of a head can only be read well from large pictures: six of the larger ones to a sheet.
const PER_AIM: usize = 6;
/// The pictures of the main animal go on one sheet, so they can be compared.
const SIDE: (usize, usize) = (400, 226);
const PER_COMPARE: usize = 20;
/// The grid of brightness that tells whether two pictures look the same.
const LOOK: (usize, usize) = (16, 9);

/// Digits as 3 x 5 dots, one row to three bits.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 1, 1, 1], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
];

fn number(sheet: &mut Pic, n: usize, x: usize, y: usize, dot: usize) {
    for (i, c) in n.to_string().bytes().enumerate() {
        for (row, bits) in DIGITS[(c - b'0') as usize].iter().enumerate() {
            for col in (0..3).filter(|col| bits & (4 >> col) != 0) {
                for py in 0..dot {
                    let at = (y + row * dot + py) * sheet.w + x + (i * 4 + col) * dot;
                    sheet.y[at..at + dot].fill(235);
                }
            }
        }
    }
}

/// Lays numbered pictures out in rows of `cols`.
fn sheet(pics: &[(usize, Pic)], cols: usize) -> Pic {
    let (w, h) = pics.first().map_or(CELL, |p| (p.1.w, p.1.h));
    let mut s = Pic::dark(w * cols, (h + STRIP) * pics.len().div_ceil(cols));
    for (i, (n, p)) in pics.iter().enumerate() {
        let (x, y) = (i % cols * w, i / cols * (h + STRIP));
        number(&mut s, *n, x + 8, y + 5, 5);
        lay(&mut s, p, x, y + STRIP, 256);
    }
    s
}

fn jpeg(b: &Path, p: &Pic) -> Option<Vec<u8>> {
    let mut cmd = ff(b, "ffmpeg");
    cmd.args(["-f", "avi", "-i", "-", "-frames:v", "1", "-vf", "scale=in_range=tv:out_range=pc", "-pix_fmt", "yuvj420p", "-c:v", "mjpeg", "-q:v", "3", "-f", "image2pipe", "-"]);
    let mut run = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut to = run.stdin.take()?;
    // FFmpeg may stop reading once it has its one frame, so a failed write says nothing.
    let _ = std::io::Write::write_all(&mut to, &avi_head(p.w as u32, p.h as u32, 24)).and_then(|_| put(&mut to, p));
    drop(to);
    let out = run.wait_with_output().ok()?.stdout;
    out.starts_with(&[0xff, 0xd8]).then_some(out)
}

fn ask(topic: &str, names: &[String]) -> String {
    format!(
        "This sheet holds {n} numbered pictures from a prehistoric animal documentary about {topic}. The number of a picture is above its top left corner. They are read from left to right, top to bottom.\n\
        For each picture, say in at most 30 words what is really in it: which animal or people, how many, what they are doing, the framing (close-up of the head, whole body, wide landscape), the place, the light. Say so if it is a skull, bones, a map, a chart or text, and write down any words in it. Describe what you see and not what the file name says.\n\
        File names: {names}\n\
        Return ONLY valid JSON: {{\"pictures\":[{{\"n\":1,\"shows\":\"...\"}}]}} with all {n} pictures.",
        n = names.len(),
        names = names.iter().enumerate().map(|(i, f)| format!("{}. {f}", i + 1)).collect::<Vec<_>>().join("; "),
    )
}

pub type See<'a> = &'a (dyn Fn(&Path, &str, &str) -> Result<Value, String> + Sync);

/// A file of the video that still has to be looked at.
struct Todo {
    key: String,
    /// Its size and time, so a changed file is looked at again.
    stamp: String,
    file: String,
    path: PathBuf,
    /// What the page sent about it.
    asked: Value,
}

impl Todo {
    fn is_clip(&self) -> bool {
        VIDEO_EXT.contains(&ext_of(&self.file).as_str())
    }
}

/// The files of `v.files` that exist, or only those that are new or changed since `v.have`.
fn files(d: &Path, v: &Value, new: bool) -> Vec<Todo> {
    let mut out = Vec::new();
    for x in v["files"].as_array().into_iter().flatten().take(400) {
        let (sub, file) = (x["sub"].as_str().unwrap_or(""), x["file"].as_str().unwrap_or(""));
        if ![video::SUBS[2], video::SUBS[3], video::SUBS[4]].contains(&sub) || !video::valid_file(file) {
            continue;
        }
        let path = d.join(sub).join(file);
        let Ok(m) = fs::metadata(&path) else { continue };
        let when = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs());
        let (key, stamp) = (format!("{sub}/{file}"), format!("{}-{when}", m.len()));
        if !new || v["have"][&key].as_str() != Some(&stamp) {
            out.push(Todo { key, stamp, file: file.to_string(), path, asked: x.clone() });
        }
    }
    out
}

/// A second in a clip, as the page sent it.
fn second(v: &Value) -> f64 {
    v.as_f64().filter(|a| (0.0..3600.0).contains(a)).unwrap_or(0.0)
}

/// One picture of a file at the given size, for each of the moments asked for, and the file's own width and height.
/// A moment that a clip does not have gives its first picture.
fn small(b: &Path, list: &[Todo], size: (usize, usize), moments: &(dyn Fn(&Todo) -> Vec<f64> + Sync)) -> Vec<(Vec<Pic>, (usize, usize))> {
    let done: Vec<Mutex<(Vec<Pic>, (usize, usize))>> = list.iter().map(|_| Mutex::new((Vec::new(), (0, 0)))).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::SeqCst);
                let Some(t) = list.get(k) else { return };
                let Some(i) = info(b, &t.path) else { continue };
                let one = |at: f64| Frames::open(b, &t.path, at, &fill(size.0, size.1, i.matrix), size, false, true)?.next();
                let pics = if t.is_clip() { moments(t) } else { vec![0.0] }.into_iter().filter_map(|at| one(at).or_else(|| one(0.0))).collect();
                *done[k].lock().unwrap() = (pics, (i.w, i.h));
            });
        }
    });
    done.into_iter().map(|m| m.into_inner().unwrap()).collect()
}

/// Shows the AI each sheet with its question, `at_once` at a time. Gives back the answers it got, and why it stopped if it did.
fn on_sheets(b: &Path, id: u64, what: &str, (from, to): (f64, f64), (cols, at_once): (usize, usize), sheets: &[(Vec<(usize, Pic)>, String)], see: See) -> (Vec<(usize, Value)>, String) {
    let home = b.join("work").join("look");
    let _ = fs::remove_dir_all(&home);
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let (answers, error) = (Mutex::new(Vec::new()), Mutex::new(String::new()));
    let one = |n: usize| -> Result<Value, String> {
        // Each sheet has a folder of its own: the AI may read that folder and nothing else.
        let dir = home.join(n.to_string());
        fs::create_dir_all(&dir).map_err(|e| video::why(&e))?;
        let jpg = jpeg(b, &sheet(&sheets[n].0, cols)).ok_or("The pictures could not be put on a sheet.")?;
        fs::write(dir.join("sheet.jpg"), jpg).map_err(|e| video::why(&e))?;
        see(&dir, "sheet.jpg", &sheets[n].1)
    };
    say(id, what.into(), from);
    std::thread::scope(|s| {
        for _ in 0..at_once {
            s.spawn(|| loop {
                let n = next.fetch_add(1, Ordering::SeqCst);
                if n >= sheets.len() || !error.lock().unwrap().is_empty() {
                    return;
                }
                match one(n) {
                    Ok(a) => answers.lock().unwrap().push((n, a)),
                    Err(e) => *error.lock().unwrap() = e,
                }
                let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                say(id, what.into(), from + (to - from) * n as f64 / sheets.len() as f64);
            });
        }
    });
    let _ = fs::remove_dir_all(&home);
    (answers.into_inner().unwrap(), error.into_inner().unwrap())
}

/// A text from the AI or the page on one line, cut to `max` characters.
fn line(v: &Value, max: usize) -> String {
    v.as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// The size at which shots are told apart, and the pictures a second for it, which is also the speed of a Short.
const TINY: (usize, usize) = (64, 36);
pub const SHORT_FPS: usize = 30;

/// The shots of a video as [start, end]. A hard cut is one picture that differs far more from the one before than its neighbours do,
/// so a running animal or a moving camera is none. In a dissolve the pictures in between are a mix of the pictures around them.
fn shots(pics: &[Vec<u8>], fps: f64) -> Vec<(f64, f64)> {
    let n = pics.len();
    // How far a picture is from a mix of two others, as the average over its dots.
    let off = |i: usize, a: usize, b: usize, part: f64| {
        pics[i].iter().zip(pics[a].iter().zip(&pics[b])).map(|(&x, (&a, &b))| (x as f64 - a as f64 * (1.0 - part) - b as f64 * part).abs()).sum::<f64>() / pics[i].len() as f64
    };
    let step: Vec<f64> = (0..n).map(|i| if i == 0 { 0.0 } else { off(i, i - 1, i - 1, 0.0) }).collect();
    let mut cuts: Vec<usize> = Vec::new();
    for i in 1..n {
        let mut near: Vec<f64> = (i.saturating_sub(8).max(1)..(i + 9).min(n)).filter(|&k| k != i).map(|k| step[k]).collect();
        near.sort_by(f64::total_cmp);
        let usual = near.get(near.len() * 3 / 4).copied().unwrap_or(0.0);
        if step[i] >= 8.0 && step[i] >= 2.2 * usual && near.last().is_none_or(|&m| step[i] > m) {
            cuts.push(i);
        }
    }
    // Dissolves of about half a second to a bit over a second; the strongest picture of each group is its middle.
    let hard = cuts.clone();
    let mut last: Option<(usize, usize, f64)> = None;
    for i in 0..n {
        for half in [6, 12, 18] {
            if i < half || i + half >= n || hard.iter().any(|&h| h + half > i && h <= i + half) {
                continue;
            }
            let (a, z) = (i - half, i + half);
            let far = off(z, a, a, 0.0);
            if far < 12.0 || off(i, a, z, 0.5) > 0.12 * far || off(i - half / 2, a, z, 0.25) + off(i + half / 2, a, z, 0.75) > 0.4 * far {
                continue;
            }
            match &mut last {
                Some((at, seen, best)) if i - *seen <= 6 => {
                    *seen = i;
                    if far > *best {
                        (*at, *best) = (i, far);
                    }
                }
                _ => {
                    cuts.extend(last.map(|x| x.0));
                    last = Some((i, i, far));
                }
            }
        }
    }
    cuts.extend(last.map(|x| x.0));
    cuts.sort();
    let mut from = vec![0];
    for c in cuts {
        if c - from.last().unwrap() >= 6 {
            from.push(c);
        }
    }
    from.iter().enumerate().map(|(k, &a)| (a as f64 / fps, from.get(k + 1).copied().unwrap_or(n) as f64 / fps)).collect()
}

/// Lines with the numbers 1 to 9 at the top, in the middle and at the bottom, so the AI can say where something is.
/// With the numbers only at the top, it placed a head low in the picture too far to the side.
fn ruler(p: &mut Pic) {
    for k in 1..10 {
        let x = p.w * k / 10;
        for row in p.y.chunks_mut(p.w) {
            row[x] = if row[x] > 120 { 20 } else { 230 };
        }
        for top in [2, p.h / 2 - 10, p.h - 23] {
            for y in top..top + 21 {
                p.y[y * p.w + x - 7..y * p.w + x + 8].fill(16);
            }
            number(p, k, x - 4, top + 3, 3);
        }
    }
}

fn ask_aim(topic: &str, n: usize, again: &str) -> String {
    let topic = if topic.is_empty() { "prehistoric animals" } else { topic };
    format!(
        "This sheet holds {n} numbered pictures from a documentary about {topic}. The large number of a picture is above its top left corner. They are read from left to right, top to bottom.\n\
        Every picture has a ruler: thin upright lines with the small numbers 1 to 9 at their top, middle and bottom. The left edge of the picture is 0 and its right edge is 10, so 3.5 is halfway between the lines 3 and 4. Each picture has its own ruler.\n\
        The film becomes an upright video that shows only a strip of each picture, about 3 wide on the ruler. The head of the animal must be in that strip, because viewers look at the face. For each picture give:\n\
        - what: its main subject and what its head does, in a few words. That is the animal the picture is about, or without an animal the person or thing.\n\
        - eye: where its eye is on the ruler, or the middle of the face when no eye can be seen.\n\
        - head: where its head begins and ends on the ruler, from the tip of the snout to behind the ears. Look for the eyes, ears, mouth and horns, not for the largest or darkest part. A head that is bent down to eat, turned away, dark or partly hidden still counts. Do not take food, a rock or a shoulder for the head.\n\
        - body: where the whole subject begins and ends on the ruler, with its head.\n\
        - wide: true when the picture has a map, a chart, a table, a size comparison, several labels, a whole skeleton or large text, because those make no sense when their sides are cut off. The name of an animal in a corner does not count.\n\
        eye and head are null only when there is no animal or person, or when the head is really outside the picture. body is null when the picture is only a landscape.\n\
        Check each head once more against the numbers nearest to it in that picture before you answer.{again}\n\
        Return ONLY valid JSON: {{\"pictures\":[{{\"n\":1,\"what\":\"a bear walking to the left, its head low\",\"eye\":2.7,\"head\":[2.2,3.4],\"body\":[2.2,7.1],\"wide\":false}}]}} with all {n} pictures."
    )
}

/// What the AI said about one picture: where the head and the whole subject are on the ruler from 0 to 10.
#[derive(Clone, Copy, Default)]
struct Spot {
    head: Option<(f64, f64)>,
    body: Option<(f64, f64)>,
    wide: bool,
    /// The eye it named is not in the head it named.
    odd: bool,
}

fn mid((a, b): (f64, f64)) -> f64 {
    (a + b) / 2.0
}

fn spot(p: &Value) -> Spot {
    let span = |v: &Value| Some((v[0].as_f64()?, v[1].as_f64()?)).filter(|(a, b)| a < b && *a >= 0.0 && *b <= 10.0);
    let head = span(&p["head"]);
    let odd = head.zip(p["eye"].as_f64()).is_some_and(|((a, b), eye)| eye < a - 0.2 || eye > b + 0.2);
    Spot { head, body: span(&p["body"]), wide: p["wide"] == true, odd }
}

/// Half of the strip that an upright video shows, and the room it keeps beside a head, both on the ruler.
const HALF: f64 = 1.5;
const ROOM: f64 = 0.4;

/// The place for a shot whose heads are too large for the strip, such as a close-up. The strip stays still there, because the edges
/// of such a head are hard to tell and the picture would only wander. None when the heads fit, or when the animal really moves.
fn close_up(shot: &[Spot]) -> Option<f64> {
    let heads: Vec<(f64, f64)> = shot.iter().filter_map(|s| s.head).collect();
    let large = heads.iter().filter(|h| h.1 - h.0 > 2.0 * (HALF - ROOM)).count();
    let mut mids: Vec<f64> = heads.into_iter().map(mid).collect();
    mids.sort_by(f64::total_cmp);
    let n = mids.len();
    (n > 0 && large * 2 > n && mids[n - 1] - mids[0] <= 2.5).then(|| (mids[(n - 1) / 2] + mids[n / 2]) / 2.0)
}

/// Whether the answers about one shot can't all be right: an animal does not jump, so they are worth a second look.
/// A map or a chart is shown in full anyway, and a second look at a close-up brings nothing new.
fn doubtful(shot: &[Spot]) -> bool {
    if shot.iter().any(|s| s.wide) || close_up(shot).is_some() {
        return false;
    }
    let heads: Vec<f64> = shot.iter().filter_map(|s| s.head.map(mid)).collect();
    shot.iter().any(|s| s.odd) || (!heads.is_empty() && heads.len() < shot.len()) || heads.windows(2).any(|w| (w[0] - w[1]).abs() > 1.0)
}

/// Where the middle of the strip is in a shot, as [second, part of the width]. The head stays in with some room on both sides,
/// the strip leans a little towards the body, and it only moves when one place can't show the head at all moments.
fn path(shot: &[(f64, Spot)]) -> Vec<(f64, f64)> {
    if let Some(x) = close_up(&shot.iter().map(|s| s.1).collect::<Vec<_>>()) {
        return vec![(shot[0].0, x / 10.0)];
    }
    let places: Vec<(f64, f64, f64, f64)> = shot
        .iter()
        .filter_map(|&(t, s)| {
            let Some(h) = s.head else { return s.body.map(|b| (t, mid(b) - 0.3, mid(b) + 0.3, mid(b))) };
            let best = mid(h) + s.body.map_or(0.0, |b| (mid(b) - mid(h)).clamp(-0.3, 0.3));
            let (lo, hi) = (h.1 + ROOM - HALF, h.0 - ROOM + HALF);
            Some(if lo < hi { (t, lo, hi, best.clamp(lo, hi)) } else { (t, mid(h), mid(h), mid(h)) })
        })
        .collect();
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut i = 0;
    while i < places.len() {
        let (mut lo, mut hi, mut n) = (places[i].1, places[i].2, i + 1);
        while n < places.len() && places[n].1.max(lo) <= places[n].2.min(hi) {
            (lo, hi, n) = (lo.max(places[n].1), hi.min(places[n].2), n + 1);
        }
        let x = (places[i..n].iter().map(|p| p.3).sum::<f64>() / (n - i) as f64).clamp(lo, hi).clamp(0.0, 10.0) / 10.0;
        out.push((places[i].0, x));
        if n - i > 1 {
            out.push((places[n - 1].0, x));
        }
        i = n;
    }
    out
}

/// The moments to look at in a shot: its middle when it is short, and one for every `every` seconds of a longer one, because the animal
/// walks and turns its head. The opening decides whether people stay, so it gets one about every second, from its start to its end.
fn moments((a, z): (f64, f64), every: f64, opening: bool) -> Vec<f64> {
    let long = z - a;
    let usual = (long / every).round().max(1.0);
    if opening && long >= 1.0 {
        let n = long.ceil().clamp(2.0, PER_AIM as f64).max(usual);
        return (0..n as usize).map(|q| a + 0.1 + (long - 0.25) * q as f64 / (n - 1.0)).collect();
    }
    (0..usual as usize).map(|q| a + long * (q as f64 + 0.5) / usual).collect()
}

/// Finds what an upright video has to show of each shot in a wide one. Gives back the shots as {from, to, wide, at: [[second, middle], …]},
/// and why the AI could not help. A shot without an answer shows its middle.
pub fn aim(b: &Path, id: u64, clip: &Path, secs: f64, topic: &str, see: See) -> (Vec<Value>, String) {
    let Some(i) = info(b, clip) else { return (Vec::new(), String::new()) };
    say(id, "Finding the shots".into(), 2.0);
    let mut pics = Vec::new();
    if let Some(mut f) = Frames::at_speed(b, clip, &fill(TINY.0, TINY.1, i.matrix), TINY, SHORT_FPS) {
        while let Some(p) = f.next() {
            pics.push(p.y);
        }
    }
    if pics.is_empty() {
        return (Vec::new(), String::new());
    }
    let list = shots(&pics, SHORT_FPS as f64);
    let topic = line(&json!(topic), 120);
    let mut looks: Vec<(usize, f64, Pic, Spot)> = Vec::new();
    for (k, &(a, z)) in list.iter().enumerate() {
        for t in moments((a, z), (secs / 24.0).max(2.0), k == 0) {
            if let Some(mut p) = Frames::open(b, clip, t.min(secs - 0.1).max(0.0), &fill(BIG.0, BIG.1, i.matrix), BIG, false, true).and_then(|mut f| f.next()) {
                ruler(&mut p);
                looks.push((k, t, p, Spot::default()));
            }
        }
    }
    let mut said = Vec::new();
    // Shows the AI the given looks, a group to a sheet, and keeps what it says about them.
    let mut ask = |looks: &mut Vec<(usize, f64, Pic, Spot)>, groups: &[(Vec<usize>, String)], what: &str, span: (f64, f64)| {
        let sheets: Vec<_> = groups.iter().map(|(g, again)| (g.iter().enumerate().map(|(i, &q)| (i + 1, looks[q].2.clone())).collect(), ask_aim(&topic, g.len(), again))).collect();
        let (answers, error) = on_sheets(b, id, what, span, (2, 5), &sheets, see);
        for (n, answer) in answers {
            for p in answer["pictures"].as_array().into_iter().flatten() {
                let Some(&q) = (p["n"].as_u64().unwrap_or(0) as usize).checked_sub(1).and_then(|i| groups[n].0.get(i)) else { continue };
                looks[q].3 = spot(p);
                said.push(json!({"at": looks[q].1, "answer": p}));
            }
        }
        error
    };
    let all: Vec<usize> = (0..looks.len()).collect();
    let groups: Vec<_> = all.chunks(PER_AIM).map(|g| (g.to_vec(), String::new())).collect();
    let error = ask(&mut looks, &groups, "The AI is looking where the animal is", (3.0, 8.0));
    if error.is_empty() {
        let mut again = Vec::new();
        for k in 0..list.len() {
            let of: Vec<usize> = all.iter().copied().filter(|&q| looks[q].0 == k).collect();
            if doubtful(&of.iter().map(|&q| looks[q].3).collect::<Vec<_>>()) {
                for g in of.chunks(PER_AIM) {
                    let was: Vec<String> = g.iter().map(|&q| looks[q].3.head.map_or("none".into(), |h| format!("{:.1} to {:.1}", h.0, h.1))).collect();
                    let why = format!("\n\
                        These pictures are one shot of the film in order, so the animal and the camera move only a little from one to the next. A first look gave these heads: {}. They do not fit together, so some or all are wrong. Look at every picture afresh: find the eye and the snout first, then read the ruler.", was.join(", "));
                    again.push((g.to_vec(), why));
                }
            }
        }
        // The first answers stay when this look fails.
        if !again.is_empty() {
            ask(&mut looks, &again, "The AI is looking a second time", (8.0, 11.0));
        }
    }
    let out = list
        .iter()
        .enumerate()
        .map(|(k, &(from, to))| {
            let of: Vec<(f64, Spot)> = looks.iter().filter(|l| l.0 == k).map(|l| (l.1, l.3)).collect();
            let wide = of.iter().filter(|s| s.1.wide).count();
            json!({"from": from, "to": to, "wide": wide > 0 && wide * 2 >= of.len(), "at": path(&of).iter().map(|x| json!([x.0, x.1])).collect::<Vec<_>>()})
        })
        .collect();
    // Kept until the next Short, to find out why a picture shows the wrong part.
    let _ = fs::write(b.join("work").join("aim.json"), json!({"shots": out, "said": said}).to_string());
    (out, error)
}

/// Describes the pictures of `v.files` that are new or changed since `v.have`. Pictures that no program here can read come back in `bad`.
pub fn look(b: &Path, id: u64, d: &Path, v: &Value, see: See) -> Result<Value, String> {
    let list = files(d, v, true);
    if list.is_empty() {
        return Ok(json!({"seen": {}, "bad": [], "error": ""}));
    }
    say(id, format!("Reading {} pictures", list.len()), 3.0);
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for (t, (mut pics, _)) in list.iter().zip(small(b, &list, CELL, &|t| vec![second(&t.asked["at"])])) {
        match pics.pop() {
            Some(p) => good.push((t, p)),
            None => bad.push(t.key.clone()),
        }
    }
    let topic = line(&v["topic"], 120);
    let sets: Vec<_> = good.chunks(PER_SHEET).collect();
    let sheets: Vec<_> = sets
        .iter()
        .map(|set| {
            let names: Vec<String> = set.iter().map(|x| x.0.file.clone()).collect();
            (set.iter().enumerate().map(|(i, x)| (i + 1, x.1.clone())).collect(), ask(&topic, &names))
        })
        .collect();
    let (answers, error) = on_sheets(b, id, &format!("The AI is looking at {} pictures", good.len()), (15.0, 100.0), (COLS, 3), &sheets, see);
    let mut seen = Map::new();
    for (n, answer) in answers {
        for p in answer["pictures"].as_array().into_iter().flatten() {
            let text = line(&p["shows"], 260);
            if let Some((t, _)) = (p["n"].as_u64().unwrap_or(0) as usize).checked_sub(1).and_then(|i| sets[n].get(i)).filter(|_| !text.is_empty()) {
                seen.insert(t.key.clone(), json!({"s": t.stamp, "t": text}));
            }
        }
    }
    Ok(json!({"seen": seen, "bad": bad, "error": error}))
}

/// The brightness of a picture on a small grid, one letter from a (darkest) to p for each cell. The page compares these.
fn looks(p: &Pic) -> String {
    let (cw, ch) = (p.w / LOOK.0, p.h / LOOK.1);
    let cells: Vec<f64> = (0..LOOK.0 * LOOK.1)
        .map(|i| {
            let (x, y) = (i % LOOK.0 * cw, i / LOOK.0 * ch);
            (y..y + ch).map(|r| p.y[r * p.w + x..r * p.w + x + cw].iter().map(|&v| v as u64).sum::<u64>()).sum::<u64>() as f64
        })
        .collect();
    let (lo, hi) = cells.iter().fold((f64::MAX, f64::MIN), |(l, h), &c| (l.min(c), h.max(c)));
    cells.iter().map(|c| (b'a' + ((c - lo) / (hi - lo).max(1.0) * 15.0).round() as u8) as char).collect()
}

fn ask_check(topic: &str, facts: &str, set: &[String]) -> String {
    format!(
        "You check the pictures of a factual documentary about {topic} before it is published. This sheet holds {n} files. The number of a file is above its picture. Two pictures with the same number are an earlier and a later moment of one video clip.\n\
        {facts}For each file, first look at the picture as if you did not know the topic, and say in \"shows\" which animal it really looks like, how many legs, heads and tails you can count on it, and what else is there. Say \"main\": true when it shows {topic} alive, and \"writing\": true when there is any writing in it, also on a label, a card, a page or a sign and also when you cannot read it.\n\
        Then report the mistakes that a viewer would notice:\n\
        - animal: the main animal is clearly another one than the words need, for example a modern lion, hyena or horse in place of an extinct animal, or an animal from a much later or earlier time.\n\
        - body: too many or missing legs, heads, eyes or tails, bodies that melt together, a face that is broken.\n\
        - place: modern things, people or buildings that the words do not ask for.\n\
        - text: a watermark or a logo, or large words that are misspelled. Small writing is checked later.\n\
        - change: in a clip, the animal turns into another one or its body changes shape between the two moments.\n\
        - broken: the picture is blank, very blurred or cut off.\n\
        These are not mistakes: a skeleton, skull, map, chart or museum scene; another animal that the words name; a wide view with no animal; legs hidden behind grass or another leg; a style you do not like. Nobody knows the exact fur or colors of extinct animals.\n\
        The files, with the words the viewer hears while seeing them:\n{list}\n\
        Return ONLY valid JSON: {{\"pictures\":[{{\"n\":1,\"shows\":\"a brown bear with five legs beside a river\",\"main\":true,\"writing\":false,\"problems\":[{{\"kind\":\"body\",\"what\":\"The animal has five legs.\",\"fix\":\"Show four legs.\"}}]}}]}} with all {n} files. A file without mistakes has \"problems\":[]. Write \"what\" and \"fix\" in plain English, each in at most 16 words.",
        n = set.len(),
        facts = if facts.is_empty() { String::new() } else { format!("What is known about the main animal's looks: {facts}\n") },
        list = set.iter().enumerate().map(|(i, f)| format!("{}. {f}", i + 1)).collect::<Vec<_>>().join("\n"),
    )
}

fn ask_read(topic: &str) -> String {
    format!(
        "This is one picture from a factual documentary about {topic}. A picture made by an AI often holds writing that is not real. Find every piece of writing in it: labels, cards, signs, open notebooks and books, screens. Write down letter by letter what is there, and do not correct it in your head.\n\
        Report it when words are misspelled or are not words of any language, or when a page is filled with marks that only look like writing. Do not report real words, numbers, names of animals and places that are spelled correctly, or writing that is too far away or too blurred for any viewer to see letters in.\n\
        Return ONLY valid JSON: {{\"read\":\"what is written, as it stands\",\"problems\":[{{\"what\":\"The card says \\\"Sarkasbosd\\\", which is not a word.\",\"fix\":\"Show the card without writing.\"}}]}}. Without mistakes, \"problems\" is []. Write \"what\" and \"fix\" in plain English, each in at most 16 words."
    )
}

fn ask_compare(topic: &str, set: &[String]) -> String {
    format!(
        "These {n} numbered pictures come from one documentary, and all of them should show the same kind of animal: {topic}. The number of a picture is above its top left corner.\n\
        Say in \"most\" how the animal looks in most of the pictures: build, head, ears, tail, and the color and length of its coat. Then list the pictures where it clearly looks like another kind of animal than in most of them, for example a long bushy tail where the others have a thin one. A viewer must be able to see it at once.\n\
        Do not list a picture because of its light, angle, distance or weather, or because the animal is wet, young or drawn. If they all fit together, or if there is no clear majority, list none.\n\
        The words the viewer hears with each picture:\n{list}\n\
        Return ONLY valid JSON: {{\"most\":\"...\",\"different\":[{{\"n\":3,\"what\":\"The tail is long and bushy here, and thin in the other pictures.\",\"fix\":\"Show a thin tail.\"}}]}}. Write \"what\" and \"fix\" in plain English, each in at most 16 words.",
        n = set.len(),
        list = set.iter().enumerate().map(|(i, f)| format!("{}. {f}", i + 1)).collect::<Vec<_>>().join("\n"),
    )
}

fn ask_sure(topic: &str, claim: &str) -> String {
    format!(
        "These pictures come from one documentary about {topic}. Somebody looked at small copies and says about picture 1: \"{claim}\" That is often wrong. Look for yourself: first say what this part of the animal is really like in picture 1, then in each of the other pictures, one by one.\n\
        Is picture 1 really different from most of the others in this way, so that a viewer would see it at once? If the part is hidden, or you are not sure, say false.\n\
        Return ONLY valid JSON: {{\"pictures\":[\"1: a long thin tail\",\"2: ...\"],\"true\":false,\"what\":\"The coat has bold stripes, and the other pictures show a plain one.\",\"fix\":\"how the picture should be instead\"}}. Write \"what\" and \"fix\" in plain English, each in at most 16 words and without picture numbers, because the reader sees only this one picture."
    )
}

const KINDS: [&str; 6] = ["animal", "body", "place", "text", "change", "broken"];

/// A mistake as the page keeps it, or None when the AI did not say what it is.
fn mistake(kind: &str, p: &Value) -> Option<Value> {
    let what = line(&p["what"], 160);
    (!what.is_empty()).then(|| json!({"k": kind, "t": what, "f": line(&p["fix"], 160)}))
}

/// The words a file is seen with, as a line for the AI.
fn heard(t: &Todo) -> String {
    let says = line(&t.asked["says"], 400);
    if says.is_empty() { "not in the film yet".into() } else { format!("\"{says}\"") }
}

/// Checks the pictures of `v.files` that are new or changed since `v.have`. Each file sends `says`, the words it is seen with, `at`, two moments
/// of a clip, and `main` when an earlier check saw the main animal in it. A picture with writing is looked at a second time on its own, and the pictures
/// of the main animal are compared with each other when one of them is new or `v.compare` is set. `odd` then holds those that do not fit with the
/// others; it is null when nothing was compared.
pub fn check(b: &Path, id: u64, d: &Path, v: &Value, see: See) -> Result<Value, String> {
    let list = files(d, v, true);
    if list.is_empty() && v["compare"] != true {
        return Ok(json!({"seen": {}, "bad": [], "odd": null, "left": 0, "error": ""}));
    }
    say(id, format!("Reading {} pictures", list.len()), 3.0);
    let moments = |t: &Todo| t.asked["at"].as_array().into_iter().flatten().take(2).map(second).collect();
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for (t, (pics, size)) in list.iter().zip(small(b, &list, BIG, &moments)) {
        if pics.is_empty() {
            bad.push(t.key.clone());
        } else {
            good.push((t, pics, size));
        }
    }
    // Sheets are filled in order. The two moments of a clip stay together.
    let mut sets: Vec<Vec<usize>> = Vec::new();
    let mut room = 0;
    for (k, x) in good.iter().enumerate() {
        if x.1.len() > room {
            sets.push(Vec::new());
            room = PER_CHECK;
        }
        room -= x.1.len();
        sets.last_mut().unwrap().push(k);
    }
    let (topic, facts) = (line(&v["topic"], 120), line(&v["facts"], 600));
    let sheets: Vec<_> = sets
        .iter()
        .map(|set| {
            let text: Vec<String> = set.iter().map(|&k| format!("{} {}: {}", if good[k].0.is_clip() { "Clip" } else { "Picture" }, good[k].0.file, heard(good[k].0))).collect();
            let pics = set.iter().enumerate().flat_map(|(i, &k)| good[k].1.iter().map(move |p| (i + 1, p.clone()))).collect();
            (pics, ask_check(&topic, &facts, &text))
        })
        .collect();
    let (answers, mut error) = on_sheets(b, id, &format!("The AI is checking {} pictures", good.len()), (10.0, 70.0), (2, 3), &sheets, see);
    let (mut seen, mut to_read) = (Map::new(), Vec::new());
    for (n, answer) in answers {
        for a in answer["pictures"].as_array().into_iter().flatten() {
            let Some(&k) = (a["n"].as_u64().unwrap_or(0) as usize).checked_sub(1).and_then(|i| sets[n].get(i)) else { continue };
            let Some(said) = a["problems"].as_array() else { continue };
            let (t, pics, (w, h)) = &good[k];
            // Stills with names like shot-1-1 and shot-1-2 are sometimes taken for one clip.
            let mut found: Vec<Value> = said.iter().filter(|p| p["kind"] != "change" || pics.len() > 1).filter_map(|p| mistake(p["kind"].as_str().filter(|k| KINDS.contains(k)).unwrap_or("broken"), p)).take(4).collect();
            if w * h < 1024 * 576 {
                found.push(json!({"k": "small", "t": format!("Only {w} x {h} pixels, so it looks soft in the film."), "f": "Use a larger one, at least 1280 x 720."}));
            }
            // The app draws the words of an infographic itself.
            if a["writing"] == true && !t.key.starts_with(video::SUBS[4]) {
                to_read.push(k);
            }
            seen.insert(t.key.clone(), json!({"s": t.stamp, "l": looks(&pics[0]), "p": found, "m": a["main"] == true}));
        }
    }

    if !to_read.is_empty() {
        let again: Vec<Todo> = files(d, v, true).into_iter().filter(|t| to_read.iter().any(|&k| good[k].0.key == t.key)).collect();
        let first = |t: &Todo| t.asked["at"].as_array().into_iter().flatten().take(1).map(second).collect();
        let (large, sheets): (Vec<_>, Vec<_>) = again.iter().zip(small(b, &again, READ, &first)).filter_map(|(t, (p, _))| Some((t, (vec![(1, p.into_iter().next()?)], ask_read(&topic))))).unzip();
        let (answers, e) = if error.is_empty() { on_sheets(b, id, "The AI is reading the writing in the pictures", (70.0, 90.0), (1, 3), &sheets, see) } else { (Vec::new(), error.clone()) };
        error = e;
        let mut read: Map<String, Value> = answers.into_iter().filter(|(_, a)| a["problems"].is_array()).map(|(n, a)| (large[n].key.clone(), a)).collect();
        for t in &again {
            // Without an answer the picture counts as not checked, so the next check does it again.
            let Some(a) = read.remove(&t.key) else {
                seen.remove(&t.key);
                continue;
            };
            let found = seen[&t.key]["p"].as_array_mut().unwrap();
            found.extend(a["problems"].as_array().into_iter().flatten().filter_map(|p| mistake("text", p)).take(2));
        }
    }

    let mut odd = Value::Null;
    if error.is_empty() && (v["compare"] == true || seen.values().any(|x| x["m"] == true)) {
        let mut all = files(d, v, false);
        all.retain(|t| seen.get(&t.key).map_or(t.asked["main"] == true, |x| x["m"] == true));
        all.truncate(PER_COMPARE);
        let middle = |t: &Todo| t.asked["at"].as_array().into_iter().flatten().take(1).map(second).collect();
        let shown: Vec<_> = all.iter().zip(small(b, &all, SIDE, &middle)).filter_map(|(t, (p, _))| Some((t, p.into_iter().next()?))).collect();
        let mut fits: Map<String, Value> = shown.iter().map(|x| (x.0.key.clone(), Value::Null)).collect();
        // Two pictures have no majority.
        if shown.len() > 2 {
            let pics = shown.iter().enumerate().map(|(i, x)| (i + 1, x.1.clone())).collect();
            let text: Vec<String> = shown.iter().map(|x| heard(x.0)).collect();
            let (answers, e) = on_sheets(b, id, "The AI is comparing how the animal looks from shot to shot", (90.0, 95.0), (4, 3), &[(pics, ask_compare(&topic, &text))], see);
            error = e;
            let different: Vec<&Value> = answers.iter().flat_map(|a| a.1["different"].as_array().into_iter().flatten()).collect();
            let named: Vec<(usize, &Value)> = different.into_iter().filter_map(|p| Some(((p["n"].as_u64()? as usize).checked_sub(1).filter(|&i| i < shown.len())?, p))).collect();
            let rest: Vec<usize> = (0..shown.len()).filter(|i| !named.iter().any(|n| n.0 == *i)).collect();
            // When it names half of them, there is no common look to fit with. Tails are easily misread at this size, so each claim is
            // looked at again, larger and beside three of the others.
            if error.is_empty() && !named.is_empty() && named.len() < rest.len() {
                let pick: Vec<Todo> = files(d, v, false);
                let get = |i: usize| pick.iter().find(|t| t.key == shown[i].0.key).and_then(|t| small(b, std::slice::from_ref(t), BIG, &middle).pop()?.0.into_iter().next());
                let beside: Vec<Pic> = [0, rest.len() / 2, rest.len() - 1].iter().filter_map(|&i| get(rest[i])).collect();
                let (who, sheets): (Vec<usize>, Vec<_>) = named
                    .iter()
                    .take(4)
                    .filter_map(|(i, p)| {
                        let pics = std::iter::once(get(*i)?).chain(beside.iter().cloned()).enumerate().map(|(n, p)| (n + 1, p)).collect();
                        Some((*i, (pics, ask_sure(&topic, &line(&p["what"], 160)))))
                    })
                    .unzip();
                let (answers, e) = on_sheets(b, id, "The AI is looking again at a picture that seems different", (95.0, 99.0), (2, 3), &sheets, see);
                error = e;
                for (n, a) in answers.iter().filter(|x| x.1["true"] == true) {
                    fits.insert(shown[who[*n]].0.key.clone(), mistake("look", a).unwrap_or(Value::Null));
                }
            }
        }
        if error.is_empty() {
            odd = Value::Object(fits);
        }
    }
    let left = good.len() - seen.len();
    Ok(json!({"seen": seen, "bad": bad, "odd": odd, "left": left, "error": error}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upright_video_follows_the_animal() {
        // A striped picture that slides fast, a hard cut after 2 seconds, then a dissolve of 14 pictures around second 4.
        let pic = |shift: usize, y: usize| (0..64 * 36).map(|i| (y + if (i % 64 + shift) / 8 % 2 == 0 { 60 } else { 0 }) as u8).collect::<Vec<u8>>();
        let mut pics: Vec<_> = (0..60).map(|i| pic(i * 2, 20)).collect();
        pics.extend(vec![pic(0, 100); 53]);
        pics.extend((0..14).map(|i| pic(0, 100 + (i + 1) * 5)));
        pics.extend(vec![pic(0, 175); 60]);
        let s = shots(&pics, 30.0);
        assert_eq!(s.len(), 3, "{s:?}");
        assert!(s[0] == (0.0, 2.0) && (s[2].0 - 4.0).abs() < 0.15 && (s[2].1 - 187.0 / 30.0).abs() < 0.01, "{s:?}");
        let shot = |all: &[Value]| path(&all.iter().enumerate().map(|(i, p)| (i as f64 * 2.0, spot(p))).collect::<Vec<_>>()).iter().map(|x| (x.0, (x.1 * 1000.0).round())).collect::<Vec<_>>();
        // The head is in the strip, which leans a little towards the body.
        assert_eq!(shot(&[json!({"head": [4.0, 5.0], "body": [4.0, 9.0]})]), [(0.0, 480.0)]);
        assert_eq!(shot(&[json!({"head": [1.0, 5.0], "body": [1.0, 9.0]})]), [(0.0, 300.0)]);
        assert_eq!(shot(&[json!({"head": null, "body": [6.0, 8.0]})]), [(0.0, 700.0)]);
        assert!(shot(&[json!({"head": null, "body": null}), json!({"head": [5.0, 2.0], "body": "left"})]).is_empty());
        // One place that suits all moments, and one move when the animal walks away.
        assert_eq!(shot(&[json!({"head": [4.0, 5.0]}), json!({"head": [4.6, 5.6]})]), [(0.0, 480.0), (2.0, 480.0)]);
        assert_eq!(shot(&[json!({"head": [2.0, 3.0]}), json!({"head": [2.2, 3.2]}), json!({"head": [7.0, 8.0]})]), [(0.0, 260.0), (2.0, 260.0), (4.0, 750.0)]);
        // A close-up keeps the strip still, unless the animal really crosses the picture.
        assert_eq!(shot(&[json!({"head": [3.0, 7.0]}), json!({"head": [1.6, 5.6]}), json!({"head": [2.8, 7.0]})]), [(0.0, 490.0)]);
        assert_eq!(shot(&[json!({"head": [0.5, 3.5]}), json!({"head": [6.0, 9.0]})]), [(0.0, 200.0), (2.0, 750.0)]);
        // The opening is looked at from its start to its end, about every second.
        assert_eq!(moments((0.0, 6.0), 2.0, false), [1.0, 3.0, 5.0]);
        let opening = moments((0.0, 6.0), 2.0, true);
        assert!(opening.len() == 6 && opening[0] == 0.1 && (opening[5] - 5.85).abs() < 0.001, "{opening:?}");
        assert!(moments((0.0, 0.5), 2.0, true) == [0.25] && moments((0.0, 40.0), 2.0, true).len() == 20);
        let odd = |all: &[Value]| doubtful(&all.iter().map(spot).collect::<Vec<_>>());
        assert!(odd(&[json!({"head": [3.4, 5.4]}), json!({"head": [5.0, 7.0]})]) && odd(&[json!({"head": [3.0, 4.0], "eye": 5.0})]) && odd(&[json!({"head": [3.0, 4.0]}), json!({})]));
        assert!(!odd(&[json!({"head": [3.0, 7.0]}), json!({"head": [1.6, 5.6]})]));
        assert!(!odd(&[json!({"head": [3.0, 4.0], "eye": 3.5}), json!({"head": [3.5, 4.8]})]) && !odd(&[json!({"body": [1, 9]})]));
    }

    fn plain(size: (usize, usize), y: u8) -> Pic {
        Pic { w: size.0, h: size.1, y: vec![y; size.0 * size.1], u: vec![128; size.0 * size.1 / 4], v: vec![128; size.0 * size.1 / 4], a: Vec::new() }
    }

    #[test]
    fn a_sheet_numbers_its_pictures() {
        let twelve: Vec<_> = (1..=12).map(|n| (n, plain(CELL, 200))).collect();
        let s = sheet(&twelve, COLS);
        assert_eq!((s.w, s.h, s.y.len()), (1440, 4 * 304, 1440 * 4 * 304));
        let at = |x: usize, y: usize| s.y[y * s.w + x];
        // The last picture sits in the last cell, under the number 12.
        assert_eq!((at(1439, 1215), at(960, 3 * 304 + STRIP), at(960, 3 * 304 + STRIP - 1)), (200, 200, 24));
        assert_eq!((at(968 + 7, 3 * 304 + 7), at(968 + 2, 3 * 304 + 7), at(968 + 22, 3 * 304 + 7)), (235, 24, 235));
        let s = sheet(&[(1, plain(BIG, 90)), (1, plain(BIG, 90)), (2, plain(BIG, 90))], 2);
        assert_eq!((s.w, s.h), (1600, 2 * (450 + STRIP)));
    }

    #[test]
    fn the_brightness_grid_ignores_a_darker_copy() {
        let mut a = plain(BIG, 40);
        for y in 0..250 {
            a.y[y * 800..y * 800 + 400].fill(200);
        }
        let mut dark = a.clone();
        dark.y.iter_mut().for_each(|v| *v = *v / 2 + 10);
        assert_eq!(looks(&a), looks(&dark));
        assert_eq!((looks(&a).len(), &looks(&a)[..16], looks(&a).ends_with("aaaaaaaa")), (144, "ppppppppaaaaaaaa", true));
        assert_eq!(looks(&plain(BIG, 90)), "a".repeat(144));
    }
}
