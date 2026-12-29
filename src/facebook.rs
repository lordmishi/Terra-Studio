//! Official Meta Graph API v22.0 client for Facebook Pages:
//! connects/upgrades tokens, publishes or schedules Text, 4:5 Photo Cards,
//! 9:16 Reels (3-phase API), and 3-5m Native Videos, posts First Comments,
//! and syncs Page & Post Insights cleanly.

use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

const GRAPH_BASE: &str = "https://graph.facebook.com/v22.0";
/// The version that can mark a post as made with AI, for Reels and for posts that are already there.
const GRAPH_AI: &str = "https://graph.facebook.com/v27.0";
const GRAPH_VIDEO: &str = "https://graph-video.facebook.com/v22.0";
const MIN_SCHED_SECS: i64 = 600;
const MAX_SCHED_SECS: i64 = 29 * 86_400;
const MAX_VIDEO_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ConnectedPage {
    pub page_id: String,
    pub page_name: String,
    pub page_token: String,
    pub followers_count: Option<u64>,
    pub ig_user_id: String,
    pub ig_username: String,
    pub pages: Vec<Value>,
}

fn fetch_instagram_account(page_id: &str, page_token: &str) -> (String, String) {
    let url = format!(
        "{GRAPH_BASE}/{}?fields=instagram_business_account{{id,username}}&access_token={}",
        url_enc(page_id),
        url_enc(page_token)
    );
    if let Ok(v) = graph_get(&url) {
        let id = v["instagram_business_account"]["id"].as_str().unwrap_or("").trim().to_string();
        let name = v["instagram_business_account"]["username"].as_str().unwrap_or("").trim().to_string();
        return (id, name);
    }
    (String::new(), String::new())
}

pub fn validate_ig_video_url(u: &str) -> Result<String, String> {
    let clean = u.trim();
    if clean.starts_with("https://") && clean.len() <= 2000 && !clean.contains(' ') {
        Ok(clean.to_string())
    } else {
        Err("Instagram Reels API requires a public HTTPS video URL.".into())
    }
}

#[derive(Clone, Debug)]
pub struct PublishReq {
    pub kind: String,
    pub title: String,
    pub message: String,
    pub first_comment: String,
    pub scheduled_unix: Option<i64>,
    pub image_bytes: Option<(Vec<u8>, String, String)>,
    pub video_path: Option<PathBuf>,
    /// Facebook shows realistic AI pictures without its AI label to followers only.
    pub ai_label: bool,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(300))
        .timeout_write(Duration::from_secs(900))
        .try_proxy_from_env(true)
        .build()
}

pub fn url_enc(s: &str) -> String {
    crate::video::enc(s)
}

pub fn parse_fb_error(status: u16, body: &str) -> String {
    if status == 0 {
        return format!("Could not reach Meta Graph API. Check your internet connection. ({body})");
    }
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let err = &v["error"];
    let code = err["code"].as_i64().unwrap_or(0);
    let sub = err["error_subcode"].as_i64().unwrap_or(0);
    let msg = err["error_user_msg"]
        .as_str()
        .or_else(|| err["message"].as_str())
        .or_else(|| v["error_description"].as_str())
        .or_else(|| v["debug_info"]["message"].as_str())
        .or_else(|| v["message"].as_str())
        .unwrap_or("")
        .trim();
    match code {
        190 => "Facebook token expired or revoked. Reconnect your Page in Settings -> Channel.".into(),
        10 | 200..=299 => {
            if msg.is_empty() {
                "Missing Facebook Page permission (pages_manage_posts, pages_read_engagement, pages_show_list, or read_insights).".into()
            } else {
                format!("Missing Facebook Page permission: {msg}")
            }
        }
        368 => format!("Facebook temporarily blocked posting on this Page: {msg}"),
        100 if msg.to_lowercase().contains("scheduled_publish_time") => {
            format!("Invalid Facebook schedule time (must be 10 minutes to 29 days in the future): {msg}")
        }
        _ if !msg.is_empty() => format!("Facebook API error ({code}/{sub}, HTTP {status}): {msg}"),
        _ => {
            let excerpt: String = body
                .trim()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(220)
                .collect();
            if excerpt.is_empty() {
                format!("Facebook API request failed (HTTP {status}).")
            } else {
                format!("Facebook API request failed (HTTP {status}): {excerpt}")
            }
        }
    }
}

pub fn validate_schedule_window(sched_unix: i64, now_unix: i64) -> Result<(), String> {
    if sched_unix < now_unix + MIN_SCHED_SECS {
        return Err("Scheduled publish time must be at least 10 minutes in the future.".into());
    }
    if sched_unix > now_unix + MAX_SCHED_SECS {
        return Err("Meta Graph API only supports scheduling up to 29 days ahead.".into());
    }
    Ok(())
}

