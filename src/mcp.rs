// Terra Studio for Claude: a small MCP server that Claude Desktop starts over stdio.
// It reads the app's own files in %APPDATA%\TerraStudio and adds work through an inbox the app picks up.
// Infographics are drawn by the running app, reached on this PC only (127.0.0.1). No keys, nothing is deleted.
#![cfg_attr(windows, windows_subsystem = "windows")]

use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const RULES: &str = include_str!("../assets/terra-skill.md");
const GRAPHIC_RULES: &str = include_str!("../assets/graphic-rules.md");
/// The ports the app listens on, as in main.rs.
const PORTS: [u16; 4] = [47815, 47816, 47817, 47818];
/// How long one call waits for a render. Clients give up on a tool after about a minute.
const WAIT: Duration = Duration::from_secs(45);
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn app_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("TerraStudio")
}

fn load(p: &Path) -> Value {
    fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{FEFF}')).ok())
        .unwrap_or(Value::Null)
}

fn long_videos(data: &Value) -> Vec<Value> {
    data["videos"].as_array().cloned().unwrap_or_default().into_iter().filter(|v| v["dur"].as_f64().unwrap_or(0.0) >= 120.0).collect()
}

fn video_row(v: &Value) -> Value {
    let views = v["v"].as_f64().unwrap_or(0.0);
    let hours = v["h"].as_f64().unwrap_or(0.0);
    let dur = v["dur"].as_f64().unwrap_or(0.0);
    let avg_min = if views > 0.0 { hours * 60.0 / views } else { 0.0 };
    let watched = if dur > 0.0 { (avg_min * 60.0 / dur * 1000.0).round() / 10.0 } else { 0.0 };
    json!({
        "title": v["t"].as_str().unwrap_or("").trim(),
        "published": v["d"],
        "minutes": (dur / 6.0).round() / 10.0,
        "views": views,
        // A Studio export covers the video's whole life; YouTube's daily reports only the last 30 to 60 days.
        "ctr_percent": if v["ctr"].is_null() { &v["rctr"] } else { &v["ctr"] },
        "impressions": if v["imp"].is_null() { &v["rimp"] } else { &v["imp"] },
        "still_watching_at_30s_percent": v["ret30"],
        "still_watching_halfway_percent": v["ret50"],
        "avg_view_minutes": (avg_min * 10.0).round() / 10.0,
        "watched_percent": watched,
        "subs_gained": v["s"],
    })
}

fn sum_days(daily: &[Value], from: usize, to: usize) -> f64 {
    daily.iter().rev().skip(from).take(to - from).map(|d| d[1].as_f64().unwrap_or(0.0)).sum()
}

fn overview(dir: &Path) -> Value {
    let data = load(&dir.join("data.json"));
    if data.is_null() {
        return json!({"error": "No channel data yet. Open Terra Studio and press Update Studio data."});
    }
    let daily = data["daily"].as_array().cloned().unwrap_or_default();
    let (a, b) = (sum_days(&daily, 0, 30), sum_days(&daily, 30, 60));
    let mut lf = long_videos(&data);
    lf.sort_by(|x, y| y["v"].as_f64().unwrap_or(0.0).total_cmp(&x["v"].as_f64().unwrap_or(0.0)));
    let top: Vec<Value> = lf.iter().take(10).map(video_row).collect();
    let mut recent = lf.clone();
    recent.sort_by(|x, y| y["d"].as_str().unwrap_or("").cmp(x["d"].as_str().unwrap_or("")));
    let newest: Vec<Value> = recent.iter().take(8).map(video_row).collect();
    json!({
        "channel": "Terra Studio Channel",
        "data_range": data["range"],
        "currency": data["currency"],
        "totals": data["totals"],
        "views_last_30_days": a,
        "views_previous_30_days": b,
        "long_videos": lf.len(),
        "top_10_by_views": top,
        "newest_8": newest,
        "where_views_come_from": data["sources"],
        "note": "CTR and impressions come from the YouTube Studio export, or for newer videos from YouTube's daily reports (last 30 to 60 days). Still-watching numbers are kept for the newest and the most watched videos. where_views_come_from holds [source, views, minutes watched] for the last 90 days and for everything before."
    })
}

fn videos(dir: &Path) -> Value {
    let data = load(&dir.join("data.json"));
    let mut lf = long_videos(&data);
    lf.sort_by(|x, y| y["d"].as_str().unwrap_or("").cmp(x["d"].as_str().unwrap_or("")));
    json!({"videos": lf.iter().map(video_row).collect::<Vec<_>>()})
}

const STATUS: [(&str, &str); 6] = [("ide", "idea"), ("naskah", "script"), ("rekam", "voice over"), ("edit", "editing"), ("siap", "ready"), ("tayang", "published")];

fn calendar(dir: &Path) -> Value {
    let last = load(&dir.join("last.json"));
    let list: Vec<Value> = last["plans"]["data"].as_array().cloned().unwrap_or_default().iter().map(|p| {
        let s = p["status"].as_str().unwrap_or("");
        json!({"video_id": p["id"], "date": p["date"], "title": p["title"], "type": p["type"], "status": STATUS.iter().find(|x| x.0 == s).map(|x| x.1).unwrap_or(s)})
    }).collect();
    json!({"calendar": list})
}

