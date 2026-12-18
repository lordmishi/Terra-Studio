// Google Gemini 3.8 Flash TTS + Voice Design API integration (REST v1beta).
// Supports Voice Design (POST /v1beta/voices), listing/deleting custom voices,
// and expressive speech synthesis (POST /v1beta/interactions) with optional style steering.
use super::*;
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const DEFAULT_MODEL: &str = "gemini-3.8-flash-tts";
pub const MODELS: [(&str, &str); 2] = [
    ("gemini-3.8-flash-tts", "Gemini 3.8 Flash TTS (best quality)"),
    ("gemini-3.8-flash-lite-tts", "Gemini 3.8 Flash-Lite TTS (faster, lower cost)"),
];
const PREBUILT: [(&str, &str); 6] = [
    ("Charon", "Informative, deep documentary narrator"),
    ("Fenrir", "Excitable, rich storytelling voice"),
    ("Kore", "Firm, clear documentary narrator"),
    ("Zephyr", "Bright, articulate voice"),
    ("Puck", "Upbeat, conversational voice"),
    ("Aoede", "Warm, calm narrative voice"),
];
const CHUNK_CHARS: usize = 900;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn is_active(c: &Config) -> bool {
    c.voice_provider == "gemini"
}

pub fn api_key(c: &Config) -> String {
    if !c.gemini_key.trim().is_empty() {
        c.gemini_key.trim().to_string()
    } else {
        c.image_key.trim().to_string()
    }
}

pub fn model(c: &Config) -> String {
    if c.gemini_tts_model.trim().is_empty() {
        DEFAULT_MODEL.to_string()
    } else {
        c.gemini_tts_model.trim().to_string()
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(300))
        .build()
}

fn friendly(code: u16, body: &str) -> String {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| body.chars().take(280).collect());
    match code {
        0 => format!("Could not reach Google Gemini TTS. Check your internet connection. ({msg})"),
        400 => format!("Gemini TTS rejected the request: {msg}"),
        401 | 403 => format!("Gemini API key was rejected for TTS/Voices. Check Settings > AI key. ({msg})"),
        404 => format!("Gemini TTS voice or model was not found: {msg}"),
        429 => "Gemini TTS rate limit reached. Wait a moment and try again.".into(),
        500..=599 => "Google Gemini TTS servers are busy. Try again shortly.".into(),
        _ => format!("Gemini TTS failed (HTTP {code}): {msg}"),
    }
}

fn parse_resp(res: Result<ureq::Response, ureq::Error>) -> Result<Value, String> {
    match res {
        Ok(r) => r.into_json::<Value>().map_err(|e| format!("Invalid JSON from Gemini TTS: {e}")),
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            Err(friendly(code, &body))
        }
        Err(e) => Err(friendly(0, &e.to_string())),
    }
}

/// Lists saved designed ("prompted") voices in the user's Gemini project, plus prebuilt studio voices.
pub fn list_voices(key: &str) -> Result<Value, String> {
    if key.trim().is_empty() {
        return Err("Set your Gemini API key in Settings > AI provider first.".into());
    }
    let url = format!("{BASE}/voices?type=prompted");
    let v = parse_resp(agent().get(&url).set("x-goog-api-key", key).call())?;
    let mut designed = Vec::new();
    for item in v["voices"].as_array().into_iter().flatten() {
        let id = item["id"].as_str().or_else(|| item["name"].as_str()).unwrap_or("").trim();
        if id.is_empty() {
            continue;
        }
        let name = item["display_name"]
            .as_str()
            .or_else(|| item["displayName"].as_str())
            .unwrap_or(id);
        let lang = item["language_code"]
            .as_str()
            .or_else(|| item["languageCode"].as_str())
            .unwrap_or("");
        let gender = item["gender"].as_str().unwrap_or("");
        let desc = [gender, lang].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        designed.push(json!({
            "id": id,
            "name": name,
            "desc": if desc.is_empty() { "Designed voice".into() } else { format!("Designed · {desc}") },
            "kind": "prompted"
        }));
    }
    let mut voices = designed;
    for (id, desc) in PREBUILT {
        voices.push(json!({
            "id": id,
            "name": id,
            "desc": format!("Prebuilt · {desc}"),
            "kind": "prebuilt"
        }));
    }
    let models: Vec<Value> = MODELS.iter().map(|(id, name)| json!({"id": id, "name": name})).collect();
    Ok(json!({ "voices": voices, "models": models }))
}

