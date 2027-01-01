//! `lib/shared/permission-mode-record.ts` (CC 2.1.317, "Fixed a background
//! session sometimes losing a just-made change of permission mode when it
//! was upgraded or retired").
//!
//! A host's `setPermissionMode` never reaches the transcript: the engine
//! writes a `permission-mode` line only for the terminal UI, so the only
//! record is the stamp on the *next* prompt. A switch with no prompt after
//! it (Default → Plan, then close the tab) was lost when the idle reaper
//! retired the session or the server restarted. So the session records every
//! committed switch in its state bag (`mergeSessionState`), and a revive
//! (`resumePermissionMode`) picks whichever record is newer: that one or the
//! transcript's last stamp.

use serde_json::{Map, Value, json};

/// The transcript's last stamp (`lastRecordedPermissionModeAt`): `at` in
/// epoch ms, `None` for an undated line (only the terminal CLI writes
/// those).
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptMode {
    pub mode: String,
    pub at: Option<f64>,
}

/// A switch the session recorded in its state bag
/// (`readPermissionModeRecord`): `at` is a finite JS number.
#[derive(Clone, Debug, PartialEq)]
pub struct PersistedMode {
    pub mode: String,
    pub at: f64,
    pub user_picked: bool,
}

/// `permissionModeRecord(mode, now, userPicked = false)`: the state-bag patch
/// recording that the session switched to `mode` at `now` (epoch ms), keys in
/// this order.
pub fn permission_mode_record(mode: &str, now: i64, user_picked: bool) -> Map<String, Value> {
    let mut patch = Map::new();
    patch.insert("permissionMode".into(), json!(mode));
    patch.insert("permissionModeAt".into(), json!(now));
    patch.insert("permissionModeUserPicked".into(), json!(user_picked));
    patch
}

/// `readPermissionModeRecord(state)`: a non-empty string `permissionMode`
/// and a finite number `permissionModeAt`, else nothing.
pub fn read_permission_mode_record(state: &Map<String, Value>) -> Option<PersistedMode> {
    let mode = state
        .get("permissionMode")?
        .as_str()
        .filter(|m| !m.is_empty())?;
    // `typeof at === "number" && Number.isFinite(at)`: a JSON number read
    // by `js::json_parse` is always finite (1e400 reads as null).
    let at = state
        .get("permissionModeAt")?
        .as_f64()
        .filter(|a| a.is_finite())?;
    let user_picked = state.get("permissionModeUserPicked") == Some(&Value::Bool(true));
    Some(PersistedMode {
        mode: mode.to_owned(),
        at,
        user_picked,
    })
}

/// `pickRecordedPermissionMode(transcript, persisted)`: the mode a session
/// last ran in or was switched to.
///
/// - Dated: the newer wins; the transcript wins a tie (a prompt stamp is the
///   mode the engine actually ran a turn in).
/// - An undated transcript stamp can't be ordered against the record, so
///   plan wins if either side says plan. The revive only ever carries plan
///   over, so this can keep a session read-only, never widen it.
pub fn pick_recorded_permission_mode(
    transcript: Option<&TranscriptMode>,
    persisted: Option<&PersistedMode>,
) -> Option<String> {
    let Some(persisted) = persisted else {
        return transcript.map(|t| t.mode.clone());
    };
    let Some(transcript) = transcript else {
        return Some(persisted.mode.clone());
    };
    let Some(at) = transcript.at else {
        return Some(if transcript.mode == "plan" || persisted.mode == "plan" {
            "plan".into()
        } else {
            transcript.mode.clone()
        });
    };
    Some(if persisted.at > at {
        persisted.mode.clone()
    } else {
        transcript.mode.clone()
    })
}

/// How much a mode lets Claude do without asking; `None` for one that isn't
/// known.
fn width(mode: &str) -> Option<u8> {
    const NARROW_FIRST: [&str; 6] = [
        "plan",
        "dontAsk",
        "default",
        "acceptEdits",
        "auto",
        "bypassPermissions",
    ];
    let at = NARROW_FIRST.iter().position(|m| *m == mode)?;
    u8::try_from(at).ok()
}