fn ideas(dir: &Path) -> Value {
    let last = load(&dir.join("last.json"));
    let saved: Vec<Value> = last["ideas"]["data"]["ideas"].as_array().cloned().unwrap_or_default().iter()
        .map(|x| json!({"title": x["title"], "subject": x["subject"], "hook": x["hook"]})).collect();
    let inbox = load(&dir.join("claude-inbox.json"));
    json!({"saved_ideas": saved, "saved_at_ms": last["ideas"]["at"], "waiting_from_claude": inbox["ideas"].as_array().cloned().unwrap_or_default()})
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn check_animal(dir: &Path, name: &str) -> Value {
    let n = norm(name);
    if n.len() < 3 {
        return json!({"error": "Give an animal name of at least 3 letters."});
    }
    let data = load(&dir.join("data.json"));
    let last = load(&dir.join("last.json"));
    let map = &last["_animals"]["data"];
    let hit = |title: &str| {
        let t = title.trim();
        if norm(t).contains(&n) {
            return true;
        }
        let a = &map[t];
        let mut names: Vec<String> = a["n"].as_array().cloned().unwrap_or_default().iter().filter_map(|x| x.as_str().map(norm)).collect();
        if let Some(g) = a["g"].as_str() { names.push(norm(g)); }
        names.iter().any(|x| !x.is_empty() && (x == &n || x.contains(&n) || n.contains(x.as_str())))
    };
    let made: Vec<Value> = long_videos(&data).iter().filter(|v| hit(v["t"].as_str().unwrap_or(""))).map(video_row).collect();
    let planned: Vec<Value> = last["plans"]["data"].as_array().cloned().unwrap_or_default().into_iter()
        .filter(|p| p["status"] != "tayang" && hit(p["title"].as_str().unwrap_or(""))).map(|p| json!({"title": p["title"], "date": p["date"]})).collect();
    json!({"animal": name, "already_published": made, "already_in_calendar": planned, "is_new": made.is_empty() && planned.is_empty()})
}

fn add_idea(dir: &Path, a: &Value) -> Value {
    let title = a["title"].as_str().unwrap_or("").trim().to_string();
    let subject = a["subject"].as_str().unwrap_or("").trim().to_string();
    if title.is_empty() || subject.is_empty() {
        return json!({"error": "title and subject are required."});
    }
    let s = |k: &str, max: usize| a[k].as_str().unwrap_or("").trim().chars().take(max).collect::<String>();
    let idea = json!({
        "title": title.chars().take(120).collect::<String>(), "subject": subject.chars().take(80).collect::<String>(),
        "genus": s("genus", 60),
        "names": a["names"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|x| x.as_str().map(|y| y.trim().to_lowercase())).filter(|x| !x.is_empty()).take(6).collect::<Vec<_>>(),
        "mammal": a["mammal"].as_bool().unwrap_or(false), "predator": a["predator"].as_bool().unwrap_or(false),
        "threat": a["threat"].as_bool().unwrap_or(false), "size": a["size"].as_bool().unwrap_or(false),
        "hook": s("hook", 400), "why": s("why", 400), "from": "claude",
    });
    let _ = fs::create_dir_all(dir);
    let path = dir.join("claude-inbox.json");
    let mut inbox = load(&path);
    if !inbox["ideas"].is_array() {
        inbox = json!({"ideas": []});
    }
    let list = inbox["ideas"].as_array_mut().unwrap();
    if list.iter().any(|x| x["title"].as_str().map(|t| t.eq_ignore_ascii_case(&title)).unwrap_or(false)) {
        return json!({"ok": true, "note": "This idea was already waiting for Terra Studio."});
    }
    if list.len() >= 30 {
        return json!({"error": "30 ideas are already waiting. Open Terra Studio so it takes them in, then try again."});
    }
    list.push(idea);
    let tmp = path.with_extension("tmp");
    match fs::write(&tmp, inbox.to_string()).and_then(|_| fs::rename(&tmp, &path)) {
        Ok(()) => json!({"ok": true, "note": "Added. It shows in the Ideas tab of Terra Studio the next time the app opens or reloads (marked From Claude)."}),
        Err(e) => json!({"error": format!("Could not save the idea: {e}")}),
    }
}

fn active_video(dir: &Path) -> Value {
    let last = load(&dir.join("last.json"));
    let plans = last["plans"]["data"].as_array().cloned().unwrap_or_default();
    let work_map = &last["work"]["data"];
    let pick = plans
        .iter()
        .find(|p| matches!(p["status"].as_str(), Some("edit") | Some("rekam") | Some("naskah") | Some("siap")))
        .or_else(|| plans.first());
    let Some(p) = pick else {
        return json!({"error": "No planned or in-progress video found in Terra Studio."});
    };
    let id = p["id"].as_str().unwrap_or("");
    let w = &work_map[id];
    let briefs: Vec<Value> = w["briefs"]["list"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|b| json!({"kind": b["kind"], "title": b["title"], "seconds": b["seconds"], "quote": b["quote"]}))
        .collect();
    json!({
        "id": id,
        "title": w["pick"].as_str().filter(|s| !s.is_empty()).unwrap_or(p["title"].as_str().unwrap_or("")),
        "status": p["status"],
        "date": p["date"],
        "folder": w["folder"],
        "thumbnail_text": w["thumb"],
        "infographic_briefs": briefs,
        "pack_done": pack_done(w),
    })
}

/// The page stores the time the edit pack was finished, not true.
fn pack_done(w: &Value) -> bool {
    w["pack"]["done"].as_bool().unwrap_or_else(|| w["pack"]["done"].is_number())
}

fn add_brief(dir: &Path, a: &Value) -> Value {
    let kind = a["kind"].as_str().unwrap_or("quote").trim().to_lowercase();
    if !["size", "number", "map", "timeline", "chart", "quote"].contains(&kind.as_str()) {
        return json!({"error": "kind must be one of: size, number, map, timeline, chart, quote."});
    }
    let title = a["title"].as_str().unwrap_or("").trim().to_string();
    let quote = a["quote"].as_str().unwrap_or("").trim().to_string();
    if title.is_empty() || quote.is_empty() {
        return json!({"error": "title and quote (spoken narration line) are required."});
    }
    let brief = json!({
        "kind": kind,
        "title": title.chars().take(100).collect::<String>(),
        "detail": a["detail"].as_str().unwrap_or("").trim().chars().take(300).collect::<String>(),
        "seconds": a["seconds"].as_u64().unwrap_or(6).clamp(4, 12),
        "quote": quote.chars().take(300).collect::<String>(),
        "from": "claude",
    });
    let _ = fs::create_dir_all(dir);
    let path = dir.join("claude-inbox.json");
    let mut inbox = load(&path);
    if !inbox.is_object() {
        inbox = json!({});
    }
    if !inbox["briefs"].is_array() {
        inbox["briefs"] = json!([]);
    }
    inbox["briefs"].as_array_mut().unwrap().push(brief);
    let tmp = path.with_extension("tmp");
    match fs::write(&tmp, inbox.to_string()).and_then(|_| fs::rename(&tmp, &path)) {
        Ok(()) => json!({"ok": true, "note": "Infographic / kinetic text brief queued for Terra Studio."}),
        Err(e) => json!({"error": format!("Could not save brief: {e}")}),
    }
}

/// The video with this id. Only an empty id or "active" means the video in progress: an id that matches
/// nothing must never end up on another video.
fn pick_plan<'a>(plans: &'a [Value], requested_id: &str) -> Option<&'a Value> {
    let req = requested_id.trim();
    if !req.is_empty() && req != "active" {
        return plans.iter().find(|p| p["id"].as_str() == Some(req));
    }
    plans
        .iter()
        .find(|p| matches!(p["status"].as_str(), Some("edit") | Some("rekam") | Some("naskah") | Some("siap")))
        .or_else(|| plans.first())
}

/// The error for a `video_id` that names no video, or `None` when it can be used.
fn unknown_video(dir: &Path, a: &Value) -> Option<String> {
    let id = a["video_id"].as_str().unwrap_or("").trim();
    if matches!(id, "" | "active" | "new" | "none") {
        return None;
    }
    let last = load(&dir.join("last.json"));
    let plans = last["plans"]["data"].as_array().cloned().unwrap_or_default();
    pick_plan(&plans, id).is_none().then(|| format!("No video has the id '{id}'. Call get_calendar for the video_id of each video. Nothing was read or saved."))
}

