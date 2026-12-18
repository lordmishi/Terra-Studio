//! Zero-token public domain & royalty-free stock footage search and download.
//! Fetches real-world B-roll landscapes, water, volcanoes, and modern comparison animals
//! from Wikimedia Commons, NASA Image & Video Library (0 API key), and Pexels Video/Photo (optional free key).

use crate::{video, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const MAX_VID_BYTES: u64 = 80 * 1024 * 1024;
const MAX_IMG_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StockItem {
    pub id: String,
    pub source: String,
    pub media_type: String,
    pub title: String,
    pub query: String,
    pub preview_url: String,
    pub download_url: String,
    pub ext: String,
    pub width: u32,
    pub height: u32,
    pub duration: Option<f64>,
    pub author: String,
    pub license: String,
    pub page_url: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ShotClass {
    pub broll: bool,
    pub query: String,
    pub reason: String,
}

const ANIMAL_CUES: &[(&[&str], &str, &str)] = &[
    (&["spotted hyena", "modern hyena", "hyena", "hiena"], "spotted hyena savanna", "modern animal comparison"),
    (&["african lion", "lioness", "lion", "singa"], "african lion wildlife", "modern animal comparison"),
    (&["siberian tiger", "bengal tiger", "tiger", "harimau"], "wild tiger wildlife", "modern animal comparison"),
    (&["grizzly", "polar bear", "brown bear", "kodiak", "black bear", "beruang"], "grizzly bear wildlife", "modern animal comparison"),
    (&["grey wolf", "gray wolf", "timber wolf", "wolf pack", "wolves", "serigala"], "grey wolf wildlife", "modern animal comparison"),
    (&["african elephant", "asian elephant", "elephant", "gajah"], "african elephant savannah", "modern animal comparison"),
    (&["white rhino", "black rhino", "rhinoceros", "rhino", "badak"], "rhinoceros wildlife savannah", "modern animal comparison"),
    (&["hippopotamus", "hippo", "kuda nil"], "hippopotamus river wildlife", "modern animal comparison"),
    (&["saltwater crocodile", "nile crocodile", "crocodile", "alligator", "buaya"], "crocodile swimming water", "modern animal comparison"),
    (&["great white shark", "hammerhead", "shark", "hiu"], "great white shark underwater", "modern animal comparison"),
    (&["killer whale", "humpback", "blue whale", "orca", "whale", "paus"], "ocean whale swimming underwater", "modern animal comparison"),
    (&["komodo dragon", "komodo", "monitor lizard"], "komodo dragon lizard", "modern animal comparison"),
    (&["reticulated python", "anaconda", "python", "cobra", "viper", "ular"], "giant python snake forest", "modern animal comparison"),
    (&["river otter", "sea otter", "otter", "berang-berang"], "wild otter swimming river", "modern animal comparison"),
    (&["bald eagle", "golden eagle", "harpy eagle", "hawk", "falcon", "elang"], "wild eagle soaring mountain", "modern animal comparison"),
    (&["ostrich", "cassowary", "emu", "burung unta"], "cassowary wild bird", "modern animal comparison"),
    (&["cheetah", "leopard", "jaguar", "cougar", "mountain lion", "panther", "macan"], "wild leopard wildlife", "modern animal comparison"),
    (&["silverback", "gorilla", "baboon", "chimpanzee"], "wild gorilla forest", "modern animal comparison"),
    (&["bison", "water buffalo", "cape buffalo", "wild ox", "banteng"], "american bison plains", "modern animal comparison"),
    (&["zebra", "wildebeest", "antelope", "gazelle", "elk", "moose", "caribou", "reindeer", "wild horse"], "wild herd savannah migration", "modern animal comparison"),
];

const ENV_CUES: &[(&[&str], &str, &str)] = &[
    (&["supervolcano", "volcanic", "volcano", "eruption", "lava", "magma", "caldera", "pyroclastic", "gunung meletus", "meletus", "letusan", "lahar"], "volcano lava eruption", "volcanic & geological event"),
    (&["glacier", "ice age", "ice sheet", "permafrost", "blizzard", "tundra", "iceberg", "arctic", "glacial", "frozen glacier", "gletser", "salju"], "arctic glacier ice mountains", "ice & cold climate"),
    (&["deep sea", "deep ocean", "abyss", "ocean trench", "open ocean", "underwater", "seafloor", "coral reef", "samudra", "laut dalam", "bawah laut"], "deep ocean underwater waves", "ocean & underwater"),
    (&["waterfall", "rapids", "floodplain", "riverbank", "river delta", "estuary", "river", "sungai", "air terjun"], "wild river forest rapids", "river & freshwater"),
    (&["rainforest", "tropical forest", "canopy", "jungle", "cloud forest", "hutan hujan", "rimba"], "tropical rainforest aerial", "rainforest habitat"),
    (&["ancient forest", "pine forest", "woodland", "taiga", "redwood", "forest", "hutan"], "misty ancient forest trees", "forest landscape"),
    (&["savanna", "savannah", "serengeti", "grassland", "steppe", "prairie", "plains", "meadow", "padang rumput"], "african savanna grassland sunset", "plains & savanna"),
    (&["canyon", "badlands", "sand dune", "arid", "desert", "gurun", "ngarai"], "desert canyon red rock landscape", "desert & canyon"),
    (&["limestone cave", "cavern", "underground cave", "sinkhole", "cave", "gua"], "dark rocky cave cavern", "cave environment"),
    (&["peat bog", "swamp", "marsh", "wetland", "mangrove", "bayou", "rawa", "bakau"], "misty swamp wetland nature", "wetland & swamp"),
    (&["earthquake", "fault line", "mudslide", "landslide", "tectonic", "tsunami", "gempa"], "rocky mountain cliff coast", "tectonic & geological landscape"),
    (&["lightning", "thunderstorm", "hurricane", "cyclone", "monsoon", "storm clouds", "badai", "petir"], "dramatic storm lightning clouds", "weather & storm"),
    (&["wildfire", "forest fire", "burning forest", "ash cloud", "wildfires", "kebakaran hutan"], "forest fire smoke landscape", "wildfire & ash"),
    (&["mountain range", "mountain", "valley", "rocky cliff", "highlands", "gunung", "pegunungan", "tebing"], "dramatic mountain valley landscape", "mountain & valley"),
    (&["shoreline", "coastline", "coastal", "sea cliffs", "ocean waves", "pantai", "ombak"], "ocean waves rocky coast", "coastal waters"),
    (&["asteroid impact", "meteor impact", "asteroid", "meteor", "crater", "cosmos", "planet", "earth from space"], "asteroid meteor space impact", "planetary & crater"),
    (&["fossil", "excavation", "skeleton", "paleontology", "museum specimen", "dig site", "strata", "sediment", "fosil"], "dinosaur fossil skeleton museum", "fossil & paleontology"),
];

const BLOCKLIST_WORDS: &[&str] = &[
    // Off-topic birds / waterfowl
    "swan", "swans", "duck", "ducks", "mallard", "goose", "geese", "pigeon", "seagull", "gull",
    "flamingo", "heron", "pelican", "stork", "parrot", "chicken", "rooster", "turkey", "peacock",
    "cygnus", "anas", "anser",
    // Domestic / farm / pets
    "dog", "dogs", "puppy", "cat", "cats", "kitten", "cow", "cows", "cattle", "sheep", "lamb",
    "goat", "pig", "horse", "pony", "donkey", "pet", "pets", "farm", "barn", "pasture", "livestock",
    // Modern human / urban / park clutter
    "city", "town", "village", "street", "road", "highway", "bridge", "building", "house", "church",
    "cathedral", "castle", "hotel", "tower", "factory", "car", "cars", "truck", "bus", "train",
    "airplane", "airport", "boat", "ship", "yacht", "kayak", "canoe", "dock", "harbor", "harbour",
    "pier", "marina", "fence", "cage", "zoo", "aquarium", "enclosure", "park", "garden", "fountain",
    "bench", "sign", "signage", "plaque", "billboard", "tourist", "tourists", "person", "people",
    "crowd", "man", "woman", "child", "hiker", "swimmer", "tent", "camping", "selfie", "wedding",
    "portrait",
    // Non-photo / graphics / artifacts
    "map", "diagram", "chart", "graph", "logo", "flag", "stamp", "coin", "poster", "book",
    "cover", "magazine", "newspaper", "painting", "drawing", "illustration", "cartoon", "sketch",
    "engraving", "watercolor", "statue", "sculpture", "monument", "screenshot", "collage", "svg",
];

const BLOCKLIST_PHRASES: &[&str] = &["3d render", "clip art", "coat of arms", "aerial map", "oil on canvas"];

const GENERIC_QUERY_FILLER: &[&str] = &[
    "nature", "wildlife", "landscape", "aerial", "dramatic", "wild", "misty", "ancient",
];

const PREHISTORIC_SUFFIXES: &[&str] = &[
    "saurus", "odon", "therium", "cuta", "smilus", "raptor", "ceratops", "stega", "titan",
    "mimus", "venator", "suchus",
];

const PREHISTORIC_TERMS: &[&str] = &[
    "pter", "rex", "megalodon", "mammoth", "saber-toothed", "prehistoric", "extinct",
    "dinosaur", "cretaceous", "jurassic", "triassic", "miocene", "pleistocene", "oligocene",
    "eocene", "bite force", "jaw", "jaws", "skull", "fangs", "teeth", "claw", "claws",
    "ambush", "stalk", "prey", "predator", "carcass", "hunt",
];

const MODERN_COMPARISON_TERMS: &[&str] = &[
    "modern", "today", "today's", "living", "compared to", "compare", "than a", "like a",
    "larger than", "bigger than", "heavier than", "stronger than", "dibanding", "bandingkan",
    "saat ini",
];

const STOP_WORDS: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "into", "over", "under", "nearly",
    "about", "million", "years", "ago", "their", "they", "them", "these", "those", "could",
    "would", "should", "across", "around", "through", "between", "against", "before", "after",
    "during", "while", "where", "when", "which", "what", "how", "more", "most", "than",
    "then", "once", "only", "even", "still", "weighed", "tons", "feet", "meters", "pounds",
    "yang", "dan", "dari", "pada", "untuk", "dengan", "saat", "ketika", "juta", "tahun",
];

fn contains_phrase(haystack: &str, phrase: &str) -> bool {
    if phrase.contains(' ') {
        return haystack.contains(phrase);
    }
    haystack
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .any(|w| w == phrase)
}

fn looks_prehistoric_creature_focus(lower: &str) -> bool {
    if PREHISTORIC_TERMS.iter().any(|t| contains_phrase(lower, t)) {
        return true;
    }
    lower
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .any(|w| PREHISTORIC_SUFFIXES.iter().any(|suf| w.ends_with(suf)))
}

fn has_modern_comparison_cue(lower: &str) -> bool {
    MODERN_COMPARISON_TERMS.iter().any(|t| contains_phrase(lower, t))
}

/// Validates strict 16:9 HD landscape geometry so low-res, portrait, and ultra-thin banners are rejected.
pub fn is_good_landscape(w: u32, h: u32) -> bool {
    if w < 1200 || h < 675 {
        return false;
    }
    let ratio = w as f64 / h as f64;
    (1.35..=2.25).contains(&ratio)
}

/// Rejects irrelevant birds/waterfowl, domestic animals, modern urban clutter, and non-photo graphics
/// unless the user query explicitly asks for that term.
pub fn is_clean_documentary_text(haystack: &str, query: &str) -> bool {
    let lower_h = haystack.to_ascii_lowercase();
    let lower_q = query.to_ascii_lowercase();
    for phrase in BLOCKLIST_PHRASES {
        if lower_h.contains(phrase) && !lower_q.contains(phrase) {
            return false;
        }
    }
    for tok in lower_h.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if BLOCKLIST_WORDS.contains(&tok) && !contains_phrase(&lower_q, tok) {
            return false;
        }
    }
    true
}