/// Creates a persistent custom voice via Gemini Voice Design (POST /v1beta/voices) and returns its ID + WAV preview.
pub fn design_voice(
    key: &str,
    model_id: &str,
    display_name: &str,
    gender: &str,
    language_code: &str,
    prompt: &str,
) -> Result<Value, String> {
    if key.trim().is_empty() {
        return Err("Set your Gemini API key in Settings > AI provider first.".into());
    }
    if display_name.trim().is_empty() || prompt.trim().is_empty() {
        return Err("Enter both a voice name and a voice description.".into());
    }
    let m = if model_id.trim().is_empty() { DEFAULT_MODEL } else { model_id.trim() };
    let body = json!({
        "store": true,
        "voice": {
            "model": m,
            "type": "prompted",
            "display_name": display_name.trim(),
            "gender": if gender.trim().is_empty() { "male" } else { gender.trim() },
            "language_code": if language_code.trim().is_empty() { "en-US" } else { language_code.trim() },
            "prompted": {
                "input": prompt.trim()
            }
        }
    });
    let url = format!("{BASE}/voices");
    let v = parse_resp(agent().post(&url).set("x-goog-api-key", key).send_json(body))?;
    let id = v["id"]
        .as_str()
        .or_else(|| v["name"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if id.is_empty() {
        return Err("Gemini Voice Design did not return a voice ID.".into());
    }
    let sample_data = v["sample_audio"]["data"]
        .as_str()
        .or_else(|| v["sampleAudio"]["data"].as_str())
        .unwrap_or("");
    let sample_mime = v["sample_audio"]["mime_type"]
        .as_str()
        .or_else(|| v["sampleAudio"]["mimeType"].as_str())
        .unwrap_or("audio/wav");
    Ok(json!({
        "id": id,
        "name": display_name.trim(),
        "sample_audio": sample_data,
        "sample_mime": sample_mime,
    }))
}

pub fn delete_voice(key: &str, id: &str) -> Result<(), String> {
    if key.trim().is_empty() {
        return Err("Set your Gemini API key in Settings > AI provider first.".into());
    }
    let clean = id.trim();
    if clean.is_empty() || !clean.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
        return Err("Invalid voice ID.".into());
    }
    let url = format!("{BASE}/voices/{clean}");
    match agent().delete(&url).set("x-goog-api-key", key).call() {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, r)) => Err(friendly(code, &r.into_string().unwrap_or_default())),
        Err(e) => Err(friendly(0, &e.to_string())),
    }
}

fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    const TABLE: [i8; 128] = {
        let mut t = [-1i8; 128];
        let mut i = 0u8;
        while i < 26 {
            t[(b'A' + i) as usize] = i as i8;
            t[(b'a' + i) as usize] = (i + 26) as i8;
            i += 1;
        }
        let mut d = 0u8;
        while d < 10 {
            t[(b'0' + d) as usize] = (d + 52) as i8;
            d += 1;
        }
        t[b'+' as usize] = 62;
        t[b'/' as usize] = 63;
        t[b'-' as usize] = 62;
        t[b'_' as usize] = 63;
        t
    };
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in s.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        if b >= 128 || TABLE[b as usize] < 0 {
            return Err("Invalid base64 audio payload from Gemini TTS.".into());
        }
        buf = (buf << 6) | (TABLE[b as usize] as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn split_chunks(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for para in text.split('\n') {
        let p = para.trim();
        if p.is_empty() {
            continue;
        }
        if cur.chars().count() + p.chars().count() < CHUNK_CHARS {
            if !cur.is_empty() {
                cur.push('\n');
            }
            cur.push_str(p);
            continue;
        }
        for sent in p.split_inclusive(['.', '!', '?']) {
            let s = sent.trim();
            if s.is_empty() {
                continue;
            }
            if !cur.is_empty() && cur.chars().count() + s.chars().count() + 1 > CHUNK_CHARS {
                out.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(s);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// Concatenates one or more PCM WAV buffers (same format) into a single valid WAV buffer.
pub fn concat_wav(parts: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    if parts.is_empty() {
        return Err("No audio chunks returned from Gemini TTS.".into());
    }
    if parts.len() == 1 {
        return Ok(parts[0].clone());
    }
    let mut fmt_chunk: Option<Vec<u8>> = None;
    let mut pcm = Vec::new();
    for b in parts {
        if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
            return Err("Gemini TTS returned non-WAV audio chunk.".into());
        }
        let mut i = 12usize;
        while i + 8 <= b.len() {
            let id = &b[i..i + 4];
            let sz = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap_or([0; 4])) as usize;
            let end = (i + 8 + sz).min(b.len());
            if id == b"fmt " && fmt_chunk.is_none() {
                fmt_chunk = Some(b[i..end].to_vec());
            } else if id == b"data" {
                pcm.extend_from_slice(&b[i + 8..end]);
            }
            i = i + 8 + sz + (sz & 1);
        }
    }
    let fmt = fmt_chunk.ok_or("Missing WAV fmt chunk.")?;
    let mut out = Vec::with_capacity(12 + fmt.len() + 8 + pcm.len());
    let riff_size = (4 + fmt.len() + 8 + pcm.len()) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(&fmt);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(&pcm);
    Ok(out)
}

fn find_ffmpeg() -> Option<PathBuf> {
    let mut cmd = Command::new("where");
    cmd.arg("ffmpeg").stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            if let Some(first) = String::from_utf8_lossy(&out.stdout).lines().next() {
                let p = PathBuf::from(first.trim());
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn wav_to_mp3(wav: &[u8]) -> Option<Vec<u8>> {
    let ff = find_ffmpeg()?;
    let tmp = std::env::temp_dir().join(format!("terra-gtts-{}", now()));
    let _ = fs::create_dir_all(&tmp);
    let inp = tmp.join("in.wav");
    let outp = tmp.join("out.mp3");
    if fs::write(&inp, wav).is_err() {
        let _ = fs::remove_dir_all(&tmp);
        return None;
    }
    let mut cmd = Command::new(ff);
    cmd.args(["-y", "-i"])
        .arg(&inp)
        .args(["-codec:a", "libmp3lame", "-b:a", "192k"])
        .arg(&outp)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let ok = cmd.status().is_ok_and(|s| s.success());
    let bytes = if ok { fs::read(&outp).ok() } else { None };
    let _ = fs::remove_dir_all(&tmp);
    bytes
}

fn synth_chunk(key: &str, model_id: &str, voice: &str, style: &str, text: &str) -> Result<Vec<u8>, String> {
    let mut item = json!({ "type": "text", "text": text });
    if !style.trim().is_empty() {
        item["annotations"] = json!([{
            "type": "speech_metadata",
            "style": style.trim(),
        }]);
    }
    let body = json!({
        "model": model_id,
        "input": [{
            "type": "user_input",
            "content": [item],
        }],
        "response_format": { "type": "audio" },
        "generation_config": {
            "speech_config": [{ "voice": voice }],
        },
    });
    let url = format!("{BASE}/interactions");
    let v = parse_resp(agent().post(&url).set("x-goog-api-key", key).send_json(body))?;
    let b64 = v["output_audio"]["data"]
        .as_str()
        .or_else(|| v["outputAudio"]["data"].as_str())
        .or_else(|| {
            v["outputs"]
                .as_array()
                .and_then(|a| a.iter().find_map(|x| x["data"].as_str()))
        })
        .ok_or("Gemini TTS response contained no audio data.")?;
    b64_decode(b64)
}

pub fn speak_act(c: &Config, text: &str, style_override: &str) -> Result<(voicestudio::ActAudio, &'static str), String> {
    let key = api_key(c);
    if key.is_empty() {
        return Err("Set your Gemini API key in Settings > AI provider first.".into());
    }
    let voice = c.gemini_tts_voice.trim();
    if voice.is_empty() {
        return Err("Choose or design a Gemini voice in Settings > Voice over first.".into());
    }
    let m = model(c);
    let style = if !style_override.trim().is_empty() {
        style_override.trim()
    } else {
        c.gemini_tts_style.trim()
    };
    let spoken_text = eleven::apply_pronunciations(text, &c.pronunciations);
    let parts_txt = split_chunks(&spoken_text);
    let mut wavs = Vec::with_capacity(parts_txt.len());
    for part in &parts_txt {
        let mut best = synth_chunk(&key, &m, voice, style, part)?;
        let mut best_s = edit::wav_info(&best, best.len() as u64).map(|(s, _, _)| s).unwrap_or(0.0);
        if eleven::is_truncated(part, best_s) {
            // Retry once; if still cut short and long enough, split in half so Gemini finishes every word.
            if let Ok(retry) = synth_chunk(&key, &m, voice, style, part) {
                let rs = edit::wav_info(&retry, retry.len() as u64).map(|(s, _, _)| s).unwrap_or(0.0);
                if rs > best_s {
                    best = retry;
                    best_s = rs;
                }
            }
            if eleven::is_truncated(part, best_s) && part.chars().count() > 220 {
                let mut mid = part.len() / 2;
                while mid > 0 && !part.is_char_boundary(mid) {
                    mid -= 1;
                }
                let split_at = part[..mid].rfind(['.', '!', '?', ';', ',']).map(|p| p + 1)
                    .or_else(|| part[..mid].rfind(' '))
                    .unwrap_or(mid);
                let (a, b) = (part[..split_at].trim(), part[split_at..].trim());
                if !a.is_empty() && !b.is_empty() {
                    if let (Ok(wa), Ok(wb)) = (synth_chunk(&key, &m, voice, style, a), synth_chunk(&key, &m, voice, style, b)) {
                        if let Ok(joined) = concat_wav(&[wa, wb]) {
                            let js = edit::wav_info(&joined, joined.len() as u64).map(|(s, _, _)| s).unwrap_or(0.0);
                            if js > best_s {
                                best = joined;
                            }
                        }
                    }
                }
            }
        }
        wavs.push(best);
    }
    let wav = concat_wav(&wavs)?;
    let seconds = edit::wav_info(&wav, wav.len() as u64)
        .map(|(s, _, _)| s)
        .unwrap_or_else(|| (text.split_whitespace().count().max(1) as f64 / 2.35).max(1.0));
    let cues = voicestudio::proportional_cues(text, seconds);
    let (audio, ext) = match wav_to_mp3(&wav) {
        Some(mp3) if !mp3.is_empty() => (mp3, "mp3"),
        _ => (wav, "wav"),
    };
    Ok((
        voicestudio::ActAudio {
            audio,
            seconds,
            chars: text.chars().count(),
            chunks: parts_txt.len(),
            cues,
            cues_source: "estimated",
        },
        ext,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concat_wav_merges_pcm_chunks_and_reports_exact_duration() {
        let make_wav = |pcm: &[u8]| {
            let mut b = Vec::new();
            let sz = (36 + pcm.len()) as u32;
            b.extend_from_slice(b"RIFF");
            b.extend_from_slice(&sz.to_le_bytes());
            b.extend_from_slice(b"WAVEfmt ");
            b.extend_from_slice(&16u32.to_le_bytes());
            b.extend_from_slice(&1u16.to_le_bytes()); // PCM
            b.extend_from_slice(&1u16.to_le_bytes()); // mono
            b.extend_from_slice(&24000u32.to_le_bytes()); // 24 kHz
            b.extend_from_slice(&48000u32.to_le_bytes()); // byte rate
            b.extend_from_slice(&2u16.to_le_bytes());
            b.extend_from_slice(&16u16.to_le_bytes());
            b.extend_from_slice(b"data");
            b.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
            b.extend_from_slice(pcm);
            b
        };
        let a = make_wav(&vec![0u8; 48000]); // 1.0s
        let b = make_wav(&vec![0u8; 24000]); // 0.5s
        let merged = concat_wav(&[a, b]).unwrap();
        let (secs, rate, ch) = edit::wav_info(&merged, merged.len() as u64).unwrap();
        assert!((secs - 1.5).abs() < 0.001);
        assert_eq!(rate, 24000);
        assert_eq!(ch, 1);
    }

    #[test]
    fn split_chunks_respects_limit() {
        let s = "Sentence one about ancient bones. ".repeat(80);
        let c = split_chunks(&s);
        assert!(c.len() >= 2);
        assert!(c.iter().all(|x| x.chars().count() <= CHUNK_CHARS));
    }
}
