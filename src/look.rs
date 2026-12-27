//! Looks at a video's pictures, so Finish film can put each one on the sentence it fits.
//!
//! The pictures go to the AI as numbered sheets, twelve at a time, which costs a twelfth of sending them one by one.
use crate::clip::{ext_of, ff, say, VIDEO_EXT};
use crate::film::{avi_head, fill, info, lay, put, Frames, Pic};
use crate::video;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// One picture on a sheet, with a strip above it for its number.
const CELL: (usize, usize) = (480, 270);
const STRIP: usize = 34;
const COLS: usize = 3;
const PER_SHEET: usize = 12;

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

fn sheet(pics: &[Pic]) -> Pic {
    let mut s = Pic::dark(CELL.0 * COLS, (CELL.1 + STRIP) * pics.len().div_ceil(COLS));
    for (i, p) in pics.iter().enumerate() {
        let (x, y) = (i % COLS * CELL.0, i / COLS * (CELL.1 + STRIP));
        number(&mut s, i + 1, x + 8, y + 5);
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

/// Describes the pictures of `v.files` that are new or changed since `v.have`. Pictures that no program here can read come back in `bad`.
pub fn look(b: &Path, id: u64, d: &Path, v: &Value, see: &(dyn Fn(&Path, &str, &str) -> Result<Value, String> + Sync)) -> Result<Value, String> {
    let mut todo: Vec<(String, String, String, PathBuf, f64)> = Vec::new();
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
            todo.push((key, stamp, file.to_string(), path, x["at"].as_f64().filter(|a| (0.0..3600.0).contains(a)).unwrap_or(0.0)));
        }
    }
    if todo.is_empty() {
        return Ok(json!({"seen": {}, "bad": [], "error": ""}));
    }
    say(id, format!("Reading {} pictures", todo.len()), 3.0);
    let small: Vec<Mutex<Option<Pic>>> = todo.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| while let Some((_, _, file, path, at)) = todo.get(next.fetch_add(1, Ordering::SeqCst)) {
                let k = todo.iter().position(|t| t.3 == *path).unwrap_or(0);
                let clip = VIDEO_EXT.contains(&ext_of(file).as_str());
                let one = |at: f64, m: &str| Frames::open(b, path, at, &fill(CELL.0, CELL.1, m), CELL, false, true)?.next();
                *small[k].lock().unwrap() = info(b, path).and_then(|i| one(if clip { *at } else { 0.0 }, i.matrix).or_else(|| one(0.0, i.matrix)));
            });
        }
    });
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for (t, p) in todo.iter().zip(small) {
        match p.into_inner().unwrap() {
            Some(p) => good.push((t, p)),
            None => bad.push(t.0.clone()),
        }
    }
    let home = b.join("work").join("look");
    let _ = fs::remove_dir_all(&home);
    let topic: String = v["topic"].as_str().unwrap_or("").chars().take(120).collect();
    let sheets: Vec<_> = good.chunks(PER_SHEET).collect();
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let (seen, error) = (Mutex::new(Map::new()), Mutex::new(String::new()));
    let one = |n: usize| -> Result<(), String> {
        let set = sheets[n];
        // Each sheet has a folder of its own: the AI may read that folder and nothing else.
        let dir = home.join(n.to_string());
        fs::create_dir_all(&dir).map_err(|e| video::why(&e))?;
        let pics: Vec<Pic> = set.iter().map(|x| x.1.clone()).collect();
        let jpg = jpeg(b, &sheet(&pics)).ok_or("The pictures could not be put on a sheet.")?;
        fs::write(dir.join("sheet.jpg"), jpg).map_err(|e| video::why(&e))?;
        let names: Vec<String> = set.iter().map(|x| x.0 .2.clone()).collect();
        let answer = see(&dir, "sheet.jpg", &ask(&topic, &names))?;
        let mut all = seen.lock().unwrap();
        for p in answer["pictures"].as_array().into_iter().flatten() {
            let n = p["n"].as_u64().unwrap_or(0) as usize;
            let text: String = p["shows"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(260).collect();
            if let Some((t, _)) = n.checked_sub(1).and_then(|n| set.get(n)).filter(|_| !text.is_empty()) {
                all.insert(t.0.clone(), json!({"s": t.1, "t": text}));
            }
        }
        Ok(())
    };
    say(id, format!("The AI is looking at {} pictures", good.len()), 15.0);
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| loop {
                let n = next.fetch_add(1, Ordering::SeqCst);
                if n >= sheets.len() || !error.lock().unwrap().is_empty() {
                    return;
                }
                if let Err(e) = one(n) {
                    *error.lock().unwrap() = e;
                }
                let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                say(id, format!("The AI is looking at {} pictures", good.len()), 15.0 + 85.0 * n as f64 / sheets.len() as f64);
            });
        }
    });
    let _ = fs::remove_dir_all(&home);
    Ok(json!({"seen": seen.into_inner().unwrap(), "bad": bad, "error": error.into_inner().unwrap()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_numbers_its_pictures() {
        let white = Pic { w: CELL.0, h: CELL.1, y: vec![200; CELL.0 * CELL.1], u: vec![128; CELL.0 * CELL.1 / 4], v: vec![128; CELL.0 * CELL.1 / 4], a: Vec::new() };
        let s = sheet(&vec![white; 12]);
        assert_eq!((s.w, s.h, s.y.len()), (1440, 4 * 304, 1440 * 4 * 304));
        let at = |x: usize, y: usize| s.y[y * s.w + x];
        // The last picture sits in the last cell, under the number 12.
        assert_eq!((at(1439, 1215), at(960, 3 * 304 + STRIP), at(960, 3 * 304 + STRIP - 1)), (200, 200, 24));
        assert_eq!((at(968 + 7, 3 * 304 + 7), at(968 + 2, 3 * 304 + 7), at(968 + 22, 3 * 304 + 7)), (235, 24, 235));
    }
}
