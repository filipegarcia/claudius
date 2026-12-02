/**
 * CC 2.1.334 parity — "Fixed voice dictation falling back to English when the
 * language is Norwegian Bokmål or Nynorsk".
 *
 * Claudius's voice proxy sends the browser's primary language subtag to the
 * speech endpoint. Norwegian browsers report `nb-NO` / `nn-NO`, and the
 * endpoint only knows the macro-language code `no`, so dictation silently
 * fell back to English. The CLI maps both to `no`; so do we.
 *
 * Only the Norwegian aliases are mapped. Other codes pass through unchanged
 * (lowercased primary subtag) rather than being forced to `en`, so a language
 * the endpoint adds later keeps working without a Claudius change.
 */
const ALIASES: Readonly<Record<string, string>> = { nb: "no", nn: "no" };

export function normalizeVoiceLanguage(raw: string | null | undefined): string {
  const primary = (raw ?? "").trim().toLowerCase().split(/[-_]/)[0];
  if (!primary) return "en";
  return ALIASES[primary] ?? primary;
}
