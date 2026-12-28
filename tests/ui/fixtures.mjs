// Made-up data for the screen check. Nothing here comes from a real channel, and there are no keys.
// Dates count from NOW, which the check also sets as the browser's clock, so every run draws the same page.
export const NOW = new Date("2026-06-17T09:00:00Z");

const at = days => NOW.getTime() + days * 864e5;
const day = days => new Date(at(days)).toISOString().slice(0, 10);
const FOLDER = "2026-06-20 Example Beast";
const MAIN = "demo-main";

const ANIMALS = ["Cave Lion", "Dire Wolf", "Giant Otter", "Short-faced Bear", "Marsupial Lion", "Terror Bird", "Hell Pig", "Giant Hyena", "Steppe Bison", "Ground Sloth"];
const videos = [
  ...ANIMALS.map((name, i) => ({
    id: `demo-video-${i}`, t: `${name}: The Predator That Ruled the Ice`, d: day(-300 + i * 30), dur: 620 + i * 25,
    v: 48000 - i * 4300, h: (48000 - i * 4300) * (0.09 - i * 0.006), s: 420 - i * 38, rev: 900000 - i * 80000,
    imp: 700000 - i * 60000, ctr: 7.4 - i * 0.5, ret30: 72 - i * 2, ret50: 41 - i,
    open: [6, 12, 18, 30, 60, 90].map((s, n) => [s, 101 - i * 3 - n * 7]),
  })),
  { id: "demo-short", t: "How Heavy Was a Cave Lion?", d: day(-4), dur: 42, v: 3100, h: 22, s: 11, rev: 0, imp: 9000, ctr: 3.1 },
];
const days = Array.from({ length: 200 }, (_, i) => [day(i - 201), 700 + ((i * 137) % 900)]);

const data = {
  videos, daily: days, daily_full: days.map(([d, v]) => [d, v, v * 0.07, 3, v * 18]),
  totals: { views: 285000, hours: 18400, subs: 2310, revenue: 5400000, imp: 4300000, ctr: 5.2 },
  currency: "USD", range: `${days[0][0]} to ${days.at(-1)[0]}`, imported_at: at(-1), source: "youtube-api",
  geo: [{ name: "United States", views: 120000, hours: 8000, rev: 3400000, imp: 0, ctr: null }, { name: "Indonesia", views: 30000, hours: 1500, rev: 200000, imp: 0, ctr: null }],
  traffic: [{ name: "Browse features", views: 160000, hours: 9000, rev: 0, imp: 2e6, ctr: 5.4 }, { name: "Suggested videos", views: 80000, hours: 5000, rev: 0, imp: 1e6, ctr: 4.2 }],
  sources: {
    recent: { from: day(-90), to: day(-1), rows: [["SUBSCRIBER", 3000, 4200], ["YT_SEARCH", 2000, 3000], ["RELATED_VIDEO", 900, 1100], ["ADVERTISING", 500, 150], ["SHORTS", 4000, 700]] },
    before: { from: day(-600), to: day(-91), rows: [["SUBSCRIBER", 160000, 430000], ["RELATED_VIDEO", 80000, 220000], ["YT_SEARCH", 40000, 90000]] },
  },
  age: { headers: ["Viewer age", "Views (%)"], rows: [["25 to 34", "38"], ["35 to 44", "27"]] },
};

const acts = ["Cold open", "The hunter", "The collapse"].map((act, i) => ({
  act,
  text: `The example beast weighed 400 kilograms and hunted along the frozen river. Its jaws could crush bone in one bite. ` +
    `Our ancestors heard it roar in the dark. In act ${i + 1} the cold winds changed the plain. Then, 11,000 years ago, it vanished.`,
}));
const cues = text => text.split(/(?<=\.)\s+/).map((t, i) => ({ start: i * 5, end: i * 5 + 4.8, text: t }));
const djb2 = s => { let h = 5381; for (const c of s) h = (h * 33 ^ c.charCodeAt(0)) >>> 0; return h.toString(36); };

const plan = (id, title, days, status, type = "video") => ({ id, title, date: day(days), type, status, note: "" });
const plans = [
  plan(MAIN, "Example Beast: The Hunter That Ate Everything", 3, "edit"),
  plan("demo-idea", "Dire Wolf: Built to Break Bone", 5, "ide"),
  plan("demo-script", "Terror Bird: A Three Meter Nightmare", 9, "naskah"),
  plan("demo-late", "Hell Pig: The Jaw That Feared Nothing", -2, "rekam"),
  plan("demo-ready", "Giant Otter: The River Killer", 1, "siap"),
  plan("demo-short", "How Big Was Its Bite?", 2, "ide", "short"),
  plan("demo-post", "Poll: Which predator wins?", 4, "ide", "post"),
  plan("demo-done", "Cave Lion: The Predator That Ruled the Ice", -10, "tayang"),
];