fn significant_query_tokens(query: &str) -> Vec<String> {
    query
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| w.len() >= 3 && !GENERIC_QUERY_FILLER.contains(w))
        .map(String::from)
        .collect()
}

pub fn score_item(item: &StockItem, query: &str) -> i32 {
    let mut score = match (item.source.as_str(), item.media_type.as_str()) {
        ("Pexels", "video") => 45,
        ("Pexels", _) => 28,
        ("NASA", _) => 18,
        _ => 6,
    };
    let lower_title = item.title.to_ascii_lowercase();
    let tokens = significant_query_tokens(query);
    let mut matches = 0i32;
    for tok in &tokens {
        if contains_phrase(&lower_title, tok) {
            matches += 1;
        }
    }
    score += matches * 12;
    if item.height > 0 {
        let ratio = item.width as f64 / item.height as f64;
        if (1.60..=1.90).contains(&ratio) {
            score += 8;
        }
    }
    if item.width >= 1920 {
        score += 6;
    }
    if item.source == "Wikimedia" && matches == 0 {
        score -= 15;
    }
    score
}

/// Picks the top item only if it meets the auto-fill documentary relevance and quality bar.
pub fn pick_best_autofill<'a>(items: &'a [StockItem], query: &str) -> Option<&'a StockItem> {
    let tokens = significant_query_tokens(query);
    items
        .iter()
        .filter(|it| {
            let s = score_item(it, query);
            if it.source == "Pexels" {
                return s >= 28;
            }
            let lower_title = it.title.to_ascii_lowercase();
            let has_tok = tokens.iter().any(|tok| contains_phrase(&lower_title, tok));
            has_tok && s >= 18
        })
        .max_by_key(|it| score_item(it, query))
}

