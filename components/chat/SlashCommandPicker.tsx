"use client";

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Check, Wrench, Cpu, Zap, ExternalLink } from "lucide-react";
import {
  CATEGORY_LABELS,
  descriptionWordPrefixScore,
  foldSlashText,
  fuzzySlashMatchIndices,
  isConfidentSlashMatch,
  isMcpPromptHead,
  mergeSuggestions,
  type SdkSlashCommandInfo,
  type SlashSuggestion,
} from "@/lib/shared/slash-commands";
import type { SlashArgOption } from "@/lib/shared/slash-args";
import { cn } from "@/lib/utils/cn";
import { isImeComposing } from "@/lib/client/key-match";
import { isHeldRepeat } from "@/lib/client/composer-keys";
import { shouldResetHighlight } from "@/lib/shared/picker-highlight";

type Props = {
  value: string;
  sdkSlashCommands: string[];
  sdkSkills: string[];
  /** Rich SDK command metadata from supportedCommands(); enriches SDK-only entries. */
  sdkRichCommands?: SdkSlashCommandInfo[];
  onSelect: (cmd: string) => void;
  onClose: () => void;
  /**
   * CC 2.1.265 — whether Enter selects the highlighted command. True only when
   * the slash token is at the start of the input (the composer is "in command
   * mode"). For a `/word` typed mid-prompt the picker is an advisory match list
   * — Tab/click insert, but Enter still submits the message — so this is false
   * and the Enter branches below are skipped. Defaults to true.
   */
  captureEnter?: boolean;
};

const HANDLER_BADGE: Record<SlashSuggestion["handler"], { label: string; tone: string; icon: typeof Wrench }> = {
  native: { label: "app", tone: "text-emerald-300 bg-emerald-500/10", icon: Zap },
  sdk: { label: "sdk", tone: "text-sky-300 bg-sky-500/10", icon: Cpu },
  external: { label: "external", tone: "text-[var(--muted)] bg-[var(--panel-2)]", icon: ExternalLink },
};

function fuzzyScore(needle: string, rawHay: string): number {
  if (!needle) return 0;
  // CC 2.1.352 — fold the name like the filter (NFC + lowercase), so an
  // NFD-stored or capitalised non-ASCII name still matches what's typed.
  const hay = foldSlashText(rawHay);
  const i = hay.indexOf(needle);
  if (i === 0) return 100;
  if (i > 0) return 60 - i;
  // subsequence match
  let h = 0;
  let n = 0;
  let score = 0;
  while (h < hay.length && n < needle.length) {
    if (hay[h] === needle[n]) {
      score += 1;
      n += 1;
    }
    h += 1;
  }
  return n === needle.length ? score : -1;
}

/** Collapses sorted, unique code-point indices into `[start, end)` runs of consecutive values. */
function toRuns(indices: number[]): Array<[number, number]> {
  const runs: Array<[number, number]> = [];
  let start = -1;
  let prev = -2;
  for (const i of indices) {
    if (i !== prev + 1) {
      if (start >= 0) runs.push([start, prev + 1]);
      start = i;
    }
    prev = i;
  }
  if (start >= 0) runs.push([start, prev + 1]);
  return runs;
}

/**
 * Renders a command name with the characters that matched the typed filter
 * bolded — CC 2.1.227 parity ("matched characters are bolded instead of
 * recolored"). Falls back to plain text when there's no filter or the name
 * itself didn't match (the row matched via an alias/description instead).
 *
 * Splits `name` by Unicode code point (`Array.from`), not UTF-16 code unit
 * (`.split("")`) — the latter cuts a surrogate-pair emoji or an
 * NFD-decomposed accented character (base + combining mark) in half across
 * two DOM nodes, which is exactly the glyph-breaking regression the CC
 * 2.1.227 changelog's "emoji or accented names keep their glyphs" clause is
 * about avoiding. Matched runs are collapsed into contiguous `<span>`s
 * (one per run, not one per character) — cheaper, and it's what keeps a
 * multi-code-point glyph that's fully inside one run intact as a single
 * rendered string rather than relying on the browser to visually reunite
 * adjacent single-character elements.
 */
