//! `advisorFamily` / `normalizeAdvisorChoice` (`lib/shared/advisor.ts`
//! :171 / :193), the one implementation claudius-status's model picker and
//! claudius-composer's `/advisor` share (U09o). Their TS goldens
//! (`status_advisor_golden`, the composer's dispatch goldens) pin the
//! callers; these pin the function itself.

use claudius_client::shared::{
    ADVISOR_ACTIVE_SENTINEL, ADVISOR_FABLE_VALUE, ADVISOR_OPUS_55_VALUE, ADVISOR_OPUS_VALUE,
    ADVISOR_SONNET_VALUE, advisor_family, normalize_advisor_choice,
};

#[test]
fn the_advisor_ids_are_the_ts_values() {
    // advisor.ts:33 / :35 / :37 / :46 / :301.
    assert_eq!(ADVISOR_OPUS_55_VALUE, "claude-opus-5-5");
    assert_eq!(ADVISOR_OPUS_VALUE, "claude-opus-4-8");
    assert_eq!(ADVISOR_SONNET_VALUE, "claude-sonnet-5");
    assert_eq!(ADVISOR_FABLE_VALUE, "claude-fable-5");
    assert_eq!(ADVISOR_ACTIVE_SENTINEL, "(active)");
}

#[test]
fn normalize_advisor_choice_takes_only_an_exact_id() {
    // advisor.ts:171–177.
    for id in [
        ADVISOR_OPUS_55_VALUE,
        ADVISOR_OPUS_VALUE,
        ADVISOR_SONNET_VALUE,
        ADVISOR_FABLE_VALUE,
    ] {
        assert_eq!(normalize_advisor_choice(id), Some(id));
    }
    for raw in [
        "",
        "opus",
        "CLAUDE-OPUS-5-5",
        "claude-opus-4-7",
        " claude-sonnet-5",
        ADVISOR_ACTIVE_SENTINEL,
    ] {
        assert_eq!(normalize_advisor_choice(raw), None, "{raw:?}");
    }
}

#[test]
fn advisor_family_is_none_for_nothing_empty_or_the_sentinel() {
    // advisor.ts:194 (non-string or empty) and :204 (the sentinel).
    assert_eq!(advisor_family(None), None);
    assert_eq!(advisor_family(Some("")), None);
    assert_eq!(advisor_family(Some(ADVISOR_ACTIVE_SENTINEL)), None);
}

#[test]
fn advisor_family_maps_the_exact_ids_to_themselves() {
    // advisor.ts:196–199.
    for id in [
        ADVISOR_OPUS_55_VALUE,
        ADVISOR_OPUS_VALUE,
        ADVISOR_SONNET_VALUE,
        ADVISOR_FABLE_VALUE,
    ] {
        assert_eq!(advisor_family(Some(id)), Some(id));
    }
}

#[test]
fn advisor_family_splits_opus_at_major_four() {
    // advisor.ts:213–217: the bare alias is the newest Opus; `opus-<n>` /
    // `opus.<n>` go by `Number.parseInt` of what follows (NaN → 5.5).
    let cases = [
        ("opus", ADVISOR_OPUS_55_VALUE),
        ("OPUS", ADVISOR_OPUS_55_VALUE),
        ("claude-opus", ADVISOR_OPUS_55_VALUE),
        ("claude-opus-4-7", ADVISOR_OPUS_VALUE),
        ("claude-Opus-4", ADVISOR_OPUS_VALUE),
        ("opus.4", ADVISOR_OPUS_VALUE),
        ("opus-0", ADVISOR_OPUS_VALUE),
        ("opus-4abc", ADVISOR_OPUS_VALUE),
        ("opus- 4", ADVISOR_OPUS_VALUE),
        ("opus-5", ADVISOR_OPUS_55_VALUE),
        ("claude-opus-10", ADVISOR_OPUS_55_VALUE),
        ("opus-x", ADVISOR_OPUS_55_VALUE),
        ("opus-", ADVISOR_OPUS_55_VALUE),
    ];
    for (raw, want) in cases {
        assert_eq!(advisor_family(Some(raw)), Some(want), "{raw:?}");
    }
    // `Number.isFinite(major)`: 400 digits parse to ±Infinity, which is
    // not finite either way (so -Infinity, though `<= 4`, is Opus 5.5).
    let nines = "9".repeat(400);
    for raw in [format!("opus-{nines}"), format!("opus--{nines}")] {
        assert_eq!(
            advisor_family(Some(&raw)),
            Some(ADVISOR_OPUS_55_VALUE),
            "{raw:?}"
        );
    }
}

#[test]
fn advisor_family_matches_sonnet_and_fable_at_a_separator() {
    // advisor.ts:218–223: the bare name, or the name then `-` / `.`.
    let cases = [
        ("sonnet", ADVISOR_SONNET_VALUE),
        ("SONNET", ADVISOR_SONNET_VALUE),
        ("claude-sonnet-4-5", ADVISOR_SONNET_VALUE),
        ("sonnet.5", ADVISOR_SONNET_VALUE),
        ("fable", ADVISOR_FABLE_VALUE),
        ("claude-fable-5-1", ADVISOR_FABLE_VALUE),
        ("Fable.6", ADVISOR_FABLE_VALUE),
    ];
    for (raw, want) in cases {
        assert_eq!(advisor_family(Some(raw)), Some(want), "{raw:?}");
    }
}

#[test]
fn advisor_family_is_none_for_another_family_or_a_glued_name() {
    // advisor.ts:226: Haiku, plugin ids; `replace(/^claude-/, "")` strips
    // one prefix at the start only, so a doubled or wrapped id is no family.
    for raw in [
        "claude-haiku-4-5",
        "haiku",
        "my-plugin/model",
        "opus4",
        "sonnetx",
        "fable5",
        "claude-claude-opus",
        "anthropic.claude-opus-4-8",
        " opus",
    ] {
        assert_eq!(advisor_family(Some(raw)), None, "{raw:?}");
    }
}
