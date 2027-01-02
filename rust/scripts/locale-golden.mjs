// Records how Intl writes dates, clock times and grouped numbers, for
// rust/app/crates/claudius-locale (GF492):
//
//   node rust/scripts/locale-golden.mjs
//
// - src/locales.json: one small table per language Chromium's interface has
//   (its .lproj folders), which is the language the web page's `undefined`
//   locale is. Each table is checked here against Intl over a year of hours.
// - tests/fixtures/locale_golden.json: Intl's own output for five languages,
//   with midnight, noon and two clock changes.
//
// Run it under node 22 (ICU 77), twice: the files come out byte-identical.
// Keep this file ASCII-only.

import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const CRATE = join(dirname(fileURLToPath(import.meta.url)), "../app/crates/claudius-locale");

// Without fa: its dates are in the Persian calendar.
const LOCALES = (
  "af am ar bg bn ca cs da de el en-GB en-US es es-419 et fi fil fr gu he hi hr hu id it ja kn ko " +
  "lt lv ml mr ms nb nl pl pt-BR pt-PT ro ru sk sl sr sv sw ta te th tr uk ur vi zh-CN zh-TW"
).split(" ");

const hm = { hour: "numeric", minute: "2-digit" };
const hm2 = { hour: "2-digit", minute: "2-digit" };
const hms2 = { ...hm2, second: "2-digit" };
const md = { month: "short", day: "numeric" };

// The option sets the app uses. `{}` with a method is toLocale*String().
const DATES = {
  date: { year: "numeric", month: "numeric", day: "numeric" },
  day: md,
  day_year: { ...md, year: "numeric" },
  weekday_day: { ...md, weekday: "short" },
};
const CLOCKS = {
  time: { hour: "numeric", minute: "numeric", second: "numeric" },
  date_time: {
    year: "numeric", month: "numeric", day: "numeric",
    hour: "numeric", minute: "numeric", second: "numeric",
  },
  hour_minute: hm,
  hour_minute_2: hm2,
  hour_minute_second_2: hms2,
  day_hour_minute: { ...md, ...hm2 },
  day_hour_minute_second: { ...md, ...hms2 },
  day_year_time: { ...md, year: "numeric", ...hms2 },
  weekday_time: { weekday: "short", ...hm },
};
const CYCLES = ["h12", "h23"];

const dtf = (locale, opts, timeZone = "UTC") => new Intl.DateTimeFormat(locale, { ...opts, timeZone });
const SAMPLE = new Date(Date.UTC(2026, 2, 5, 4, 7, 9));

function digitsOf(locale) {
  const f = new Intl.NumberFormat(locale, { useGrouping: false });
  return Array.from({ length: 10 }, (_, i) => f.format(i)).join("");
}

const toLatin = (s, digits) => s.replace(/./gu, (c) => {
  const i = [...digits].indexOf(c);
  return i < 0 ? c : String(i);
});

function pattern(locale, opts, digits) {
  const f = dtf(locale, opts);
  const cycle = f.resolvedOptions().hourCycle;
  const pad = (v, one, two) => (toLatin(v, digits).length > 1 ? `{${two}}` : `{${one}}`);
  // V8's format() writes a plain space for U+202F; formatToParts() doesn't.
  return f.formatToParts(SAMPLE).map(({ type, value }) => {
    switch (type) {
      case "literal":
        if (/[{}]/.test(value)) throw new Error(`${locale}: a brace`);
        return value.replaceAll("\u202f", " ");
      case "year":
        if (toLatin(value, digits).length !== 4) throw new Error(`${locale}: year ${value}`);
        return "{y}";
      case "month":
        return /^[0-9]+$/.test(toLatin(value, digits)) ? pad(value, "M", "MM") : "{b}";
      case "day":
        return pad(value, "d", "dd");
      case "weekday":
        return "{E}";
      case "hour":
        if (cycle === "h23") return pad(value, "H", "HH");
        if (cycle === "h12") return pad(value, "h", "hh");
        if (cycle === "h11") return pad(value, "K", "KK");
        throw new Error(`${locale}: ${cycle}`);
      case "minute":
        return pad(value, "m", "mm");
      case "second":
        return pad(value, "s", "ss");
      case "dayPeriod":
        return "{p}";
      default:
        throw new Error(`${locale}: part ${type}`);
    }
  }).join("");
}