fn write_inbox(dir: &Path, updater: impl FnOnce(&mut Value)) -> Result<(), String> {
    let _ = fs::create_dir_all(dir);
    let path = dir.join("claude-inbox.json");
    let mut inbox = load(&path);
    if !inbox.is_object() {
        inbox = json!({});
    }
    updater(&mut inbox);
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, inbox.to_string())
        .and_then(|_| fs::rename(&tmp, &path))
        .map_err(|e| format!("Could not save claude-inbox.json: {e}"))
}

fn video_project(dir: &Path, args: &Value) -> Value {
    let last = load(&dir.join("last.json"));
    let plans = last["plans"]["data"].as_array().cloned().unwrap_or_default();
    let req_id = args["video_id"].as_str().unwrap_or("");
    let include_script = args["include_full_script"].as_bool().unwrap_or(false);
    if let Some(e) = unknown_video(dir, args) {
        return json!({"error": e});
    }
    let Some(p) = pick_plan(&plans, req_id) else {
        return json!({"error": "No planned or in-progress video found in Terra Studio."});
    };
    let id = p["id"].as_str().unwrap_or("");
    let w = &last["work"]["data"][id];
    let outline = &last[format!("o:{id}")]["data"];
    let narr = &last[format!("n:{id}")]["data"];
    let script_info = if narr.is_null() {
        Value::Null
    } else {
        let acts: Vec<Value> = narr["narration"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|a| {
                let txt = a["text"].as_str().unwrap_or("");
                let wc = txt.split_whitespace().count();
                if include_script {
                    json!({"act": a["act"], "words": wc, "text": txt})
                } else {
                    json!({"act": a["act"], "words": wc})
                }
            })
            .collect();
        let total_words: usize = acts.iter().map(|a| a["words"].as_u64().unwrap_or(0) as usize).sum();
        json!({"title": narr["title"], "word_count": total_words, "acts": acts})
    };
    json!({
        "plan": {
            "id": id,
            "title": p["title"],
            "date": p["date"],
            "status": p["status"],
            "note": p["note"],
        },
        "work": {
            "topic": w["topic"],
            "titles": w["titles"],
            "pick": w["pick"],
            "thumb": w["thumb"],
            "hook": w["hook"],
            "folder": w["folder"],
            "briefs_count": w["briefs"]["list"].as_array().map(|a| a.len()).unwrap_or(0),
            "seo": w["seo"],
            "pack_done": pack_done(w),
        },
        "outline": outline,
        "script": script_info,
    })
}

fn save_package_inbox(dir: &Path, a: &Value) -> Value {
    if let Some(e) = unknown_video(dir, a) {
        return json!({"error": e});
    }
    let topic = a["topic"].as_str().unwrap_or("").trim().chars().take(120).collect::<String>();
    if topic.is_empty() {
        return json!({"error": "topic is required."});
    }
    let titles: Vec<String> = a["titles"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_str().map(|s| s.trim().chars().take(120).collect::<String>()))
        .filter(|s| !s.is_empty())
        .take(8)
        .collect();
    let pick = a["pick"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(120).collect::<String>())
        .or_else(|| titles.first().cloned())
        .unwrap_or_else(|| topic.clone());
    let video_id = a["video_id"].as_str().unwrap_or("active").trim().to_string();
    let pkg = json!({
        "video_id": video_id,
        "topic": topic,
        "titles": if titles.is_empty() { json!([pick]) } else { json!(titles) },
        "pick": pick,
        "thumb": a["thumb"].as_str().unwrap_or("").trim().to_ascii_uppercase().chars().take(60).collect::<String>(),
        "hook": a["hook"].as_str().unwrap_or("").trim().chars().take(2500).collect::<String>(),
        "date": a["date"].as_str().unwrap_or("").trim().chars().take(20).collect::<String>(),
        "why": a["why"].as_str().unwrap_or("").trim().chars().take(400).collect::<String>(),
        "from": "mcp",
    });
    match write_inbox(dir, |inbox| {
        if !inbox["packages"].is_array() {
            inbox["packages"] = json!([]);
        }
        inbox["packages"].as_array_mut().unwrap().push(pkg);
    }) {
        Ok(()) => json!({"ok": true, "note": "Video package queued for Terra Studio. Click 'Sync inbox now' or refocus Terra Studio to apply."}),
        Err(e) => json!({"error": e}),
    }
}

fn save_outline_inbox(dir: &Path, a: &Value) -> Value {
    if let Some(e) = unknown_video(dir, a) {
        return json!({"error": e});
    }
    let acts = a["acts"].as_array().cloned().unwrap_or_default();
    if acts.is_empty() {
        return json!({"error": "acts array is required and cannot be empty."});
    }
    let clean_acts: Vec<Value> = acts
        .into_iter()
        .take(10)
        .map(|x| {
            json!({
                "name": x["name"].as_str().unwrap_or("Act").trim().chars().take(120).collect::<String>(),
                "words": x["words"].as_u64().unwrap_or(800).clamp(100, 3000),
                "beats": x["beats"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|b| b.as_str().map(|s| s.trim().chars().take(400).collect::<String>())).filter(|s| !s.is_empty()).take(12).collect::<Vec<_>>(),
                "open_loop": x["open_loop"].as_str().unwrap_or("").trim().chars().take(400).collect::<String>(),
                "cta": x["cta"].as_str().unwrap_or("").trim().chars().take(300).collect::<String>(),
                "flow_prompts": x["flow_prompts"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|p| p.as_str().map(|s| s.trim().chars().take(800).collect::<String>())).filter(|s| !s.is_empty()).take(10).collect::<Vec<_>>(),
            })
        })
        .collect();
    let outline = json!({
        "video_id": a["video_id"].as_str().unwrap_or("active").trim(),
        "title": a["title"].as_str().unwrap_or("").trim().chars().take(160).collect::<String>(),
        "cold_open": a["cold_open"].as_str().unwrap_or("").trim().chars().take(1500).collect::<String>(),
        "flow_style": a["flow_style"].as_str().unwrap_or("").trim().chars().take(500).collect::<String>(),
        "acts": clean_acts,
        "visuals": a["visuals"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|v| v.as_str().map(|s| s.trim().chars().take(240).collect::<String>())).filter(|s| !s.is_empty()).take(40).collect::<Vec<_>>(),
        "fact_check": a["fact_check"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|v| v.as_str().map(|s| s.trim().chars().take(400).collect::<String>())).filter(|s| !s.is_empty()).take(30).collect::<Vec<_>>(),
        "from": "mcp",
    });
    match write_inbox(dir, |inbox| {
        if !inbox["outlines"].is_array() {
            inbox["outlines"] = json!([]);
        }
        inbox["outlines"].as_array_mut().unwrap().push(outline);
    }) {
        Ok(()) => json!({"ok": true, "note": "Outline queued for Terra Studio. Click 'Sync inbox now' or refocus Terra Studio to apply."}),
        Err(e) => json!({"error": e}),
    }
}