/// Classifies whether a narration shot suits real-world / modern comparison stock B-roll,
/// and extracts a clean English search query suitable for stock & public-domain APIs.
pub fn classify_shot(text: &str) -> ShotClass {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return ShotClass {
            broll: false,
            query: "dramatic nature landscape".into(),
            reason: "empty narration".into(),
        };
    }
    let prehistoric = looks_prehistoric_creature_focus(&lower);
    let modern_cmp = has_modern_comparison_cue(&lower);
    if !prehistoric || modern_cmp {
        for (terms, query, reason) in ANIMAL_CUES {
            if terms.iter().any(|t| contains_phrase(&lower, t)) {
                return ShotClass {
                    broll: true,
                    query: (*query).into(),
                    reason: (*reason).into(),
                };
            }
        }
    }
    for (terms, query, reason) in ENV_CUES {
        if terms.iter().any(|t| contains_phrase(&lower, t)) {
            return ShotClass {
                broll: true,
                query: (*query).into(),
                reason: (*reason).into(),
            };
        }
    }
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .map(|w| w.trim().to_ascii_lowercase())
        .filter(|w| w.len() >= 4 && !STOP_WORDS.contains(&w.as_str()))
        .take(3)
        .collect();
    let fallback = if words.is_empty() {
        "misty ancient forest landscape".into()
    } else {
        words.join(" ")
    };
    ShotClass {
        broll: false,
        query: fallback,
        reason: "creature / narrative focus (AI or Flow best; manual Stock search also available)".into(),
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout_connect(Duration::from_secs(12))
        .timeout_read(Duration::from_secs(20))
        .user_agent("TerraStudio/7.1 (+https://github.com/terra-studio)")
        .build()
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push_str("%20"),
            x => out.push_str(&format!("%{x:02X}")),
        }
    }
    out
}

pub fn allowed_download_host(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("").split(':').next().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    const EXACT: &[&str] = &[
        "videos.pexels.com",
        "images.pexels.com",
        "player.vimeo.com",
        "vod-progressive.akamaized.net",
        "upload.wikimedia.org",
        "images-assets.nasa.gov",
        "images-api.nasa.gov",
    ];
    EXACT.contains(&host.as_str())
        || host.ends_with(".pexels.com")
        || host.ends_with(".wikimedia.org")
        || host.ends_with(".nasa.gov")
}

