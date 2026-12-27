//! Local CLI AI engine for Terra Studio.
//! Invokes installed `claude` (Claude Code) and `gemini` (Gemini CLI) executables
//! using the user's existing subscription/account login with zero extra API keys.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeminiRunner {
    NodeScript { node: PathBuf, script: PathBuf },
    Command(PathBuf),
}

impl GeminiRunner {
    pub fn display_path(&self) -> String {
        match self {
            GeminiRunner::NodeScript { script, .. } => script.display().to_string(),
            GeminiRunner::Command(cmd) => cmd.display().to_string(),
        }
    }
}

fn find_in_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Locates the user's Claude Code CLI executable without spawning any subprocess.
pub fn find_claude_cli() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let exe = PathBuf::from(appdata)
                .join("npm")
                .join("node_modules")
                .join("@anthropic-ai")
                .join("claude-code")
                .join("bin")
                .join("claude.exe");
            if exe.is_file() {
                return Some(exe);
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let exe = PathBuf::from(local).join("Programs").join("claude").join("claude.exe");
            if exe.is_file() {
                return Some(exe);
            }
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let exe = PathBuf::from(home).join(".local").join("bin").join("claude.exe");
            if exe.is_file() {
                return Some(exe);
            }
        }
        if let Some(p) = find_in_path(&["claude.exe", "claude.cmd"]) {
            return Some(p);
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(p) = find_in_path(&["claude"]) {
            return Some(p);
        }
    }
    None
}

/// Locates Gemini CLI, preferring `node.exe` + `bundle/gemini.js` on Windows to avoid `.cmd` quoting bugs.
pub fn find_gemini_cli() -> Option<GeminiRunner> {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let npm = PathBuf::from(&appdata).join("npm");
            let js = npm
                .join("node_modules")
                .join("@google")
                .join("gemini-cli")
                .join("bundle")
                .join("gemini.js");
            if js.is_file() {
                let bundled_node = npm.join("node.exe");
                if let Some(node) = bundled_node.is_file().then_some(bundled_node).or_else(|| find_in_path(&["node.exe"])) {
                    return Some(GeminiRunner::NodeScript { node, script: js });
                }
            }
            let cmd = npm.join("gemini.cmd");
            if cmd.is_file() {
                return Some(GeminiRunner::Command(cmd));
            }
        }
        if let Some(p) = find_in_path(&["gemini.exe", "gemini.cmd"]) {
            return Some(GeminiRunner::Command(p));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(p) = find_in_path(&["gemini"]) {
            return Some(GeminiRunner::Command(p));
        }
    }
    None
}

/// Locates the Antigravity CLI (`agy`) executable without spawning any subprocess.
pub fn find_antigravity_cli() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let l = PathBuf::from(local);
            candidates.push(l.join("agy").join("bin").join("agy.exe"));
            candidates.push(l.join("Programs").join("antigravity-cli").join("agy.exe"));
            candidates.push(l.join("Programs").join("antigravity").join("bin").join("agy.exe"));
            candidates.push(l.join("Programs").join("antigravity").join("resources").join("bin").join("agy.exe"));
            candidates.push(l.join("antigravity").join("agy.exe"));
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let h = PathBuf::from(home);
            candidates.push(h.join(".local").join("bin").join("agy.exe"));
            candidates.push(h.join(".antigravity").join("bin").join("agy.exe"));
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            candidates.push(PathBuf::from(appdata).join("npm").join("agy.cmd"));
        }
        for p in candidates {
            if p.is_file() {
                return Some(p);
            }
        }
        if let Some(p) = find_in_path(&["agy.exe", "agy.cmd"]) {
            return Some(p);
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let p = PathBuf::from(home).join(".local").join("bin").join("agy");
            if p.is_file() {
                return Some(p);
            }
        }
        if let Some(p) = find_in_path(&["agy"]) {
            return Some(p);
        }
    }
    None
}

