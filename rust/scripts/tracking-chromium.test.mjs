// Letter-spacing (Tailwind's `tracking-*`) in headless Chromium, on static
// pages (no dev server): `node --test rust/scripts/tracking-chromium.test.mjs`.
// Each element is the TS's markup, class for class from its .tsx, over the
// compiled globals.css and the bundled Geist; the numbers are the ones the
// Rust tests pin.
//
// - T07b2d2: `tracking-tight` (-0.025em) on the splash greeting
//   (SplashScreen.tsx) and the welcome title (WelcomeSplash.tsx), lines that
//   wrap: the spacing follows every character, the last of a line too, and
//   counts when a line is fitted; a space that ends a line hangs, its
//   spacing with it; `text-center` centres each line by that width; and
//   Chromium turns the common ligatures off (`ff`, `fi` in Geist).
// - U43a3: the prompt cards' `text-[11px]` / `text-[10px] uppercase
//   tracking-wide` caps (Overlay.tsx, PermissionPrompt.tsx,
//   McpElicitationPrompt.tsx, AskUserQuestionPrompt.tsx), the ask's preview
//   label wrapping.
// - T07b2a1b: the goal banner's "Goal achieved" badge (GoalBanner.tsx):
//   `tracking-wide`, and the 13.33 px line `text-[10px]` gets from `text-xs`'s
//   unitless `calc(1 / 0.75)`. CC 2.1.354's "Goal ended \u2014 limit reached"
//   label (a goal its stop condition ended) is the same caps, muted.
import assert from "node:assert/strict";
import { readFileSync, realpathSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withPage } from "./clamp-chromium.mjs";

const read = (path) => readFileSync(new URL(`../../components/${path}`, import.meta.url), "utf8");
const pick = (source, re) => {
  const m = source.match(re);
  if (!m) throw new Error(`no match for ${re}`);
  return m[1];
};
const splash = read("chat/SplashScreen.tsx");
const welcome = read("welcome/WelcomeSplash.tsx");
const overlay = read("overlays/Overlay.tsx");
const permission = read("chat/PermissionPrompt.tsx");
const elicitation = read("chat/McpElicitationPrompt.tsx");
const ask = read("chat/AskUserQuestionPrompt.tsx");
const goal = read("chat/GoalBanner.tsx");

const CLASSES = {
  splashRoot: pick(splash, /return \(\s*<div className="([^"]+)">\s*<ClaudiusMark/),
  splashTitle: pick(splash, /<h1\s+className="([^"]+)"\s+data-testid="splash-greeting"/),
  welcomeMain: pick(welcome, /<main className="([^"]+)">/),
  welcomeColumn: pick(welcome, /<main[^>]*>\s*<div className="([^"]+)">/),
  welcomeTitle: pick(welcome, /<h1 className="([^"]+)">Welcome to Claudius<\/h1>/),
  overlaySubtitle: pick(overlay, /<div className="([^"]+)">\{subtitle/),
  permissionCaps: pick(permission, /<div className="([^"]+)">\s*<span>Permission required<\/span>/),
  elicitationCaps: pick(elicitation, /<div className="([^"]+)">\s*<span>MCP server request<\/span>/),
  opens: pick(elicitation, /<div className="([^"]+)">Opens<\/div>/),
  askHeader: pick(ask, /data-testid="ask-question-header"\s+dir="auto"\s+className="([^"]+)"/),
  askAnswerRow: pick(ask, /<div className="([^"]+)">\s*<Pencil className="[^"]+" \/>\s*Your answer/),
  askAnswerIcon: pick(ask, /<Pencil className="([^"]+)" \/>\s*Your answer/),
  askPreviewLabel: pick(ask, /<div className="([^"]+)">\s*Preview \u00b7 \{label\}/),
  goalRow: pick(goal, /"(mx-auto flex w-full max-w-\[var\(--chat-col\)\] items-start gap-2 px-4 text-xs)"/),
  goalBadge: pick(goal, /<span className="([^"]+)">\s*<Sparkles/),
  goalBadgeIcon: pick(goal, /<Sparkles className="([^"]+)" aria-hidden \/>/),
  goalLimit: pick(goal, /data-testid="goal-banner-limit"\s+className="([^"]+)"/),
};

