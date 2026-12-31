# Terra Studio

A Windows desktop app (Rust) for documentary YouTube creators: topic and calendar planning, step-by-step script writing, voice over with local [VoiceStudio](src/voicestudio.rs) or ElevenLabs, built-in [Google Flow](src/flow.rs), timeline export to Adobe Premiere Pro (FCP 7 XML), and YouTube Studio analytics.

> **Note:** Every screenshot below uses **synthetic sample data** (*Prehistory Sample Channel*). None of them contain private channel data or API keys.

## Screens (v7.8.2)

### Latest features (v7.0 – v7.7)
- **Shorts and posts from one film (Social → Growth Planner):** AI reads everything that is said in a finished film or a published YouTube video and picks up to 5 parts that work on their own. The app cuts them on whole sentences, 18 to 58 seconds. The AI looks where the animal is in every shot, so it stays in the upright picture. Each Short ends with a line that leads to the full film, and is added to the planner for YouTube Shorts and for Facebook, with its file, caption and first comment. Photo card facts and a question come from the same reading. This replaces the 7-day pack and the promo pack, which used fixed texts.
- **Facebook AI label:** Posts from the app can carry Facebook's AI label. Since December 2026 Facebook does not recommend realistic AI pictures and videos without it. The monetization page now shows Facebook's own rules for earning.
- **Picture check (Edit & Timeline):** AI looks at every picture and clip for wrong animals, broken bodies, misspelled text and pictures that do not fit with the others. The app finds repeats itself.
- **Title and thumbnail check (Title step):** Before the script is written, shows how many people read about the subject on Wikipedia and what YouTube already shows for it, puts the pair beside the channel's best videos, and offers one better pair to use or leave.
- **Opening coach (Hook step):** Compares the start of the script with the channel's most watched videos before recording: how many people still watch after 15, 30 and 60 seconds, what was said there, what is weak, and one better opening to use or leave.
- **Finish film (Edit & Timeline):** One button turns the voice over and your pictures into the finished 1080p video. The AI looks at every picture, clip and infographic and puts each one on the sentence it fits. This PC then draws the camera moves, dissolves, names and titles, mixes music, ambience and effects under the voice at -14 LUFS, and saves captions, chapters and stock credits beside the film. Moments without a fitting picture are listed first, so nothing is dark by surprise.
- **Fix for voice overs cut off mid-paragraph:** Joining MP3 chunks now strips ID3v2/ID3v1 headers and Xing/Info/VBRI metadata frames in every TTS engine. Gemini TTS chunks are now 900 characters, cut-off chunks are detected and retried automatically, and `silenceremove` is gentler (`-48dB` + `stop_silence=0.35s`).
- **Pronunciation Dictionary (Settings → Voice over):** Rules (`Term = Phonetic`) are applied before text goes to ElevenLabs, Gemini TTS or VoiceStudio, without changing the script or subtitles.
- **Audio patch per sentence or paragraph:** Re-voice one problem sentence or paragraph and splice it into the act file with FFmpeg, without redoing the whole act.
- **ElevenLabs SFX Generator & Sound Library Preview:** Generate sound effects straight into the `Sound library` folder and play them in the Editing tab.
- **Picture check:** Before Finish film, Claude or Antigravity looks at every picture and clip for wrong animals, broken bodies and misspelled text, and the app finds repeats. You make a new one, take it out or keep it.
- **Claude and Antigravity together:** Sign in to both with a button in Settings → AI connection. When one can't answer, the other does the work and the app says so. It never switches to a paid API by itself. Claude runs with Claude Opus 5.6 unless you choose another model there.
- **Infographics page:** Describe the infographic you want, Claude makes it, and you save it as a picture, a video or a transparent overlay for Premiere.
- **Manual upload:** Copy buttons for the title, description and tags in the Upload step; you upload the video yourself in YouTube Studio.
- **Full Backup & Restore:** Export and import the profile, Studio data, calendar, AI results, pronunciation dictionary and voice preferences. API keys are never exported.

