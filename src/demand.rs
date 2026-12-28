//! What the title check knows about a subject before the script is written: how many people read its Wikipedia article,
//! beside the subjects of the channel's own best videos, and what YouTube shows for its name.
//! Both are open to everyone, so no key and no sign-in goes along.
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

const WIKI: &str = "https://en.wikipedia.org/w/rest.php/v1/search/title";
const VIEWS: &str = "https://wikimedia.org/api/rest_v1/metrics/pageviews/per-article/en.wikipedia/all-access/user";

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(15))
        .user_agent(concat!("TerraStudio/", env!("CARGO_PKG_VERSION"), " (desktop app)"))
        .build()
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Year and month of a moment in seconds since 1970, in UTC.
fn month_of(secs: u64) -> (u64, u64) {
    // Days to a date, counting years from March so the leap day comes last.
    let z = secs / 86_400 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mp = (5 * (doe - (365 * yoe + yoe / 4 - yoe / 100)) + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + u64::from(m <= 2), m)
}

/// The four whole months before this one, as the first and last day that the page view service wants.
/// The last day has to be inside the last month: any day of this month would add this month as if it were whole.
fn months(secs: u64) -> (String, String) {
    let (y, m) = month_of(secs);
    let n = y * 12 + m - 1;
    let at = |n: u64, day: u64| format!("{}{:02}{day:02}00", n / 12, n % 12 + 1);
    let (y, m) = ((n - 1) / 12, (n - 1) % 12 + 1);
    let days = match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (at(n - 4, 1), at(n - 1, days))
}

/// The article that a name leads to. A page that only lists meanings of the name says nothing about the subject.
fn article(found: &Value) -> Option<(&str, &str, &str)> {
    found["pages"].as_array()?.iter().find_map(|p| {
        let about = p["description"].as_str().unwrap_or("");
        let list = about.to_lowercase().contains("referred to by the same term") || about.to_lowercase().contains("disambiguation");
        (!list).then_some((p["key"].as_str()?, p["title"].as_str()?, about))
    })
}

/// The average of the last three months that have a number.
fn readers(found: &Value) -> Option<u64> {
    let all: Vec<u64> = found["items"].as_array()?.iter().filter_map(|x| x["views"].as_u64()).collect();
    let last = &all[all.len().saturating_sub(3)..];
    (!last.is_empty()).then(|| last.iter().sum::<u64>() / last.len() as u64)
}

fn get(a: &ureq::Agent, url: &str) -> Result<Value, String> {
    match a.get(url).call() {
        Ok(r) => r.into_json().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(404, _)) => Ok(Value::Null),
        Err(ureq::Error::Status(429, _)) => Err("Wikipedia asks to wait a while. Try again in an hour.".into()),
        Err(ureq::Error::Status(code, _)) => Err(format!("Wikipedia answered with code {code}.")),
        Err(_) => Err("Wikipedia could not be reached.".into()),
    }
}

/// One line per name: the article it leads to and its readers a month. Asks one thing at a time, as Wikipedia wants.
fn interest(names: &[String], secs: u64) -> (Vec<Value>, String) {
    let (a, (from, to)) = (agent(), months(secs));
    let mut out = Vec::new();
    for name in names {
        let one = || -> Result<Value, String> {
            let found = get(&a, &format!("{WIKI}?q={}&limit=3", encode(name)))?;
            let Some((key, title, about)) = article(&found) else { return Ok(json!({"name": name})) };
            let n = readers(&get(&a, &format!("{VIEWS}/{}/monthly/{from}/{to}", encode(key)))?);
            Ok(json!({"name": name, "title": title, "about": about, "month": n}))
        };
        match one() {
            Ok(x) => out.push(x),
            Err(e) => return (out, e),
        }
    }
    (out, String::new())
}

/// The videos in a yt-dlp search answer: id, title, channel, views and seconds.
fn videos(v: &Value) -> Vec<Value> {
    let entries = v["entries"].as_array().map_or(&[][..], |a| a);
    entries
        .iter()
        .filter_map(|e| {
            let id = crate::clip::parse_yt_id(e["id"].as_str()?)?;
            let views = e["view_count"].as_f64()?;
            Some(json!({"id": id, "t": e["title"].as_str()?, "ch": e["channel"].as_str().or(e["uploader"].as_str()).unwrap_or(""), "v": views as u64, "s": e["duration"].as_f64().unwrap_or(0.0) as u64}))
        })
        .collect()
}

/// The titles as their makers wrote them. The search translates them into the language of the PC's country.
fn own_titles(found: &mut [Value]) {
    let (a, share) = (agent(), found.len().div_ceil(4).max(1));
    std::thread::scope(|s| {
        for part in found.chunks_mut(share) {
            let a = &a;
            s.spawn(move || {
                for v in part {
                    let url = format!("https://www.youtube.com/oembed?format=json&url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3D{}", v["id"].as_str().unwrap_or(""));
                    match a.get(&url).call() {
                        Ok(r) => {
                            if let Some(t) = r.into_json::<Value>().ok().as_ref().and_then(|j| j["title"].as_str()).filter(|t| !t.trim().is_empty()) {
                                v["t"] = json!(t);
                            }
                        }
                        // This one may not be shown elsewhere, so it keeps the title from the search.
                        Err(ureq::Error::Status(..)) => {}
                        Err(_) => return,
                    }
                }
            });
        }
    });
}