const kinds = [["size", "Example beast beside a man"], ["number", "400 kilograms"], ["timeline", "The last ice age"]];
const work = {
  [MAIN]: {
    topic: "Example Beast", folder: FOLDER, pick: "Example Beast: The Hunter That Ate Everything", thumb: "IT ATE US",
    titles: ["Example Beast: The Hunter That Ate Everything", "The 400 kg Killer We Forgot"], at: { topic: at(-6), titles: at(-6), hook: at(-5) },
    hook: "Something is breathing outside the cave. It weighs 400 kilograms, and it has already eaten tonight.",
    hooks: [{ text: "Something is breathing outside the cave.", why: "Starts inside the danger." }, { text: "It weighed 400 kilograms.", why: "Leads with the number." }],
    pack: {
      want: "example-beast", slug: "example-beast", dir: "C:\\Demo", done: at(-2), files: [{ name: "script.txt" }, { name: "subtitles.srt" }],
      acts: acts.map((a, i) => ({ file: `act-${i + 1}.mp3`, seconds: 25, chars: a.text.length, sig: "demo", textSig: djb2(a.text), cuesSource: "exact" })),
    },
    briefs: { sig: djb2(acts.map(a => a.text).join("\n\n")), at: at(-2), list: kinds.map(([kind, title]) => ({ kind, title, detail: "Draw it at 400 kilograms, then hold.", seconds: 6, quote: "The example beast weighed 400 kilograms and hunted along the frozen river." })) },
    seo: {
      at: at(-1), keywords: { primary: "example beast", secondary: ["ice age predators", "extinct animals"] }, titles: [{ text: "Example Beast: The Hunter That Ate Everything", angle: "Threat" }],
      description: "The example beast hunted the frozen river.\n\n00:00 Cold open\n01:20 The hunter", hashtags: ["#iceage", "#extinct"], tags: ["example beast", "ice age"], pinned_comment: "Would you survive one night?", community_post: "Which predator wins?",
    },
    flowThumb: { at: at(-1), list: [{ name: "Face to face", text: "IT ATE US", composition: "One animal, facing the viewer.", why: "The threat is clear.", prompt: "A giant predator at dusk, 16:9" }] },
    pub: { t60: true },
    coach: {
      sig: djb2(acts[0].text), at: at(-1), verdict: "weak", summary: "It opens with a number instead of the danger your best videos start with.", kept: false,
      weak: [{ quote: "The example beast weighed 400 kilograms", why: "A fact comes before anything happens." }],
      better: "Our ancestors heard it before they saw it. A roar in the dark, close to the river. Then the crack of bone.", check: ["Its jaws could crush bone in one bite"],
    },
    pair: {
      name: "Example Beast", sig: djb2("Example Beast: The Hunter That Ate Everything|IT ATE US"), at: at(-1), seen: at(-1), verdict: "weak", kept: false, used: false,
      summary: "The threat is clear, but the title gives no size and the thumbnail repeats its idea.", weak: [{ part: "title", why: "It says it ate everything, which nobody can picture." }, { part: "thumbnail", why: "It says the same as the title." }],
      better: { t: "Example Beast: The 400 kg Hunter at the Cave Door", x: "NO WAY OUT" }, check: ["It weighed 400 kilograms"], same: ["demo-other-0", "demo-other-1", "demo-other-2", "demo-other-3"],
      found: ["Why the Example Beast Vanished", "Example Beast vs Cave Bear", "The Largest Hunter of the Ice Age", "Example Beast Documentary", "Example Beast Song"].map((t, i) => ({ id: `demo-other-${i}`, t, ch: `Other Channel ${i + 1}`, v: 420000 - i * 90000, s: 700 })),
    },
  },
  // Its script was replaced: the title, opening, infographics and description belong to the older one.
  "demo-script": {
    topic: "Terror Bird", folder: "2026-06-26 Terror Bird", pick: "Terror Bird: A Three Meter Nightmare", thumb: "RUN OR DIE", at: { topic: at(-9), titles: at(-9), hook: at(-9) },
    hook: "Three meters of muscle step out of the grass. The bird cannot fly, and it does not need to. One kick breaks the back of its prey before the herd has even turned to run.",
    briefs: { sig: "older", at: at(-9), list: [{ kind: "number", title: "Three meters tall", detail: "Count up to three meters.", seconds: 5, quote: "Three meters of muscle step out of the grass." }] },
    seo: { at: at(-9), titles: [], description: "A bird that hunted horses.", hashtags: [], tags: ["terror bird"] },
  },
  "demo-idea": { topic: "Dire Wolf", folder: "2026-06-22 Dire Wolf" },
};