fn save_script_inbox(dir: &Path, a: &Value) -> Value {
    if let Some(e) = unknown_video(dir, a) {
        return json!({"error": e});
    }
    let raw = a["narration"].as_array().cloned().unwrap_or_default();
    let narration: Vec<Value> = raw
        .into_iter()
        .take(12)
        .filter_map(|x| {
            let act = x["act"].as_str().unwrap_or("").trim().chars().take(120).collect::<String>();
            let text = x["text"].as_str().unwrap_or("").trim().chars().take(25_000).collect::<String>();
            if text.is_empty() {
                None
            } else {
                Some(json!({"act": if act.is_empty() { "Act".to_string() } else { act }, "text": text}))
            }
        })
        .collect();
    if narration.is_empty() {
        return json!({"error": "narration array must contain at least one act with non-empty text."});
    }
    let words: usize = narration
        .iter()
        .map(|n| n["text"].as_str().unwrap_or("").split_whitespace().count())
        .sum();
    let script = json!({
        "video_id": a["video_id"].as_str().unwrap_or("active").trim(),
        "title": a["title"].as_str().unwrap_or("").trim().chars().take(160).collect::<String>(),
        "narration": narration,
        "from": "mcp",
    });
    match write_inbox(dir, |inbox| {
        if !inbox["scripts"].is_array() {
            inbox["scripts"] = json!([]);
        }
        inbox["scripts"].as_array_mut().unwrap().push(script);
    }) {
        Ok(()) => json!({
            "ok": true,
            "word_count": words,
            "estimated_minutes": (words as f64 / 140.0 * 10.0).round() / 10.0,
            "note": "Full narration script queued for Terra Studio. Click 'Sync inbox now' or refocus Terra Studio to apply.",
            "made_for_the_older_script": made_before(dir, a)
        }),
        Err(e) => json!({"error": e}),
    }
}

/// What the video already has from an earlier script, so the caller can bring it in line with the new one.
fn made_before(dir: &Path, a: &Value) -> Value {
    let last = load(&dir.join("last.json"));
    let plans = last["plans"]["data"].as_array().cloned().unwrap_or_default();
    let id = a["video_id"].as_str().unwrap_or("").trim();
    let id = if matches!(id, "" | "active") { active_video(dir)["id"].as_str().unwrap_or("").to_string() } else { pick_plan(&plans, id).and_then(|p| p["id"].as_str()).unwrap_or("").to_string() };
    let w = &last["work"]["data"][&id];
    if !last[format!("n:{id}")].is_object() || !["pick", "hook"].iter().any(|k| w[k].as_str().is_some_and(|s| !s.is_empty())) {
        return Value::Null;
    }
    json!({"title": w["pick"], "thumbnail_text": w["thumb"], "opening": w["hook"], "infographic_briefs": w["briefs"]["list"].as_array().map_or(0, |l| l.len()),
        "do": "If these no longer fit the new script, send save_video_package with the new title, thumbnail text and opening."})
}

fn save_seo_inbox(dir: &Path, a: &Value) -> Value {
    if let Some(e) = unknown_video(dir, a) {
        return json!({"error": e});
    }
    let desc = a["description"].as_str().unwrap_or("").trim().to_string();
    let titles = a["titles"].as_array().cloned().unwrap_or_default();
    if desc.is_empty() && titles.is_empty() {
        return json!({"error": "At least titles or description is required."});
    }
    let seo = json!({
        "video_id": a["video_id"].as_str().unwrap_or("active").trim(),
        "keywords": a["keywords"],
        "titles": titles,
        "description": desc.chars().take(8000).collect::<String>(),
        "hashtags": a["hashtags"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|v| v.as_str().map(|s| s.trim().chars().take(80).collect::<String>())).filter(|s| !s.is_empty()).take(10).collect::<Vec<_>>(),
        "tags": a["tags"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|v| v.as_str().map(|s| s.trim().chars().take(100).collect::<String>())).filter(|s| !s.is_empty()).take(30).collect::<Vec<_>>(),
        "pinned_comment": a["pinned_comment"].as_str().unwrap_or("").trim().chars().take(1000).collect::<String>(),
        "community_post": a["community_post"].as_str().unwrap_or("").trim().chars().take(1500).collect::<String>(),
        "from": "mcp",
    });
    match write_inbox(dir, |inbox| {
        if !inbox["seos"].is_array() {
            inbox["seos"] = json!([]);
        }
        inbox["seos"].as_array_mut().unwrap().push(seo);
    }) {
        Ok(()) => json!({"ok": true, "note": "YouTube SEO pack queued for Terra Studio. Click 'Sync inbox now' or refocus Terra Studio to apply."}),
        Err(e) => json!({"error": e}),
    }
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(secs)).try_proxy_from_env(false).build()
}

/// The address of the running app.
fn app_url() -> Result<String, String> {
    PORTS
        .iter()
        .map(|p| format!("http://127.0.0.1:{p}"))
        .find(|u| {
            let ping = agent(2).get(&format!("{u}/api/ping")).call().ok().and_then(|r| r.into_string().ok());
            ping.is_some_and(|s| s.starts_with("terra-studio "))
        })
        .ok_or_else(|| "Terra Studio is not open on this PC. Open it, then try again.".to_string())
}