pub fn status() -> Value {
    let agy = find_antigravity_cli();
    let claude = find_claude_cli();
    let gemini = find_gemini_cli();
    json!({
        "has_antigravity_cli": agy.is_some(),
        "antigravity_cli_path": agy.map(|p| p.display().to_string()).unwrap_or_default(),
        "has_claude_cli": claude.is_some(),
        "claude_cli_path": claude.map(|p| p.display().to_string()).unwrap_or_default(),
        "has_gemini_cli": gemini.is_some(),
        "gemini_cli_path": gemini.map(|g| g.display_path()).unwrap_or_default(),
    })
}

pub fn antigravity_args(model: &str, test: bool) -> Vec<String> {
    let mut args = vec![
        "--disable-slash-commands".to_string(),
        "--input-format".to_string(),
        "stream-json".to_string(),
        "--output-format".to_string(),
        "stream-json".to_string(),
    ];
    let m = model.trim();
    if !m.is_empty() {
        args.push("--model".to_string());
        args.push(m.to_string());
    }
    if test {
        args.push("--effort".to_string());
        args.push("low".to_string());
    }
    args
}

pub fn parse_antigravity_stream(raw: &str) -> Result<String, String> {
    let mut last_result_ok: Option<String> = None;
    let mut last_result_err: Option<String> = None;
    let mut deltas = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        match v["event"].as_str() {
            Some("step_update") => {
                let su = &v["step_update"];
                if su["step_type"].as_str() == Some("agent_response") {
                    if let Some(d) = su["text_delta"].as_str() {
                        deltas.push_str(d);
                    }
                }
            }
            Some("result") => {
                let res = &v["result"];
                let is_err = res["status"].as_str() == Some("ERROR");
                let err_msg = res["error"].as_str().map(str::trim).filter(|s| !s.is_empty());
                if is_err || err_msg.is_some() {
                    last_result_err = Some(err_msg.unwrap_or("Antigravity CLI returned an error.").to_string());
                } else if let Some(resp) = res["response"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    last_result_ok = Some(resp.to_string());
                }
            }
            _ => {}
        }
    }
    if let Some(ok) = last_result_ok {
        return Ok(ok);
    }
    if let Some(err) = last_result_err {
        return Err(err);
    }
    let delta_trimmed = deltas.trim();
    if !delta_trimmed.is_empty() {
        return Ok(delta_trimmed.to_string());
    }
    Err("Antigravity CLI returned no response.".into())
}

pub fn claude_args(model: &str, test: bool) -> Vec<String> {
    let mut args = vec![
        "-p".to_string(),
        "--output-format".to_string(),
        "text".to_string(),
        "--no-session-persistence".to_string(),
        "--setting-sources".to_string(),
        "user".to_string(),
        "--strict-mcp-config".to_string(),
        "--tools".to_string(),
        String::new(),
    ];
    let m = model.trim();
    if !m.is_empty() {
        args.push("--model".to_string());
        args.push(m.to_string());
    }
    if test {
        args.push("--effort".to_string());
        args.push("low".to_string());
    }
    args
}

pub fn gemini_args(model: &str) -> Vec<String> {
    let mut args = vec![
        "-p".to_string(),
        "Follow the instructions provided on stdin and reply only with the requested output.".to_string(),
        "-o".to_string(),
        "text".to_string(),
    ];
    let m = model.trim();
    if !m.is_empty() {
        args.push("-m".to_string());
        args.push(m.to_string());
    }
    args
}

pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(n) = chars.next() {
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn friendly_cli_error(provider: &str, raw_out: &str, raw_err: &str, status_code: Option<i32>) -> String {
    let combined = format!("{}\n{}", strip_ansi(raw_err), strip_ansi(raw_out));
    let lower = combined.to_ascii_lowercase();
    if provider == "antigravity_cli" {
        if lower.contains("not logged in")
            || lower.contains("unauthenticated")
            || lower.contains("sign in")
            || lower.contains("login")
            || lower.contains("authenticate")
            || lower.contains("unauthorized")
            || lower.contains("credentials")
        {
            return "Antigravity CLI is installed, but not signed in yet. Open Terminal, run 'agy' once to sign in with Google, then click Test connection again.".into();
        }
    } else if provider == "gemini_cli" {
        if lower.contains("ineligibletiererror") || lower.contains("no longer supported for gemini code assist") {
            return "Google discontinued personal Google login in Gemini CLI (IneligibleTierError). Switch AI connection to Antigravity CLI (agy) to use your Google/Antigravity account, or use Gemini API (free key from Google AI Studio).".into();
        }
        if lower.contains("please set an auth method") || lower.contains("gemini_api_key") || lower.contains("google_genai_use_gca") {
            return "Gemini CLI is installed, but not signed in yet. Open Terminal, run 'gemini' once to sign in with your Google account, then click Test connection again.".into();
        }
    } else if provider == "claude_cli" {
        if lower.contains("failed to authenticate") || lower.contains("not logged in") || lower.contains("403") {
            let detail = combined.lines().find(|l| !l.trim().is_empty()).unwrap_or("Authentication / model permission error.").trim();
            return format!(
                "Claude CLI returned an auth/model error: {detail}. Run 'claude auth login' in Terminal, or leave the Claude CLI model field blank to use your default model."
            );
        }
    }
    let detail = combined
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    if detail.is_empty() {
        let name = match provider {
            "antigravity_cli" => "Antigravity CLI",
            "gemini_cli" => "Gemini CLI",
            _ => "Claude CLI",
        };
        format!(
            "{name} exited{} without returning any output.",
            status_code.map(|c| format!(" with code {c}")).unwrap_or_default()
        )
    } else {
        detail.chars().take(420).collect()
    }
}

fn run_piped(
    exe: &Path,
    dir: &Path,
    pre_args: &[&str],
    args: &[String],
    prompt: &str,
    timeout_secs: u64,
    label: &str,
    provider_id: &str,
    extra_env: &[(&str, &str)],
) -> Result<String, (u16, String)> {
    let mut cmd = Command::new(exe);
    cmd.args(pre_args)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| (502, format!("Could not start {label}: {e}")))?;

    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let prompt_bytes = prompt.as_bytes().to_vec();
    let w_handle = thread::spawn(move || {
        if let Some(mut s) = stdin.take() {
            let _ = s.write_all(&prompt_bytes);
            let _ = s.flush();
        }
    });
    let out_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stdout {
            let _ = s.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let err_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let start = Instant::now();
    let deadline = Duration::from_secs(timeout_secs);
    let exit_status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if start.elapsed() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if provider_id == "claude_cli" {
                        if let Some(base) = std::env::var("ANTHROPIC_BASE_URL")
                            .ok()
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                        {
                            break Err((
                                504,
                                format!("Claude CLI timed out after {timeout_secs}s (ANTHROPIC_BASE_URL={base} is set in your Windows environment and may be retrying a 503/unavailable default model; try setting Model override e.g. 'sonnet', or remove ANTHROPIC_BASE_URL to use your own Claude login)."),
                            ));
                        }
                    }
                    break Err((504, format!("{label} timed out after {timeout_secs}s.")));
                }
                thread::sleep(Duration::from_millis(60));
            }
            Err(e) => {
                let _ = child.kill();
                break Err((502, format!("Failed waiting for {label}: {e}")));
            }
        }
    };

    let _ = w_handle.join();
    let raw_out = out_handle.join().unwrap_or_default();
    let raw_err = err_handle.join().unwrap_or_default();
    let status = exit_status?;

    let clean = strip_ansi(&raw_out).trim().to_string();
    if !status.success() || clean.is_empty() {
        if provider_id == "antigravity_cli" && !clean.is_empty() {
            if let Err(e) = parse_antigravity_stream(&clean) {
                if !e.contains("returned no response") {
                    return Err((502, friendly_cli_error(provider_id, "", &e, status.code())));
                }
            }
        }
        return Err((502, friendly_cli_error(provider_id, &clean, &raw_err, status.code())));
    }
    if provider_id == "claude_cli"
        && (clean.starts_with("Failed to authenticate") || clean.contains("API Error: 403"))
    {
        return Err((502, friendly_cli_error(provider_id, &clean, &raw_err, status.code())));
    }
    Ok(clean)
}

