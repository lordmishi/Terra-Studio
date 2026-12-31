// Screen check: opens every main view of Terra Studio in a headless browser with made-up data and fails on
// duplicate IDs, page errors, sideways overflow, low text contrast and controls without a name.
//
//   npm ci && npx playwright install chromium      (once, inside tests/ui)
//   npm run check                                  every view, both themes, default and smallest window
//   npm run check -- --only edit                   only views whose name contains "edit"
//   npm run check -- --shots shots                 also save a screenshot of every view
//   npm run self-test                              breaks the page on purpose; passes only if each break is caught
//
// A new view goes in VIEWS below. A new local API call goes in fixtures.mjs.
import { readFileSync, readdirSync, mkdirSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import path from "node:path";
import { chromium } from "playwright";
import { API, MAIN_ID, NOW } from "./fixtures.mjs";

const { values: args } = parseArgs({ options: { only: { type: "string", default: "" }, shots: { type: "string" }, "self-test": { type: "boolean" } } });
const ASSETS = fileURLToPath(new URL("../../assets/", import.meta.url));
const asset = name => readFileSync(path.join(ASSETS, name));
// The same five parts, in the same order, as the page constant in src/main.rs.
const PAGE = ["head", "style", "mid", "body", "tail"].map(p => asset(`${p}.part`).toString("utf8")).join("");
const AXE = readFileSync(createRequire(import.meta.url).resolve("axe-core/axe.min.js"), "utf8");
const ORIGIN = "http://terra.test";
// The logo, and any font that is in assets. A font the page asks for that is not there fails the check.
const FILES = { "/logo.png": ["logo.png", "image/png"] };
for (const f of readdirSync(ASSETS)) if (f.endsWith(".woff2")) FILES[`/fonts/${f}`] = [f, "font/woff2"];

// The default and the smallest size of the app's own window, as set in src/main.rs.
const CONFIGS = [["default", { width: 1440, height: 920 }], ["smallest", { width: 1024, height: 680 }]]
  .flatMap(([size, viewport]) => [["forest", "terang"], ["charcoal", "batu"]].map(([theme, skin]) => ({ name: `${size}-${theme}`, viewport, skin })));

// [name, code run in the page to open it, selector that must be visible once it is open]
const click = sel => `document.querySelector(${JSON.stringify(sel)}).click()`;
const step = key => `openMake(${JSON.stringify(MAIN_ID)},${JSON.stringify(key)});VD.open=true;renderDetail()`;
const VIEWS = [
  ["home-board", `show("today");${click('#home-seg [data-view="board"]')}`, "#td-pipe"],
  ["home-week", `show("today");${click('#home-seg [data-view="week"]')}`, "#wk"],
  ["home-month", `show("today");${click('#home-seg [data-view="month"]')}`, "#cal"],
  ["studio-videos", `VD.view="list";studioTab="videos";show("make")`, "#vl-rows"],
  ["studio-ideas", `show("ideas")`, "#o-ideas .idea2"],
  ...["topic", "titles", "hook", "outline", "script", "check", "voice", "pack", "info", "thumb", "seo", "upload"].map(k => [`studio-${k}`, step(k), `#vd-pane [data-tool="${k}"]`]),
  ...["tl", "guide", "tools"].map((k, i) => [`studio-edit-${k}`, `ED.tab="${k}";${step("edit")};edRender()`, `#ed-t${i}`]),
  ["studio-coach", `openMake("${MAIN_ID}","hook");VD.open=true;renderDetail();document.querySelector(".hc").scrollIntoView()`, "#hc-out [data-hc=use]"],
  ["studio-title-check", `openMake("${MAIN_ID}","titles");VD.open=true;renderDetail();document.querySelector(".tc").scrollIntoView()`, "#tc-out [data-tc=use]"],
  ["studio-older-script", `openMake("demo-script","script")`, "#vd-old [data-old=title]"],
  ["studio-edit-film-gaps", `work(${JSON.stringify(MAIN_ID)}).film={match:{}};ED.gapAsk=${JSON.stringify(MAIN_ID)};ED.tab="tl";${step("edit")};edRender()`, "#ed-film-any"],
  ["studio-edit-picture-check", `edScan(${JSON.stringify(MAIN_ID)}).then(S=>{Object.assign(S,{images:["beast-hunting.png","beast-running.png","old-map.png"]});const id=${JSON.stringify(MAIN_ID)},g="p".repeat(72)+"a".repeat(72),x=(p,l)=>({s:"1",q:pkHash(""),l,p});CFG.has_image=true;`
    + `work(id).qa={seen:{"03 Images/beast-hunting.png":x([{k:"body",t:"The animal has five legs.",f:"Show four legs."}],g),"03 Images/beast-running.png":x([{k:"animal",t:"This is a modern lion.",f:"Show the example beast."}],g),"03 Images/old-map.png":x([{k:"text",t:"The word Eurasia is misspelled.",f:"Spell it Eurasia."}],"")}};`
    + `const k=filmKeys(edPlan(id,true).shots);work(id).film={match:{[k[0]]:{sub:"03 Images",file:"beast-hunting.png"},[k[4]]:{sub:"03 Images",file:"beast-running.png"}}};const q=work(id).qa,F=qaFiles(id,edPlan(id),qaUses(edPlan(id)));F.forEach(f=>{if(q.seen[f.k])q.seen[f.k].q=f.q});ED.tab="tl";${step("edit")};edRender();document.querySelector("#ed-qa").scrollIntoView()})`, "#ed-qa [data-qa-keep]"],
  ["infographics-connect", `CFG.claude_via="";show("graphics")`, "#gr-check"],
  ["infographics-made", `CFG.claude_via="claude_cli";show("graphics");grOpen("demo")`, "#gr-chg-go"],
  ...["planner", "card", "monet"].map(k => [`social-${k}`, `show("social");setSocTab("${k}")`, `#soc-${k}`]),
  ["social-parts", `CUT.src=${JSON.stringify(MAIN_ID)};show("social");setSocTab("planner")`, "#cut-box [data-cut-make]"],
  ...["overview", "action", "learn", "shorts", "social"].map(k => [`analytics-${k}`, `show("growth");setAnaTab("${k}")`, `#ana-${k}`]),
  ...["voice", "image", "ai", "channel"].map(k => [`settings-${k}`, `show("settings");setSettingsTab("${k}")`, `#p-settings [data-set-panel="${k}"]`]),
  ["studio-hook-run-with", `Object.assign(CFG,{provider:"antigravity_cli",cli_ai:{has_claude_cli:true,has_antigravity_cli:true}});${step("hook")};runPaint()`, "input[data-runk=coach][value=claude_cli]"],
  ["settings-ai-pair", `Object.assign(CFG,{cli_ai:{has_claude_cli:true,has_antigravity_cli:true,claude_router:"router.example"},provider_choice:"antigravity_cli"});show("settings");setSettingsTab("ai");$("#cfg-provider").value="antigravity_cli";showProv();pairFields()`, "[data-signin=claude]"],
  ["dialog-plan", `show("today");openPlan(plans()[0])`, "#plan-dlg"],
  ["dialog-stock", `openStockModal("1.1","A frozen river")`, "#stock-dlg"],
  ["dialog-social-post", `openSocPostDialog(socPosts()[0])`, "#soc-post-dlg"],
  ["dialog-social-log", `openSocLogDialog(null,socLogs()[0])`, "#soc-log-dlg"],
  ["dialog-facebook", `openFbPublishDialog({post:socPosts()[1]})`, "#fb-pub-dlg"],
];

const RULES = {
  contrast: ["color-contrast"],
  "no name": ["button-name", "link-name", "label", "select-name", "input-button-name", "aria-input-field-name", "aria-toggle-field-name", "aria-tab-name", "aria-command-name", "summary-name", "aria-dialog-name"],
};
const KIND = Object.fromEntries(Object.entries(RULES).flatMap(([kind, ids]) => ids.map(id => [id, kind])));

async function openApp(browser, { viewport, skin }, html = PAGE) {
  const context = await browser.newContext({ viewport, reducedMotion: "reduce", locale: "en-US", timezoneId: "UTC", serviceWorkers: "block" });
  await context.addInitScript(s => { localStorage.setItem("ts-look", JSON.stringify(s)); localStorage.setItem("ts-ver2", "true"); }, skin);
  const page = await context.newPage();
  const errors = [];
  await page.clock.setFixedTime(NOW);
  page.on("pageerror", e => errors.push(e.message.split("\n")[0]));
  page.on("console", m => { if (m.type() === "error") errors.push(m.text()); });
  await page.route("**/*", route => {
    const url = new URL(route.request().url()), method = route.request().method();
    if (url.origin !== ORIGIN) { errors.push(`request to the internet: ${url.origin}`); return route.abort(); }
    if (url.pathname === "/") return route.fulfill({ contentType: "text/html; charset=utf-8", body: html });
    const file = FILES[url.pathname];
    if (file) return route.fulfill({ contentType: file[1], body: asset(file[0]) });
    // Clips and voice files: an empty answer is enough, because no view plays them.
    if (/^\/api\/(vmedia|audio)\//.test(url.pathname)) return route.fulfill({ contentType: "video/mp4", body: "" });
    if (url.pathname.startsWith("/api/ytthumb/")) return route.fulfill({ contentType: "image/svg+xml", body: `<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="320" height="180" fill="#4a5a50"/></svg>` });
    const stub = API[url.pathname] || API[url.pathname.replace(/[^/]+$/, "*")];
    if (!stub) { errors.push(`local API call with no made-up answer: ${method} ${url.pathname}`); return route.fulfill({ status: 404, json: { error: "not stubbed" } }); }
    let body = null;
    try { body = route.request().postDataJSON(); } catch {}
    if (url.pathname === "/api/last" && method === "POST" && body?.value?.data == null) errors.push(`saved nothing over "${body?.key}", which wipes it`);
    return route.fulfill({ json: stub(method, body) });
  });
  await page.goto(ORIGIN);
  // The last thing the app does on start is save this flag, after its data is in and the first tab is drawn.
  await page.waitForFunction(() => localStorage.getItem("ts-tab") !== null);
  await page.evaluate(() => document.fonts.ready);
  await page.addStyleTag({ content: "*,*::before,*::after{animation:none!important;transition:none!important}" });
  await page.evaluate(AXE);
  return { page, errors, close: () => context.close() };
}

// The page redraws itself after local calls, so wait until nothing has changed for a moment.
const settle = page => page.evaluate(() => new Promise(done => {
  let quiet;
  const finish = () => { clearTimeout(quiet); clearTimeout(limit); seen.disconnect(); done(); };
  const again = () => { clearTimeout(quiet); quiet = setTimeout(finish, 250); };
  const limit = setTimeout(finish, 4000);
  const seen = new MutationObserver(again);
  seen.observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
  again();
}));

async function inspect({ page, errors }, [, open, ready]) {
  const found = [], add = (kind, where, detail = "") => found.push({ kind, where, detail });
  try {
    await page.evaluate(code => { document.querySelectorAll("dialog[open]").forEach(d => d.close()); return (0, eval)(`(()=>{${code}})()`); }, open);
    await page.locator(ready).first().waitFor({ state: "visible", timeout: 5000 });
  } catch (e) { add("not open", ready, e.message.split("\n")[0]); }
  await settle(page);

  const layout = await page.evaluate(() => {
    const out = [], count = new Map(), name = el => el.id ? `#${el.id}` : `${el.tagName.toLowerCase()}${[...el.classList].map(c => `.${c}`).join("")}`;
    document.querySelectorAll("[id]").forEach(el => count.set(el.id, (count.get(el.id) || 0) + 1));
    count.forEach((n, id) => { if (n > 1) out.push({ kind: "duplicate id", where: `#${id}`, detail: `${n} times` }); });
    const areas = [document.documentElement, document.querySelector("#main"), ...document.querySelectorAll("dialog[open]")];
    for (const area of areas) {
      const extra = area.scrollWidth - area.clientWidth;
      if (extra <= 1) continue;
      const edge = area.getBoundingClientRect().left + area.clientLeft + area.clientWidth;
      // Name the widest element that is not inside its own sideways scroller.
      let worst = null, far = edge + 1;
      for (const el of area.querySelectorAll("*")) {
        const right = el.getBoundingClientRect().right;
        if (right <= far) continue;
        let p = el.parentElement;
        while (p && p !== area && getComputedStyle(p).overflowX === "visible") p = p.parentElement;
        if (!p || p === area) { worst = el; far = right; }
      }
      out.push({ kind: "overflow", where: name(area), detail: `${extra}px too wide${worst ? `, from ${name(worst)}` : ""}` });
    }
    return out;
  });
  found.push(...layout);

  const { violations, incomplete } = await page.evaluate(rules => {
    const dialog = document.querySelector("dialog[open]");
    return axe.run(dialog || document, { runOnly: { type: "rule", values: rules }, resultTypes: ["violations", "incomplete"], elementRef: false });
  }, Object.keys(KIND));
  for (const v of violations) for (const node of v.nodes) {
    const c = node.any[0]?.data;
    add(KIND[v.id], node.target.join(" ").replace(/\[data-[^\]]*\]|:nth-child\(\d+\)/g, ""), v.id === "color-contrast" ? `${c.contrastRatio}:1, needs ${c.expectedContrastRatio} (${c.fgColor} on ${c.bgColor})` : v.help);
  }
  // Errors from the start of the app are still in the list when the first view is read.
  [...new Set(errors)].forEach(e => add("page error", "script", e));
  errors.length = 0;
  const unsure = incomplete.filter(r => r.id === "color-contrast").reduce((n, r) => n + r.nodes.length, 0);
  return { found, unsure };
}

async function check(browser) {
  const views = VIEWS.filter(([name]) => name.includes(args.only));
  if (!views.length) throw new Error(`No view has "${args.only}" in its name.`);
  if (args.shots) mkdirSync(args.shots, { recursive: true });
  const problems = new Map();
  let unsure = 0;
  await Promise.all(CONFIGS.map(async config => {
    const app = await openApp(browser, config);
    for (const view of views) {
      const r = await inspect(app, view);
      unsure += r.unsure;
      if (args.shots) await app.page.screenshot({ path: path.join(args.shots, `${config.name}-${view[0]}.png`) });
      for (const f of r.found) {
        const key = `${f.kind}  ${f.where}  ${f.detail}`;
        problems.set(key, (problems.get(key) || new Set()).add(`${config.name}/${view[0]}`));
      }
    }
    await app.close();
  }));
  for (const [what, places] of [...problems].sort()) { const where = [...places]; console.log(`FAIL  ${what}\n      in ${where.slice(0, 4).join(", ")}${where.length > 4 ? ` and ${where.length - 4} more` : ""}`); }
  console.log(`${views.length} views x ${CONFIGS.length} layouts: ${problems.size ? `${problems.size} different problems` : "no problems"}.` +
    (unsure ? ` ${unsure} texts (icons, text over an image, text scrolled out of a table) could not be measured for contrast.` : ""));
  return !problems.size;
}

// Each break changes the page the way a bad edit would. The unbroken page must pass and each broken one must fail for its own reason.
const BREAKS = {
  contrast: html => html.replace(/--muted:#[0-9A-F]{6}/, "--muted:#C9D1CB"),
  "duplicate id": html => html.replace("</body>", '<div id="main"></div></body>'),
  "no name": html => html.replace('<div id="soc-planner"', '<button type="button"></button><div id="soc-planner"'),
  overflow: html => html.replace("</style>", "#soc-planner{min-width:2400px}</style>"),
  "page error": html => html.replace("function renderSocPlanner(){", "function renderSocPlanner(){setTimeout(()=>missingName());"),
};
async function selfTest(browser) {
  const view = VIEWS.find(([name]) => name === "social-planner");
  let ok = true;
  for (const [kind, edit] of [["nothing", html => html], ...Object.entries(BREAKS)]) {
    const html = edit(PAGE);
    if (kind !== "nothing" && html === PAGE) { console.log(`FAIL  the "${kind}" break no longer matches the page, so update BREAKS`); ok = false; continue; }
    const app = await openApp(browser, CONFIGS[0], html);
    const { found } = await inspect(app, view);
    await app.close();
    const hit = found.find(f => f.kind === kind), good = kind === "nothing" ? !found.length : !!hit;
    ok &&= good;
    console.log(`${good ? "ok  " : "FAIL"}  broke ${kind}: ${hit ? `caught ${hit.where} ${hit.detail}` : `${found.length} problems found`}`);
  }
  return ok;
}

const browser = await chromium.launch();
try { process.exitCode = await (args["self-test"] ? selfTest(browser) : check(browser)) ? 0 : 1; }
finally { await browser.close(); }
