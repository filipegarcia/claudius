/**
 * Calendar-day windows in the process's local timezone, DST-safe.
 *
 * CC 2.1.334 parity — "Fixed `/stats` leaving out today where daylight saving
 * time skips midnight". Claudius's Cost page had the same family of bug: its
 * "Last 7d / 30d" tiles and 60-day chart built windows as
 * `dayKey(now - i * 86_400_000)`. A 23-hour spring-forward day makes that
 * skip a date (yesterday's spend vanished from the tiles), and a 25-hour
 * fall-back day lists one date twice. Stepping the calendar date from local
 * noon never lands on the wrong day.
 */

/** `YYYY-MM-DD` for a local date. */
export function localDayKey(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** The trailing `n` calendar days ending on `todayMs`'s date, oldest first. */
export function trailingDays(todayMs: number, n: number): string[] {
  const out: string[] = [];
  for (let i = n - 1; i >= 0; i--) {
    const d = new Date(todayMs);
    d.setHours(12, 0, 0, 0);
    d.setDate(d.getDate() - i);
    out.push(localDayKey(d));
  }
  return out;
}
