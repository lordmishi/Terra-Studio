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
/// A check needs to see paws and letters, so its sheets hold four larger pictures, two in a row.
const BIG: (usize, usize) = (640, 360);
const PER_CHECK: usize = 4;
/// The grid of brightness that tells whether two pictures look the same.
const LOOK: (usize, usize) = (16, 9);

/// Digits as 3 x 5 dots, one row to three bits.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 1, 1, 1], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
];

fn number(sheet: &mut Pic, n: usize, x: usize, y: usize) {
    const DOT: usize = 5;
    for (i, c) in n.to_string().bytes().enumerate() {
        for (row, bits) in DIGITS[(c - b'0') as usize].iter().enumerate() {
            for col in (0..3).filter(|col| bits & (4 >> col) != 0) {
                for py in 0..DOT {
                    let at = (y + row * DOT + py) * sheet.w + x + (i * 4 + col) * DOT;
                    sheet.y[at..at + DOT].fill(235);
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
        number(&mut s, *n, x + 8, y + 5);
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

type See<'a> = &'a (dyn Fn(&Path, &str, &str) -> Result<Value, String> + Sync);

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

/// The files of `v.files` that are new or changed since `v.have`.
fn todo(d: &Path, v: &Value) -> Vec<Todo> {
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
        if v["have"][&key].as_str() != Some(&stamp) {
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

/// Shows the AI each sheet with its question, three at a time. Gives back the answers it got, and why it stopped if it did.
fn on_sheets(b: &Path, id: u64, what: &str, cols: usize, sheets: &[(Vec<(usize, Pic)>, String)], see: See) -> (Vec<(usize, Value)>, String) {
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
    say(id, what.into(), 15.0);
    std::thread::scope(|s| {
        for _ in 0..3 {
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
                say(id, what.into(), 15.0 + 85.0 * n as f64 / sheets.len() as f64);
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

/// Describes the pictures of `v.files` that are new or changed since `v.have`. Pictures that no program here can read come back in `bad`.
pub fn look(b: &Path, id: u64, d: &Path, v: &Value, see: See) -> Result<Value, String> {
    let list = todo(d, v);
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
    let (answers, error) = on_sheets(b, id, &format!("The AI is looking at {} pictures", good.len()), COLS, &sheets, see);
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
        {facts}Report only mistakes that a viewer would notice and that you can point at:\n\
        - animal: the main animal is clearly another one than the words need, for example a modern lion or hyena in place of the extinct animal, or an animal from a much later or earlier time.\n\
        - body: too many or missing legs, heads, eyes or tails, bodies that melt together, a face that is broken.\n\
        - place: modern things, people or buildings that the words do not ask for.\n\
        - text: misspelled or meaningless words, a watermark or a logo.\n\
        - change: in a clip, the animal turns into another one or its body changes shape between the two moments.\n\
        - broken: the picture is blank, very blurred or cut off.\n\
        These are not mistakes: a skeleton, skull, map, chart or museum scene; another animal that the words name; a wide view with no animal; a style you do not like. Nobody knows the exact fur or colors of extinct animals. The pictures are small, so when you are not sure, do not report it.\n\
        The files, with the words the viewer hears while seeing them:\n{list}\n\
        Return ONLY valid JSON: {{\"pictures\":[{{\"n\":1,\"problems\":[{{\"kind\":\"body\",\"what\":\"The front left leg is missing.\",\"fix\":\"Show all four legs.\"}}]}}]}} with all {n} files. A file without mistakes has \"problems\":[]. Write \"what\" and \"fix\" in plain English, each in at most 16 words.",
        n = set.len(),
        facts = if facts.is_empty() { String::new() } else { format!("What is known about the main animal's looks: {facts}\n") },
        list = set.iter().enumerate().map(|(i, f)| format!("{}. {f}", i + 1)).collect::<Vec<_>>().join("\n"),
    )
}

const KINDS: [&str; 6] = ["animal", "body", "place", "text", "change", "broken"];

/// Checks the pictures of `v.files` that are new or changed since `v.have`. Each file sends `says`, the words it is seen with, and `at`, two moments of a clip.
pub fn check(b: &Path, id: u64, d: &Path, v: &Value, see: See) -> Result<Value, String> {
    let list = todo(d, v);
    if list.is_empty() {
        return Ok(json!({"seen": {}, "bad": [], "left": 0, "error": ""}));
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
            let text: Vec<String> = set
                .iter()
                .map(|&k| {
                    let (t, says) = (good[k].0, line(&good[k].0.asked["says"], 400));
                    format!("{} {}: {}", if t.is_clip() { "Clip" } else { "Picture" }, t.file, if says.is_empty() { "not in the film yet".into() } else { format!("\"{says}\"") })
                })
                .collect();
            let pics = set.iter().enumerate().flat_map(|(i, &k)| good[k].1.iter().map(move |p| (i + 1, p.clone()))).collect();
            (pics, ask_check(&topic, &facts, &text))
        })
        .collect();
    let (answers, error) = on_sheets(b, id, &format!("The AI is checking {} pictures", good.len()), 2, &sheets, see);
    let mut seen = Map::new();
    for (n, answer) in answers {
        for a in answer["pictures"].as_array().into_iter().flatten() {
            let Some(&k) = (a["n"].as_u64().unwrap_or(0) as usize).checked_sub(1).and_then(|i| sets[n].get(i)) else { continue };
            let Some(said) = a["problems"].as_array() else { continue };
            let (t, pics, (w, h)) = &good[k];
            let mut found: Vec<Value> = said
                .iter()
                .map(|p| (p["kind"].as_str().filter(|k| KINDS.contains(k)).unwrap_or("broken"), line(&p["what"], 160), line(&p["fix"], 160)))
                .filter(|p| !p.1.is_empty())
                .take(4)
                .map(|(k, t, f)| json!({"k": k, "t": t, "f": f}))
                .collect();
            if w * h < 1024 * 576 {
                found.push(json!({"k": "small", "t": format!("Only {w} x {h} pixels, so it looks soft in the film."), "f": "Use a larger one, at least 1280 x 720."}));
            }
            seen.insert(t.key.clone(), json!({"s": t.stamp, "l": looks(&pics[0]), "p": found}));
        }
    }
    let left = good.len() - seen.len();
    Ok(json!({"seen": seen, "bad": bad, "left": left, "error": error}))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!((s.w, s.h), (1280, 2 * (360 + STRIP)));
    }

    #[test]
    fn the_brightness_grid_ignores_a_darker_copy() {
        let mut a = plain(BIG, 40);
        for y in 0..180 {
            a.y[y * 640..y * 640 + 320].fill(200);
        }
        let mut dark = a.clone();
        dark.y.iter_mut().for_each(|v| *v = *v / 2 + 10);
        assert_eq!(looks(&a), looks(&dark));
        assert_eq!((looks(&a).len(), &looks(&a)[..16], looks(&a).ends_with("aaaaaaaa")), (144, "ppppppppaaaaaaaa", true));
        assert_eq!(looks(&plain(BIG, 90)), "a".repeat(144));
    }
}
