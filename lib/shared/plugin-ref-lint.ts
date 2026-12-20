/**
 * CC 2.1.221 parity — Claude Code added plugin-config validation that
 * *warns* when a marketplace or plugin name is rejected (invalid characters,
 * an owner-wildcard used where a single repo is required, etc.) instead of
 * silently dropping it. See the SDK settings schema: marketplace names run
 * "Same validation as PluginMarketplaceSchema plus reserved-name rejection",
 * and the owner-wildcard form `owner/*` only means "every repo under this
 * owner" inside the managed policy lists (`strictKnownMarketplaces` /
 * `blockedMarketplaces`) — "Everywhere else … the value must name a single
 * repository — a wildcard is taken literally and fails to clone."
 *
 * Claudius has no CLI startup phase to hook, and the plugins page writes
 * marketplace refs / install refs straight into `settings.json` (bypassing
 * the CLI's `/plugin marketplace add` validation). So this mirrors the
 * upstream warning inline on the `/plugins` page as the user types. Kept
 * pure (no React) so it's unit-testable without a DOM.
 */

export type PluginLintWarning = { message: string };

/**
 * Plugin and marketplace *names* are identifiers: they must start with an
 * alphanumeric and may then contain letters, digits, `.`, `-`, or `_`. This
 * matches the manifest-name shape the SDK enforces (and mirrors the MCP
 * server-name charset `[a-zA-Z0-9_-]`, widened by `.` which plugin ids use).
 */
const NAME_RE = /^[a-zA-Z0-9][a-zA-Z0-9._-]*$/;

/**
 * Lints an install reference typed into the "Install a plugin" form. Accepts
 * a bare `<name>` or the fully-qualified `<name>@<marketplace>` form (an
 * optional trailing `@<version>` segment is tolerated, not validated).
 * Returns a warning when the plugin or marketplace name would be rejected,
 * or `null` when the ref looks well-formed.
 */
export function lintPluginRef(ref: string): PluginLintWarning | null {
  const trimmed = ref.trim();
  if (!trimmed) return null;

  // `<ref> --marketplace <source>` (Claude Code 2.1.275): the CLI offers to
  // register the marketplace before installing when it isn't already known.
  // This is the one legitimate two-token ref, so split it off before the
  // whitespace check below — otherwise a correctly-typed flag would get
  // flagged as "can't contain spaces". The name half still gets the normal
  // NAME_RE check; the source half (a git URL, npm package, or local path)
  // isn't validated here for the same reason `lintMarketplaceRef` doesn't
  // validate marketplace sources beyond the wildcard case.
  const withMarketplaceFlag = trimmed.match(/^(\S+)\s+--marketplace(?:\s+(\S+))?$/);
  if (withMarketplaceFlag) {
    const [, refPart, source] = withMarketplaceFlag;
    const name = refPart.split("@")[0] ?? "";
    if (!NAME_RE.test(name)) {
      return {
        message: `“${name}” isn't a valid plugin name — use letters, digits, “.”, “-”, or “_” (starting with a letter or digit).`,
      };
    }
    if (!source) {
      return { message: "Missing a marketplace source after “--marketplace”." };
    }
    return null;
  }

  if (/\s/.test(trimmed)) {
    return { message: "A plugin reference can't contain spaces." };
  }

  const parts = trimmed.split("@");
  const name = parts[0];
  const marketplace = parts.length >= 2 ? parts[1] : undefined;

  if (!name) {
    return { message: "Missing plugin name before “@”." };
  }
  if (!NAME_RE.test(name)) {
    return {
      message: `“${name}” isn't a valid plugin name — use letters, digits, “.”, “-”, or “_” (starting with a letter or digit).`,
    };
  }
  if (marketplace !== undefined) {
    if (!marketplace) {
      return { message: "Missing marketplace name after “@”." };
    }
    if (!NAME_RE.test(marketplace)) {
      return {
        message: `“${marketplace}” isn't a valid marketplace name — use letters, digits, “.”, “-”, or “_”.`,
      };
    }
  }
  return null;
}

/**
 * Lints a marketplace reference typed into the Marketplaces lists. The only
 * shape we can flag without false positives (refs may be `owner/repo`, git
 * URLs, or local paths) is the owner-wildcard `owner/*`, which is a valid
 * matcher *only* in the managed policy lists — pass `allowWildcard: true`
 * for the Blocked list. Everywhere else it's taken literally and fails to
 * clone. Whitespace is always rejected.
 */
export function lintMarketplaceRef(
  ref: string,
  opts?: { allowWildcard?: boolean },
): PluginLintWarning | null {
  const trimmed = ref.trim();
  if (!trimmed) return null;
  if (/\s/.test(trimmed)) {
    return { message: "A marketplace reference can't contain spaces." };
  }
  if (!opts?.allowWildcard && /\/\*$/.test(trimmed)) {
    return {
      message:
        "The “owner/*” wildcard only matches inside blocked/strict policy lists — here it's taken literally and fails to clone. Name a single owner/repo instead.",
    };
  }
  return null;
}

