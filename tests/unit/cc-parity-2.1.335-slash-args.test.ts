import { describe, expect, it } from "vitest";
import {
  applySlashArg,
  FALLBACK_EFFORT_LEVELS,
  slashArgOptions,
  slashArgTokenBeforeCaret,
} from "@/lib/shared/slash-args";
import { PROMPT_COLOR_NAMES, PROMPT_COLOR_RESET_WORDS } from "@/lib/shared/prompt-colors";

const tok = (text: string, caret = text.length) => slashArgTokenBeforeCaret(text, caret);
const values = (opts: { value: string }[]) => opts.map((o) => o.value);

describe("slashArgTokenBeforeCaret", () => {
  it("finds the argument of the four covered commands", () => {
    expect(tok("/color r")).toEqual({ command: "color", partial: "r", start: 7 });
    expect(tok("/effort ")).toEqual({ command: "effort", partial: "", start: 8 });
    expect(tok("/advisor op")).toEqual({ command: "advisor", partial: "op", start: 9 });
    expect(tok("/model claude-")).toEqual({ command: "model", partial: "claude-", start: 7 });
  });

  it("keeps spaces inside the argument (`ultracode o`)", () => {
    expect(tok("/effort ultracode o")).toEqual({ command: "effort", partial: "ultracode o", start: 8 });
  });

  it("is case-insensitive on the command name", () => {
    expect(tok("/Color b")?.command).toBe("color");
  });

  it("ignores the bare command (no space yet) — that's the command picker's", () => {
    expect(tok("/color")).toBeNull();
    expect(tok("/model")).toBeNull();
  });

  it("ignores other commands, including ones Claudius doesn't act on (/mcp, /tui)", () => {
    expect(tok("/mcp ")).toBeNull();
    expect(tok("/tui ")).toBeNull();
    expect(tok("/compact foo")).toBeNull();
    expect(tok("/nope x")).toBeNull();
  });

  it("only fires in command mode: whole input, caret at the end of the argument", () => {
    expect(tok("hello /color r")).toBeNull();
    expect(tok(" /color r")).toBeNull();
    expect(tok("/color r\nmore")).toBeNull();
    // Caret in the middle of the argument with text after it.
    expect(tok("/color red", 8)).toBeNull();
    // Trailing whitespace after the caret is fine.
    expect(tok("/color r  ", 8)).toEqual({ command: "color", partial: "r", start: 7 });
  });

  it("rejects an out-of-range caret", () => {
    expect(slashArgTokenBeforeCaret("/color r", 99)).toBeNull();
    expect(slashArgTokenBeforeCaret("/color r", -1)).toBeNull();
  });
});

describe("slashArgOptions", () => {
  it("/color offers the palette names and reset words, filtered by prefix", () => {
    expect(values(slashArgOptions("color", ""))).toEqual([...PROMPT_COLOR_NAMES, ...PROMPT_COLOR_RESET_WORDS]);
    expect(values(slashArgOptions("color", "r"))).toEqual(["red", "reset"]);
    expect(values(slashArgOptions("color", "PU"))).toEqual(["purple"]);
    expect(slashArgOptions("color", "zzz")).toEqual([]);
  });

  it("/effort falls back to the standard tiers plus auto and ultracode on/off", () => {
    expect(values(slashArgOptions("effort", ""))).toEqual([
      ...FALLBACK_EFFORT_LEVELS,
      "auto",
      "ultracode on",
      "ultracode off",
    ]);
    expect(values(slashArgOptions("effort", "hi"))).toEqual(["high"]);
    expect(values(slashArgOptions("effort", "ultracode o"))).toEqual(["ultracode on", "ultracode off"]);
    expect(values(slashArgOptions("effort", "ultracode of"))).toEqual(["ultracode off"]);
  });

  it("/effort uses the current model's supported levels when the catalog has them", () => {
    const models = [
      { value: "haiku", supportedEffortLevels: ["low", "medium", "high"] },
      { value: "opus", supportedEffortLevels: ["low", "medium", "high", "xhigh", "max"] },
    ];
    expect(values(slashArgOptions("effort", "", { models, currentModel: "haiku" }))).toEqual([
      "low",
      "medium",
      "high",
      "auto",
      "ultracode on",
      "ultracode off",
    ]);
    // `[1m]`-tagged current model still resolves its row.
    expect(values(slashArgOptions("effort", "x", { models, currentModel: "opus[1m]" }))).toEqual(["xhigh"]);
    // Unknown current model → fallback tiers.
    expect(values(slashArgOptions("effort", "m", { models, currentModel: "mystery" }))).toEqual(["medium", "max"]);
  });

  it("/advisor offers the picker's advisors and off; matches label and id words", () => {
    expect(values(slashArgOptions("advisor", ""))).toEqual([
      "claude-opus-5-5",
      "claude-opus-4-8",
      "claude-sonnet-5",
      "off",
    ]);
    expect(values(slashArgOptions("advisor", "op"))).toEqual(["claude-opus-5-5", "claude-opus-4-8"]);
    expect(values(slashArgOptions("advisor", "son"))).toEqual(["claude-sonnet-5"]);
    expect(values(slashArgOptions("advisor", "of"))).toEqual(["off"]);
  });

  it("/advisor adds Fable only when the catalog advertises it", () => {
    expect(values(slashArgOptions("advisor", "fa"))).toEqual([]);
    expect(values(slashArgOptions("advisor", "fa", { models: [{ value: "fable" }] }))).toEqual(["claude-fable-5"]);
  });

  it("/model lists the catalog: value inserted, displayName shown", () => {
    const models = [
      { value: "default", displayName: "Default (recommended)" },
      { value: "opus", displayName: "Opus 5.5" },
      { value: "claude-sonnet-5", displayName: "Sonnet 5" },
      { value: "haiku", displayName: "" },
    ];
    const all = slashArgOptions("model", "", { models });
    expect(values(all)).toEqual(["default", "opus", "claude-sonnet-5", "haiku"]);
    expect(all.find((o) => o.value === "haiku")?.label).toBe("haiku");
    expect(all.find((o) => o.value === "opus")?.label).toBe("Opus 5.5");
    // Value-prefix matches rank before label/word matches.
    expect(values(slashArgOptions("model", "son", { models }))).toEqual(["claude-sonnet-5"]);
    expect(values(slashArgOptions("model", "o", { models }))).toEqual(["opus"]);
    expect(slashArgOptions("model", "", {})).toEqual([]);
  });
});

describe("applySlashArg", () => {
  it("replaces the whole argument span", () => {
    const t = tok("/effort ultracode o")!;
    expect(applySlashArg("/effort ultracode o", t, "ultracode on")).toBe("/effort ultracode on");
    const c = tok("/color r")!;
    expect(applySlashArg("/color r", c, "red")).toBe("/color red");
  });
});