const social = (i, platform, format, pillar, status) => ({
  id: `demo-social-${i}`, videoId: MAIN, platform, format, pillar, status, date: day(i - 2), timeWib: "19:00", title: `Example Beast: post ${i + 1}`,
  hook3s: "It weighed 400 kilograms.", caption: "The example beast hunted the frozen river. #iceage", firstComment: "Watch the full episode on YouTube.",
});
// "m25" is left out on purpose: without it the app runs its start-up migration, as it does for a new user's second start.
const last = {
  plans, work,
  [`n:${MAIN}`]: { title: "Example Beast", planId: MAIN, narration: acts },
  [`c:${MAIN}`]: acts.map(a => cues(a.text)),
  [`o:${MAIN}`]: {
    title: "Example Beast", cold_open: "Something is breathing outside the cave.", flow_style: "Dark natural light", visuals: ["Frozen river", "Cave mouth"], fact_check: ["Body mass estimate"],
    acts: acts.map((a, i) => ({ name: a.act, words: 1200 + i * 200, beats: ["Show the size", "Show the hunt"], open_loop: "What stopped it?", flow_prompts: ["The beast runs along the river", "The beast roars at night"] })),
  },
  "n:demo-script": { title: "The Bird That Replaced the Wolf", planId: "demo-script", narration: [{ act: "Act 1", text: "A bird is watching the camp. It stands as tall as a person, and its beak is as long as a horse's skull. For 40 million years nothing on this continent could outrun it. Then the wolves came north. Which one of them had to go?" }] },
  ideas: {
    want: 3, ideas: [
      { title: "Megalania: The Lizard That Hunted People", subject: "Giant monitor", genus: "Megalania", names: ["megalania"], mammal: false, predator: true, threat: true, size: false, hook: "It waited in the grass.", why: "A clear threat angle." },
      { title: "Andrewsarchus: One Skull, One Giant", subject: "Andrewsarchus", genus: "Andrewsarchus", names: ["andrewsarchus"], mammal: true, predator: true, threat: false, size: true, hook: "We only have the skull.", why: "A record and a mystery." },
    ],
  },
  shorts: { shorts: [{ title: "Its bite in 30 seconds", hook: "A bone snaps.", outline: "Show the bite, then the number.", length: "30 seconds", cta: "Watch the full video" }] },
  ai: { summary: "Threat titles do best.", findings: [{ title: "Openings", detail: "Viewers stay longer when danger comes first." }], plan: [{ title: "Upload 1", detail: "A new predator." }] },
  graphics: [{
    id: "demo", vid: MAIN, ask: "Compare the example beast with a person.", sec: 6, shape: "wide", photos: [], title: "Example beast and a person", code: "export const Custom = () => null;", prev: { code: "export const Custom = () => null;", title: "Example beast", facts: [], thumb: "" },
    thumb: "/logo.png", facts: ["The person is 1.75 meters tall"], files: ["example-beast.png"],
  }],
  _social_posts: [
    social(0, "Facebook", "Reel 9:16", "Predator vs Human", "posted"), social(1, "Facebook", "Photo Card 4:5", "Size Scale", "ready"),
    social(2, "Instagram", "Reel 9:16", "Fossil Mystery", "draft"), social(3, "TikTok", "Reel 9:16", "Extinction & Survival", "idea"),
  ],
  _social_logs: Array.from({ length: 8 }, (_, i) => ({
    ...social(0, i % 3 ? "Facebook" : "TikTok", i % 2 ? "Photo Card 4:5" : "Reel 9:16", i % 2 ? "Size Scale" : "Predator vs Human"), id: `demo-log-${i}`, postId: null, date: day(-i * 2 - 1),
    impressions: 9000 + i * 700, views: 6000 + i * 500, reachNonFollower: 5000, hook3sPct: 61, watch50Pct: 38, watch100Pct: 17, avgWatchSec: 14, saves: 40, shares: 32, likes: 410, comments: 25, netFollowers: 12,
  })),
  _cuts: { [MAIN]: { id: MAIN, folder: "demo", yt: "", file: "film.mp4", title: "Example Beast", topic: "Example Beast", at: 1, question: "It had a stronger bite than a lion, but did it hunt alone?", cards: [{ headline: "400 KILOGRAMS", fact: "The example beast weighed as much as a horse.", caption: "One leg bone gives the weight." }], parts: [
    { s: 62.1, e: 101.4, say: "Something is breathing outside the cave. The example beast hunted at night, and people lived in its valley. How do we know? The marks are still on the bones.", top: "It hunted where people slept", name: "The beast outside the cave", cap: "The marks on the bones show who came first.", why: "A clear danger in the first line.", media: "demo/07 Upload/short-the-beast.mp4" },
    { s: 240, e: 268, say: "Its jaw closed with more force than a lion's. A bone found by the river was bitten in two.", top: "Stronger than a lion", name: "One bite was enough", cap: "The broken bone is in a museum today.", why: "A comparison everyone understands." },
  ] } },
  _animals: Object.fromEntries(ANIMALS.map(n => [`${n}: The Predator That Ruled the Ice`, { g: "", n: [n] }])),
  _readers: { "example beast": { title: "Example Beast", about: "Extinct predator", month: 42900, at: at(-1) }, "cave lion": { title: "Panthera spelaea", about: "Extinct big cat", month: 21400, at: at(-1) }, "dire wolf": { title: "Dire wolf", about: "Extinct canine", month: 88000, at: at(-1) }, "giant otter": { title: "", about: "", month: null, at: at(-1) } },
  _social_fb: { pageName: "Demo Page", followersNow: 1200, followersGoal: 10000 },
};
for (const k of Object.keys(last)) last[k] = { at: at(-0.2), data: last[k] };