function HighlightedCommandName({ name: rawName, filter }: { name: string; filter: string }) {
  // CC 2.1.352 — the indices count code points of the NFC form (see
  // `fuzzySlashMatchIndices`), so render that form: an NFD name would
  // otherwise bold the wrong letters.
  const name = rawName.normalize("NFC");
  const indices = useMemo(() => fuzzySlashMatchIndices(filter, name), [filter, name]);
  if (!indices || indices.length === 0) return <>{name}</>;
  const chars = Array.from(name);
  const runs = toRuns(indices);
  const nodes: ReactNode[] = [];
  let cursor = 0;
  runs.forEach(([start, end], i) => {
    if (start > cursor) nodes.push(chars.slice(cursor, start).join(""));
    nodes.push(
      <span key={i} className="font-semibold">
        {chars.slice(start, end).join("")}
      </span>,
    );
    cursor = end;
  });
  if (cursor < chars.length) nodes.push(chars.slice(cursor).join(""));
  return <>{nodes}</>;
}

export function SlashCommandPicker({
  value,
  sdkSlashCommands,
  sdkSkills,
  sdkRichCommands,
  onSelect,
  onClose,
  captureEnter = true,
}: Props) {
  const all = useMemo(
    () => mergeSuggestions(sdkSlashCommands, sdkSkills, sdkRichCommands),
    [sdkSlashCommands, sdkSkills, sdkRichCommands],
  );
  const filter = value.startsWith("/") ? foldSlashText(value.slice(1).trim()) : "";
  const filtered = useMemo(() => {
    if (!filter) return all;
    const scored: Array<{ cmd: SlashSuggestion; score: number }> = [];
    for (const cmd of all) {
      // CC 2.1.286 — name/aliases stay fuzzy; the description matches by word
      // prefix (not a loose subsequence over a joined haystack), so a short
      // query no longer surfaces unrelated commands via their descriptions.
      const score = Math.max(
        fuzzyScore(filter, cmd.name),
        ...((cmd.aliases ?? []).map((a) => fuzzyScore(filter, a))),
        descriptionWordPrefixScore(filter, cmd.description),
      );
      if (score > 0) scored.push({ cmd, score });
    }
    scored.sort((a, b) => b.score - a.score);
    return scored.map((s) => s.cmd);
  }, [filter, all]);

  const visible = filtered.slice(0, 16);
  const [hi, setHi] = useState(0);
  const ref = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);

  // Reset the highlight to the top whenever the visible result set
  // resizes — "store previous props" pattern keeps the setState out of
  // a useEffect body.
  // https://react.dev/reference/react/useState#storing-information-from-previous-renders
  // CC 2.1.331 — and whenever the filter text changes: the list is capped at
  // 16 rows and usually full, so a length-only reset left the highlight on a
  // slot that now held a different command.
  const shape = { filter, count: visible.length };
  const [lastShape, setLastShape] = useState(shape);
  if (shouldResetHighlight(lastShape, shape)) {
    setLastShape(shape);
    setHi(0);
  }

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (isImeComposing(e)) return; // CC 2.1.329: the IME owns a composing key
      if (visible.length === 0) return;
      // Cmd/Ctrl+↑/↓ is the composer's prompt-history recall chord — leave it
      // for PromptInput even while this picker is open (the history walk can
      // start from a draft with the picker open). Plain arrows still move the
      // highlight.
      if ((e.metaKey || e.ctrlKey) && (e.key === "ArrowUp" || e.key === "ArrowDown")) return;
      // CC 2.1.330 — a held Enter/Tab's auto-repeat never picks or runs a
      // command: swallow it. A mid-prompt Enter (no `captureEnter`) is left to
      // the composer, which ignores repeats too.
      if (isHeldRepeat(e) && (e.key === "Tab" || captureEnter)) {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      if (e.key === "ArrowDown") {
        e.preventDefault();
        e.stopPropagation();
        setHi((h) => (h + 1) % visible.length);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        e.stopPropagation();
        setHi((h) => (h - 1 + visible.length) % visible.length);
      } else if (
        e.key === "Tab" ||
        // CC 2.1.236 parity: "Pressing Enter on a slash-command typo... now
        // reports it instead of running the closest fuzzy match; prefixes
        // and aliases still run." `filtered` ranks by subsequence fuzzy
        // score (loose enough that a typo can still land a weak positive
        // match on an unrelated command), which is fine for narrowing the
        // visible list but not confident enough to silently rewrite the
        // composer on Enter. Tab keeps the looser fuzzy pick — it's an
        // explicit "insert the top suggestion" gesture, not an accidental
        // Enter with a typo underneath it.
        (captureEnter && e.key === "Enter" && filter !== "" && isConfidentSlashMatch(visible[hi], filter))
      ) {
        e.preventDefault();
        // stopPropagation is load-bearing: without it, the same keydown can
        // still reach PromptInput's onKeyDown (bubble phase) after onSelect
        // has already flipped `pickerOpen` false, tripping the Tab-indent or
        // Enter-submit fallback on the very keystroke that was meant to just
        // insert the command. Same class of bug fixed in AtMentionPicker /
        // EmojiShortcodePicker — found while wiring up the latter (CC
        // 2.1.217 parity).
        e.stopPropagation();
        onSelect(visible[hi].name);
      } else if (captureEnter && e.key === "Enter" && filter !== "" && !isMcpPromptHead(filter)) {
        // (CC 2.1.336 — an `mcp__server__prompt` head with no confident row
        // is left to the composer, which sends it: its server may still be
        // connecting, so its prompt isn't listed yet.)
        // Enter with the picker open but no confident match. Without this
        // branch, the keydown falls through unhandled: PromptInput's own
        // Enter-submit is gated on `!pickerOpen` (still true here) so it
        // no-ops too, and the browser's default textarea behavior inserts a
        // literal newline into the composer — a confusing regression this
        // fix is supposed to prevent, not reintroduce in a different shape.
        // Swallow the keystroke instead: no autocomplete, no stray newline,
        // picker stays open so the user can see why nothing happened and
        // keep refining the query (matches the CC intent of "reports it"
        // over "silently runs the closest match", without adding a new
        // inline-error affordance for what's a rare typo case).
        e.preventDefault();
        e.stopPropagation();
      } else if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    }
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [hi, visible, filter, onClose, onSelect, captureEnter]);

  useEffect(() => {
    itemRefs.current[hi]?.scrollIntoView({ block: "nearest" });
  }, [hi]);

  if (visible.length === 0) return null;

  return (
    <div
      ref={ref}
      className="absolute bottom-full left-0 right-0 z-20 mb-2 max-h-96 overflow-auto rounded-xl border border-[var(--border)] bg-[var(--panel)] p-1 shadow-2xl scroll-thin"
    >
      <div className="px-2 pb-1 pt-1.5 text-[10px] uppercase tracking-wide text-[var(--muted)]">
        Slash commands · Tab to insert
      </div>
      {visible.map((c, i) => {
        // Group by category — show a header when the category differs from
        // the previous visible item. Pure lookup (no render-time mutation).
        const prevCat = i > 0 ? visible[i - 1].category : null;
        const showHeader = !filter && c.category !== prevCat;
        const badge = HANDLER_BADGE[c.handler];
        const Icon = badge.icon;
        return (
          <div key={c.id}>
            {showHeader && (
              <div className="mt-1 px-2 py-0.5 text-[10px] font-medium uppercase tracking-wide text-[var(--muted)]/80">
                {CATEGORY_LABELS[c.category]}
              </div>
            )}
            <button
              data-testid="slash-command-row"
              ref={(el) => {
                itemRefs.current[i] = el;
              }}
              onMouseEnter={() => setHi(i)}
              onMouseDown={(e) => {
                e.preventDefault();
                onSelect(c.name);
              }}
              className={cn(
                "flex w-full items-start gap-2 rounded-md px-2 py-1.5 text-left",
                i === hi ? "bg-[var(--panel-2)]" : "",
              )}
            >
              {/* CC 2.1.290 — a ❯ pointer marks the selected row, so the
                  selection is visible without relying on the tint's color. */}
              <span
                aria-hidden
                data-testid={i === hi ? "picker-selected-pointer" : undefined}
                className="mt-0.5 w-2.5 shrink-0 text-center text-[11px] leading-4 text-[var(--accent)]"
              >
                {i === hi ? "❯" : ""}
              </span>
              <span className={cn("mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded text-[10px]", badge.tone)}>
                <Icon className="h-2.5 w-2.5" />
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex items-baseline gap-2">
                  <span className="font-mono text-sm">
                    <span className="text-[var(--accent)]">/</span>
                    <HighlightedCommandName name={c.name} filter={filter} />
                  </span>
                  {c.argsHint && (
                    <span className="font-mono text-[10px] text-[var(--muted)]">{c.argsHint}</span>
                  )}
                  {c.builtin && (
                    <span
                      data-testid="slash-command-builtin-badge"
                      className="rounded bg-[var(--panel-2)] px-1 py-0.5 text-[9px] font-medium uppercase tracking-wide text-[var(--muted)]"
                      title="Built into Claude Code"
                    >
                      built-in
                    </span>
                  )}
                </div>
                <div className="line-clamp-1 text-[11px] text-[var(--muted)]">{c.description}</div>
              </div>
            </button>
          </div>
        );
      })}
    </div>
  );
}