pub fn build_multipart_body(
    boundary: &str,
    fields: &[(&str, &str)],
    file_field: &str,
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 512);
    for (k, v) in fields {
        if v.is_empty() {
            continue;
        }
        out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    let clean_name = filename.replace(['"', '\r', '\n'], "_");
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"{clean_name}\"\r\nContent-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(bytes);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

pub fn decode_data_url_image(data_url: &str) -> Result<(Vec<u8>, String, String), String> {
    let (hdr, b64) = data_url
        .split_once(";base64,")
        .ok_or_else(|| "Image payload must be a base64 PNG/JPG data URL.".to_string())?;
    let mime = hdr.strip_prefix("data:").unwrap_or("image/png");
    let (ct, ext) = if mime.eq_ignore_ascii_case("image/jpeg") || mime.eq_ignore_ascii_case("image/jpg") {
        ("image/jpeg", "jpg")
    } else if mime.eq_ignore_ascii_case("image/webp") {
        ("image/webp", "webp")
    } else {
        ("image/png", "png")
    };
    let bytes = crate::base64_decode(b64).ok_or_else(|| "Could not decode image base64 data.".to_string())?;
    if bytes.is_empty() {
        return Err("Image payload is empty.".into());
    }
    Ok((bytes, format!("terra-card.{ext}"), ct.to_string()))
}

fn graph_get(url: &str) -> Result<Value, String> {
    match agent().get(url).call() {
        Ok(resp) => resp.into_json::<Value>().map_err(|e| format!("Invalid JSON from Meta: {e}")),
        Err(ureq::Error::Status(code, r)) => Err(parse_fb_error(code, &r.into_string().unwrap_or_default())),
        Err(e) => Err(parse_fb_error(0, &e.to_string())),
    }
}

fn graph_post_form(url: &str, params: &[(&str, &str)]) -> Result<Value, String> {
    let body = params
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{}={}", url_enc(k), url_enc(v)))
        .collect::<Vec<_>>()
        .join("&");
    match agent()
        .post(url)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_string(&body)
    {
        Ok(resp) => resp.into_json::<Value>().map_err(|e| format!("Invalid JSON from Meta: {e}")),
        Err(ureq::Error::Status(code, r)) => Err(parse_fb_error(code, &r.into_string().unwrap_or_default())),
        Err(e) => Err(parse_fb_error(0, &e.to_string())),
    }
}

fn graph_post_multipart(
    url: &str,
    fields: &[(&str, &str)],
    file_field: &str,
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) -> Result<Value, String> {
    let boundary = format!("TerraFB{:x}", crate::now());
    let body = build_multipart_body(&boundary, fields, file_field, filename, content_type, bytes);
    match agent()
        .post(url)
        .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
        .send_bytes(&body)
    {
        Ok(resp) => resp.into_json::<Value>().map_err(|e| format!("Invalid JSON from Meta: {e}")),
        Err(ureq::Error::Status(code, r)) => Err(parse_fb_error(code, &r.into_string().unwrap_or_default())),
        Err(e) => Err(parse_fb_error(0, &e.to_string())),
    }
}

fn fetch_page_followers(page_id: &str, token: &str) -> Option<u64> {
    let url = format!(
        "{GRAPH_BASE}/{}?fields=followers_count,fan_count&access_token={}",
        url_enc(page_id.trim()),
        url_enc(token.trim())
    );
    graph_get(&url)
        .ok()
        .and_then(|pg| pg["followers_count"].as_u64().or_else(|| pg["fan_count"].as_u64()))
}

fn find_business_pages(user_token: &str) -> Vec<Value> {
    let biz_url = format!(
        "{GRAPH_BASE}/me/businesses?fields=id,name&limit=25&access_token={}",
        url_enc(user_token)
    );
    let Ok(biz_json) = graph_get(&biz_url) else {
        return Vec::new();
    };
    let Some(bizs) = biz_json["data"].as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for b in bizs {
        let Some(bid) = b["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        for edge in ["owned_pages", "client_pages"] {
            let url = format!(
                "{GRAPH_BASE}/{}/{edge}?fields=id,name,access_token&limit=50&access_token={}",
                url_enc(bid),
                url_enc(user_token)
            );
            if let Ok(res) = graph_get(&url) {
                if let Some(arr) = res["data"].as_array() {
                    out.extend(arr.iter().cloned());
                }
            }
        }
    }
    out
}

fn is_user_token(token: &str) -> bool {
    let url = format!("{GRAPH_BASE}/me?fields=id&metadata=1&access_token={}", url_enc(token));
    graph_get(&url)
        .ok()
        .and_then(|v| v["metadata"]["type"].as_str().map(|s| s == "user"))
        .unwrap_or(false)
}

fn ensure_page_token(page_id: &str, token: &str) -> Result<String, String> {
    let pid = page_id.trim();
    let tok = token.trim();
    if pid.is_empty() || tok.is_empty() {
        return Err("Facebook Page is not connected. Connect your Page in Settings -> Channel.".into());
    }
    if !is_user_token(tok) {
        return Ok(tok.to_string());
    }
    let upg_url = format!(
        "{GRAPH_BASE}/{}?fields=access_token&access_token={}",
        url_enc(pid),
        url_enc(tok)
    );
    if let Some(page_tok) = graph_get(&upg_url)
        .ok()
        .and_then(|v| v["access_token"].as_str().filter(|s| !s.is_empty()).map(|s| s.to_string()))
    {
        return Ok(page_tok);
    }
    Err("Your saved Facebook token is a User Token, not a Page Access Token (needed for Business Portfolio Pages). Reconnect in Settings -> Channel using a token that includes the 'business_management' permission, or select your Page directly under 'User or Page' in Graph API Explorer.".into())
}

/// Validates a User, Page, or System User token and resolves the target Page ID & long-lived Page token.
pub fn connect(token: &str, app_id: &str, app_secret: &str, preferred_page_id: &str) -> Result<ConnectedPage, String> {
    let mut active_token = token.trim().to_string();
    if active_token.is_empty() {
        return Err("Paste an Access Token from Meta Graph API Explorer or System Users.".into());
    }
    // Optional upgrade: short-lived User Token -> 60-day User Token (which yields non-expiring Page tokens via /me/accounts).
    if !app_id.trim().is_empty() && !app_secret.trim().is_empty() {
        let ex_url = format!(
            "{GRAPH_BASE}/oauth/access_token?grant_type=fb_exchange_token&client_id={}&client_secret={}&fb_exchange_token={}",
            url_enc(app_id.trim()),
            url_enc(app_secret.trim()),
            url_enc(&active_token)
        );
        if let Ok(ex) = graph_get(&ex_url) {
            if let Some(long_tok) = ex["access_token"].as_str().filter(|s| !s.is_empty()) {
                active_token = long_tok.to_string();
            }
        }
    }

    let pref = preferred_page_id.trim();
    let acc_url = format!(
        "{GRAPH_BASE}/me/accounts?fields=id,name,access_token&limit=50&access_token={}",
        url_enc(&active_token)
    );
    match graph_get(&acc_url) {
        Ok(acc) => {
            let biz_pages = if acc["data"].as_array().map(|a| a.is_empty()).unwrap_or(true) {
                find_business_pages(&active_token)
            } else {
                Vec::new()
            };
            let arr_slice = acc["data"]
                .as_array()
                .filter(|a| !a.is_empty())
                .map(|a| a.as_slice())
                .unwrap_or(biz_pages.as_slice());
            if !arr_slice.is_empty() {
                let chosen = arr_slice
                    .iter()
                    .find(|p| !pref.is_empty() && p["id"].as_str() == Some(pref))
                    .unwrap_or(&arr_slice[0]);
                let pid = chosen["id"].as_str().unwrap_or("").to_string();
                let pname = chosen["name"].as_str().unwrap_or("Facebook Page").to_string();
                let ptok = chosen["access_token"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                if !pid.is_empty() {
                    let final_tok = match ptok {
                        Some(t) => t,
                        None if !is_user_token(&active_token) => active_token.clone(),
                        None => {
                            return Err("Meta found your Page, but did not issue a Page Access Token (common for Meta Business Suite / Business Portfolio Pages). In Graph API Explorer, add 'business_management' to Permissions, click Generate Access Token, check your Business Portfolio + Page, then paste the new token here.".into());
                        }
                    };
                    let fol = fetch_page_followers(&pid, &final_tok);
                    let (ig_user_id, ig_username) = fetch_instagram_account(&pid, &final_tok);
                    let pages = arr_slice
                        .iter()
                        .map(|p| {
                            let id = p["id"].as_str().unwrap_or("");
                            json!({
                                "id": p["id"],
                                "name": p["name"],
                                "followers_count": if id == pid { json!(fol) } else { Value::Null }
                            })
                        })
                        .collect();
                    return Ok(ConnectedPage {
                        page_id: pid,
                        page_name: pname,
                        page_token: final_tok,
                        followers_count: fol,
                        ig_user_id,
                        ig_username,
                        pages,
                    });
                }
            }
            if !pref.is_empty() {
                let pg_url = format!(
                    "{GRAPH_BASE}/{}?fields=id,name,access_token&access_token={}",
                    url_enc(pref),
                    url_enc(&active_token)
                );
                if let Ok(pg) = graph_get(&pg_url) {
                    if let Some(pid) = pg["id"].as_str().filter(|s| !s.is_empty()) {
                        let pname = pg["name"].as_str().unwrap_or("Facebook Page").to_string();
                        let ptok = match pg["access_token"].as_str().filter(|s| !s.is_empty()) {
                            Some(t) => t.to_string(),
                            None if !is_user_token(&active_token) => active_token.clone(),
                            None => {
                                return Err("Meta found your Page, but did not issue a Page Access Token (common for Meta Business Suite / Business Portfolio Pages). In Graph API Explorer, add 'business_management' to Permissions, click Generate Access Token, check your Business Portfolio + Page, then paste the new token here.".into());
                            }
                        };
                        let fol = fetch_page_followers(pid, &ptok);
                        let (ig_user_id, ig_username) = fetch_instagram_account(pid, &ptok);
                        return Ok(ConnectedPage {
                            page_id: pid.to_string(),
                            page_name: pname.clone(),
                            page_token: ptok,
                            followers_count: fol,
                            ig_user_id,
                            ig_username,
                            pages: vec![json!({"id": pid, "name": pname, "followers_count": fol})],
                        });
                    }
                }
            }
            Err("Meta returned 0 Facebook Pages for this User Token. Make sure you selected your Facebook Page in the login popup, enter your numeric Page ID in the Page ID box below, or select your Page under 'User or Page' in Graph API Explorer and paste that Page Access Token.".into())
        }
        Err(acc_err) => {
            // Fallback: token is already a direct Page Access Token or System User token.
            let target = if pref.is_empty() { "me" } else { pref };
            let pg_url = format!(
                "{GRAPH_BASE}/{}?fields=id,name&metadata=1&access_token={}",
                url_enc(target),
                url_enc(&active_token)
            );
            let pg = graph_get(&pg_url)?;
            if pg["metadata"]["type"].as_str() == Some("user") {
                return Err(format!(
                    "This token is a Facebook User Token (not a Page Token) and listing your Pages failed: {acc_err}"
                ));
            }
            let pid = pg["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Meta did not return a Page ID. Provide your Page ID or generate a token with pages_show_list & pages_manage_posts.".to_string())?
                .to_string();
            let pname = pg["name"].as_str().unwrap_or("Facebook Page").to_string();
            let fol = fetch_page_followers(&pid, &active_token);
            let (ig_user_id, ig_username) = fetch_instagram_account(&pid, &active_token);
            Ok(ConnectedPage {
                page_id: pid.clone(),
                page_name: pname.clone(),
                page_token: active_token,
                followers_count: fol,
                ig_user_id,
                ig_username,
                pages: vec![json!({"id": pid, "name": pname, "followers_count": fol})],
            })
        }
    }
}

pub fn post_comment(object_id: &str, page_token: &str, message: &str) -> Result<String, String> {
    let msg = message.trim();
    if object_id.trim().is_empty() || msg.is_empty() {
        return Err("Missing Facebook post ID or comment text.".into());
    }
    let url = format!("{GRAPH_BASE}/{}/comments", url_enc(object_id.trim()));
    let resp = graph_post_form(&url, &[("message", msg), ("access_token", page_token.trim())])?;
    Ok(resp["id"].as_str().unwrap_or("").to_string())
}

/// Publishes a local image to the linked Instagram Business account by staging an unpublished FB Page photo for its CDN URL.
pub fn publish_instagram_photo(
    page_id: &str,
    ig_user_id: &str,
    page_token: &str,
    image_bytes: &[u8],
    filename: &str,
    content_type: &str,
    caption: &str,
) -> Result<Value, String> {
    let pid = page_id.trim();
    let ig_id = ig_user_id.trim();
    if pid.is_empty() || ig_id.is_empty() {
        return Err("Instagram Business account is not linked to this Facebook Page.".into());
    }
    let tok_owned = ensure_page_token(pid, page_token)?;
    let tok = tok_owned.as_str();
    let stage_url = format!("{GRAPH_BASE}/{}/photos", url_enc(pid));
    let staged = graph_post_multipart(
        &stage_url,
        &[("published", "false"), ("access_token", tok)],
        "source",
        filename,
        content_type,
        image_bytes,
    )?;
    let photo_id = staged["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Could not stage image on Meta CDN for Instagram.".to_string())?;
    let info_url = format!(
        "{GRAPH_BASE}/{}?fields=images&access_token={}",
        url_enc(photo_id),
        url_enc(tok)
    );
    let info = graph_get(&info_url)?;
    let img_url = info["images"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|x| x["source"].as_str())
        .filter(|s| s.starts_with("https://"))
        .ok_or_else(|| "Meta did not return a public HTTPS URL for the staged image.".to_string())?;
    let create_url = format!("{GRAPH_BASE}/{}/media", url_enc(ig_id));
    let created = graph_post_form(
        &create_url,
        &[("image_url", img_url), ("caption", caption.trim()), ("access_token", tok)],
    )?;
    let container_id = created["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Instagram did not return a media container ID.".to_string())?;
    let pub_url = format!("{GRAPH_BASE}/{}/media_publish", url_enc(ig_id));
    let published = graph_post_form(
        &pub_url,
        &[("creation_id", container_id), ("access_token", tok)],
    )?;
    Ok(json!({
        "ok": true,
        "platform": "instagram",
        "id": published["id"].as_str().unwrap_or(""),
        "container_id": container_id,
        "photo_id": photo_id
    }))
}

/// Publishes an Instagram Reel from a public HTTPS MP4 URL via Meta Graph API containers.
pub fn publish_instagram_reel_url(
    ig_user_id: &str,
    page_token: &str,
    video_url: &str,
    caption: &str,
) -> Result<Value, String> {
    let ig_id = ig_user_id.trim();
    if ig_id.is_empty() {
        return Err("Instagram Business account is not connected.".into());
    }
    let clean_url = validate_ig_video_url(video_url)?;
    let tok = page_token.trim();
    let create_url = format!("{GRAPH_BASE}/{}/media", url_enc(ig_id));
    let created = graph_post_form(
        &create_url,
        &[
            ("media_type", "REELS"),
            ("video_url", &clean_url),
            ("caption", caption.trim()),
            ("access_token", tok),
        ],
    )?;
    let container_id = created["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Instagram did not return a Reel container ID.".to_string())?;
    let mut ready = false;
    for _ in 0..15 {
        let st_url = format!(
            "{GRAPH_BASE}/{}?fields=status_code&access_token={}",
            url_enc(container_id),
            url_enc(tok)
        );
        if let Ok(st) = graph_get(&st_url) {
            match st["status_code"].as_str().unwrap_or("") {
                "FINISHED" => {
                    ready = true;
                    break;
                }
                "ERROR" => return Err("Instagram failed processing this Reel video URL.".into()),
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    if !ready {
        return Err("Instagram Reel container is still processing. Try again in a moment.".into());
    }
    let pub_url = format!("{GRAPH_BASE}/{}/media_publish", url_enc(ig_id));
    let published = graph_post_form(
        &pub_url,
        &[("creation_id", container_id), ("access_token", tok)],
    )?;
    Ok(json!({
        "ok": true,
        "platform": "instagram",
        "kind": "reel",
        "id": published["id"].as_str().unwrap_or(""),
        "container_id": container_id
    }))
}

pub fn publish(page_id: &str, page_token: &str, req: &PublishReq, now_unix: i64) -> Result<Value, String> {
    let pid = page_id.trim();
    let tok_owned = ensure_page_token(pid, page_token)?;
    let tok = tok_owned.as_str();
    if let Some(sched) = req.scheduled_unix {
        validate_schedule_window(sched, now_unix)?;
    }

    let sched_str = req.scheduled_unix.map(|x| x.to_string()).unwrap_or_default();
    let is_sched = req.scheduled_unix.is_some();
    let published_flag = if is_sched { "false" } else { "true" };

    let post_id = match req.kind.as_str() {
        "text" => {
            if req.message.trim().is_empty() {
                return Err("Caption / post text cannot be empty.".into());
            }
            let url = format!("{GRAPH_BASE}/{}/feed", url_enc(pid));
            let mut params = vec![
                ("message", req.message.as_str()),
                ("published", published_flag),
                ("access_token", tok),
            ];
            if is_sched {
                params.push(("scheduled_publish_time", sched_str.as_str()));
            }
            let res = graph_post_form(&url, &params)?;
            res["id"].as_str().unwrap_or("").to_string()
        }
        "photo" => {
            let (bytes, fname, ct) = req
                .image_bytes
                .as_ref()
                .ok_or_else(|| "Select or generate a Photo Card / image before publishing.".to_string())?;
            let url = format!("{GRAPH_BASE}/{}/photos", url_enc(pid));
            let mut fields = vec![
                ("caption", req.message.as_str()),
                ("published", published_flag),
                ("access_token", tok),
            ];
            if is_sched {
                fields.push(("scheduled_publish_time", sched_str.as_str()));
            }
            let res = graph_post_multipart(&url, &fields, "source", fname, ct, bytes)?;
            res["post_id"]
                .as_str()
                .or_else(|| res["id"].as_str())
                .unwrap_or("")
                .to_string()
        }
        "video" => {
            let vpath = req
                .video_path
                .as_ref()
                .ok_or_else(|| "Choose an MP4 video file before publishing.".to_string())?;
            let meta = fs::metadata(vpath).map_err(|e| format!("Could not read video file: {e}"))?;
            if meta.len() == 0 {
                return Err("Selected video file is empty.".into());
            }
            if meta.len() > MAX_VIDEO_BYTES {
                return Err("Video file exceeds 512 MB limit for direct upload.".into());
            }
            let bytes = fs::read(vpath).map_err(|e| format!("Could not read video bytes: {e}"))?;
            let fname = vpath
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("video.mp4");
            let url = format!("{GRAPH_VIDEO}/{}/videos", url_enc(pid));
            let mut fields = vec![
                ("title", req.title.as_str()),
                ("description", req.message.as_str()),
                ("published", published_flag),
                ("access_token", tok),
            ];
            if is_sched {
                fields.push(("scheduled_publish_time", sched_str.as_str()));
            }
            let res = graph_post_multipart(&url, &fields, "source", fname, "video/mp4", &bytes)?;
            res["id"].as_str().unwrap_or("").to_string()
        }
        "reel" => {
            let vpath = req
                .video_path
                .as_ref()
                .ok_or_else(|| "Choose an MP4 Reel file before publishing.".to_string())?;
            let meta = fs::metadata(vpath).map_err(|e| format!("Could not read Reel file: {e}"))?;
            let file_len = meta.len();
            if file_len == 0 {
                return Err("Selected Reel file is empty.".into());
            }
            if file_len > MAX_VIDEO_BYTES {
                return Err("Reel file exceeds 512 MB limit.".into());
            }
            // Phase 1: start upload session
            let start_url = format!("{}/{}/video_reels", if req.ai_label { GRAPH_AI } else { GRAPH_BASE }, url_enc(pid));
            let start = graph_post_form(&start_url, &[("upload_phase", "start"), ("access_token", tok)])?;
            let video_id = start["video_id"]
                .as_str()
                .ok_or_else(|| "Meta Reels API did not return video_id.".to_string())?
                .to_string();
            let upload_url = start["upload_url"]
                .as_str()
                .ok_or_else(|| "Meta Reels API did not return upload_url.".to_string())?
                .to_string();

            // Phase 2: send raw MP4 bytes with exact Content-Length matching file_size
            let bytes = fs::read(vpath).map_err(|e| format!("Could not read Reel file: {e}"))?;
            match agent()
                .post(&upload_url)
                .set("Authorization", &format!("OAuth {tok}"))
                .set("offset", "0")
                .set("file_size", &bytes.len().to_string())
                .set("Content-Type", "application/octet-stream")
                .send_bytes(&bytes)
            {
                Ok(resp) => {
                    if let Ok(text) = resp.into_string() {
                        if let Ok(v) = serde_json::from_str::<Value>(&text) {
                            if v["success"].as_bool() == Some(false) {
                                return Err(parse_fb_error(200, &text));
                            }
                        }
                    }
                }
                Err(ureq::Error::Status(code, r)) => {
                    return Err(parse_fb_error(code, &r.into_string().unwrap_or_default()));
                }
                Err(e) => return Err(parse_fb_error(0, &e.to_string())),
            }

            // Phase 3: finish & publish or schedule
            let state = if is_sched { "SCHEDULED" } else { "PUBLISHED" };
            let mut fin = vec![
                ("upload_phase", "finish"),
                ("video_id", video_id.as_str()),
                ("video_state", state),
                ("description", req.message.as_str()),
                ("access_token", tok),
            ];
            if is_sched {
                fin.push(("scheduled_publish_time", sched_str.as_str()));
            }
            if req.ai_label {
                fin.push(("is_ai_generated", "true"));
            }
            let _ = graph_post_form(&start_url, &fin)?;
            video_id
        }
        other => return Err(format!("Unsupported Facebook post type: {other}")),
    };

    // Only a Reel takes the label while it is made. Other posts get it right after.
    let mut label_error = String::new();
    if req.ai_label && req.kind != "reel" && !post_id.is_empty() {
        if let Err(e) = graph_post_form(&format!("{GRAPH_AI}/{}", url_enc(&post_id)), &[("is_ai_generated", "true"), ("access_token", tok)]) {
            label_error = e;
        }
    }

    let mut comment_id = String::new();
    let mut comment_error = String::new();
    let has_comment = !req.first_comment.trim().is_empty();
    let pending_comment = is_sched && has_comment;
    if !is_sched && has_comment && !post_id.is_empty() {
        match post_comment(&post_id, tok, &req.first_comment) {
            Ok(cid) => comment_id = cid,
            Err(e) => comment_error = e,
        }
    }

    Ok(json!({
        "ok": true,
        "post_id": post_id,
        "scheduled": is_sched,
        "scheduled_unix": req.scheduled_unix,
        "comment_id": comment_id,
        "comment_error": comment_error,
        "label_error": label_error,
        "pending_comment": pending_comment
    }))
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Turns Meta's UTC time `"YYYY-MM-DDTHH:MM:SS+0000"` into the date on the user's PC, which is `ahead` minutes before UTC, and the nearest hour of the planner.
pub fn utc_iso_to_local(created: &str, ahead: i64) -> (String, String) {
    let fallback = ("1970-01-01".to_string(), "19:00".to_string());
    let parts: Vec<&str> = created.split('T').collect();
    if parts.len() < 2 {
        return fallback;
    }
    let ymd: Vec<i64> = parts[0].split('-').filter_map(|x| x.parse::<i64>().ok()).collect();
    let hms_str = parts[1].split(['+', '-', 'Z']).next().unwrap_or("");
    let hms: Vec<i64> = hms_str.split(':').filter_map(|x| x.parse::<i64>().ok()).collect();
    if ymd.len() < 3 || hms.is_empty() {
        return fallback;
    }
    let day = days_from_civil(ymd[0], ymd[1] as u32, ymd[2] as u32);
    let secs = day * 86_400 + hms[0] * 3600 + hms.get(1).copied().unwrap_or(0) * 60 + ahead * 60;
    let local_day = secs.div_euclid(86_400);
    let hour = (secs.rem_euclid(86_400) / 3600) as i64;
    let (y, m, d) = civil_from_days(local_day);
    let date = format!("{y:04}-{m:02}-{d:02}");
    let slots = [7_i64, 10, 15, 19, 21, 23];
    let best = slots
        .iter()
        .min_by_key(|&&s| (s - hour).abs())
        .copied()
        .unwrap_or(19);
    (date, format!("{best:02}:00"))
}

fn infer_pillar(title: &str) -> &'static str {
    let s = title.to_lowercase();
    if s.contains("human") || s.contains("ancestor") || s.contains("hominin") || s.contains("hunt") || s.contains("vs") {
        "Predator vs Human"
    } else if s.contains("foot") || s.contains("feet") || s.contains("tall") || s.contains("kg") || s.contains("lb") || s.contains("giant") {
        "Size Scale"
    } else if s.contains("extinct") || s.contains("vanish") || s.contains("climate") || s.contains("ice age") {
        "Extinction & Survival"
    } else {
        "Fossil Mystery"
    }
}

pub fn normalize_insights_posts(posts_data: &[Value], ahead: i64) -> Vec<Value> {
    posts_data
        .iter()
        .filter_map(|p| {
            let fb_id = p["id"].as_str()?.to_string();
            let raw_msg = p["message"]
                .as_str()
                .or_else(|| p["description"].as_str())
                .unwrap_or("")
                .trim();
            let title: String = raw_msg
                .lines()
                .next()
                .unwrap_or("Facebook Post")
                .trim()
                .chars()
                .take(120)
                .collect();
            let title = if title.is_empty() { "Facebook Post".to_string() } else { title };
            let (date, time) = utc_iso_to_local(p["created_time"].as_str().unwrap_or(""), ahead);
            let perm = p["permalink_url"].as_str().unwrap_or("").to_lowercase();
            let format = if perm.contains("/reel/") {
                "Reel 9:16"
            } else if perm.contains("/videos/") {
                "Native 3-5m"
            } else if perm.contains("/photos/") || perm.contains("/photo") {
                "Photo Card 4:5"
            } else {
                "Poll / Text"
            };
            let shares = p["shares"]["count"].as_u64().unwrap_or(0);
            let likes = p["reactions"]["summary"]["total_count"].as_u64().unwrap_or(0);
            let comments = p["comments"]["summary"]["total_count"].as_u64().unwrap_or(0);

            let mut impressions = 0_u64;
            let mut video_views = p["views"].as_u64().unwrap_or(0);
            if let Some(ins) = p["insights"]["data"].as_array() {
                for m in ins {
                    let val = m["values"]
                        .as_array()
                        .and_then(|v| v.first())
                        .and_then(|v| v["value"].as_u64())
                        .unwrap_or(0);
                    match m["name"].as_str().unwrap_or("") {
                        "post_media_view"
                        | "post_total_media_view_unique"
                        | "post_impressions"
                        | "post_impressions_unique" => impressions = impressions.max(val),
                        "post_video_views" => video_views = video_views.max(val),
                        _ => {}
                    }
                }
            }
            let views = if video_views > 0 { video_views } else { impressions };
            let impressions = impressions.max(views);

            Some(json!({
                "id": format!("fb_{}", fb_id.replace('_', "")),
                "fbPostId": fb_id,
                "date": date,
                "timeWib": time,
                "platform": "Facebook",
                "format": format,
                "pillar": infer_pillar(&title),
                "title": title,
                "impressions": impressions,
                "views": views,
                "reachNonFollower": Value::Null,
                "hook3sPct": Value::Null,
                "watch50Pct": Value::Null,
                "watch100Pct": Value::Null,
                "avgWatchSec": Value::Null,
                "saves": 0,
                "shares": shares,
                "likes": likes,
                "comments": comments,
                "netFollowers": 0
            }))
        })
        .collect()
}

pub fn sync_post_field_tiers() -> &'static [(&'static str, &'static str, &'static str)] {
    &[
        (
            "published_posts",
            "id,message,created_time,permalink_url,shares,reactions.summary(true).limit(0),comments.summary(true).limit(0),insights.metric(post_media_view,post_impressions_unique,post_video_views)",
            "",
        ),
        (
            "published_posts",
            "id,message,created_time,permalink_url,shares,reactions.summary(true).limit(0),insights.metric(post_media_view,post_impressions_unique,post_video_views)",
            "Comment counts skipped (grant pages_read_user_content in Graph API Explorer to include comments).",
        ),
        (
            "published_posts",
            "id,message,created_time,permalink_url,shares,reactions.summary(true).limit(0),insights.metric(post_impressions,post_impressions_unique,post_video_views)",
            "Comment counts skipped (grant pages_read_user_content if needed).",
        ),
        (
            "published_posts",
            "id,message,created_time,permalink_url,shares,reactions.summary(true).limit(0)",
            "Post views/impressions & comments skipped (grant read_insights and pages_read_user_content if needed).",
        ),
        (
            "published_posts",
            "id,message,created_time,permalink_url,shares",
            "Reactions, comments & impressions skipped due to token permissions.",
        ),
        (
            "posts",
            "id,message,created_time,permalink_url,shares,reactions.summary(true).limit(0)",
            "Synced via /posts (comments & insights skipped; grant pages_read_user_content & read_insights for full metrics).",
        ),
        (
            "posts",
            "id,message,created_time,permalink_url",
            "Synced basic post list via /posts.",
        ),
        (
            "video_reels",
            "id,description,created_time,permalink_url,views",
            "Synced Reels via /video_reels (published_posts blocked by token permissions).",
        ),
    ]
}

/// `ahead` is how many minutes the user's PC is ahead of UTC.
pub fn sync_insights(page_id: &str, page_token: &str, ahead: i64) -> Result<Value, String> {
    let pid = page_id.trim();
    let tok = ensure_page_token(pid, page_token)?;
    let page_url = format!(
        "{GRAPH_BASE}/{}?fields=id,name,followers_count,fan_count&access_token={}",
        url_enc(pid),
        url_enc(&tok)
    );
    let pg = match graph_get(&page_url) {
        Ok(v) => v,
        Err(_) => {
            let fallback_url = format!(
                "{GRAPH_BASE}/{}?fields=id,name&access_token={}",
                url_enc(pid),
                url_enc(&tok)
            );
            graph_get(&fallback_url)?
        }
    };
    let page_name = pg["name"].as_str().unwrap_or("Facebook Page").to_string();
    let followers_count = pg["followers_count"].as_u64().or_else(|| pg["fan_count"].as_u64());

    let mut posts_json: Option<Value> = None;
    let mut used_note = "";
    let mut last_err = String::new();
    for &(edge, fields, note) in sync_post_field_tiers() {
        let url = format!(
            "{GRAPH_BASE}/{}/{}?fields={}&limit=25&access_token={}",
            url_enc(pid),
            edge,
            fields,
            url_enc(&tok)
        );
        match graph_get(&url) {
            Ok(v) => {
                posts_json = Some(v);
                used_note = note;
                break;
            }
            Err(e) => last_err = e,
        }
    }

    let Some(posts_json) = posts_json else {
        if followers_count.is_some() {
            return Ok(json!({
                "ok": true,
                "page_name": page_name,
                "followers_count": followers_count,
                "synced": 0,
                "logs": [],
                "warning": format!("Synced Page followers, but posts could not be read: {last_err}")
            }));
        }
        return Err(last_err);
    };

    let arr = posts_json["data"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let logs = normalize_insights_posts(arr, ahead);

    Ok(json!({
        "ok": true,
        "page_name": page_name,
        "followers_count": followers_count,
        "synced": logs.len(),
        "logs": logs,
        "note": used_note
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_window_validation() {
        let now = 1_700_000_000;
        assert!(validate_schedule_window(now + 599, now).is_err());
        assert!(validate_schedule_window(now + 600, now).is_ok());
        assert!(validate_schedule_window(now + 29 * 86_400, now).is_ok());
        assert!(validate_schedule_window(now + 29 * 86_400 + 1, now).is_err());
    }

    #[test]
    fn multipart_body_format() {
        let body = build_multipart_body(
            "B123",
            &[("caption", "Hello"), ("empty", "")],
            "source",
            "card.png",
            "image/png",
            &[1, 2, 3],
        );
        let s = String::from_utf8_lossy(&body);
        assert!(s.contains("--B123\r\nContent-Disposition: form-data; name=\"caption\"\r\n\r\nHello\r\n"));
        assert!(!s.contains("name=\"empty\""));
        assert!(s.contains("name=\"source\"; filename=\"card.png\"\r\nContent-Type: image/png\r\n\r\n"));
        assert!(s.ends_with("--B123--\r\n"));
    }

    #[test]
    fn fb_error_mapping() {
        let e190 = parse_fb_error(400, r#"{"error":{"message":"Session expired","code":190}}"#);
        assert!(e190.contains("expired or revoked"));
        let e200 = parse_fb_error(403, r#"{"error":{"message":"Needs pages_manage_posts","code":200}}"#);
        assert!(e200.contains("pages_manage_posts"));
        let erup = parse_fb_error(400, r#"{"debug_info":{"type":"ProcessingFailedError","message":"Invalid file size"}}"#);
        assert!(erup.contains("Invalid file size"));
    }

    #[test]
    fn utc_to_local_date_and_hour() {
        // 18:15 UTC is 01:15 the next day at UTC+7, and the nearest hour is 07:00.
        let (d, s) = utc_iso_to_local("2026-12-08T18:15:00+0000", 420);
        assert_eq!(d, "2026-12-09");
        assert_eq!(s, "07:00");
        assert_eq!(utc_iso_to_local("2026-12-08T04:15:00+0000", -300), ("2026-12-07".into(), "23:00".into()));
        // 14:10 UTC is 21:10 at UTC+7.
        let (d2, s2) = utc_iso_to_local("2026-12-14T14:10:00+0000", 420);
        assert_eq!(d2, "2026-12-14");
        assert_eq!(s2, "21:00");
    }

    #[test]
    fn normalize_insights_posts_handles_missing_metrics_honestly() {
        let posts = vec![json!({
            "id": "123_456",
            "message": "Smilodon bite force\nMore details",
            "created_time": "2026-12-14T12:00:00+0000",
            "permalink_url": "https://www.facebook.com/reel/999",
            "shares": {"count": 14},
            "reactions": {"summary": {"total_count": 88}},
            "comments": {"summary": {"total_count": 9}}
        })];
        let norm = normalize_insights_posts(&posts, 420);
        assert_eq!(norm.len(), 1);
        assert_eq!(norm[0]["platform"], "Facebook");
        assert_eq!(norm[0]["format"], "Reel 9:16");
        assert_eq!(norm[0]["date"], "2026-12-14");
        assert_eq!(norm[0]["timeWib"], "19:00");
        assert!(norm[0]["reachNonFollower"].is_null());
        assert!(norm[0]["hook3sPct"].is_null());
        assert_eq!(norm[0]["shares"], 14);
    }

    #[test]
    fn normalize_insights_posts_reads_v22_post_media_view() {
        let posts = vec![json!({
            "id": "555_777",
            "message": "Arctodus on the move",
            "created_time": "2026-12-16T12:00:00+0000",
            "permalink_url": "https://www.facebook.com/reel/555",
            "insights": {
                "data": [
                    { "name": "post_media_view", "values": [{ "value": 1840 }] },
                    { "name": "post_total_media_view_unique", "values": [{ "value": 1420 }] }
                ]
            }
        })];
        let norm = normalize_insights_posts(&posts, 420);
        assert_eq!(norm.len(), 1);
        assert_eq!(norm[0]["impressions"], 1840);
        assert_eq!(norm[0]["views"], 1840);
    }

    #[test]
    fn sync_post_field_tiers_drops_comments_on_tier2_fallback() {
        let tiers = sync_post_field_tiers();
        assert_eq!(tiers.len(), 8);
        assert_eq!(tiers[0].0, "published_posts");
        assert!(tiers[0].1.contains("comments.summary"));
        assert_eq!(tiers[1].0, "published_posts");
        assert!(!tiers[1].1.contains("comments.summary"));
        assert!(tiers[1].1.contains("reactions.summary"));
        assert!(tiers[1].1.contains("post_media_view"));
        assert_eq!(tiers[5].0, "posts");
        assert_eq!(tiers[7].0, "video_reels");
    }

    #[test]
    fn normalize_insights_posts_handles_video_reels_shape() {
        let reels = vec![json!({
            "id": "999888",
            "description": "Giant Otter Ambush #shorts",
            "created_time": "2026-12-17T10:00:00+0000",
            "permalink_url": "https://www.facebook.com/reel/999888",
            "views": 3120
        })];
        let norm = normalize_insights_posts(&reels, 420);
        assert_eq!(norm.len(), 1);
        assert_eq!(norm[0]["title"], "Giant Otter Ambush #shorts");
        assert_eq!(norm[0]["format"], "Reel 9:16");
        assert_eq!(norm[0]["views"], 3120);
        assert_eq!(norm[0]["impressions"], 3120);
    }

    #[test]
    fn validate_ig_video_url_requires_https() {
        assert!(validate_ig_video_url("https://cdn.example.com/reel.mp4").is_ok());
        assert!(validate_ig_video_url("http://cdn.example.com/reel.mp4").is_err());
        assert!(validate_ig_video_url("file:///C:/reel.mp4").is_err());
        assert!(validate_ig_video_url("").is_err());
    }
}