pub fn parse_antigravity_models(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in strip_ansi(raw).lines() {
        let Some((id, label)) = line.split_once('\t') else {
            continue;
        };
        let id = id.trim();
        let label = label.trim();
        if id.is_empty()
            || id.len() >= 100
            || !id.chars().all(|ch| ch.is_ascii_alphanumeric() || "-._:/".contains(ch))
        {
            continue;
        }
        let lbl = if label.is_empty() { id } else { label };
        out.push((id.to_string(), lbl.to_string()));
    }
    out
}

pub fn list_antigravity_models() -> Result<Vec<(String, String)>, String> {
    let Some(exe) = find_antigravity_cli() else {
        return Err("Antigravity CLI (agy) was not found on this PC.".into());
    };
    let mut cmd = Command::new(&exe);
    cmd.arg("models")
        .env("AGY_CLI_NONINTERACTIVE_HEADLESS", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().map_err(|e| format!("Could not run agy models: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stdout {
            let _ = s.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let err_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let start = Instant::now();
    let deadline = Duration::from_secs(25);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if start.elapsed() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("agy models timed out after 25s.".to_string());
                }
                thread::sleep(Duration::from_millis(60));
            }
            Err(e) => {
                let _ = child.kill();
                break Err(format!("Failed waiting for agy models: {e}"));
            }
        }
    }?;
    let raw_out = out_handle.join().unwrap_or_default();
    let raw_err = err_handle.join().unwrap_or_default();
    let models = parse_antigravity_models(&raw_out);
    if !models.is_empty() {
        return Ok(models);
    }
    if !status.success() {
        return Err(friendly_cli_error("antigravity_cli", &raw_out, &raw_err, status.code()));
    }
    Err("agy models returned no models. Make sure you are signed in to Antigravity.".into())
}

pub fn pick_antigravity_model<'a>(deep_model: &'a str, fast_model: &'a str, tier: &str, test: bool) -> &'a str {
    let deep = deep_model.trim();
    let fast = fast_model.trim();
    if (test || tier == "fast") && !fast.is_empty() {
        fast
    } else {
        deep
    }
}

pub fn generate_antigravity(model_override: &str, prompt: &str, test: bool) -> (u16, Value) {
    if prompt.trim().is_empty() {
        return (400, json!({"error": "The request is empty."}));
    }
    let Some(exe) = find_antigravity_cli() else {
        return (400, json!({"error": "Antigravity CLI (agy) was not found on this PC. Install it in PowerShell with: irm https://antigravity.google/cli/install.ps1 | iex, then run 'agy' once to sign in with Google."}));
    };
    let args = antigravity_args(model_override, test);
    let timeout = if test { 90 } else { 360 };
    let stdin_payload = format!("{}\n", json!({"event": "user", "message": {"content": prompt}}));
    match run_piped(
        &exe,
        &std::env::temp_dir(),
        &[],
        &args,
        &stdin_payload,
        timeout,
        "Antigravity CLI",
        "antigravity_cli",
        &[("AGY_CLI_NONINTERACTIVE_HEADLESS", "true")],
    ) {
        Ok(raw_ndjson) => match parse_antigravity_stream(&raw_ndjson) {
            Ok(text) => {
                let m = if model_override.trim().is_empty() { "Antigravity CLI (default)" } else { model_override.trim() };
                (200, json!({"text": text, "model": m, "provider": "antigravity_cli", "usage": {}}))
            }
            Err(err) => (502, json!({"error": friendly_cli_error("antigravity_cli", "", &err, Some(1))})),
        },
        Err((code, msg)) => (code, json!({"error": msg})),
    }
}

/// Asks Claude about a picture in `dir`. Files in the folder it runs in are the only ones it may read without asking,
/// and here there is nobody to ask.
pub fn look_claude(model: &str, dir: &Path, prompt: &str) -> Result<String, String> {
    let exe = find_claude_cli().ok_or("Claude CLI was not found on this PC.")?;
    let mut args = claude_args(model, false);
    if let Some(i) = args.iter().position(|a| a == "--tools") {
        args[i + 1] = "Read".into();
    }
    run_piped(&exe, dir, &[], &args, prompt, 300, "Claude CLI", "claude_cli", &[]).map_err(|e| e.1)
}