pub fn is_commercial_safe_license(short: &str, usage_terms: &str) -> bool {
    let combined = format!("{} {}", short, usage_terms).to_ascii_lowercase();
    if combined.contains("non-commercial") || combined.contains("noncommercial") || combined.contains("-nc") || combined.contains("-nd") || combined.contains("fair use") || combined.contains("all rights reserved") {
        return false;
    }
    combined.contains("public domain")
        || combined.contains("pd")
        || combined.contains("cc0")
        || combined.contains("cc-by")
        || combined.contains("cc by")
        || combined.contains("cc-sa")
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fetch_pexels_videos(key: &str, query: &str, out: &mut Vec<StockItem>) -> Result<(), String> {
    let url = format!(
        "https://api.pexels.com/videos/search?query={}&orientation=landscape&per_page=8",
        urlencode(query)
    );
    let resp = agent()
        .get(&url)
        .set("Authorization", key)
        .call()
        .map_err(|e| format!("Pexels videos error: {e}"))?;
    let v: Value = resp.into_json().map_err(|e| format!("Pexels JSON error: {e}"))?;
    let Some(videos) = v["videos"].as_array() else {
        return Ok(());
    };
    for vid in videos {
        let vw = vid["width"].as_u64().unwrap_or(0) as u32;
        let vh = vid["height"].as_u64().unwrap_or(0) as u32;
        if !is_good_landscape(vw, vh) {
            continue;
        }
        let Some(files) = vid["video_files"].as_array() else {
            continue;
        };
        let best = files
            .iter()
            .filter(|f| {
                let fw = f["width"].as_u64().unwrap_or(0) as u32;
                let fh = f["height"].as_u64().unwrap_or(0) as u32;
                f["file_type"].as_str() == Some("video/mp4") && fw <= 2560 && is_good_landscape(fw, fh)
            })
            .max_by_key(|f| {
                let fw = f["width"].as_u64().unwrap_or(0);
                if fw == 1920 { 3000 } else if fw == 1280 { 2500 } else { fw }
            });
        let Some(file) = best else {
            continue;
        };
        let dl = file["link"].as_str().unwrap_or("");
        if !allowed_download_host(dl) {
            continue;
        }
        let id = vid["id"].as_u64().map(|x| x.to_string()).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let preview = vid["image"].as_str().unwrap_or("").to_string();
        let author = vid["user"]["name"].as_str().unwrap_or("Pexels Contributor").to_string();
        let page_url = vid["url"].as_str().unwrap_or("https://www.pexels.com").to_string();
        let dur = vid["duration"].as_f64();
        let title_slug = page_url
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("Stock video")
            .split('-')
            .filter(|s| !s.is_empty() && !s.chars().all(|c| c.is_ascii_digit()))
            .take(7)
            .collect::<Vec<_>>()
            .join(" ");
        let title = if title_slug.is_empty() { query.into() } else { title_slug };
        if !is_clean_documentary_text(&title, query) {
            continue;
        }
        out.push(StockItem {
            id: format!("pexels:v:{id}"),
            source: "Pexels".into(),
            media_type: "video".into(),
            title,
            query: query.into(),
            preview_url: preview,
            download_url: dl.into(),
            ext: "mp4".into(),
            width: file["width"].as_u64().unwrap_or(vw as u64) as u32,
            height: file["height"].as_u64().unwrap_or(vh as u64) as u32,
            duration: dur,
            author,
            license: "Pexels License (Free Commercial)".into(),
            page_url,
        });
    }
    Ok(())
}

fn fetch_pexels_photos(key: &str, query: &str, out: &mut Vec<StockItem>) -> Result<(), String> {
    let url = format!(
        "https://api.pexels.com/v1/search?query={}&orientation=landscape&per_page=6",
        urlencode(query)
    );
    let resp = agent()
        .get(&url)
        .set("Authorization", key)
        .call()
        .map_err(|e| format!("Pexels photos error: {e}"))?;
    let v: Value = resp.into_json().map_err(|e| format!("Pexels JSON error: {e}"))?;
    let Some(photos) = v["photos"].as_array() else {
        return Ok(());
    };
    for p in photos {
        let w = p["width"].as_u64().unwrap_or(0) as u32;
        let h = p["height"].as_u64().unwrap_or(0) as u32;
        if !is_good_landscape(w, h) {
            continue;
        }
        let dl = p["src"]["large2x"]
            .as_str()
            .or_else(|| p["src"]["large"].as_str())
            .unwrap_or("");
        if !allowed_download_host(dl) {
            continue;
        }
        let id = p["id"].as_u64().map(|x| x.to_string()).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let title: String = p["alt"].as_str().filter(|s| !s.is_empty()).unwrap_or(query).chars().take(90).collect();
        if !is_clean_documentary_text(&title, query) {
            continue;
        }
        out.push(StockItem {
            id: format!("pexels:i:{id}"),
            source: "Pexels".into(),
            media_type: "image".into(),
            title,
            query: query.into(),
            preview_url: p["src"]["medium"].as_str().unwrap_or(dl).into(),
            download_url: dl.into(),
            ext: "jpg".into(),
            width: w,
            height: h,
            duration: None,
            author: p["photographer"].as_str().unwrap_or("Pexels Contributor").into(),
            license: "Pexels License (Free Commercial)".into(),
            page_url: p["url"].as_str().unwrap_or("https://www.pexels.com").into(),
        });
    }
    Ok(())
}

fn fetch_wikimedia(query: &str, out: &mut Vec<StockItem>) -> Result<(), String> {
    let url = format!(
        "https://commons.wikimedia.org/w/api.php?action=query&generator=search&gsrnamespace=6&gsrlimit=12&gsrsearch={}&prop=imageinfo&iiprop=url|size|mime|extmetadata&iiurlwidth=1920&format=json",
        urlencode(&format!("{query} filetype:bitmap"))
    );
    let resp = agent().get(&url).call().map_err(|e| format!("Wikimedia error: {e}"))?;
    let v: Value = resp.into_json().map_err(|e| format!("Wikimedia JSON error: {e}"))?;
    let Some(pages) = v["query"]["pages"].as_object() else {
        return Ok(());
    };
    for (pid, page) in pages {
        let Some(info) = page["imageinfo"].as_array().and_then(|a| a.first()) else {
            continue;
        };
        let mime = info["mime"].as_str().unwrap_or("");
        let ext = match mime {
            "image/jpeg" => "jpg",
            "image/png" => "png",
            _ => continue,
        };
        let w = info["thumbwidth"].as_u64().or_else(|| info["width"].as_u64()).unwrap_or(0) as u32;
        let h = info["thumbheight"].as_u64().or_else(|| info["height"].as_u64()).unwrap_or(0) as u32;
        if !is_good_landscape(w, h) {
            continue;
        }
        let meta = &info["extmetadata"];
        let lic = meta["LicenseShortName"]["value"].as_str().unwrap_or("");
        let usage = meta["UsageTerms"]["value"].as_str().unwrap_or("");
        if !is_commercial_safe_license(lic, usage) {
            continue;
        }
        let dl = info["thumburl"].as_str().or_else(|| info["url"].as_str()).unwrap_or("");
        if !allowed_download_host(dl) {
            continue;
        }
        let raw_title = page["title"].as_str().unwrap_or("Wikimedia media");
        let clean_title = raw_title
            .trim_start_matches("File:")
            .rsplit_once('.')
            .map(|(a, _)| a)
            .unwrap_or(raw_title)
            .replace('_', " ")
            .chars()
            .take(80)
            .collect::<String>();
        let desc = strip_html_tags(meta["ImageDescription"]["value"].as_str().unwrap_or(""));
        let cats = strip_html_tags(meta["Categories"]["value"].as_str().unwrap_or(""));
        let combined_text = format!("{clean_title} {desc} {cats}");
        if !is_clean_documentary_text(&combined_text, query) {
            continue;
        }
        let artist = strip_html_tags(meta["Artist"]["value"].as_str().unwrap_or("Wikimedia Commons"));
        let author = if artist.is_empty() { "Wikimedia Commons".into() } else { artist.chars().take(60).collect() };
        out.push(StockItem {
            id: format!("wiki:{pid}"),
            source: "Wikimedia".into(),
            media_type: "image".into(),
            title: clean_title,
            query: query.into(),
            preview_url: dl.into(),
            download_url: dl.into(),
            ext: ext.into(),
            width: w,
            height: h,
            duration: None,
            author,
            license: if lic.is_empty() { "Public domain / CC".into() } else { lic.into() },
            page_url: info["descriptionurl"].as_str().unwrap_or("https://commons.wikimedia.org").into(),
        });
    }
    Ok(())
}

fn fetch_nasa(query: &str, out: &mut Vec<StockItem>) -> Result<(), String> {
    let url = format!(
        "https://images-api.nasa.gov/search?q={}&media_type=image&page_size=6",
        urlencode(query)
    );
    let resp = agent().get(&url).call().map_err(|e| format!("NASA API error: {e}"))?;
    let v: Value = resp.into_json().map_err(|e| format!("NASA JSON error: {e}"))?;
    let Some(items) = v["collection"]["items"].as_array() else {
        return Ok(());
    };
    for it in items {
        let Some(d) = it["data"].as_array().and_then(|a| a.first()) else {
            continue;
        };
        let Some(link) = it["links"].as_array().and_then(|a| {
            a.iter().find(|l| l["render"].as_str() == Some("image") && l["href"].as_str().is_some())
        }) else {
            continue;
        };
        let preview = link["href"].as_str().unwrap_or("");
        if !allowed_download_host(preview) {
            continue;
        }
        let nasa_id = d["nasa_id"].as_str().unwrap_or("");
        if nasa_id.is_empty() {
            continue;
        }
        let title = d["title"].as_str().unwrap_or(query).chars().take(80).collect::<String>();
        let desc = d["description"].as_str().unwrap_or("");
        if !is_clean_documentary_text(&format!("{title} {desc}"), query) {
            continue;
        }
        let dl = preview.replace("~thumb.", "~medium.");
        let final_dl = if allowed_download_host(&dl) { dl } else { preview.to_string() };
        out.push(StockItem {
            id: format!("nasa:{nasa_id}"),
            source: "NASA".into(),
            media_type: "image".into(),
            title,
            query: query.into(),
            preview_url: preview.into(),
            download_url: final_dl,
            ext: "jpg".into(),
            width: 1280,
            height: 720,
            duration: None,
            author: d["center"].as_str().unwrap_or("NASA").into(),
            license: "NASA Public Domain".into(),
            page_url: format!("https://images.nasa.gov/details/{}", urlencode(nasa_id)),
        });
    }
    Ok(())
}

pub fn search(pexels_key: &str, query: &str, media_pref: &str, exclude: &HashSet<String>) -> Result<Vec<StockItem>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("Search query is empty.".into());
    }
    let mut items = Vec::new();
    let mut errs = Vec::new();

    if !pexels_key.trim().is_empty() {
        if media_pref != "image" {
            if let Err(e) = fetch_pexels_videos(pexels_key.trim(), q, &mut items) {
                errs.push(e);
            }
        }
        if media_pref != "video" {
            if let Err(e) = fetch_pexels_photos(pexels_key.trim(), q, &mut items) {
                errs.push(e);
            }
        }
    }

    if media_pref != "video" {
        if let Err(e) = fetch_wikimedia(q, &mut items) {
            errs.push(e);
        }
        let lq = q.to_ascii_lowercase();
        let nasa_fit = ["volcano", "lava", "glacier", "arctic", "ocean", "storm", "asteroid", "meteor", "space", "mountain", "river", "desert", "forest fire"]
            .iter()
            .any(|k| lq.contains(k));
        if nasa_fit || items.len() < 4 {
            if let Err(e) = fetch_nasa(q, &mut items) {
                errs.push(e);
            }
        }
    }

    let mut seen = HashSet::new();
    items.retain(|x| !exclude.contains(&x.id) && seen.insert(x.id.clone()));
    items.sort_by_key(|x| -score_item(x, q));
    items.truncate(12);

    if items.is_empty() && !errs.is_empty() {
        return Err(errs[0].clone());
    }
    Ok(items)
}