type ArgPickerProps = {
  /** Canonical command whose argument is being completed (for the header). */
  command: string;
  /** The argument typed so far — a change drops any arrowed selection. */
  partial: string;
  /** Already filtered by `slashArgOptions`. */
  options: SlashArgOption[];
  /**
   * Insert `value` as the argument. `submit` is true for an arrowed Enter —
   * the command runs with that row; Tab and click only insert.
   */
  onPick: (value: string, opts: { submit: boolean }) => void;
  onClose: () => void;
};

/**
 * CC 2.1.335 parity — the argument menu for `/model`, `/effort`, `/advisor`
 * and `/color`, in the same popover as the command picker. Unlike the command
 * picker, nothing is selected until the user arrows: "Enter runs what you
 * typed unless you arrow to a row". So:
 *   - ↑/↓ move the selection (from none to the last/first row);
 *   - Tab inserts the selected row, or the first match when none is selected;
 *   - Enter with no selection is left to the composer, which runs the typed
 *     text as-is; with an arrowed selection it runs the command with that row;
 *   - Escape closes the menu.
 */
export function SlashArgPicker({ command, partial, options, onPick, onClose }: ArgPickerProps) {
  const visible = options.slice(0, 16);
  // -1 = nothing arrowed to yet.
  const [hi, setHi] = useState(-1);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);

  // Typing more of the argument (or a different result set) drops the arrowed
  // row back to "none" — Enter must again run what's typed. Same "store
  // previous props" pattern as the command picker.
  const shape = { filter: `${command} ${partial}`, count: visible.length };
  const [lastShape, setLastShape] = useState(shape);
  if (shouldResetHighlight(lastShape, shape)) {
    setLastShape(shape);
    setHi(-1);
  }

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (isImeComposing(e)) return; // the IME owns a composing key
      if (visible.length === 0) return;
      // Cmd/Ctrl+↑/↓ is prompt-history recall — leave it to the composer.
      if ((e.metaKey || e.ctrlKey) && (e.key === "ArrowUp" || e.key === "ArrowDown")) return;
      // Modifier chords (Ctrl+Enter send-all-queued, …) stay the composer's.
      const modified = e.ctrlKey || e.metaKey || e.altKey;
      if (e.key === "ArrowDown") {
        e.preventDefault();
        e.stopPropagation();
        setHi((h) => (h + 1) % visible.length);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        e.stopPropagation();
        setHi((h) => (h <= 0 ? visible.length - 1 : h - 1));
      } else if (e.key === "Tab" && !e.shiftKey && !modified) {
        e.preventDefault();
        e.stopPropagation();
        // A held Tab's auto-repeat never inserts (CC 2.1.330).
        if (isHeldRepeat(e)) return;
        onPick(visible[hi >= 0 ? hi : 0].value, { submit: false });
      } else if (e.key === "Enter" && !e.shiftKey && !modified && hi >= 0) {
        e.preventDefault();
        e.stopPropagation();
        if (isHeldRepeat(e)) return;
        onPick(visible[hi].value, { submit: true });
      } else if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
      // Enter with nothing arrowed falls through to the composer: it runs
      // exactly what was typed.
    }
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [hi, visible, onPick, onClose]);

  useEffect(() => {
    if (hi >= 0) itemRefs.current[hi]?.scrollIntoView({ block: "nearest" });
  }, [hi]);

  if (visible.length === 0) return null;

  return (
    <div
      data-testid="slash-arg-picker"
      className="absolute bottom-full left-0 right-0 z-20 mb-2 max-h-96 overflow-auto rounded-xl border border-[var(--border)] bg-[var(--panel)] p-1 shadow-2xl scroll-thin"
    >
      <div className="truncate px-2 pb-1 pt-1.5 text-[10px] uppercase tracking-wide text-[var(--muted)]">
        <span className="font-mono normal-case">/{command}</span> · Tab to insert · Enter runs as typed
      </div>
      <div role="listbox" aria-label={`/${command} arguments`}>
        {visible.map((o, i) => {
          const selected = i === hi;
          // Nothing arrowed yet: row 0 is what Tab inserts. A muted ghost
          // pointer + "Tab" hint says so without the selected tint/pointer —
          // Enter would still run the typed text, not this row.
          const tabTarget = hi === -1 && i === 0;
          return (
            <button
              key={o.value}
              type="button"
              role="option"
              aria-selected={o.current === true}
              data-testid="slash-arg-option"
              data-value={o.value}
              data-selected={selected ? "true" : undefined}
              data-current={o.current ? "true" : undefined}
              ref={(el) => {
                itemRefs.current[i] = el;
              }}
              // No onMouseEnter → setHi, unlike the command picker: hovering
              // must not select, or a plain Enter would run the hovered row
              // instead of what was typed.
              onMouseDown={(e) => {
                e.preventDefault();
                onPick(o.value, { submit: false });
              }}
              className={cn(
                "flex w-full items-start gap-2 rounded-md px-2 py-1.5 text-left hover:bg-[var(--panel-2)]/60",
                selected ? "bg-[var(--panel-2)]" : "",
              )}
            >
              {/* The ghost pointer is CSS content, not text, so the row's text
                  stays just its label (and screen readers don't read it). */}
              <span
                aria-hidden
                data-testid={selected ? "picker-selected-pointer" : tabTarget ? "slash-arg-tab-pointer" : undefined}
                className={cn(
                  "mt-0.5 w-2.5 shrink-0 text-center text-[11px] leading-4",
                  selected ? "text-[var(--accent)]" : "text-[var(--muted)]/50",
                  tabTarget && "before:content-['❯']",
                )}
              >
                {selected ? "❯" : ""}
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex min-w-0 items-baseline gap-2">
                  <span className="truncate font-mono text-sm">{o.label}</span>
                  {o.label !== o.value && (
                    <span className="truncate font-mono text-[10px] text-[var(--muted)]">{o.value}</span>
                  )}
                </div>
                {o.description && o.description !== o.value && (
                  <div className="line-clamp-1 text-[11px] text-[var(--muted)]">{o.description}</div>
                )}
              </div>
              {o.current && (
                <Check
                  aria-label="Current"
                  data-testid="slash-arg-current"
                  className="mt-1 h-3 w-3 shrink-0 text-[var(--accent)]"
                />
              )}
              {tabTarget && (
                <kbd
                  aria-hidden
                  data-testid="slash-arg-tab-hint"
                  className="mt-0.5 shrink-0 rounded border border-[var(--border)] px-1 font-mono text-[9px] leading-4 text-[var(--muted)]/70"
                >
                  Tab
                </kbd>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}
