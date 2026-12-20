//! The status line's prompt-cache chip, as the hook feeds it (CC 2.1.347,
//! main's 36ffac72 / fb0e2da2): `lib/shared/prompt-cache.ts`'s
//! `PromptCacheTtl`, `promptCacheTtlFromUsage` and `promptCacheTouchAt`.
//! The hook keeps the bucket the last main-thread cache write landed in
//! (`observedPromptCacheTtl`) and when the last real main-thread call read
//! from or wrote to the cache (`promptCacheTouchedAt`), from the call's
//! `message_start` time when it streamed.
//!
//! `resolvePromptCacheTtl` / `promptCacheMinutesLeft` turn those into the
//! chip's minutes; they are the status line's (U45), not the hook's.

use serde::Serialize;
use serde_json::Value;

use crate::JsThrow;
use crate::text::prop;

/// `PromptCacheTtl`: `"5m"` or `"1h"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum PromptCacheTtl {
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    OneHour,
}

/// `(Number(v) || 0) > 0`, `Number`'s `TypeError` included.
fn positive(v: Option<&Value>) -> Result<bool, JsThrow> {
    let n = claudius_core::js_string::to_js_number(v)
        .map_err(|_| JsThrow::type_error("Cannot convert object to primitive value"))?;
    // `NaN || 0` is 0, and `NaN > 0` is false either way.
    Ok(n > 0.0)
}

/// `promptCacheTtlFromUsage(usage)`: the TTL this call's cache write used,
/// or `None` for a call that wrote nothing (a pure hit; the hook keeps the
/// last value then). Both buckets non-zero is `"5m"` (prompt-cache.ts:110-115).
pub fn prompt_cache_ttl_from_usage(
    usage: Option<&Value>,
) -> Result<Option<PromptCacheTtl>, JsThrow> {
    let buckets = prop(usage, "cache_creation");
    if !buckets.is_some_and(claudius_agent::js::truthy) {
        return Ok(None);
    }
    if positive(prop(buckets, "ephemeral_5m_input_tokens"))? {
        return Ok(Some(PromptCacheTtl::FiveMinutes));
    }
    if positive(prop(buckets, "ephemeral_1h_input_tokens"))? {
        return Ok(Some(PromptCacheTtl::OneHour));
    }
    Ok(None)
}

/// `promptCacheTouchAt({ model, usage, streamStartAt, at })`: when a
/// main-thread assistant message refreshed the cache (its stream start,
/// else the envelope's `at`), or `None`: a `<synthetic>` message, or a call
/// that neither read from nor wrote to the cache (prompt-cache.ts:129-148).
/// The four reads short-circuit as the TS's `||` does.
pub fn prompt_cache_touch_at(
    model: Option<&Value>,
    usage: Option<&Value>,
    stream_start_at: Option<f64>,
    at: Option<f64>,
) -> Result<Option<f64>, JsThrow> {
    if model.and_then(Value::as_str) == Some("<synthetic>") {
        return Ok(None);
    }
    if !usage.is_some_and(claudius_agent::js::truthy) {
        return Ok(None);
    }
    let buckets = prop(usage, "cache_creation");
    let touched = positive(prop(usage, "cache_read_input_tokens"))?
        || positive(prop(usage, "cache_creation_input_tokens"))?
        || positive(prop(buckets, "ephemeral_5m_input_tokens"))?
        || positive(prop(buckets, "ephemeral_1h_input_tokens"))?;
    if !touched {
        return Ok(None);
    }
    Ok(stream_start_at
        .filter(|t| t.is_finite())
        .or(at.filter(|t| t.is_finite())))
}

/// The typed fast path's read of the same: `usage` as `FastUsage` gives
/// its numbers (`null` / missing as 0) and the two buckets, if any.
pub(crate) fn fast_ttl(buckets: Option<(f64, f64)>) -> Option<PromptCacheTtl> {
    let (five, hour) = buckets?;
    if five > 0.0 {
        Some(PromptCacheTtl::FiveMinutes)
    } else if hour > 0.0 {
        Some(PromptCacheTtl::OneHour)
    } else {
        None
    }
}

/// [`prompt_cache_touch_at`] over the fast path's numbers: `[read,
/// creation]` and the buckets.
pub(crate) fn fast_touch_at(
    model: Option<&str>,
    counts: [f64; 2],
    buckets: Option<(f64, f64)>,
    stream_start_at: Option<f64>,
    at: Option<f64>,
) -> Option<f64> {
    if model == Some("<synthetic>") {
        return None;
    }
    let (five, hour) = buckets.unwrap_or_default();
    if !(counts[0] > 0.0 || counts[1] > 0.0 || five > 0.0 || hour > 0.0) {
        return None;
    }
    stream_start_at
        .filter(|t| t.is_finite())
        .or(at.filter(|t| t.is_finite()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_ttl_is_the_bucket_written_and_five_minutes_wins_a_mix() {
        let ttl = |u: Value| prompt_cache_ttl_from_usage(Some(&u)).unwrap();
        assert_eq!(ttl(json!({})), None);
        assert_eq!(ttl(json!({ "cache_creation": null })), None);
        assert_eq!(
            ttl(json!({ "cache_creation": { "ephemeral_1h_input_tokens": 9 } })),
            Some(PromptCacheTtl::OneHour)
        );
        assert_eq!(
            ttl(json!({ "cache_creation": {
                "ephemeral_5m_input_tokens": 1, "ephemeral_1h_input_tokens": 9 } })),
            Some(PromptCacheTtl::FiveMinutes)
        );
        // `Number("3")` is 3; an object's `toString` key throws.
        assert_eq!(
            ttl(json!({ "cache_creation": { "ephemeral_1h_input_tokens": "3" } })),
            Some(PromptCacheTtl::OneHour)
        );
        assert!(
            prompt_cache_ttl_from_usage(Some(&json!({ "cache_creation": {
                "ephemeral_5m_input_tokens": { "toString": 1 } } })))
            .is_err()
        );
        assert_eq!(prompt_cache_ttl_from_usage(None).unwrap(), None);
    }

    #[test]
    fn a_touch_needs_a_real_call_that_read_or_wrote_the_cache() {
        let u = json!({ "cache_read_input_tokens": 5 });
        let touch = |model: Value, u: &Value, start, at| {
            prompt_cache_touch_at(Some(&model), Some(u), start, at).unwrap()
        };
        assert_eq!(touch(json!("m"), &u, Some(1.0), Some(2.0)), Some(1.0));
        assert_eq!(touch(json!("m"), &u, None, Some(2.0)), Some(2.0));
        assert_eq!(touch(json!("m"), &u, None, None), None);
        assert_eq!(touch(json!("<synthetic>"), &u, Some(1.0), None), None);
        assert_eq!(
            touch(json!("m"), &json!({ "input_tokens": 9 }), None, Some(2.0)),
            None
        );
        // The first positive read short-circuits the rest, as `||` does.
        let odd = json!({ "cache_read_input_tokens": 1,
            "cache_creation_input_tokens": { "toString": 1 } });
        assert_eq!(touch(json!("m"), &odd, None, Some(3.0)), Some(3.0));
    }
}