/// Non-destructively archives every shot file logged in `07 Upload/stock-credits.txt` into `_removed/`,
/// archives `stock-credits.txt` itself, and clears `.stock-used.json`.
pub fn clear_stock_files(vdir: &Path) -> Result<Value, String> {
    let up_dir = vdir.join(video::SUBS[6]);
    let cred_path = up_dir.join("stock-credits.txt");
    let used_path = up_dir.join(".stock-used.json");
    let mut slugs: HashSet<String> = HashSet::new();
    if let Ok(text) = fs::read_to_string(&cred_path) {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Shot ") {
                if let Some((slug, _)) = rest.split_once(" | ") {
                    let s: String = slug
                        .trim()
                        .replace('.', "-")
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                        .collect();
                    if !s.is_empty() {
                        slugs.insert(s);
                    }
                }
            }
        }
    }

    let mut removed = Vec::new();
    for slug in &slugs {
        for sub in [video::SUBS[2], video::SUBS[3]] {
            let sdir = vdir.join(sub);
            for ext in ["jpg", "jpeg", "png", "webp", "mp4", "mov", "m4v"] {
                let fname = format!("shot-{slug}.{ext}");
                let src = sdir.join(&fname);
                if src.is_file() {
                    let rem_dir = sdir.join("_removed");
                    fs::create_dir_all(&rem_dir).map_err(|e| format!("Could not create _removed: {}", video::why(&e)))?;
                    let dst = video::free_path(&rem_dir, &fname, |p| p.exists());
                    fs::rename(&src, &dst).map_err(|e| format!("Could not archive {fname}: {}", video::why(&e)))?;
                    removed.push(format!("{sub}/{fname}"));
                }
            }
        }
    }

    if cred_path.is_file() {
        let rem_dir = up_dir.join("_removed");
        if fs::create_dir_all(&rem_dir).is_ok() {
            let dst = video::free_path(&rem_dir, "stock-credits.txt", |p| p.exists());
            let _ = fs::rename(&cred_path, &dst);
        }
    }
    if used_path.is_file() {
        let _ = fs::remove_file(&used_path);
    }

    Ok(json!({
        "ok": true,
        "removed": removed,
        "count": removed.len(),
    }))
}