const { compile: compileGlobals } = await import(import.meta.resolve("@tailwindcss/node"));
const { Scanner } = await import(import.meta.resolve("@tailwindcss/oxide"));
const globalsPath = fileURLToPath(new URL("../../app/globals.css", import.meta.url));
const globals = await compileGlobals(readFileSync(globalsPath, "utf8"), {
  base: dirname(globalsPath),
  onDependency: () => {},
});
const components = realpathSync(fileURLToPath(new URL("../../components", import.meta.url)));
const globalsCss = globals.build(
  new Scanner({
    sources: [
      { base: components, pattern: "chat/{SplashScreen,PermissionPrompt,McpElicitationPrompt,AskUserQuestionPrompt,GoalBanner}.tsx", negated: false },
      { base: components, pattern: "welcome/WelcomeSplash.tsx", negated: false },
      { base: components, pattern: "overlays/Overlay.tsx", negated: false },
    ],
  }).scan(),
);
const fonts = new URL("../app/crates/claudius-gpui-theme/assets/fonts/", import.meta.url).href;
const FACES = [["Regular", 400], ["Medium", 500], ["SemiBold", 600], ["Bold", 700]]
  .map(([name, weight]) => `@font-face { font-family: "Geist"; src: url("${fonts}Geist-${name}.ttf"); font-weight: ${weight}; }`)
  .join("\n");
// next/font/google's `.variable` classes on <html> (app/layout.tsx).
const NEXT_FONTS = `:root { --font-geist-sans: "Geist"; --font-geist-mono: "Geist Mono"; }`;

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const svg = (cls) => `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" class="${cls}"></svg>`;

// Lays `html` out in a `width` px wide page and reads the element `#t`: its
// box (from the page's left and top), and its text's lines (each line's
// text, its first character's x from the box's left, and the width from
// there to its last character's right edge, the letter-spacing after it
// included; a space that ends a line takes no room). LayoutUnits (1/64 px),
// so exact in decimal.
async function lay(page, width, html) {
  await page.setViewportSize({ width, height: 900 });
  return await page.evaluate((html) => {
    document.body.innerHTML = html;
    const t = document.getElementById("t");
    const box = t.getBoundingClientRect();
    const walker = document.createTreeWalker(t, NodeFilter.SHOW_TEXT);
    const lines = [];
    let node;
    while ((node = walker.nextNode())) {
      const s = node.data;
      for (let i = 0; i < s.length; i++) {
        const r = document.createRange();
        r.setStart(node, i);
        r.setEnd(node, i + 1);
        const rects = [...r.getClientRects()].filter((q) => q.width > 0);
        if (!rects.length) continue;
        const q = rects[0];
        let line = lines.find((l) => Math.abs(l.y - q.y) < 1);
        if (!line) {
          line = { y: q.y, text: "", x: q.x - box.left, right: 0 };
          lines.push(line);
        }
        line.text += s[i];
        line.right = Math.max(line.right, q.right - box.left);
      }
    }
    return {
      box: [box.left, box.top, box.width, box.height],
      lines: lines.map((l) => [l.text, l.x, l.right - l.x]),
    };
  }, html);
}

async function setUp(page) {
  await page.addStyleTag({ content: FACES + "\n" + NEXT_FONTS + "\n" + globalsCss });
  await page.evaluate(async () => {
    for (const w of [400, 500, 600]) await document.fonts.load(`${w} 16px Geist`);
    document.documentElement.style.cssText = "background: white; color: black;";
    document.body.style.cssText = "margin: 0; padding: 0;";
  });
}

const C = CLASSES;