pub fn generate_claude(model_override: &str, prompt: &str, test: bool) -> (u16, Value) {
    if prompt.trim().is_empty() {
        return (400, json!({"error": "The request is empty."}));
    }
    let Some(exe) = find_claude_cli() else {
        return (400, json!({"error": "Claude CLI was not found on this PC. Install Claude Code (npm i -g @anthropic-ai/claude-code) and run 'claude auth login' once."}));
    };
    let args = claude_args(model_override, test);
    // Writing an infographic can take several minutes.
    let timeout = if test { 90 } else { 600 };
    match run_piped(&exe, &std::env::temp_dir(), &[], &args, prompt, timeout, "Claude CLI", "claude_cli", &[]) {
        Ok(text) => {
            let m = if model_override.trim().is_empty() { "Claude CLI (default)" } else { model_override.trim() };
            (200, json!({"text": text, "model": m, "provider": "claude_cli", "usage": {}}))
        }
        Err((code, msg)) => (code, json!({"error": msg})),
    }
}

pub fn generate_gemini(model_override: &str, prompt: &str, test: bool) -> (u16, Value) {
    if prompt.trim().is_empty() {
        return (400, json!({"error": "The request is empty."}));
    }
    let Some(runner) = find_gemini_cli() else {
        return (400, json!({"error": "Gemini CLI was not found on this PC. Install it (npm i -g @google/gemini-cli) and sign in by running 'gemini' once in Terminal."}));
    };
    let args = gemini_args(model_override);
    let timeout = if test { 90 } else { 360 };
    let res = match &runner {
        GeminiRunner::NodeScript { node, script } => {
            let s = script.to_string_lossy().into_owned();
            run_piped(node, &std::env::temp_dir(), &[s.as_str()], &args, prompt, timeout, "Gemini CLI", "gemini_cli", &[])
        }
        GeminiRunner::Command(cmd) => run_piped(cmd, &std::env::temp_dir(), &[], &args, prompt, timeout, "Gemini CLI", "gemini_cli", &[]),
    };
    match res {
        Ok(text) => {
            let m = if model_override.trim().is_empty() { "Gemini CLI (default)" } else { model_override.trim() };
            (200, json!({"text": text, "model": m, "provider": "gemini_cli", "usage": {}}))
        }
        Err((code, msg)) => (code, json!({"error": msg})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_args_sets_print_text_optional_model_and_test_effort() {
        let a1 = antigravity_args("", false);
        assert!(a1.contains(&"--disable-slash-commands".to_string()));
        assert!(a1.windows(2).any(|w| w == ["--input-format", "stream-json"]));
        assert!(a1.windows(2).any(|w| w == ["--output-format", "stream-json"]));
        assert!(!a1.contains(&"--model".to_string()));
        assert!(!a1.contains(&"--effort".to_string()));

        let a2 = antigravity_args("gemini-4-hydrogen", true);
        assert!(a2.windows(2).any(|w| w == ["--model", "gemini-4-hydrogen"]));
        assert!(a2.windows(2).any(|w| w == ["--effort", "low"]));
    }

    #[test]
    fn parse_antigravity_stream_extracts_response_and_errors() {
        let ok_ndjson = concat!(
            "{\"event\":\"init\",\"conversation_id\":\"abc\"}\n",
            "{\"event\":\"step_update\",\"step_update\":{\"step_type\":\"agent_response\",\"text_delta\":\"O\"}}\n",
            "{\"event\":\"step_update\",\"step_update\":{\"step_type\":\"agent_response\",\"text_delta\":\"K\"}}\n",
            "{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"OK\\n\"}}\n"
        );
        assert_eq!(parse_antigravity_stream(ok_ndjson).unwrap(), "OK");

        let delta_only = concat!(
            "{\"event\":\"step_update\",\"step_update\":{\"step_type\":\"agent_response\",\"text_delta\":\"Hello \"}}\n",
            "{\"event\":\"step_update\",\"step_update\":{\"step_type\":\"agent_response\",\"text_delta\":\"world\"}}\n"
        );
        assert_eq!(parse_antigravity_stream(delta_only).unwrap(), "Hello world");

        let err_ndjson = "{\"event\":\"result\",\"result\":{\"status\":\"ERROR\",\"response\":\"\",\"error\":\"unauthenticated\"}}\n";
        assert_eq!(parse_antigravity_stream(err_ndjson).unwrap_err(), "unauthenticated");

        assert!(parse_antigravity_stream("").is_err());
    }

    #[test]
    fn claude_args_omits_model_when_empty_and_sets_low_effort_on_test() {
        let def_args = claude_args("", false);
        assert!(!def_args.contains(&"--model".to_string()));
        assert!(!def_args.contains(&"--effort".to_string()));
        assert!(def_args.contains(&"-p".to_string()));
        assert!(def_args.contains(&"--strict-mcp-config".to_string()));
        assert!(def_args.windows(2).any(|w| w == ["--tools", ""]));

        let custom = claude_args("sonnet", true);
        assert!(custom.windows(2).any(|w| w == ["--model", "sonnet"]));
        assert!(custom.windows(2).any(|w| w == ["--effort", "low"]));
    }

    #[test]
    fn gemini_args_uses_non_empty_prompt_flag_and_optional_model() {
        let a1 = gemini_args("");
        assert_eq!(a1[0], "-p");
        assert!(!a1[1].is_empty());
        assert!(!a1.contains(&"-m".to_string()));

        let a2 = gemini_args("gemini-2.5-pro");
        assert!(a2.windows(2).any(|w| w == ["-m", "gemini-2.5-pro"]));
    }

    #[test]
    fn friendly_cli_error_guides_antigravity_and_gemini_ineligible_tier() {
        let agy = friendly_cli_error("antigravity_cli", "", "Error: unauthenticated, please sign in", Some(1));
        assert!(agy.contains("run 'agy' once"));

        let gem_old = friendly_cli_error("gemini_cli", "", "Error authenticating: IneligibleTierError: This client is no longer supported for Gemini Code Assist", Some(1));
        assert!(gem_old.contains("Antigravity CLI (agy)"));
    }

    #[test]
    fn friendly_cli_error_guides_gemini_auth_and_claude_403() {
        let gem = friendly_cli_error("gemini_cli", "", "Please set an Auth method in settings.json", Some(1));
        assert!(gem.contains("run 'gemini' once"));

        let cl = friendly_cli_error("claude_cli", "Failed to authenticate. API Error: 403 model blocked", "", Some(1));
        assert!(cl.contains("claude auth login"));
        assert!(cl.contains("model field blank"));
    }

    #[test]
    fn parse_antigravity_models_reads_tab_separated_lines() {
        let raw = "Fetching available models...\n\ngemini-4-neon-high\tGemini Neon (High)\ngemini-4-hydrogen-medium\tGemini Hydrogen (Medium)\ninvalid line without tab\nbad id!\tLabel\n";
        let got = parse_antigravity_models(raw);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], ("gemini-4-neon-high".into(), "Gemini Neon (High)".into()));
        assert_eq!(got[1], ("gemini-4-hydrogen-medium".into(), "Gemini Hydrogen (Medium)".into()));
    }

    #[test]
    fn pick_antigravity_model_routes_fast_and_deep() {
        assert_eq!(pick_antigravity_model("gemini-4-neon-high", "gemini-4-hydrogen-medium", "fast", false), "gemini-4-hydrogen-medium");
        assert_eq!(pick_antigravity_model("gemini-4-neon-high", "gemini-4-hydrogen-medium", "deep", false), "gemini-4-neon-high");
        assert_eq!(pick_antigravity_model("gemini-4-neon-high", "gemini-4-hydrogen-medium", "deep", true), "gemini-4-hydrogen-medium");
        assert_eq!(pick_antigravity_model("gemini-4-neon-high", "", "fast", false), "gemini-4-neon-high");
        assert_eq!(pick_antigravity_model("", "", "fast", false), "");
    }

    #[test]
    fn strip_ansi_cleans_terminal_codes() {
        assert_eq!(strip_ansi("\x1b[32mOK\x1b[0m"), "OK");
    }
}