pub fn load_used_ids(vdir: &Path) -> HashSet<String> {
    let path = vdir.join(video::SUBS[6]).join(".stock-used.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

fn record_credit_and_used(vdir: &Path, shot_slug: &str, item: &StockItem) {
    let up_dir = vdir.join(video::SUBS[6]);
    if fs::create_dir_all(&up_dir).is_err() {
        return;
    }
    let used_path = up_dir.join(".stock-used.json");
    let mut used: Vec<String> = fs::read_to_string(&used_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if !used.iter().any(|x| x == &item.id) {
        used.push(item.id.clone());
        if let Ok(bytes) = serde_json::to_vec_pretty(&used) {
            let _ = write_atomic(&used_path, &bytes);
        }
    }
    let cred_path = up_dir.join("stock-credits.txt");
    let existing = fs::read_to_string(&cred_path).unwrap_or_default();
    let marker = format!("[{}]", item.id);
    if !existing.contains(&marker) {
        let line = format!(
            "Shot {shot_slug} | {} ({}) by {} | {} | {} {}\n",
            item.title, item.source, item.author, item.license, item.page_url, marker
        );
        let next = if existing.is_empty() {
            format!("Terra Studio Stock & Public-Domain Attribution\n==============================================\n{line}")
        } else {
            format!("{existing}{line}")
        };
        let _ = write_atomic(&cred_path, next.as_bytes());
    }
}

fn validate_magic(ext: &str, bytes: &[u8]) -> Result<(), String> {
    match ext {
        "mp4" => {
            if bytes.len() < 12 || !bytes[..16.min(bytes.len())].windows(4).any(|w| w == b"ftyp") {
                return Err("Downloaded video is not a valid MP4 file.".into());
            }
        }
        "jpg" | "jpeg" => {
            if bytes.len() < 4 || !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                return Err("Downloaded image is not a valid JPEG file.".into());
            }
        }
        "png" => {
            if bytes.len() < 8 || !bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
                return Err("Downloaded image is not a valid PNG file.".into());
            }
        }
        _ => return Err("Unsupported stock file format.".into()),
    }
    Ok(())
}

/// Downloads a verified stock image or MP4 clip into `03 Images` or `04 Video clips` as `shot-{slug}.{ext}`,
/// clears conflicting `shot-{slug}.*` files, archives replaced `clip-{slug}.*` clips, and logs attribution.
pub fn download_for_shot(vdir: &Path, shot_slug: &str, item: &StockItem) -> Result<Value, String> {
    if !allowed_download_host(&item.download_url) {
        return Err("Blocked unverified stock download URL.".into());
    }
    let ext = item.ext.trim().to_ascii_lowercase();
    let is_vid = ext == "mp4";
    let is_img = matches!(ext.as_str(), "jpg" | "jpeg" | "png");
    if !is_vid && !is_img {
        return Err(format!("Unsupported stock format: {ext}"));
    }
    let max_bytes = if is_vid { MAX_VID_BYTES } else { MAX_IMG_BYTES };
    let resp = agent()
        .get(&item.download_url)
        .call()
        .map_err(|e| format!("Could not download stock media: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Failed reading stock media: {e}"))?;
    if bytes.is_empty() || bytes.len() as u64 > max_bytes {
        return Err("Stock media is empty or exceeds size limit.".into());
    }
    validate_magic(&ext, &bytes)?;

    let sub = if is_vid { video::SUBS[3] } else { video::SUBS[2] };
    let dest_dir = vdir.join(sub);
    fs::create_dir_all(&dest_dir).map_err(|e| format!("Could not open {sub}: {}", video::why(&e)))?;

    for old_sub in [video::SUBS[2], video::SUBS[3]] {
        let d0 = vdir.join(old_sub);
        for old_ext in ["jpg", "jpeg", "png", "webp", "mp4", "mov", "m4v"] {
            let p0 = d0.join(format!("shot-{shot_slug}.{old_ext}"));
            if p0.is_file() {
                let _ = fs::remove_file(&p0);
            }
        }
    }
    let cdir = vdir.join(video::SUBS[3]);
    for old_ext in ["mp4", "mov", "m4v"] {
        let cp = cdir.join(format!("clip-{shot_slug}.{old_ext}"));
        if cp.is_file() {
            let rep = cdir.join("_replaced");
            if fs::create_dir_all(&rep).is_ok() {
                let dst = video::free_path(&rep, &format!("clip-{shot_slug}.{old_ext}"), |p| p.exists());
                let _ = fs::rename(&cp, &dst);
            }
        }
    }

    let fname = format!("shot-{shot_slug}.{ext}");
    write_atomic(&dest_dir.join(&fname), &bytes).map_err(|e| format!("Could not save {fname}: {}", video::why(&e)))?;
    record_credit_and_used(vdir, shot_slug, item);

    Ok(json!({
        "ok": true,
        "file": fname,
        "sub": sub,
        "source": item.source,
        "media_type": item.media_type,
        "title": item.title,
        "query": item.query,
        "license": item.license,
        "credit_file": format!("{}/stock-credits.txt", video::SUBS[6]),
        "bytes": bytes.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("terra-stock-{tag}-{n}"));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn classify_volcano_water_modern_animal_and_extinct() {
        let c1 = classify_shot("When a supervolcano erupted across prehistoric Java, rivers boiled in ash.");
        assert!(c1.broll);
        assert_eq!(c1.query, "volcano lava eruption");

        let c2 = classify_shot("Even a massive modern African lion could not match its bite force.");
        assert!(c2.broll);
        assert_eq!(c2.query, "african lion wildlife");

        let c3 = classify_shot("Bandingkan ukurannya dengan gunung meletus dan sungai purba yang tenang.");
        assert!(c3.broll);

        let c4 = classify_shot("Sixty-six million years ago, an Ankylosaurus weighed nearly eight tons.");
        assert!(!c4.broll);
        assert!(!c4.query.is_empty());
    }

    #[test]
    fn allowed_download_host_blocks_ssrf() {
        assert!(allowed_download_host("https://videos.pexels.com/video-files/123/hd.mp4"));
        assert!(allowed_download_host("https://upload.wikimedia.org/wikipedia/commons/a/b/File.jpg"));
        assert!(allowed_download_host("https://images-assets.nasa.gov/image/GSFC_01/test~medium.jpg"));
        assert!(!allowed_download_host("http://videos.pexels.com/insecure.mp4"));
        assert!(!allowed_download_host("https://127.0.0.1:8080/secret.jpg"));
        assert!(!allowed_download_host("https://evil.example.com/pexels.com/fake.mp4"));
    }

    #[test]
    fn commercial_safe_license_filter() {
        assert!(is_commercial_safe_license("Public domain", "Public domain"));
        assert!(is_commercial_safe_license("CC0", "No copyright"));
        assert!(is_commercial_safe_license("CC BY 4.0", "Attribution"));
        assert!(!is_commercial_safe_license("CC BY-NC-SA 3.0", "Non-commercial"));
        assert!(!is_commercial_safe_license("Copyrighted", "All rights reserved"));
    }

    #[test]
    fn credits_and_used_ids_deduplicate() {
        let dir = tmp_dir("cred");
        let item = StockItem {
            id: "wiki:12345".into(),
            source: "Wikimedia".into(),
            media_type: "image".into(),
            title: "Mount Bromo eruption".into(),
            query: "volcano".into(),
            preview_url: "https://upload.wikimedia.org/a.jpg".into(),
            download_url: "https://upload.wikimedia.org/a.jpg".into(),
            ext: "jpg".into(),
            width: 1920,
            height: 1080,
            duration: None,
            author: "Jane Doe".into(),
            license: "CC BY 4.0".into(),
            page_url: "https://commons.wikimedia.org/wiki/File:Bromo.jpg".into(),
        };
        record_credit_and_used(&dir, "1-1", &item);
        record_credit_and_used(&dir, "1-2", &item);
        let used = load_used_ids(&dir);
        assert_eq!(used.len(), 1);
        assert!(used.contains("wiki:12345"));
        let cred = fs::read_to_string(dir.join(video::SUBS[6]).join("stock-credits.txt")).unwrap();
        assert_eq!(cred.matches("[wiki:12345]").count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn documentary_cleanliness_rejects_swans_city_and_diagrams() {
        assert!(!is_clean_documentary_text("Mute swan on a calm river in city park", "wild river forest rapids"));
        assert!(!is_clean_documentary_text("City bridge over river with boats", "wild river forest rapids"));
        assert!(!is_clean_documentary_text("Fossil distribution map diagram of Miocene basin", "dinosaur fossil skeleton museum"));
        assert!(is_clean_documentary_text("Wild river rapids in misty ancient temperate rainforest", "wild river forest rapids"));
        assert!(is_clean_documentary_text("Mute swan swimming at dawn", "swan lake wildlife"));
    }

    #[test]
    fn landscape_geometry_filter_requires_hd_widescreen() {
        assert!(!is_good_landscape(800, 600));
        assert!(!is_good_landscape(1080, 1920));
        assert!(!is_good_landscape(2400, 400));
        assert!(!is_good_landscape(1199, 700));
        assert!(is_good_landscape(1920, 1080));
        assert!(is_good_landscape(1280, 720));
    }

    #[test]
    fn autofill_quality_gate_rejects_unrelated_wikimedia() {
        let unrelated = StockItem {
            id: "wiki:999".into(),
            source: "Wikimedia".into(),
            media_type: "image".into(),
            title: "Random summer pond in countryside".into(),
            query: "volcano lava eruption".into(),
            preview_url: "https://upload.wikimedia.org/x.jpg".into(),
            download_url: "https://upload.wikimedia.org/x.jpg".into(),
            ext: "jpg".into(),
            width: 1920,
            height: 1080,
            duration: None,
            author: "A".into(),
            license: "CC0".into(),
            page_url: "https://commons.wikimedia.org/wiki/File:X.jpg".into(),
        };
        assert!(pick_best_autofill(&[unrelated.clone()], "volcano lava eruption").is_none());

        let relevant = StockItem {
            id: "wiki:1000".into(),
            source: "Wikimedia".into(),
            media_type: "image".into(),
            title: "Mount Kilauea volcano lava eruption at dusk".into(),
            ..unrelated
        };
        assert_eq!(pick_best_autofill(&[relevant], "volcano lava eruption").map(|x| x.id.as_str()), Some("wiki:1000"));
    }

    #[test]
    fn classify_shot_avoids_false_positives_on_creature_action() {
        let c1 = classify_shot("The sheer impact of its bite shattered heavy bone.");
        assert!(!c1.broll);

        let c2 = classify_shot("A prehistoric lion-sized hunter stalked prey in darkness.");
        assert!(!c2.broll);
    }

    #[test]
    fn clear_stock_files_archives_to_removed() {
        let dir = tmp_dir("clear");
        let img_dir = dir.join(video::SUBS[2]);
        fs::create_dir_all(&img_dir).unwrap();
        fs::write(img_dir.join("shot-1-2.jpg"), b"fakejpg").unwrap();
        let item = StockItem {
            id: "wiki:777".into(),
            source: "Wikimedia".into(),
            media_type: "image".into(),
            title: "Volcanic crater".into(),
            query: "volcano".into(),
            preview_url: "https://upload.wikimedia.org/v.jpg".into(),
            download_url: "https://upload.wikimedia.org/v.jpg".into(),
            ext: "jpg".into(),
            width: 1920,
            height: 1080,
            duration: None,
            author: "Author".into(),
            license: "CC0".into(),
            page_url: "https://commons.wikimedia.org/wiki/File:V.jpg".into(),
        };
        record_credit_and_used(&dir, "1-2", &item);
        let res = clear_stock_files(&dir).unwrap();
        assert_eq!(res["count"].as_u64(), Some(1));
        assert!(!img_dir.join("shot-1-2.jpg").exists());
        assert!(img_dir.join("_removed").join("shot-1-2.jpg").exists());
        assert!(!dir.join(video::SUBS[6]).join(".stock-used.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