/// Whether `mode` asks more than the workspace's `default` (none: Manual).
pub fn narrower(mode: &str, default: Option<&str>) -> bool {
    let default = width(default.unwrap_or("default")).unwrap_or(u8::MAX);
    width(mode).is_some_and(|m| m < default)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: f64 = 1_793_700_000_000.0; // 2026-11-03T10:00:00.000Z

    fn t(mode: &str, at: Option<f64>) -> TranscriptMode {
        TranscriptMode {
            mode: mode.into(),
            at,
        }
    }

    fn p(mode: &str, at: f64) -> PersistedMode {
        PersistedMode {
            mode: mode.into(),
            at,
            user_picked: false,
        }
    }

    fn pick(tr: Option<TranscriptMode>, pe: Option<PersistedMode>) -> Option<String> {
        pick_recorded_permission_mode(tr.as_ref(), pe.as_ref())
    }

    #[test]
    fn the_newer_record_wins_each_way() {
        // A switch persisted after the last prompt.
        assert_eq!(
            pick(Some(t("default", Some(T0))), Some(p("plan", T0 + 1.0))).as_deref(),
            Some("plan")
        );
        // A prompt sent after the persisted switch.
        assert_eq!(
            pick(Some(t("plan", Some(T0 + 1.0))), Some(p("default", T0))).as_deref(),
            Some("plan")
        );
        assert_eq!(
            pick(Some(t("default", Some(T0 + 1.0))), Some(p("plan", T0))).as_deref(),
            Some("default")
        );
        // A fraction of a millisecond still orders them.
        assert_eq!(
            pick(Some(t("default", Some(T0))), Some(p("plan", T0 + 0.5))).as_deref(),
            Some("plan")
        );
    }

    #[test]
    fn the_transcript_wins_a_tie() {
        assert_eq!(
            pick(Some(t("default", Some(T0))), Some(p("plan", T0))).as_deref(),
            Some("default")
        );
        assert_eq!(
            pick(Some(t("plan", Some(T0))), Some(p("acceptEdits", T0))).as_deref(),
            Some("plan")
        );
    }

    #[test]
    fn an_undated_stamp_resolves_toward_plan() {
        assert_eq!(
            pick(Some(t("default", None)), Some(p("plan", T0))).as_deref(),
            Some("plan")
        );
        assert_eq!(
            pick(Some(t("plan", None)), Some(p("acceptEdits", T0))).as_deref(),
            Some("plan")
        );
        assert_eq!(
            pick(Some(t("acceptEdits", None)), Some(p("default", T0))).as_deref(),
            Some("acceptEdits")
        );
        // An empty transcript mode is a mode too (any string counts).
        assert_eq!(
            pick(Some(t("", None)), Some(p("default", T0))).as_deref(),
            Some("")
        );
    }

    #[test]
    fn either_side_alone_is_used() {
        assert_eq!(pick(None, Some(p("plan", T0))).as_deref(), Some("plan"));
        assert_eq!(
            pick(Some(t("acceptEdits", Some(T0))), None).as_deref(),
            Some("acceptEdits")
        );
        assert_eq!(pick(Some(t("plan", None)), None).as_deref(), Some("plan"));
        assert_eq!(pick(None, None), None);
    }

    fn bag(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn the_record_round_trips_and_malformed_bags_read_as_none() {
        let rec = permission_mode_record("plan", T0 as i64, false);
        assert_eq!(
            serde_json::to_string(&rec).unwrap(),
            r#"{"permissionMode":"plan","permissionModeAt":1793700000000,"permissionModeUserPicked":false}"#
        );
        assert_eq!(read_permission_mode_record(&rec), Some(p("plan", T0)));
        let picked = permission_mode_record("default", T0 as i64, true);
        assert_eq!(
            read_permission_mode_record(&picked),
            Some(PersistedMode {
                mode: "default".into(),
                at: T0,
                user_picked: true,
            })
        );
        assert_eq!(read_permission_mode_record(&Map::new()), None);
        // A missing stamp.
        assert_eq!(
            read_permission_mode_record(&bag(json!({"permissionMode": "plan"}))),
            None
        );
        // A stamp that isn't a number.
        for at in [
            json!("x"),
            json!("1793786400000"),
            json!(null),
            json!(true),
            json!([1]),
            json!({}),
        ] {
            assert_eq!(
                read_permission_mode_record(&bag(
                    json!({"permissionMode": "plan", "permissionModeAt": at})
                )),
                None,
                "{at}"
            );
        }
        // An empty or non-string mode.
        for mode in [json!(""), json!(5), json!(null), json!(["plan"])] {
            assert_eq!(
                read_permission_mode_record(&bag(
                    json!({"permissionMode": mode, "permissionModeAt": T0})
                )),
                None,
                "{mode}"
            );
        }
        // Any finite number counts, fractions and negatives included.
        assert_eq!(
            read_permission_mode_record(&bag(
                json!({"permissionMode": "x", "permissionModeAt": -1.5})
            )),
            Some(p("x", -1.5))
        );
    }
}