/**
 * Names the bundled CLI reserves for Anthropic's own marketplaces (2.1.294
 * bundle: the official set, the community/directory names, and `healthcare`).
 * Compared case-insensitively. A marketplace may only be registered under one
 * of these when its source is a GitHub repo in the `anthropics/` org.
 */
const RESERVED_MARKETPLACE_NAMES: ReadonlySet<string> = new Set([
  "claude-code-marketplace",
  "claude-code-plugins",
  "claude-plugins-official",
  "anthropic-marketplace",
  "anthropic-plugins",
  "agent-skills",
  "anthropic-agent-skills",
  "life-sciences",
  "knowledge-work-plugins",
  "claude-for-legal",
  "claude-for-financial-services",
  "financial-services-plugins",
  "first-party-plugins",
  "claude-tag-plugins",
  "healthcare",
  "claude-community",
  "claude-plugins-community",
  "anthropic-plugin-directory",
  "claude-plugin-directory",
]);

/**
 * Marketplace names the CLI reserves for a plugin source of its own, refused
 * regardless of source (case-insensitive): the built-in sources (`inline`,
 * `builtin`, `skills-dir`, `synced`, `claude-plugin-test`) — plugins loaded by
 * Claude Code itself, which would collide with a marketplace of the same name.
 * Copied from the bundled CLI's reserved-name map.
 *
 * CC 2.1.323 parity — "Fixed marketplaces named npm, pip, uv, cargo, github
 * or gh being refused as reserved names": the install-routing suffixes
 * (`npm`, `pip`, `uv`, `cargo`, `github`, `gh`) left the engine's map in
 * 2.1.323, so Claudius no longer refuses them either.
 */
const RESERVED_SOURCE_NAMES: Readonly<Record<string, string>> = {
  inline: "--plugin-dir session plugins",
  builtin: "built-in plugins",
  "skills-dir": "plugins auto-loaded from .claude/skills/",
  synced: "plugins synced from your claude.ai account",
  "claude-plugin-test": "plugins loaded by claude plugin test",
};

/** True when `source` is a GitHub `anthropics/<repo>` source. */
function isAnthropicsGithubSource(source: unknown): boolean {
  if (!source || typeof source !== "object") return false;
  const s = source as { source?: unknown; repo?: unknown };
  return (
    s.source === "github" &&
    typeof s.repo === "string" &&
    /^anthropics\/[^/\s:]+$/i.test(s.repo.trim())
  );
}

/**
 * CC 2.1.295 parity — "Fixed claude plugin marketplace add reporting success
 * for a marketplace whose name no plugin can be installed under; such an add
 * is now refused". Plugins are installed as `<plugin>@<marketplace>`, so a
 * marketplace name with spaces, `@`, `/`, or a leading `.`/`-` can never be
 * the target of an install ref, nor can one named after a built-in plugin
 * source (`builtin`, `inline`, …). (Until CC 2.1.323 the install-routing
 * suffixes `npm`, `gh`, … were refused too.) The CLI also refuses Anthropic's reserved
 * marketplace names unless the source is a GitHub repo under `anthropics/`.
 * Since CC 2.1.296 it also refuses a name that is an own key of
 * `Object.prototype` (`constructor`, `toString`, …).
 *
 * `source` is the source the name will be registered with (pass the one being
 * typed so the reserved-name warning clears for an `anthropics/…` repo; when
 * it's absent the reserved check assumes a non-Anthropic source). Only the
 * ADD path calls this — existing entries keep working untouched.
 */
export function lintMarketplaceName(name: string, source?: unknown): PluginLintWarning | null {
  const trimmed = name.trim();
  if (!trimmed) return null;
  if (!NAME_RE.test(trimmed) || trimmed.includes("..")) {
    return {
      message: `“${trimmed}” can't be used as a marketplace name — plugins are installed as <plugin>@<marketplace>, so use letters, digits, “.”, “-”, or “_” (starting with a letter or digit).`,
    };
  }
  // CC 2.1.296 — `marketplace add` refuses a name that is an own key of
  // `Object.prototype` (`constructor`, `toString`, `valueOf`, …): the engine's
  // marketplace maps are plain objects, so such a name made `marketplace
  // update` / `plugin install` fail with an internal error. Exact,
  // case-sensitive own-key lookup — the CLI's check (`prototype` is not an own
  // key, so it stays allowed; `__proto__` already fails NAME_RE).
  if (Object.hasOwn(Object.prototype, trimmed)) {
    return {
      message: `“${trimmed}” is reserved by Claude Code and can't be used as a marketplace name — use another name.`,
    };
  }
  const lower = trimmed.toLowerCase();
  if (Object.hasOwn(RESERVED_SOURCE_NAMES, lower)) {
    return {
      message: `“${trimmed}” is reserved for ${RESERVED_SOURCE_NAMES[lower]} — use another name.`,
    };
  }
  if (RESERVED_MARKETPLACE_NAMES.has(lower) && !isAnthropicsGithubSource(source)) {
    return { message: `“${trimmed}” is reserved for Anthropic's official marketplace.` };
  }
  return null;
}