fn answer(r: Result<ureq::Response, ureq::Error>) -> Result<Value, String> {
    match r {
        Ok(r) => r.into_json().map_err(|e| format!("Terra Studio sent an answer that could not be read: {e}")),
        Err(ureq::Error::Status(_, r)) => {
            let j: Value = r.into_json().unwrap_or(Value::Null);
            Err(j["error"].as_str().unwrap_or("Terra Studio refused this. Update Terra Studio and try again.").to_string())
        }
        Err(_) => Err("Terra Studio stopped answering. Check that it is still open.".to_string()),
    }
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn text(v: &Value) -> Value {
    json!([{"type": "text", "text": serde_json::to_string_pretty(v).unwrap_or_default()}])
}

/// The body for the app's clip maker. `file` is empty for a preview.
fn clip_body(dir: &Path, a: &Value, file: &str) -> Result<Value, String> {
    if let Some(e) = unknown_video(dir, a) {
        return Err(e);
    }
    let code = a["code"].as_str().unwrap_or("").trim();
    if code.is_empty() {
        return Err("code is required: the whole .tsx file. Read get_infographic_rules first.".into());
    }
    let shape = a["shape"].as_str().unwrap_or("wide");
    if !["wide", "tall", "post", "square"].contains(&shape) {
        return Err("shape must be one of: wide, tall, post, square.".into());
    }
    let mut v = json!({"template": "Custom", "code": code, "shape": shape, "props": {"seconds": a["seconds"].as_u64().unwrap_or(6).clamp(3, 20)}});
    if file.is_empty() {
        v["still"] = json!(true);
    } else {
        let last = load(&dir.join("last.json"));
        let plans = last["plans"]["data"].as_array().cloned().unwrap_or_default();
        let want = a["video_id"].as_str().unwrap_or("active");
        // Without a video, or for one that has no folder yet, it goes to the shared Infographics folder.
        let id = if want == "none" { None } else { pick_plan(&plans, want).and_then(|p| p["id"].as_str()) };
        v["folder"] = json!(id.and_then(|id| last["work"]["data"][id]["folder"].as_str()).unwrap_or(""));
        v["file"] = json!(file);
    }
    Ok(v)
}

fn file_slug(title: &str) -> String {
    let s = norm(title).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(50).collect::<String>();
    if s.is_empty() { "infographic".into() } else { s.trim_end_matches('-').into() }
}

/// Renders that are still going, with the entry for the app's Infographics page (null for a preview).
#[derive(Default)]
struct Renders(Vec<(u64, Value)>);

impl Renders {
    fn preview(&mut self, dir: &Path, a: &Value) -> Result<Value, String> {
        let url = app_url()?;
        self.start(dir, &url, clip_body(dir, a, "")?, Value::Null)
    }

    fn save(&mut self, dir: &Path, a: &Value) -> Result<Value, String> {
        let title = a["title"].as_str().unwrap_or("").trim().chars().take(80).collect::<String>();
        if title.is_empty() {
            return Err("title is required.".into());
        }
        let ext = match a["format"].as_str().unwrap_or("video") {
            "video" => "mp4",
            "picture" => "png",
            "overlay" => "mov",
            _ => return Err("format must be one of: video, picture, overlay.".into()),
        };
        let body = clip_body(dir, a, &format!("{}.{ext}", file_slug(&title)))?;
        let last = load(&dir.join("last.json"));
        let plans = last["plans"]["data"].as_array().cloned().unwrap_or_default();
        let vid = match a["video_id"].as_str().unwrap_or("active") {
            "none" => String::new(),
            id => pick_plan(&plans, id).and_then(|p| p["id"].as_str()).unwrap_or("").to_string(),
        };
        let facts: Vec<String> = a["facts"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(|f| f.trim().chars().take(300).collect::<String>()).filter(|f| !f.is_empty()).take(12).collect();
        let entry = json!({
            "title": title, "ask": a["about"].as_str().unwrap_or(&title).trim().chars().take(1000).collect::<String>(),
            "shape": body["shape"], "sec": body["props"]["seconds"], "vid": vid, "code": body["code"], "facts": facts,
        });
        let url = app_url()?;
        self.start(dir, &url, body, entry)
    }

    fn start(&mut self, dir: &Path, url: &str, body: Value, entry: Value) -> Result<Value, String> {
        let j = answer(agent(20).post(&format!("{url}/api/clip/render")).set("X-Terra", "1").send_json(body))?;
        let job = j["job"].as_u64().ok_or("Terra Studio did not start the render.")?;
        self.0.push((job, entry));
        self.wait(dir, url, job)
    }

    /// Waits for a render, up to `WAIT`. A longer one keeps going and is asked for again with check_infographic.
    fn wait(&mut self, dir: &Path, url: &str, job: u64) -> Result<Value, String> {
        let end = Instant::now() + WAIT;
        loop {
            let j = answer(agent(10).get(&format!("{url}/api/clip/job/{job}")).call())?;
            match j["state"].as_str().unwrap_or("") {
                "done" => return self.done(dir, url, job, &j),
                "error" => {
                    self.0.retain(|(id, _)| *id != job);
                    return Err(format!("It did not render. Fix the code and try again.\n{}", j["error"].as_str().unwrap_or("")));
                }
                _ if Instant::now() > end => {
                    return Ok(text(&json!({"job": job, "percent": j["pct"], "doing": j["msg"], "note": "Still rendering. Call check_infographic with this job in a moment."})));
                }
                _ => std::thread::sleep(Duration::from_millis(400)),
            }
        }
    }

    fn done(&mut self, dir: &Path, url: &str, job: u64, j: &Value) -> Result<Value, String> {
        let entry = self.0.iter().position(|(id, _)| *id == job).map(|i| self.0.remove(i).1).unwrap_or(Value::Null);
        if let Some(p) = j["still"].as_str() {
            let r = agent(20).get(&format!("{url}{p}")).call().map_err(|_| "The preview could not be read.".to_string())?;
            let mut png = Vec::new();
            r.into_reader().take(20 * 1024 * 1024).read_to_end(&mut png).map_err(|e| format!("The preview could not be read: {e}"))?;
            return Ok(json!([
                {"type": "image", "data": base64(&png), "mimeType": "image/png"},
                {"type": "text", "text": "This is the last frame. Check it for overlaps, text that is cut off or too small, and wrong scale before saving."}
            ]));
        }
        let mut note = "Saved in Terra Studio.";
        if entry.is_object() {
            let mut e = entry;
            e["files"] = json!([j["file"]]);
            // The file is already saved, so a page entry that cannot be written is only worth a note.
            note = match write_inbox(dir, |inbox| {
                if !inbox["graphics"].is_array() {
                    inbox["graphics"] = json!([]);
                }
                inbox["graphics"].as_array_mut().unwrap().push(e);
            }) {
                Ok(()) => "Saved in Terra Studio. It is in the video's 05 Infographics folder (or the shared Infographics folder), and on the Infographics page the next time the app is in front.",
                Err(_) => "Saved as a file, but it could not be added to the list on the Infographics page.",
            };
        }
        Ok(text(&json!({"ok": true, "file": j["file"], "note": note})))
    }

    fn check(&mut self, dir: &Path, a: &Value) -> Result<Value, String> {
        let job = a["job"].as_u64().ok_or("job is required: the number from preview_infographic or save_infographic.")?;
        let url = app_url()?;
        self.wait(dir, &url, job)
    }
}

fn tools() -> Value {
    let none = json!({"type": "object", "properties": {}});
    let code = json!({"type": "string", "description": "The whole .tsx file, as get_infographic_rules describes"});
    let seconds = json!({"type": "integer", "description": "Length of the video, 3 to 20 (default 6)"});
    let shape = json!({"type": "string", "enum": ["wide", "tall", "post", "square"], "description": "wide 16:9 (default), tall 9:16, post 4:5, square"});
    json!([
        {"name": "get_channel_overview", "description": "Channel numbers from Terra Studio: totals, views in the last 30 days vs the 30 before, top 10 long videos by views and the 8 newest, with CTR, average view minutes and percent watched.", "inputSchema": none, "annotations": {"readOnlyHint": true}},
        {"name": "list_videos", "description": "Every published long video (2 minutes or more) with date, length, views, CTR, impressions, average view minutes and percent watched, newest first.", "inputSchema": none, "annotations": {"readOnlyHint": true}},
        {"name": "get_calendar", "description": "Videos planned or in progress in Terra Studio's calendar, with video_id, date and status (idea, script, voice over, editing, ready, published).", "inputSchema": none, "annotations": {"readOnlyHint": true}},
        {"name": "get_ideas", "description": "The idea list saved in Terra Studio's Ideas tab, plus ideas from Claude/Antigravity that wait for the app to take them in.", "inputSchema": none, "annotations": {"readOnlyHint": true}},
        {"name": "get_active_video", "description": "Inspect the active in-progress video in Terra Studio (title, folder, locked thumbnail text, infographic briefs, edit pack status).", "inputSchema": none, "annotations": {"readOnlyHint": true}},
        {"name": "get_video_project", "description": "Inspect full project state for a planned video (topic, chosen title, hook, outline, SEO, and word counts or full script acts).", "inputSchema": {"type": "object", "properties": {
            "video_id": {"type": "string", "description": "Plan ID or 'active' (default)"},
            "include_full_script": {"type": "boolean", "description": "Set true to include full narration act text (default false)"}
        }}, "annotations": {"readOnlyHint": true}},
        {"name": "check_animal", "description": "Check whether the channel already has a published video or a calendar entry about an animal (genus or common name). Use this before suggesting any topic.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "Genus or common name, e.g. Smilodon or giant lion"}}, "required": ["name"]}, "annotations": {"readOnlyHint": true}},
        {"name": "get_channel_rules", "description": "The channel's fixed house rules: topics, titles, thumbnails, scripts of 3,000 to 5,500 words in 5 acts, the pre-upload checklist and the CTR rule. Read these before suggesting topics or writing anything.", "inputSchema": none, "annotations": {"readOnlyHint": true}},
        {"name": "add_idea", "description": "Send one approved video idea to Terra Studio's Ideas tab. Only call this after the owner agreed to the idea, and after check_animal says the animal is new.", "inputSchema": {"type": "object", "properties": {
            "title": {"type": "string", "description": "Video title, under 60 characters, naming the animal"},
            "subject": {"type": "string", "description": "The animal's usual name"},
            "genus": {"type": "string", "description": "Scientific genus, one word"},
            "names": {"type": "array", "items": {"type": "string"}, "description": "Other common names, lowercase"},
            "hook": {"type": "string", "description": "One-sentence cold-open hook"},
            "why": {"type": "string", "description": "One sentence on why it can perform for this channel"},
            "mammal": {"type": "boolean"}, "predator": {"type": "boolean"},
            "threat": {"type": "boolean", "description": "True only if the evidence supports a danger to humans or our ancestors"},
            "size": {"type": "boolean", "description": "True if the title states a size, weight or record"}
        }, "required": ["title", "subject", "mammal", "predator", "threat", "size"]}},
        {"name": "save_video_package", "description": "Save a video topic, 5 title options, picked title, 2-4 word thumbnail overlay, and 60s cold-open hook into Terra Studio (updates active video or creates a new calendar entry when video_id is 'new').", "inputSchema": {"type": "object", "properties": {
            "video_id": {"type": "string", "description": "Target plan ID, 'active' (default), or 'new' to create a new calendar entry"},
            "topic": {"type": "string", "description": "Animal / documentary subject"},
            "titles": {"type": "array", "items": {"type": "string"}, "description": "Up to 5 candidate titles under 60 chars"},
            "pick": {"type": "string", "description": "Chosen main title (defaults to titles[0])"},
            "thumb": {"type": "string", "description": "2-4 word UPPERCASE thumbnail text overlay"},
            "hook": {"type": "string", "description": "120-160 word opening 60s cold-open narration"},
            "date": {"type": "string", "description": "Optional YYYY-MM-DD schedule date when video_id is 'new'"},
            "why": {"type": "string", "description": "Optional calendar note on why the topic fits"}
        }, "required": ["topic"]}},
        {"name": "save_outline", "description": "Save a multi-act documentary outline (cold open, flow_style, act beats, open loops, and 16:9 Google Flow prompts) into Terra Studio.", "inputSchema": {"type": "object", "properties": {
            "video_id": {"type": "string", "description": "Target plan ID or 'active' (default)"},
            "title": {"type": "string"},
            "cold_open": {"type": "string"},
            "flow_style": {"type": "string", "description": "One consistent visual lighting/camera style sentence for all shots"},
            "acts": {"type": "array", "items": {"type": "object", "properties": {
                "name": {"type": "string"},
                "words": {"type": "integer"},
                "beats": {"type": "array", "items": {"type": "string"}},
                "open_loop": {"type": "string"},
                "cta": {"type": "string"},
                "flow_prompts": {"type": "array", "items": {"type": "string"}}
            }, "required": ["name", "words", "beats"]}},
            "visuals": {"type": "array", "items": {"type": "string"}},
            "fact_check": {"type": "array", "items": {"type": "string"}}
        }, "required": ["acts"]}},
        {"name": "save_script", "description": "Save the full voice-over narration script (array of acts matching the outline) straight into Terra Studio's Full script & Voice over steps.", "inputSchema": {"type": "object", "properties": {
            "video_id": {"type": "string", "description": "Target plan ID or 'active' (default)"},
            "title": {"type": "string"},
            "narration": {"type": "array", "items": {"type": "object", "properties": {
                "act": {"type": "string"},
                "text": {"type": "string"}
            }, "required": ["act", "text"]}}
        }, "required": ["narration"]}},
        {"name": "save_seo", "description": "Save YouTube SEO metadata (keywords, 5 titles, description with chapters, hashtags, tags, pinned comment, release post) into Terra Studio.", "inputSchema": {"type": "object", "properties": {
            "video_id": {"type": "string", "description": "Target plan ID or 'active' (default)"},
            "keywords": {"type": "object", "properties": {"primary": {"type": "string"}, "secondary": {"type": "array", "items": {"type": "string"}}}},
            "titles": {"type": "array", "items": {"type": "object", "properties": {"text": {"type": "string"}, "angle": {"type": "string"}}}},
            "description": {"type": "string"},
            "hashtags": {"type": "array", "items": {"type": "string"}},
            "tags": {"type": "array", "items": {"type": "string"}},
            "pinned_comment": {"type": "string"},
            "community_post": {"type": "string"}
        }}},
        {"name": "add_infographic_brief", "description": "Queue a data infographic or KineticText quote overlay brief for the active video in Terra Studio.", "inputSchema": {"type": "object", "properties": {
            "kind": {"type": "string", "description": "One of: size, number, map, timeline, chart, quote"},
            "title": {"type": "string", "description": "Short headline or emphasis phrase"},
            "detail": {"type": "string", "description": "Numbers or visual notes"},
            "seconds": {"type": "integer", "description": "Clip length in seconds (4 to 12)"},
            "quote": {"type": "string", "description": "Exact narration sentence where this graphic should appear"}
        }, "required": ["kind", "title", "quote"]}},
        {"name": "get_infographic_rules", "description": "How to write an infographic picture or video for this channel: the file format, the drawing kit, the channel's design rules. Read this before preview_infographic or save_infographic.", "inputSchema": none, "annotations": {"readOnlyHint": true}},
        {"name": "preview_infographic", "description": "Draw an infographic on the owner's PC and get its last frame back as a picture. Look at it, fix the code, and preview again until it is right. Saves nothing. Terra Studio must be open.", "inputSchema": {"type": "object", "properties": {
            "code": code, "seconds": seconds, "shape": shape
        }, "required": ["code"]}, "annotations": {"readOnlyHint": true}},
        {"name": "save_infographic", "description": "Render a finished infographic and save it in Terra Studio: as a video (.mp4), a picture (.png, 4K when wide) or a see-through overlay for Premiere (.mov). It never replaces another file. Preview it first.", "inputSchema": {"type": "object", "properties": {
            "title": {"type": "string", "description": "3 to 6 words, also used as the file name"},
            "code": code, "seconds": seconds, "shape": shape,
            "format": {"type": "string", "enum": ["video", "picture", "overlay"], "description": "Default video"},
            "video_id": {"type": "string", "description": "Plan ID, 'active' (default), or 'none' for the shared Infographics folder"},
            "about": {"type": "string", "description": "What it shows, one or two sentences"},
            "facts": {"type": "array", "items": {"type": "string"}, "description": "Every number, date, place or size that is not from the script, for the owner to check"}
        }, "required": ["title", "code"]}},
        {"name": "check_infographic", "description": "Get the result of a preview or save that was still rendering.", "inputSchema": {"type": "object", "properties": {"job": {"type": "integer"}}, "required": ["job"]}}
    ])
}

/// Runs one tool. The answer is the list of content blocks to send back.
fn call(dir: &Path, renders: &mut Renders, name: &str, args: &Value) -> Result<Value, String> {
    let v = match name {
        "get_channel_overview" => overview(dir),
        "list_videos" => videos(dir),
        "get_calendar" => calendar(dir),
        "get_ideas" => ideas(dir),
        "get_active_video" => active_video(dir),
        "get_video_project" => video_project(dir, args),
        "check_animal" => check_animal(dir, args["name"].as_str().unwrap_or("")),
        "get_channel_rules" => return Ok(json!([{"type": "text", "text": RULES}])),
        "get_infographic_rules" => return Ok(json!([{"type": "text", "text": GRAPHIC_RULES}])),
        "preview_infographic" => return renders.preview(dir, args),
        "save_infographic" => return renders.save(dir, args),
        "check_infographic" => return renders.check(dir, args),
        "add_idea" => add_idea(dir, args),
        "save_video_package" => save_package_inbox(dir, args),
        "save_outline" => save_outline_inbox(dir, args),
        "save_script" => save_script_inbox(dir, args),
        "save_seo" => save_seo_inbox(dir, args),
        "add_infographic_brief" => add_brief(dir, args),
        _ => return Err(format!("Unknown tool: {name}")),
    };
    if let Some(e) = v["error"].as_str() {
        return Err(e.to_string());
    }
    Ok(text(&v))
}

fn reply(renders: &mut Renders, msg: &str, dir: &Path) -> Option<Value> {
    let req: Value = serde_json::from_str(msg).ok()?;
    let method = req["method"].as_str().unwrap_or("");
    let id = req.get("id").cloned()?; // notifications get no answer
    let result = match method {
        "initialize" => json!({
            "protocolVersion": req["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "terra-studio", "version": VERSION},
            "instructions": "Terra Studio documentary workspace & analytics bridge. Read get_channel_rules first, check check_animal before pitching topics, inspect existing work with get_video_project, and save full episodes directly via save_video_package -> save_outline -> save_script -> save_seo / add_infographic_brief. To make an infographic picture or video, read get_infographic_rules, then preview_infographic until it looks right, then save_infographic."
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "resources/list" => json!({"resources": []}),
        "prompts/list" => json!({"prompts": []}),
        "tools/call" => {
            let name = req["params"]["name"].as_str().unwrap_or("");
            let empty = json!({});
            let args = req["params"].get("arguments").unwrap_or(&empty);
            match call(dir, renders, name, args) {
                Ok(content) => json!({"content": content}),
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            }
        }
        _ => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("Method not found: {method}")}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn main() {
    let dir = std::env::var_os("TERRA_DIR").map(PathBuf::from).unwrap_or_else(app_dir);
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut renders = Renders::default();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(r) = reply(&mut renders, &line, &dir) {
            let _ = writeln!(out, "{r}");
            let _ = out.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inbox_and_check() {
        let dir = std::env::temp_dir().join(format!("terra-mcp-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("data.json"), r#"{"daily":[["2026-11-01",5]],"videos":[{"t":"The Saber-Toothed Predator of the Steppe","d":"2026-11-21","dur":700,"v":10,"h":1}]}"#).unwrap();
        fs::write(dir.join("last.json"), "\u{FEFF}{\"plans\":{\"data\":[{\"id\":\"v1\",\"title\":\"Megacerops: Titan of the Plains\",\"date\":\"2026-12-19\",\"status\":\"edit\",\"type\":\"video\"}]},\"work\":{\"data\":{\"v1\":{\"folder\":\"2026-12-19 Megacerops\",\"thumb\":\"GIANTS\"}}},\"_animals\":{\"data\":{\"The Saber-Toothed Predator of the Steppe\":{\"g\":\"Smilodon\",\"n\":[\"sabertooth\"]}}}}").unwrap();
        assert_eq!(check_animal(&dir, "Smilodon")["is_new"], false);
        assert_eq!(check_animal(&dir, "megacerops")["already_in_calendar"].as_array().unwrap().len(), 1);
        assert_eq!(check_animal(&dir, "Epicyon")["is_new"], true);
        assert_eq!(active_video(&dir)["title"], "Megacerops: Titan of the Plains");
        assert!(add_brief(&dir, &json!({"kind":"quote","title":"TITAN","quote":"It walked the plains."}))["ok"].as_bool().unwrap());
        assert_eq!(load(&dir.join("claude-inbox.json"))["briefs"].as_array().unwrap().len(), 1);
        assert!(add_idea(&dir, &json!({"title":"Epicyon","subject":"Epicyon","mammal":true,"predator":true,"threat":false,"size":true}))["ok"].as_bool().unwrap());
        assert_eq!(load(&dir.join("claude-inbox.json"))["ideas"].as_array().unwrap().len(), 1);
        let r = reply(&mut Renders::default(), r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#, &dir).unwrap();
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 18);
        assert!(reply(&mut Renders::default(), r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, &dir).is_none());

        let proj = video_project(&dir, &json!({"video_id":"v1"}));
        assert_eq!(proj["plan"]["title"], "Megacerops: Titan of the Plains");
        assert!(save_package_inbox(&dir, &json!({"video_id":"v1","topic":"Megacerops","titles":["Megacerops: Titan of the Plains"],"thumb":"HORNED TITAN","hook":"Before horses ruled..."}))["ok"].as_bool().unwrap());
        assert!(save_outline_inbox(&dir, &json!({"video_id":"v1","title":"Megacerops","cold_open":"Fog rolled.","acts":[{"name":"Act 1","words":800,"beats":["Beat A"]}] }))["ok"].as_bool().unwrap());
        let scr = save_script_inbox(&dir, &json!({"video_id":"v1","title":"Megacerops","narration":[{"act":"Act 1","text":"Heavy footsteps echoed across the Oligocene plain."}]}));
        assert!(scr["ok"].as_bool().unwrap());
        assert_eq!(scr["word_count"], 7);
        assert!(save_seo_inbox(&dir, &json!({"video_id":"v1","description":"00:00 Intro","tags":["megacerops"]}))["ok"].as_bool().unwrap());

        // A first script replaces nothing; a second one names what was made for the first.
        let send = || save_script_inbox(&dir, &json!({"video_id":"v1","narration":[{"act":"Act 1","text":"A new story."}]}));
        assert!(send()["made_for_the_older_script"].is_null());
        let before = fs::read_to_string(dir.join("last.json")).unwrap();
        let mut last = load(&dir.join("last.json"));
        last["n:v1"] = json!({"at": 1, "data": {"narration": [{"act": "Act 1", "text": "The old story."}]}});
        last["work"]["data"]["v1"]["pick"] = json!("The Old Title");
        last["work"]["data"]["v1"]["pack"] = json!({"done": 1_798_000_000_000u64});
        fs::write(dir.join("last.json"), last.to_string()).unwrap();
        assert_eq!(send()["made_for_the_older_script"]["title"], "The Old Title");
        assert_eq!((active_video(&dir)["pack_done"].clone(), video_project(&dir, &json!({"video_id":"v1"}))["work"]["pack_done"].clone()), (json!(true), json!(true)));
        fs::write(dir.join("last.json"), before).unwrap();

        // Newer videos have their click numbers only from YouTube's daily reports.
        assert_eq!(video_row(&json!({"t": "New", "rctr": 3.1, "rimp": 900, "ret30": 41.0}))["ctr_percent"], 3.1);
        assert_eq!(video_row(&json!({"t": "Old", "ctr": 6.7, "rctr": 3.1}))["ctr_percent"], 6.7);

        // An id that matches nothing is refused, and never lands on another video.
        assert_eq!(calendar(&dir)["calendar"][0]["video_id"], "v1");
        for wrong in ["Sarkastodon", "v9"] {
            assert!(video_project(&dir, &json!({"video_id": wrong}))["error"].is_string());
            assert!(save_package_inbox(&dir, &json!({"video_id": wrong, "topic": "X"}))["error"].is_string());
            assert!(save_outline_inbox(&dir, &json!({"video_id": wrong, "acts": [{"name": "Act 1", "words": 1, "beats": ["b"]}]}))["error"].is_string());
            assert!(save_script_inbox(&dir, &json!({"video_id": wrong, "narration": [{"act": "Act 1", "text": "Words."}]}))["error"].is_string());
            assert!(save_seo_inbox(&dir, &json!({"video_id": wrong, "description": "x"}))["error"].is_string());
            assert!(clip_body(&dir, &json!({"code": "x", "video_id": wrong}), "a.mp4").is_err());
        }

        let inbox = load(&dir.join("claude-inbox.json"));
        assert_eq!(inbox["packages"].as_array().unwrap().len(), 1);
        assert_eq!(inbox["outlines"].as_array().unwrap().len(), 1);
        assert_eq!(inbox["scripts"].as_array().unwrap().len(), 3);
        assert_eq!(inbox["seos"].as_array().unwrap().len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn infographics_are_checked_before_they_are_sent() {
        let dir = std::env::temp_dir().join(format!("terra-mcp-gr-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("last.json"), r#"{"plans":{"data":[{"id":"v1","title":"A","status":"edit"},{"id":"v2","title":"B","status":"ide"}]},"work":{"data":{"v1":{"folder":"2026-12-19 A"}}}}"#).unwrap();
        let folder = |id: &str| clip_body(&dir, &json!({"code": "x", "video_id": id}), "a.mp4").unwrap()["folder"].clone();
        assert_eq!([folder("active"), folder("v1"), folder("v2"), folder("none")], ["2026-12-19 A", "2026-12-19 A", "", ""]);
        let still = clip_body(&dir, &json!({"code": "x", "seconds": 90}), "").unwrap();
        assert_eq!((still["still"].clone(), still["props"]["seconds"].clone(), still["shape"].clone()), (json!(true), json!(20), json!("wide")));
        assert!(clip_body(&dir, &json!({"code": " "}), "").is_err());
        assert!(clip_body(&dir, &json!({"code": "x", "shape": "round"}), "").is_err());
        assert_eq!(file_slug("  Enhydriodon: 200 kg / 440 lb! "), "enhydriodon-200-kg-440-lb");
        assert_eq!(file_slug("巨獣"), "infographic");
        assert_eq!([base64(b"Man"), base64(b"Ma"), base64(b"M"), base64(b"")], ["TWFu", "TWE=", "TQ==", ""]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// The Infographics page and Claude outside the app must describe the same drawing kit.
    #[test]
    fn infographic_rules_match_the_page() {
        let page = include_str!("../assets/body.part");
        for l in GRAPHIC_RULES.lines().skip_while(|l| *l != "Rules for the file:").filter(|l| l.starts_with("- ")) {
            assert!(page.contains(l), "assets/graphic-rules.md differs from grPrompt: {l}");
        }
    }
}