// The splash's column in a `width` px window (the transcript's full width,
// as natively): the greeting, `#t`.
const splashPage = (text) =>
  `<div class="${C.splashRoot}" style="min-height: 400px;"><h1 id="t" class="${C.splashTitle}">${esc(text)}</h1></div>`;
// WelcomeSplash's `<main>` (the rail beside it is not the window's) and its
// column, the title `#t`, the lead paragraph making the column `max-w-md`.
const welcomePage = () =>
  `<div style="display: flex; height: 600px;"><main class="${C.welcomeMain}"><div class="${C.welcomeColumn}">` +
  `<h1 id="t" class="${C.welcomeTitle}">Welcome to Claudius</h1>` +
  `<p class="mb-8 text-sm">Claude Code in your browser. To get started, open one of your own projects as a workspace \u2014 then drop into the community to say hi.</p>` +
  `</div></main></div>`;

/** claudius-prompts' prompt_headers.rs's long option label. */
const LONG_LABEL = "Compact table with sortable columns, a pinned header and filters";

async function measureAll(page, version) {
  await setUp(page);
  const out = { version };
  // T07b2d2. The greeting at the splash tests' clock (hour-independent:
  // the 10-minute bucket 2833913, no name) in an 800 px window, in one at
  // 459 px (its 395 px column fits the tracked line, 386.375 wide, and not
  // the untracked one, 406.625), and at 360 px, where it wraps.
  const greeting = "What are we building today?";
  out.greeting = {};
  for (const w of [800, 459, 360]) out.greeting[w] = await lay(page, w, splashPage(greeting));
  out.greetingUntracked = await lay(page, 800, splashPage(greeting).replace("tracking-tight", ""));
  // Ligatures: Geist's `ff` and `fi` are off with the spacing on.
  out.ligatures = await lay(page, 800, splashPage("Coffee's ready, office fluff"));
  // The welcome title in a 1280 px window, in a 360 px one (its 296 px
  // column fits the tracked 288.78 and not the untracked 303.03) and in a
  // 300 px one, where it wraps.
  out.welcome = {};
  for (const w of [1280, 360, 300]) out.welcome[w] = await lay(page, w, welcomePage());
  // U43a3. The caps, each as a box of its own.
  const block = (cls, text) => `<div id="t" class="${cls}">${esc(text)}</div>`;
  const rowSpan = (cls, text) => `<div class="${cls}"><span id="t">${esc(text)}</span></div>`;
  out.caps = {
    exitPlanMode: await lay(page, 1280, `<div style="width: 400px">${block(C.overlaySubtitle, "ExitPlanMode")}</div>`),
    permission: await lay(page, 1280, rowSpan(C.permissionCaps, "Permission required")),
    elicitation: await lay(page, 1280, rowSpan(C.elicitationCaps, "MCP server request")),
    opens: await lay(page, 1280, `<div style="width: 400px">${block(C.opens, "Opens")}</div>`),
    askHeader: await lay(page, 1280, `<div style="width: 400px"><p id="t" dir="auto" class="${C.askHeader}">Layout</p></div>`),
    askAnswer: await lay(
      page,
      1280,
      `<div style="width: 400px"><div id="t" class="${C.askAnswerRow}">${svg(C.askAnswerIcon)}\n        Your answer\n      </div></div>`,
    ),
    askPreview: await lay(page, 1280, `<div style="width: 400px">${block(C.askPreviewLabel, "Preview \u00b7 Table")}</div>`),
    // A long option's label in the native preview pane's 427.5 px content
    // box (1280 x 800): 432.52 px tracked (414.02 untracked), so it wraps.
    askPreviewLong: await lay(page, 1280, `<div style="width: 427.5px">${block(C.askPreviewLabel, `Preview \u00b7 ${LONG_LABEL}`)}</div>`),
  };
  // T07b2a1b. The badge in the goal row's `text-xs`.
  out.goal = await lay(
    page,
    1280,
    `<div class="${C.goalRow}"><div class="flex min-w-0 flex-1 flex-col gap-0.5"><div class="flex min-w-0 items-center gap-2">` +
      `<span class="min-w-0 truncate">Ship the release</span>` +
      `<span id="t" class="${C.goalBadge}">${svg(C.goalBadgeIcon)}\n                Goal achieved\n              </span></div></div></div>`,
  );
  // CC 2.1.354: the limit-reached label in the same row.
  out.goalLimit = await lay(
    page,
    1280,
    `<div class="${C.goalRow}"><div class="flex min-w-0 flex-1 flex-col gap-0.5"><div class="flex min-w-0 items-center gap-2">` +
      `<span class="min-w-0 truncate">Ship the release</span>` +
      `<span id="t" class="${C.goalLimit}">\n                Goal ended \u2014 limit reached\n              </span></div></div></div>`,
  );
  return out;
}