const partOf = (locale, opts, date, type) =>
  dtf(locale, opts).formatToParts(date).find((p) => p.type === type)?.value;

function table(locale) {
  const digits = digitsOf(locale);
  const number = new Intl.NumberFormat(locale);
  const parts = number.formatToParts(-1234567.5);
  const sizes = parts.filter((p) => p.type === "integer").map((p) => p.value.length);
  const one = (type) => parts.find((p) => p.type === type).value;
  const t = {
    months: Array.from({ length: 12 }, (_, m) => partOf(locale, DATES.day, new Date(Date.UTC(2026, m, 5)), "month")),
    // Sunday first.
    weekdays: Array.from({ length: 7 }, (_, d) => partOf(locale, DATES.weekday_day, new Date(Date.UTC(2026, 2, 1 + d)), "weekday")),
    periods: Array.from({ length: 24 }, (_, h) =>
      partOf(locale, { ...hm, hourCycle: "h12" }, new Date(Date.UTC(2026, 2, 5, h, 7)), "dayPeriod") ?? ""),
    year: Number(toLatin(partOf(locale, DATES.date, SAMPLE, "year"), digits)) - 2026,
    h23: dtf(locale, hm).resolvedOptions().hourCycle === "h23",
    group: one("group"),
    decimal: one("decimal"),
    minus: number.formatToParts(-1).filter((p) => p.type !== "integer").map((p) => p.value).join(""),
    // The digits before the first separator: 1,234 and 12.345.
    group_from: number.format(1234).length > 4 ? 4 : 5,
    // 12,34,567.
    lakh: sizes[sizes.length - 2] === 2,
  };
  if (digits !== "0123456789") t.digits = digits;
  for (const [name, opts] of Object.entries(DATES)) t[name] = pattern(locale, opts, digits);
  for (const [name, opts] of Object.entries(CLOCKS)) {
    t[name] = CYCLES.map((hourCycle) => pattern(locale, { ...opts, hourCycle }, digits));
  }
  return t;
}

// What the Rust does with a table, to check each against Intl.
function write(t, p, d) {
  const two = (n) => String(n).padStart(2, "0");
  const [M, D, H, m, s] = [d.getUTCMonth() + 1, d.getUTCDate(), d.getUTCHours(), d.getUTCMinutes(), d.getUTCSeconds()];
  const h = H % 12 || 12;
  const K = H % 12;
  const names = {
    y: () => String(d.getUTCFullYear() + t.year), b: () => t.months[M - 1], E: () => t.weekdays[d.getUTCDay()], p: () => t.periods[H],
    M: () => String(M), MM: () => two(M), d: () => String(D), dd: () => two(D), H: () => String(H), HH: () => two(H),
    h: () => String(h), hh: () => two(h), K: () => String(K), KK: () => two(K), m: () => String(m), mm: () => two(m),
    s: () => String(s), ss: () => two(s),
  };
  const local = (v) => (t.digits ? v.replace(/[0-9]/g, (c) => [...t.digits][Number(c)]) : v);
  return p.replace(/\{(\w+)\}/g, (_, k) => (k === "b" || k === "E" || k === "p" ? names[k]() : local(names[k]())));
}