const config = {
  provider: "manual", provider_choice: "manual", model: "claude-sonnet-5-5", effort: "medium", cli_ai: {}, voice_provider: "eleven", image_provider: "flow", clip_provider: "flow",
  dir: "C:\\Demo", audio_dir: "C:\\Demo", thumb_dir: "C:\\Demo", pack_dir: "C:\\Demo", pronunciations: "", yt_connected: false, fb_connected: false,
  profile: { name: "Demo Channel", niche: "Prehistoric animals", lang: "English", length: "10 to 15 minutes" },
};

const SUBS = ["01 Script", "02 Narration", "03 Images", "04 Video clips", "05 Infographics", "06 Thumbnail", "07 Upload", "08 Premiere"];
const folder = name => ({ name, dir: "C:\\Demo", exists: true, total: 9, root_files: 0, folders: SUBS.map((s, i) => ({ name: s, files: i % 3, older: 0, list: ["demo.txt"] })) });
const sounds = { sounds: [{ file: "river-ambience.mp3", seconds: 30 }, { file: "whoosh.wav", seconds: 1.2 }], library: "C:\\Demo\\Sounds", library_exists: true };
const heroSlot = { file: "", sub: "03 Images", bible: null };

// Every local API call the page makes while the check opens screens. A call that is not listed fails the check,
// so a new feature cannot draw an error state here without anyone noticing.
export const API = {
  "/api/heartbeat": () => ({ ok: true }),
  "/api/skin": () => ({ ok: true }),
  "/api/config": () => config,
  "/api/cli-signed": (_, body) => ({ signed_in: body?.who === "antigravity" }),
  "/api/data": () => data,
  "/api/last": method => (method === "GET" ? last : { ok: true }),
  "/api/mcp/status": () => ({ has_exe: true, antigravity: { configured: true }, claude_code: { configured: false }, claude_desktop: { configured: false, paths: [] } }),
  "/api/clip/status": () => ({ ready: true, update: false, running: false, step: "", pct: 0, error: "", mb: 400, dir: "C:\\Demo" }),
  "/api/flow/status": () => ({ open: false, native: true, queue_len: 0, index: 0, current: null, done_ids: [], downloading: false, recent: [], last_error: "", seq: 1 }),
  "/api/edit/filmcraft/status": () => ({ installed: false, running: false }),
  "/api/bible-library": () => ({ items: [] }),
  "/api/video/folder": (_, body) => folder(body?.name || `${body?.date} Demo`),
  "/api/video/takes": (_, body) => ({ folder: body?.name, dir: "C:\\Demo", inuse: null, count: 0, takes: [] }),
  "/api/video/migrate": () => ({ dry: true, count: 0, moves: [], errors: [] }),
  "/api/vthumbs/*": () => ({ files: [] }),
  "/api/edit/library-list": () => sounds,
  "/api/edit/scan": (_, body) => ({
    folder: body?.folder, dir: "C:\\Demo", narration: acts.map((_, i) => `act-${i + 1}.mp3`), narration_info: {}, clips: ["clip-1-1.mp4"], infographics: [], clip_durations: { "clip-1-1.mp4": 8 },
    premiere: [], images: [], upload: [], ...sounds, hero_ref: heroSlot, hero_refs: { primary: heroSlot, secondary: heroSlot, environment: heroSlot }, dup_clips: [],
  }),
  "/api/edit/stock-search": () => ({
    query: "frozen river", has_pexels: false,
    items: [["image", "Frozen river"], ["video", "River in winter"]].map(([media_type, title]) => ({ media_type, title, source: "Demo", preview_url: "/logo.png", duration: 12, width: 1920, height: 1080, license: "Public domain" })),
  }),
  "/api/fb/media-list": () => ({ ok: true, images: [{ label: "06 Thumbnail: demo.png", rel: "demo/06 Thumbnail/demo.png" }], videos: [] }),
};

export const MAIN_ID = MAIN;
