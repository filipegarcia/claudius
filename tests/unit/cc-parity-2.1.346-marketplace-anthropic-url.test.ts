import { describe, expect, test } from "vitest";
import {
  anthropicWebUrlKind,
  isAnthropicWebUrl,
  lintMarketplaceUrl,
  OFFICIAL_MARKETPLACE_REPO,
} from "@/lib/shared/plugin-ref-lint";
import { addExtraMarketplace, validateAddSource } from "@/lib/shared/marketplace-settings";

/**
 * CC 2.1.346 — "Fixed the error for adding an Anthropic web address as a
 * plugin marketplace, which now names the official marketplace to add
 * instead".
 */
describe("anthropicWebUrlKind (CC 2.1.346)", () => {
  test.each([
    "https://claude.com/plugins",
    "https://claude.ai",
    "https://anthropic.com/",
    "https://www.claude.com/plugins",
    "https://www.anthropic.com/news",
    "https://docs.claude.com/en/docs/claude-code/plugins",
    "https://code.claude.com/docs/en/plugin-marketplaces",
    "https://support.claude.com/en/articles/1",
    "https://help.anthropic.com/",
    "http://claude.com/plugins",
    "HTTPS://CLAUDE.COM/Plugins",
    "https://claude.com./plugins",
    "  https://claude.com/plugins  ",
  ])("%s is an Anthropic website", (url) => {
    expect(anthropicWebUrlKind(url)).toBe("website");
    expect(isAnthropicWebUrl(url)).toBe(true);
  });

  test.each([
    "https://github.com/anthropics/claude-plugins-official",
    "https://github.com/anthropics/claude-plugins-official/",
    "https://github.com/anthropics/claude-plugins-official.git",
    "https://github.com/Anthropics/Claude-Plugins-Official/tree/main",
    "https://github.com/anthropics/claude-plugins-official/blob/main/.claude-plugin/marketplace.json",
    "https://github.com/anthropics/claude-plugins-official/blob/main/.claude-plugin/marketplace.json?raw=false",
    "https://www.github.com/anthropics/claude-plugins-official",
  ])("%s is the official repo's GitHub web page", (url) => {
    expect(anthropicWebUrlKind(url)).toBe("official-repo");
  });

  test.each([
    // Raw catalog URLs — legitimate marketplace.json sources.
    "https://raw.githubusercontent.com/anthropics/claude-plugins-official/main/.claude-plugin/marketplace.json",
    "https://example.com/marketplace.json",
    // Look-alikes and the userinfo trick are judged by their real host.
    "https://notclaude.com/marketplace.json",
    "https://claude.com.evil.io/marketplace.json",
    "https://claude.com@evil.example/marketplace.json",
    // The official repo's raw views redirect to the raw marketplace.json.
    "https://github.com/anthropics/claude-plugins-official/raw/main/.claude-plugin/marketplace.json",
    "https://github.com/anthropics/claude-plugins-official/blob/main/.claude-plugin/marketplace.json?raw=true",
    // Other GitHub repos.
    "https://github.com/anthropics/other-repo",
    "https://github.com/someone/claude-plugins-official",
    // Conservative: non-website Anthropic subdomains could host a catalog.
    "https://downloads.claude.ai/marketplace.json",
    "https://api.anthropic.com/marketplace.json",
    // Not a URL / not http(s).
    "claude.com/plugins",
    "ftp://claude.com/plugins",
    "",
    "not a url",
  ])("%s is not flagged", (url) => {
    expect(anthropicWebUrlKind(url)).toBeNull();
    expect(lintMarketplaceUrl(url)).toBeNull();
  });
});

describe("lintMarketplaceUrl (CC 2.1.346)", () => {
  test("names the official marketplace for an Anthropic website", () => {
    const w = lintMarketplaceUrl("https://claude.com/plugins");
    expect(w?.message).toBe(
      "https://claude.com/plugins is an Anthropic website, so it can't be used as a plugin marketplace. To add the official marketplace, use the GitHub source anthropics/claude-plugins-official.",
    );
  });

  test("points the official repo's web page at its GitHub source", () => {
    const w = lintMarketplaceUrl("https://github.com/anthropics/claude-plugins-official");
    expect(w?.message).toContain("not a marketplace.json URL");
    expect(w?.message).toContain(`use the GitHub source ${OFFICIAL_MARKETPLACE_REPO}`);
  });
});

describe("validateAddSource / addExtraMarketplace (CC 2.1.346)", () => {
  test("refuses an Anthropic website URL source with the official-marketplace hint", () => {
    const res = validateAddSource({ source: "url", url: "https://claude.com/plugins" });
    expect(res.ok).toBe(false);
    if (!res.ok) {
      expect(res.error).toContain("is an Anthropic website");
      expect(res.error).toContain("anthropics/claude-plugins-official");
    }
    const add = addExtraMarketplace({}, "my-market", { source: "url", url: "https://www.anthropic.com/" });
    expect(add.ok).toBe(false);
  });

  test("refuses the official repo's GitHub web URL as a url source", () => {
    const res = validateAddSource({
      source: "url",
      url: "https://github.com/anthropics/claude-plugins-official",
    });
    expect(res.ok).toBe(false);
  });

  test("still accepts raw marketplace.json URLs and the GitHub source itself", () => {
    expect(
      validateAddSource({
        source: "url",
        url: "https://raw.githubusercontent.com/anthropics/claude-plugins-official/main/.claude-plugin/marketplace.json",
      }).ok,
    ).toBe(true);
    expect(
      validateAddSource({
        source: "url",
        url: "https://github.com/anthropics/claude-plugins-official/raw/main/.claude-plugin/marketplace.json",
      }).ok,
    ).toBe(true);
    expect(validateAddSource({ source: "url", url: "https://example.com/marketplace.json" }).ok).toBe(true);
    const add = addExtraMarketplace({}, "claude-plugins-official", {
      source: "github",
      repo: OFFICIAL_MARKETPLACE_REPO,
    });
    expect(add.ok).toBe(true);
  });
});