### Update of 19 December 2026 (after v7.1.0)
- **Antigravity CLI (Settings → AI connection):** Runs AI through `agy` on your PC with your Google / Antigravity login, no API key needed. Click **Load agy models** to choose a **Flagship model** (scripts, outlines, script check, infographics) and a **Fast model** (titles, image prompts, social posts). Claude CLI and Gemini CLI are also available.
- **Visual Bible (Edit & Timeline):** Lock up to 3 visual references per video (Main Creature, Co-Subject / Scale, Habitat / Biome) to keep the animal and habitat consistent across shots. **Save to Channel Bank** keeps them for other videos.
- **Thumbnail A/B Lab (Thumbnail step):** Phone (168px) and desktop previews in light and dark, an **AI CTR Critic**, and **Save all 3 for Test & Compare** into `06 Thumbnail`.
- **Flow batch (V1 Shot Coverage):** **Send Missing to Flow** sends prompts for every empty shot (up to 80 at a time) to Google Flow, and **Animate Hook** sends video prompts for the still images in the first 60 seconds.
- **Hook pacing audit:** Shots in the first 60 seconds that run longer than 6 seconds and are still a picture or a gap are marked **Slow Hook**.
- **Instagram auto-publish:** When you publish a Photo Card to Facebook with **Publish Now**, the same card can also go to the Instagram Business account linked to the Page.
- **Burn-in captions:** The finished film can have captions burned into the picture, for the full video or only the 60-second hook.
- **KIE.ai removed:** Shot animation and video clips now go through Google Flow. Old settings that still name KIE.ai fall back to an available choice.

### Dashboard (Light & Dark Look)
Key numbers, daily and monthly views charts with `7 days`, `30 days`, `90 days`, `12 months` and `All time` filters, CTR tracking after publishing, and production status.

| Light look | Dark look |
|---|---|
| ![Dashboard Light](assets/screenshots/dashboard-light.png) | ![Dashboard Dark](assets/screenshots/dashboard-dark.png) |

### Make video (4-phase workflow)
Production is split into 4 phases (`Plan & Hook`, `Script & Check`, `Audio & Visuals`, `SEO & Upload`), with a per-act `Audio & Edit pack` and a `Stop after this act` button.

![Make Video 4-Phase Workflow](assets/screenshots/make-video.png)

### Editing & Premiere Timeline
A Premiere readiness summary (`Narration A1`, `Video clips V1`, `Infographics V2`, `Sound library A2-A4`), a full multi-track timeline, and direct export to `edit-guide.xml`.

![Editing & Premiere Timeline](assets/screenshots/editing-timeline.png)

### Analytics & Learn
Combines performance reports and revenue simulation with audience retention Report Cards and a Shorts checklist, with `7 days`, `30 days`, `90 days` and `All time` filters.

![Analytics & Learn](assets/screenshots/analytics-30d.png)

## How it works

- `TerraStudio.exe` runs a local server on `127.0.0.1` (ports 47815 to 47818) and opens the interface in a WebView2 window, or in a browser as a fallback.
- The HTML/CSS/JS interface lives in `assets/` and is embedded in the binary at build time.
- Encrypted settings, Studio data, the calendar and the latest AI results are stored locally in `%APPDATA%\TerraStudio` and are not part of this repository.
- AI runs through Antigravity CLI, Claude CLI, Gemini CLI, Gemini API, Claude API, or copy and paste with claude.ai.
- Thumbnail images come from Google Flow or Gemini, and video clips from Google Flow.
- Voice over uses VoiceStudio (local, free), Gemini TTS or ElevenLabs.

## Build

```sh
# on Windows
cargo test --locked
cargo build --release --locked
```

The release binaries are `target/release/TerraStudio.exe` and `target/release/TerraMCP.exe`.

## User guide

See [READ-ME-FIRST.txt](READ-ME-FIRST.txt).