const line = (text, x, width) => [text, x, width];
const one = (box, text, width) => ({ box, lines: [line(text, 0, width)] });

// What the Rust tests pin (claudius-gpui-theme tests/tracking_text.rs,
// claudius-chat tests/splash.rs, claudius-workspaces-ui tests/view.rs,
// claudius-prompts tests/prompt_headers.rs, claudius-panels tests/view.rs).
const WANT = {
  greeting: {
    800: one([206.8125, 170, 386.375, 36], "What are we building today?", 386.375),
    459: one([36.3125, 170, 386.375, 36], "What are we building today?", 386.375),
    360: {
      box: [32, 152, 296, 72],
      lines: [line("What are we building", 5.5, 285), line("today?", 100.46875, 95.046875)],
    },
  },
  greetingUntracked: one([196.6875, 170, 406.625, 36], "What are we building today?", 406.625),
  ligatures: one([224.296875, 170, 351.390625, 36], "Coffee's ready, office fluff", 351.390625),
  welcome: {
    1280: one([495.609375, 242, 288.78125, 36], "Welcome to Claudius", 288.78125),
    360: one([35.609375, 222, 288.78125, 36], "Welcome to Claudius", 288.78125),
    300: {
      box: [32, 204, 236, 72],
      lines: [line("Welcome to", 36.203125, 163.59375), line("Claudius", 58.5625, 118.875)],
    },
  },
  caps: {
    exitPlanMode: one([0, 0, 400, 16.5], "ExitPlanMode", 85.3125),
    permission: one([0, 0, 128.65625, 16.5], "Permission required", 128.65625),
    elicitation: one([0, 0, 125.546875, 16.5], "MCP server request", 125.546875),
    opens: one([0, 0, 400, 15], "Opens", 34.6875),
    askHeader: one([0, 0, 400, 15], "Layout", 38.9375),
    askAnswer: { box: [0, 0, 400, 15], lines: [line("Your answer", 20, 73.515625)] },
    askPreview: one([0, 0, 400, 15], "Preview \u00b7 Table", 83.78125),
    askPreviewLong: {
      box: [0, 0, 427.5, 30],
      lines: [
        line("Preview \u00b7 Compact table with sortable columns, a pinned header and", 0, 391.09375),
        line("filters", 0, 38.671875),
      ],
    },
  },
  goal: { box: [368.984375, 1.328125, 98.796875, 13.328125], lines: [line("Goal achieved", 16, 82.796875)] },
  goalLimit: {
    box: [368.984375, 1.328125, 158.671875, 13.328125],
    lines: [line("Goal ended \u2014 limit reached", 0, 158.671875)],
  },
};

test("letter-spacing in Chromium", async (t) => {
  const result = await withPage(measureAll);
  t.diagnostic(JSON.stringify(result));
  // The browser version is reported in the diagnostic only.
  const got = { ...result };
  delete got.version;
  assert.deepEqual(got, WANT);
  // The same on a second launch.
  const again = await withPage(measureAll);
  assert.deepEqual(again, result);
});