fn on_youtube(name: &str) -> Result<Vec<Value>, String> {
    let out = crate::clip::ytdlp()?
        .args(["--flat-playlist", "--no-warnings", "--socket-timeout", "15", "--retries", "1", "-J"])
        .arg(format!("ytsearch15:{name}"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run yt-dlp: {e}"))?;
    let mut found = videos(&serde_json::from_slice(&out.stdout).unwrap_or(Value::Null));
    if !found.is_empty() {
        own_titles(&mut found);
        return Ok(found);
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let why: String = err.lines().rev().find(|l| l.contains("ERROR")).unwrap_or("it found no videos").chars().take(160).collect();
    Err(format!("YouTube search did not work: {why}"))
}

/// `v.name` is the subject of the next video, and `v.mine` holds the subjects of the channel's best videos to compare it with.
pub fn look(v: &Value, secs: u64) -> Result<Value, String> {
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().to_string();
    let name = clean(v["name"].as_str().unwrap_or(""));
    if name.chars().count() < 3 {
        return Err("Type the name people would search for first.".into());
    }
    let mut names = vec![name.clone()];
    for m in v["mine"].as_array().into_iter().flatten().filter_map(|m| m.as_str()).map(clean) {
        if m.chars().count() >= 3 && names.len() < 6 && !names.iter().any(|n| n.eq_ignore_ascii_case(&m)) {
            names.push(m);
        }
    }
    let ((readers, late), found) = std::thread::scope(|s| {
        let w = s.spawn(|| interest(&names, secs));
        let y = on_youtube(&name);
        (w.join().unwrap_or_else(|_| (Vec::new(), "Wikipedia could not be read.".into())), y)
    });
    let mut notes: Vec<String> = Some(late).filter(|e| !e.is_empty()).into_iter().collect();
    let videos = found.unwrap_or_else(|e| {
        notes.push(e);
        Vec::new()
    });
    Ok(json!({"name": name, "readers": readers, "videos": videos, "notes": notes}))
}

/// The thumbnail of a published video as YouTube shows it, kept for a week because it can be changed there.
pub fn thumb(app: &Path, id: &str) -> Option<Vec<u8>> {
    let id = crate::clip::parse_yt_id(id)?;
    let file = app.join("yt-thumbs").join(format!("{id}.jpg"));
    let age = fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if age.is_some_and(|a| a < Duration::from_secs(7 * 86_400)) {
        return fs::read(&file).ok();
    }
    let mut b = Vec::new();
    let got = agent().get(&format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")).call().ok().and_then(|r| r.into_reader().take(1 << 20).read_to_end(&mut b).ok());
    if got.is_none() || !b.starts_with(&[0xFF, 0xD8]) {
        // An older copy is better than none.
        return fs::read(&file).ok();
    }
    let _ = fs::create_dir_all(app.join("yt-thumbs"));
    let _ = fs::write(&file, &b);
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_end_before_this_one() {
        // 28 December 2026, 1 January 2027 and 29 February 2028.
        assert_eq!(months(1_798_416_000), ("2026080100".into(), "2026113000".into()));
        assert_eq!(months(1_798_761_600), ("2026090100".into(), "2026123100".into()));
        assert_eq!(month_of(1_835_395_200), (2028, 2));
        // 1 March 2028 comes after a leap day.
        assert_eq!(months(1_835_481_600), ("2027110100".into(), "2028022900".into()));
    }

    #[test]
    fn a_name_leads_to_an_article_with_readers() {
        let found = json!({"pages": [
            {"key": "Terror", "title": "Terror", "description": "Topics referred to by the same term"},
            {"key": "Phorusrhacidae", "title": "Phorusrhacidae", "description": "Extinct family of birds"}]});
        assert_eq!(article(&found).unwrap().0, "Phorusrhacidae");
        assert!(article(&json!({"pages": []})).is_none() && article(&Value::Null).is_none());
        let views = json!({"items": [{"views": 900}, {"views": 10}, {"views": 20}, {"views": 30}]});
        assert_eq!((readers(&views), readers(&json!({"items": []})), readers(&Value::Null)), (Some(20), None, None));
        assert_eq!(encode("Bear dog/é"), "Bear%20dog%2F%C3%A9");
    }

    #[test]
    fn a_search_answer_keeps_only_real_videos() {
        let v = json!({"entries": [
            {"id": "dQw4w9WgXcQ", "title": "Arctodus", "channel": "A", "view_count": 1200, "duration": 700.0},
            {"id": "UCabc", "title": "A channel", "view_count": 5},
            {"id": "aaaaaaaaaaa", "title": "A live stream", "view_count": null}, null]});
        let found = videos(&v);
        assert_eq!(found, [json!({"id": "dQw4w9WgXcQ", "t": "Arctodus", "ch": "A", "v": 1200, "s": 700})]);
        assert!(videos(&Value::Null).is_empty());
        assert!(look(&json!({"name": " a "}), 0).is_err());
    }
}