function check(locale, t) {
  const at = [];
  for (let day = 0; day < 365; day += 5) at.push(new Date(Date.UTC(2026, 0, 1 + day, (day * 7) % 24, (day * 11) % 60, day % 60)));
  for (let h = 0; h < 24; h++) for (const m of [0, 30]) at.push(new Date(Date.UTC(2026, 10, 9, h, m, 0)));
  const same = (name, f, p) => {
    for (const d of at) {
      const [want, got] = [f(d), write(t, p, d)];
      if (want !== got) throw new Error(`${locale} ${name} ${d.toISOString()}: ${JSON.stringify(want)} is written ${JSON.stringify(got)}`);
    }
  };
  for (const [name, opts] of Object.entries(DATES)) same(name, (d) => dtf(locale, opts).format(d), t[name]);
  for (const [name, opts] of Object.entries(CLOCKS)) {
    same(name, (d) => dtf(locale, opts).format(d), t[name][t.h23 ? 1 : 0]);
    CYCLES.forEach((hourCycle, i) => same(`${name} ${hourCycle}`, (d) => dtf(locale, { ...opts, hourCycle }).format(d), t[name][i]));
  }
  // The plain methods use the same sets.
  same("toLocaleDateString", (d) => d.toLocaleDateString(locale, { timeZone: "UTC" }), t.date);
  same("toLocaleTimeString", (d) => d.toLocaleTimeString(locale, { timeZone: "UTC" }), t.time[t.h23 ? 1 : 0]);
  same("toLocaleString", (d) => d.toLocaleString(locale, { timeZone: "UTC" }), t.date_time[t.h23 ? 1 : 0]);
}

// Spaces that don't show, and the marks of right-to-left text, as escapes.
const json = (v) => JSON.stringify(v, null, 0)
  .replace(/[\u00a0\u061c\u200e\u200f\u202f]/g, (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));

const tables = LOCALES.map((l) => {
  const t = table(l);
  check(l, t);
  return `${JSON.stringify(l)}:${json(t)}`;
});
writeFileSync(join(CRATE, "src/locales.json"), `{\n${tables.join(",\n")}\n}\n`);

// ---- the golden -------------------------------------------------------------

const ZONE = "Europe/Berlin";
const INSTANTS = [
  "2026-12-05T23:00:00Z", // midnight
  "2026-12-06T11:00:00Z", // noon
  "2026-12-06T20:05:07Z",
  "2026-03-29T00:59:59Z", // 01:59:59, then 03:00
  "2026-03-29T01:00:00Z",
  "2026-10-25T00:30:00Z", // 02:30, twice
  "2026-10-25T01:30:00Z",
  "2024-02-29T07:08:09Z",
];
const offset = (d) => {
  const p = Object.fromEntries(dtf("en-US", { ...CLOCKS.date_time, hourCycle: "h23" }, ZONE).formatToParts(d).map((x) => [x.type, Number(x.value)]));
  return (Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute, p.second) - d.getTime()) / 1000;
};
const NUMBERS = [0, 7, 999, 1234, 9999, 12345, 1234567, 1234567890, -1234, -0.5, 0.25, 1234.5678, 1999.9996];
const golden = ["en-US", "en-GB", "de-DE", "pt-PT", "ja-JP"].map((locale) => ({
  locale,
  numbers: NUMBERS.map((n) => [n, n.toLocaleString(locale)]),
  dates: INSTANTS.map((iso) => {
    const d = new Date(iso);
    const row = { ms: d.getTime(), offset: offset(d) };
    for (const [name, opts] of Object.entries(DATES)) row[name] = dtf(locale, opts, ZONE).format(d);
    for (const [name, opts] of Object.entries(CLOCKS)) {
      row[name] = [{}, { hourCycle: "h12" }, { hourCycle: "h23" }].map((hc) => dtf(locale, { ...opts, ...hc }, ZONE).format(d));
    }
    return row;
  }),
}));
mkdirSync(join(CRATE, "tests/fixtures"), { recursive: true });
writeFileSync(join(CRATE, "tests/fixtures/locale_golden.json"), `${JSON.stringify(golden, null, 1)}\n`);
console.log(`${LOCALES.length} languages, ICU ${process.versions.icu}`);