/** The official marketplace's GitHub source, named by the Anthropic-URL hint. */
export const OFFICIAL_MARKETPLACE_REPO = "anthropics/claude-plugins-official";

/**
 * Anthropic *website* hosts — the apex domains plus their well-known website
 * subdomains. Deliberately an explicit list, not a `*.claude.ai` wildcard:
 * Anthropic also serves files from other subdomains (e.g. `downloads.claude.ai`,
 * `api.anthropic.com`), and one of those could legitimately host a raw
 * `marketplace.json`, so we only refuse hosts that are clearly web pages.
 */
const ANTHROPIC_WEB_APEXES = ["claude.com", "claude.ai", "anthropic.com"] as const;
const ANTHROPIC_WEB_SUBDOMAINS: ReadonlySet<string> = new Set([
  "www",
  "docs",
  "code",
  "support",
  "help",
]);

/**
 * CC 2.1.346 — "Fixed the error for adding an Anthropic web address as a
 * plugin marketplace, which now names the official marketplace to add
 * instead". Classifies a URL marketplace source:
 *
 * - `"website"` — an Anthropic website page (claude.com, claude.ai,
 *   anthropic.com, or their www./docs./code./support./help. subdomains),
 *   e.g. `https://claude.com/plugins`. It serves HTML, never a catalog.
 * - `"official-repo"` — the official marketplace's GitHub *HTML* pages: the
 *   repo root (`https://github.com/anthropics/claude-plugins-official[.git][/]`)
 *   and its `/tree/…` / `/blob/…` views (unless `?raw=true`). Those serve
 *   HTML, not a `marketplace.json`.
 * - `null` — anything else, including raw catalog URLs such as
 *   `https://raw.githubusercontent.com/anthropics/claude-plugins-official/…`,
 *   `https://github.com/anthropics/claude-plugins-official/raw/…`, or a
 *   `/blob/…?raw=true` link (GitHub redirects those to the raw file).
 *
 * Parsed with `URL` (not a regex) so `https://claude.com@evil.example/` is
 * judged by its real host and look-alikes (`notclaude.com`,
 * `claude.com.evil.io`) don't match.
 */
export function anthropicWebUrlKind(url: string): "website" | "official-repo" | null {
  let parsed: URL;
  try {
    parsed = new URL(url.trim());
  } catch {
    return null;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
  const host = parsed.hostname.toLowerCase().replace(/\.$/, "");
  for (const apex of ANTHROPIC_WEB_APEXES) {
    if (host === apex) return "website";
    if (host.endsWith(`.${apex}`)) {
      const sub = host.slice(0, -(apex.length + 1));
      if (ANTHROPIC_WEB_SUBDOMAINS.has(sub)) return "website";
    }
  }
  if (host === "github.com" || host === "www.github.com") {
    const segments = parsed.pathname.split("/").filter(Boolean);
    const [owner, repo, view] = segments;
    if (
      owner?.toLowerCase() === "anthropics" &&
      repo?.toLowerCase().replace(/\.git$/, "") === "claude-plugins-official"
    ) {
      // Only the repo's HTML pages are refused: the root and `/tree/…` or
      // `/blob/…` views. `/raw/…` and `?raw=true` redirect to the raw file,
      // so they are working marketplace.json URLs.
      if (segments.length === 2) return "official-repo";
      const v = view.toLowerCase();
      if ((v === "tree" || v === "blob") && parsed.searchParams.get("raw") !== "true") {
        return "official-repo";
      }
    }
  }
  return null;
}

/** True when `url` is an Anthropic web address (see {@link anthropicWebUrlKind}). */
export function isAnthropicWebUrl(url: string): boolean {
  return anthropicWebUrlKind(url) !== null;
}

/**
 * CC 2.1.346 — lints a URL marketplace source typed into the add form (and
 * re-checked by `validateAddSource` on the server). Mirrors the engine's
 * "<url> is an Anthropic website, so it can't be used as a plugin
 * marketplace. To add the official marketplace, use …" refusal, naming the
 * GitHub source to add instead.
 */
export function lintMarketplaceUrl(url: string): PluginLintWarning | null {
  const trimmed = url.trim();
  if (!trimmed) return null;
  const kind = anthropicWebUrlKind(trimmed);
  if (kind === "website") {
    return {
      message: `${trimmed} is an Anthropic website, so it can't be used as a plugin marketplace. To add the official marketplace, use the GitHub source ${OFFICIAL_MARKETPLACE_REPO}.`,
    };
  }
  if (kind === "official-repo") {
    return {
      message: `${trimmed} is the official marketplace's GitHub page, not a marketplace.json URL. To add the official marketplace, use the GitHub source ${OFFICIAL_MARKETPLACE_REPO}.`,
    };
  }
  return null;
}
