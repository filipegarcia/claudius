//! Single-pass typed JSON parser for the hot SSE / replay event path (U04s).
//!
//! Over 90% of events in a session replay are `sdk` (`stream_event`,
//! `assistant`, `user`, `result`) and `turn_status`. Parsing them into
//! `serde_json::Value` (after a full UTF-16 `JsonScanner` pass) and then
//! re-reading fields by string key accounted for ~45% of replay time after
//! U04o.
//!
//! [`parse_fast`] deserializes those hot shapes directly from `&str` into
//! typed structs in a single `serde_json` pass:
//! - zero-copy key matching ([`StrKey`], borrowing `&'de str` with no `String`
//!   allocations for unescaped keys);
//! - unknown fields skipped with `serde::de::IgnoredAny` (no `Value` or `Map`
//!   allocations);
//! - duplicate fields follow JS last-key-wins semantics;
//! - any non-standard shape, unexpected field type, rare field, duplicate
//!   `"type"` key, lone-surrogate escape, overflow number, or malformed JSON
//!   returns `Err`, and `ChatState::on_message` falls back to
//!   [`crate::event::ServerEvent::parse`] -> `apply` for 100% JS parity.

use std::borrow::Cow;
use std::fmt;

use indexmap::IndexSet;
use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

// ------------------------------------------------------------ zero-copy keys

/// A JSON object key that borrows `&'de str` when unescaped.
pub(crate) struct StrKey<'de>(pub Cow<'de, str>);

impl<'de> StrKey<'de> {
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for StrKey<'de> {
    #[inline]
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrKey<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string key")
            }
            #[inline]
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(StrKey(Cow::Borrowed(v)))
            }
            #[inline]
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(StrKey(Cow::Owned(v.to_owned())))
            }
            #[inline]
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(StrKey(Cow::Owned(v)))
            }
        }
        d.deserialize_str(V)
    }
}

// ------------------------------------------------------------ primitive helpers

/// JSON string or `null`; anything else bails out of the fast path.
struct OptStr(Option<String>);

impl<'de> Deserialize<'de> for OptStr {
    #[inline]
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptStr;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string or null")
            }
            #[inline]
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            #[inline]
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptStr(Some(v.to_owned())))
            }
            #[inline]
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptStr(Some(v)))
            }
        }
        d.deserialize_any(V)
    }
}

/// JSON number or `null`; anything else bails out.
struct OptF64(Option<f64>);

impl<'de> Deserialize<'de> for OptF64 {
    #[inline]
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptF64;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number or null")
            }
            #[inline]
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptF64(None))
            }
            #[inline]
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(OptF64(Some(v as f64)))
            }
            #[inline]
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(OptF64(Some(v as f64)))
            }
            #[inline]
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(OptF64(Some(v)))
            }
        }
        d.deserialize_any(V)
    }
}

/// JSON boolean or `null`; anything else bails out.
struct OptBool(Option<bool>);

impl<'de> Deserialize<'de> for OptBool {
    #[inline]
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptBool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a boolean or null")
            }
            #[inline]
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptBool(None))
            }
            #[inline]
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(OptBool(Some(v)))
            }
        }
        d.deserialize_any(V)
    }
}

/// True iff the JSON value is an object (`isForkedCopy` checks
/// `!!ff && typeof ff === "object"`). Skips all inner contents without
/// allocating.
struct IsObject(bool);

impl<'de> Deserialize<'de> for IsObject {
    #[inline]
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = IsObject;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(IsObject(false))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(IsObject(false))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IsObject(false))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IsObject(false))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IsObject(false))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(IsObject(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(IsObject(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(IsObject(true))
            }
        }
        d.deserialize_any(V)
    }
}

/// Accepts only JSON `null`; any non-null value bails out to the fallback path.
struct MustBeNull;

impl<'de> Deserialize<'de> for MustBeNull {
    #[inline]
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MustBeNull;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null")
            }
            #[inline]
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(MustBeNull)
            }
        }
        d.deserialize_any(V)
    }
}

/// Accepts only JSON `false` or `null`; `true` or any other type bails out.
struct MustBeFalseOrNull;

impl<'de> Deserialize<'de> for MustBeFalseOrNull {
    #[inline]
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MustBeFalseOrNull;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("false or null")
            }
            #[inline]
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(MustBeFalseOrNull)
            }
            #[inline]
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                if !v {
                    Ok(MustBeFalseOrNull)
                } else {
                    Err(E::custom("bail: true flag"))
                }
            }
        }
        d.deserialize_any(V)
    }
}

/// Optional object: `null` -> `None`, object -> `Some(T)`, anything else bails.
struct OptObj<T>(Option<T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OptObj<T> {
    #[inline]
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Option::<T>::deserialize(d).map(OptObj)
    }
}

// ------------------------------------------------------------ typed event shapes

pub(crate) enum FastEvent {
    TurnStatus(FastTurnStatus),
    SdkStreamEvent {
        at: Option<f64>,
        msg: FastStreamEventMsg,
    },
    SdkAssistant {
        at: Option<f64>,
        msg: FastAssistantMsg,
    },
    SdkUser {
        at: Option<f64>,
        msg: FastUserMsg,
    },
    SdkResult {
        msg: FastResultMsg,
    },
}

pub(crate) struct FastTurnStatus {
    pub status: Option<String>,
    pub background_tasks: Option<Value>,
}

// ---- stream_event ----------------------------------------------------------

pub(crate) struct FastStreamEventMsg {
    pub uuid: Option<String>,
    pub parent_tool_use_id: Option<String>,
    pub event: FastStreamEvent,
}

pub(crate) struct FastStreamEvent {
    pub kind: Option<String>,
    pub index: Option<f64>,
    pub message_id: Option<String>,
    pub content_block: Option<FastContentBlock>,
    pub delta: Option<FastDelta>,
}

pub(crate) struct FastContentBlock {
    pub kind: Option<String>,
    pub text: Option<String>,
    pub thinking: Option<String>,
    pub id: Option<String>,
    pub name: Option<String>,
}

pub(crate) struct FastDelta {
    pub kind: Option<String>,
    pub text: Option<String>,
    pub thinking: Option<String>,
    pub partial_json: Option<String>,
}

struct StreamMessageStart {
    id: Option<String>,
}

impl<'de> Deserialize<'de> for StreamMessageStart {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StreamMessageStart;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a message_start message object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut id = None;
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    if k.as_str() == "id" {
                        id = map.next_value::<OptStr>()?.0;
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(StreamMessageStart { id })
            }
        }
        d.deserialize_map(V)
    }
}

impl<'de> Deserialize<'de> for FastContentBlock {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastContentBlock;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a stream content_block object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = FastContentBlock {
                    kind: None,
                    text: None,
                    thinking: None,
                    id: None,
                    name: None,
                };
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "type" => out.kind = map.next_value::<OptStr>()?.0,
                        "text" => out.text = map.next_value::<OptStr>()?.0,
                        "thinking" => out.thinking = map.next_value::<OptStr>()?.0,
                        "id" => out.id = map.next_value::<OptStr>()?.0,
                        "name" => out.name = map.next_value::<OptStr>()?.0,
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

impl<'de> Deserialize<'de> for FastDelta {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastDelta;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a stream delta object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = FastDelta {
                    kind: None,
                    text: None,
                    thinking: None,
                    partial_json: None,
                };
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "type" => out.kind = map.next_value::<OptStr>()?.0,
                        "text" => out.text = map.next_value::<OptStr>()?.0,
                        "thinking" => out.thinking = map.next_value::<OptStr>()?.0,
                        "partial_json" => out.partial_json = map.next_value::<OptStr>()?.0,
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

impl<'de> Deserialize<'de> for FastStreamEvent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastStreamEvent;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a stream_event.event object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = FastStreamEvent {
                    kind: None,
                    index: None,
                    message_id: None,
                    content_block: None,
                    delta: None,
                };
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "type" => out.kind = map.next_value::<OptStr>()?.0,
                        "index" => out.index = map.next_value::<OptF64>()?.0,
                        "message" => {
                            out.message_id = map
                                .next_value::<OptObj<StreamMessageStart>>()?
                                .0
                                .and_then(|m| m.id);
                        }
                        "content_block" => {
                            out.content_block = map.next_value::<OptObj<FastContentBlock>>()?.0;
                        }
                        "delta" => {
                            out.delta = map.next_value::<OptObj<FastDelta>>()?.0;
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

// ---- assistant -------------------------------------------------------------

pub(crate) struct FastAssistantMsg {
    pub uuid: Option<String>,
    pub parent_tool_use_id: Option<String>,
    pub aborted: bool,
    pub error: Option<String>,
    pub supersedes: Option<IndexSet<String>>,
    pub inherited: bool,
    pub message: FastBetaMessage,
}

pub(crate) struct FastBetaMessage {
    pub id: Option<String>,
    pub model: Option<String>,
    pub usage: Option<FastUsage>,
    pub content: FastAssistantContent,
}

#[derive(Default)]
pub(crate) struct FastUsage {
    pub input_tokens: f64,
    pub output_tokens: f64,
    pub cache_read_input_tokens: f64,
    pub cache_creation_input_tokens: f64,
    /// `cache_creation`'s TTL buckets (CC 2.1.347); `None` for `null` or
    /// missing.
    pub cache_creation: Option<FastCacheCreation>,
}

/// `usage.cache_creation`: the tokens each TTL bucket wrote (`null` or
/// missing as 0).
#[derive(Default)]
pub(crate) struct FastCacheCreation {
    pub ephemeral_5m: f64,
    pub ephemeral_1h: f64,
}

impl<'de> Deserialize<'de> for FastCacheCreation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastCacheCreation;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a cache_creation object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = FastCacheCreation::default();
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "ephemeral_5m_input_tokens" => {
                            out.ephemeral_5m = map.next_value::<OptF64>()?.0.unwrap_or(0.0);
                        }
                        "ephemeral_1h_input_tokens" => {
                            out.ephemeral_1h = map.next_value::<OptF64>()?.0.unwrap_or(0.0);
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

pub(crate) enum FastAssistantContent {
    Empty,
    Text(String),
    Blocks(Vec<FastAssistantBlock>),
}

pub(crate) struct FastAssistantBlock {
    pub kind: Option<String>,
    pub text: Option<String>,
    pub thinking: Option<String>,
    pub id: Option<String>,
    pub name: Option<String>,
    pub input: Option<Value>,
}

struct Supersedes(Option<IndexSet<String>>);

impl<'de> Deserialize<'de> for Supersedes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Supersedes;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null or an array of strings")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(Supersedes(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut set = IndexSet::new();
                while let Some(s) = seq.next_element::<String>()? {
                    if !s.is_empty() {
                        set.insert(s);
                    }
                }
                Ok(Supersedes((!set.is_empty()).then_some(set)))
            }
        }
        d.deserialize_any(V)
    }
}

impl<'de> Deserialize<'de> for FastUsage {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastUsage;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a usage object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = FastUsage::default();
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "input_tokens" => {
                            out.input_tokens = map.next_value::<OptF64>()?.0.unwrap_or(0.0);
                        }
                        "output_tokens" => {
                            out.output_tokens = map.next_value::<OptF64>()?.0.unwrap_or(0.0);
                        }
                        "cache_read_input_tokens" => {
                            out.cache_read_input_tokens =
                                map.next_value::<OptF64>()?.0.unwrap_or(0.0);
                        }
                        "cache_creation_input_tokens" => {
                            out.cache_creation_input_tokens =
                                map.next_value::<OptF64>()?.0.unwrap_or(0.0);
                        }
                        "cache_creation" => {
                            out.cache_creation = map.next_value::<OptObj<FastCacheCreation>>()?.0;
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

impl<'de> Deserialize<'de> for FastAssistantBlock {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastAssistantBlock;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an assistant content block object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = FastAssistantBlock {
                    kind: None,
                    text: None,
                    thinking: None,
                    id: None,
                    name: None,
                    input: None,
                };
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "type" => out.kind = map.next_value::<OptStr>()?.0,
                        "text" => out.text = map.next_value::<OptStr>()?.0,
                        "thinking" => out.thinking = map.next_value::<OptStr>()?.0,
                        "id" => out.id = map.next_value::<OptStr>()?.0,
                        "name" => out.name = map.next_value::<OptStr>()?.0,
                        "input" => out.input = Some(map.next_value::<Value>()?),
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

impl<'de> Deserialize<'de> for FastAssistantContent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastAssistantContent;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("assistant content (string, array, or null)")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(FastAssistantContent::Empty)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(FastAssistantContent::Text(v.to_owned()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(FastAssistantContent::Text(v))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut blocks = Vec::new();
                while let Some(b) = seq.next_element::<FastAssistantBlock>()? {
                    blocks.push(b);
                }
                Ok(FastAssistantContent::Blocks(blocks))
            }
        }
        d.deserialize_any(V)
    }
}

impl<'de> Deserialize<'de> for FastBetaMessage {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastBetaMessage;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an assistant.message object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = FastBetaMessage {
                    id: None,
                    model: None,
                    usage: None,
                    content: FastAssistantContent::Empty,
                };
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "id" => out.id = map.next_value::<OptStr>()?.0,
                        "model" => out.model = map.next_value::<OptStr>()?.0,
                        "usage" => out.usage = map.next_value::<OptObj<FastUsage>>()?.0,
                        "content" => out.content = map.next_value::<FastAssistantContent>()?,
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

// ---- user ------------------------------------------------------------------

pub(crate) struct FastUserMsg {
    pub uuid: Option<String>,
    pub parent_tool_use_id: Option<String>,
    pub content: FastUserContent,
}

pub(crate) enum FastUserContent {
    Text(String),
    Blocks(Vec<FastUserBlock>),
}

pub(crate) struct FastUserBlock {
    pub kind: Option<String>,
    pub text: Option<String>,
    pub tool_use_id: Option<String>,
    pub is_error: Option<bool>,
    pub content: Option<String>,
}

struct ToolResultContent(Option<String>);

struct ToolResultPart(Option<String>);

impl<'de> Deserialize<'de> for ToolResultPart {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ToolResultPart;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a tool_result content part object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut text = None;
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    if k.as_str() == "text" {
                        text = map.next_value::<OptStr>()?.0;
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(ToolResultPart(text))
            }
        }
        d.deserialize_map(V)
    }
}

impl<'de> Deserialize<'de> for ToolResultContent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ToolResultContent;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("tool_result content (string, array, or null)")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(ToolResultContent(None))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(ToolResultContent(Some(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(ToolResultContent(Some(v)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = String::new();
                while let Some(part) = seq.next_element::<ToolResultPart>()? {
                    if let Some(t) = part.0 {
                        crate::text::push_js(&mut out, &t);
                    }
                }
                Ok(ToolResultContent(Some(out)))
            }
        }
        d.deserialize_any(V)
    }
}

impl<'de> Deserialize<'de> for FastUserBlock {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastUserBlock;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a user content block object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = FastUserBlock {
                    kind: None,
                    text: None,
                    tool_use_id: None,
                    is_error: None,
                    content: None,
                };
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "type" => {
                            let t = map.next_value::<OptStr>()?.0;
                            if t.as_deref() == Some("image") {
                                return Err(de::Error::custom("bail: image block"));
                            }
                            out.kind = t;
                        }
                        "text" => out.text = map.next_value::<OptStr>()?.0,
                        "tool_use_id" => out.tool_use_id = map.next_value::<OptStr>()?.0,
                        "is_error" => out.is_error = map.next_value::<OptBool>()?.0,
                        "content" => out.content = map.next_value::<ToolResultContent>()?.0,
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_map(V)
    }
}

impl<'de> Deserialize<'de> for FastUserContent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastUserContent;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("user content (string or array)")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(FastUserContent::Text(v.to_owned()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(FastUserContent::Text(v))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut blocks = Vec::new();
                while let Some(b) = seq.next_element::<FastUserBlock>()? {
                    blocks.push(b);
                }
                Ok(FastUserContent::Blocks(blocks))
            }
        }
        d.deserialize_any(V)
    }
}

struct FastUserInner {
    content: FastUserContent,
}

impl<'de> Deserialize<'de> for FastUserInner {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastUserInner;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a user.message object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut content = None;
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    if k.as_str() == "content" {
                        content = Some(map.next_value::<FastUserContent>()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                let content = content.ok_or_else(|| de::Error::custom("bail: missing content"))?;
                Ok(FastUserInner { content })
            }
        }
        d.deserialize_map(V)
    }
}

// ---- result ----------------------------------------------------------------

pub(crate) struct FastResultMsg {
    pub uuid: Option<String>,
    pub subtype: Option<String>,
    pub total_cost_usd: Option<f64>,
}

// ---- sdk message dispatcher ------------------------------------------------

enum FastSdkMessage {
    StreamEvent(FastStreamEventMsg),
    Assistant(FastAssistantMsg),
    User(FastUserMsg),
    Result(FastResultMsg),
}

impl<'de> Deserialize<'de> for FastSdkMessage {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastSdkMessage;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an sdk message object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                // Skip leading ignored metadata (e.g. `session_id`) before `type`.
                let kind = loop {
                    let Some(k) = map.next_key::<StrKey<'de>>()? else {
                        return Err(de::Error::custom("bail: missing sdk type"));
                    };
                    match k.as_str() {
                        "type" => break map.next_value::<StrKey<'de>>()?,
                        "session_id" => {
                            map.next_value::<IgnoredAny>()?;
                        }
                        _ => return Err(de::Error::custom("bail: sdk type not first")),
                    }
                };
                match kind.as_str() {
                    "stream_event" => {
                        let mut uuid = None;
                        let mut parent_tool_use_id = None;
                        let mut event = None;
                        while let Some(k) = map.next_key::<StrKey<'de>>()? {
                            match k.as_str() {
                                "type" => return Err(de::Error::custom("bail: dup sdk type")),
                                "uuid" => uuid = map.next_value::<OptStr>()?.0,
                                "parent_tool_use_id" => {
                                    parent_tool_use_id = map.next_value::<OptStr>()?.0;
                                }
                                "event" => {
                                    event = Some(map.next_value::<FastStreamEvent>()?);
                                }
                                _ => {
                                    map.next_value::<IgnoredAny>()?;
                                }
                            }
                        }
                        let event =
                            event.ok_or_else(|| de::Error::custom("bail: missing event"))?;
                        Ok(FastSdkMessage::StreamEvent(FastStreamEventMsg {
                            uuid,
                            parent_tool_use_id,
                            event,
                        }))
                    }
                    "assistant" => {
                        let mut uuid = None;
                        let mut parent_tool_use_id = None;
                        let mut aborted = false;
                        let mut error = None;
                        let mut supersedes = None;
                        let mut inherited = false;
                        let mut message = None;
                        while let Some(k) = map.next_key::<StrKey<'de>>()? {
                            match k.as_str() {
                                "type" => return Err(de::Error::custom("bail: dup sdk type")),
                                "uuid" => uuid = map.next_value::<OptStr>()?.0,
                                "parent_tool_use_id" => {
                                    parent_tool_use_id = map.next_value::<OptStr>()?.0;
                                }
                                "aborted" => {
                                    aborted = map.next_value::<OptBool>()?.0 == Some(true);
                                }
                                "error" => error = map.next_value::<OptStr>()?.0,
                                "supersedes" => supersedes = map.next_value::<Supersedes>()?.0,
                                "forkedFrom" => inherited = map.next_value::<IsObject>()?.0,
                                "message" => {
                                    message = Some(map.next_value::<FastBetaMessage>()?);
                                }
                                _ => {
                                    map.next_value::<IgnoredAny>()?;
                                }
                            }
                        }
                        let message =
                            message.ok_or_else(|| de::Error::custom("bail: missing message"))?;
                        Ok(FastSdkMessage::Assistant(FastAssistantMsg {
                            uuid,
                            parent_tool_use_id,
                            aborted,
                            error,
                            supersedes,
                            inherited,
                            message,
                        }))
                    }
                    "user" => {
                        let mut uuid = None;
                        let mut parent_tool_use_id = None;
                        let mut inner = None;
                        while let Some(k) = map.next_key::<StrKey<'de>>()? {
                            match k.as_str() {
                                "type" => return Err(de::Error::custom("bail: dup sdk type")),
                                "uuid" => uuid = map.next_value::<OptStr>()?.0,
                                "parent_tool_use_id" => {
                                    parent_tool_use_id = map.next_value::<OptStr>()?.0;
                                }
                                "message" => {
                                    inner = Some(map.next_value::<FastUserInner>()?);
                                }
                                "tool_use_result" | "tool_result_meta" | "origin" => {
                                    map.next_value::<MustBeNull>()?;
                                }
                                "isSynthetic"
                                | "isCompactSummary"
                                | "isMeta"
                                | "isVisibleInTranscriptOnly" => {
                                    map.next_value::<MustBeFalseOrNull>()?;
                                }
                                _ => {
                                    map.next_value::<IgnoredAny>()?;
                                }
                            }
                        }
                        let inner =
                            inner.ok_or_else(|| de::Error::custom("bail: missing user message"))?;
                        Ok(FastSdkMessage::User(FastUserMsg {
                            uuid,
                            parent_tool_use_id,
                            content: inner.content,
                        }))
                    }
                    "result" => {
                        let mut uuid = None;
                        let mut subtype = None;
                        let mut total_cost_usd = None;
                        while let Some(k) = map.next_key::<StrKey<'de>>()? {
                            match k.as_str() {
                                "type" => return Err(de::Error::custom("bail: dup sdk type")),
                                "uuid" => uuid = map.next_value::<OptStr>()?.0,
                                "subtype" => subtype = map.next_value::<OptStr>()?.0,
                                "total_cost_usd" => total_cost_usd = map.next_value::<OptF64>()?.0,
                                "fast_mode_state"
                                | "resume_reason"
                                | "startup_failure_reason"
                                | "errors"
                                | "invalid_config_file" => {
                                    map.next_value::<MustBeNull>()?;
                                }
                                _ => {
                                    map.next_value::<IgnoredAny>()?;
                                }
                            }
                        }
                        // The chat says why, which isn't read here.
                        if subtype
                            .as_deref()
                            .is_some_and(|s| s.starts_with("error") && s != "error_max_budget_usd")
                        {
                            return Err(de::Error::custom("bail: a failed turn"));
                        }
                        Ok(FastSdkMessage::Result(FastResultMsg {
                            uuid,
                            subtype,
                            total_cost_usd,
                        }))
                    }
                    _ => Err(de::Error::custom("bail: other sdk type")),
                }
            }
        }
        d.deserialize_map(V)
    }
}

// ---- outer event dispatcher ------------------------------------------------

impl<'de> Deserialize<'de> for FastEvent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastEvent;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a hot server event object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut at = None;
                let kind = loop {
                    let Some(k) = map.next_key::<StrKey<'de>>()? else {
                        return Err(de::Error::custom("bail: missing type"));
                    };
                    match k.as_str() {
                        "type" => break map.next_value::<StrKey<'de>>()?,
                        "at" => at = map.next_value::<OptF64>()?.0,
                        _ => return Err(de::Error::custom("bail: type not first")),
                    }
                };
                match kind.as_str() {
                    "sdk" => {
                        let mut message = None;
                        while let Some(k) = map.next_key::<StrKey<'de>>()? {
                            match k.as_str() {
                                "type" => return Err(de::Error::custom("bail: dup type")),
                                "at" => at = map.next_value::<OptF64>()?.0,
                                "message" => {
                                    message = Some(map.next_value::<FastSdkMessage>()?);
                                }
                                _ => {
                                    map.next_value::<IgnoredAny>()?;
                                }
                            }
                        }
                        let message = message
                            .ok_or_else(|| de::Error::custom("bail: missing sdk message"))?;
                        Ok(match message {
                            FastSdkMessage::StreamEvent(msg) => {
                                FastEvent::SdkStreamEvent { at, msg }
                            }
                            FastSdkMessage::Assistant(msg) => FastEvent::SdkAssistant { at, msg },
                            FastSdkMessage::User(msg) => FastEvent::SdkUser { at, msg },
                            FastSdkMessage::Result(msg) => FastEvent::SdkResult { msg },
                        })
                    }
                    "turn_status" => {
                        let mut status = None;
                        let mut background_tasks = None;
                        while let Some(k) = map.next_key::<StrKey<'de>>()? {
                            match k.as_str() {
                                "type" => return Err(de::Error::custom("bail: dup type")),
                                "status" => status = map.next_value::<OptStr>()?.0,
                                "backgroundTasks" => {
                                    background_tasks = Some(map.next_value::<Value>()?);
                                }
                                _ => {
                                    map.next_value::<IgnoredAny>()?;
                                }
                            }
                        }
                        Ok(FastEvent::TurnStatus(FastTurnStatus {
                            status,
                            background_tasks,
                        }))
                    }
                    _ => Err(de::Error::custom("bail: non-hot event type")),
                }
            }
        }
        d.deserialize_map(V)
    }
}

/// Parse a hot SSE / replay event directly into its typed shape in one pass.
/// Returns `Err` for rare event types, odd field types, lone surrogates, or
/// malformed JSON so the caller falls back to `ServerEvent::parse`.
#[inline]
pub(crate) fn parse_fast(data: &str) -> Result<FastEvent, serde_json::Error> {
    serde_json::from_str(data)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::FixedEnv;
    use crate::effect::Effect;
    use crate::event::ServerEvent;
    use crate::state::ChatState;

    /// Replay a sequence of raw JSON SSE lines through both:
    /// 1. `ChatState::on_message` (single-pass typed fast path + fallback), and
    /// 2. the reference `Value` path (`js_string::parse` -> `ServerEvent::from_value` -> `apply`).
    ///
    /// Asserts identical state and effects after every single line.
    fn assert_parity(lines: &[String], expect_all_fast: bool) {
        let mut fast_state = ChatState::new("tab-parity");
        let mut val_state = ChatState::new("tab-parity");
        let mut fast_env = FixedEnv::new(1_700_000_000_000.0);
        let mut val_env = FixedEnv::new(1_700_000_000_000.0);

        for (i, line) in lines.iter().enumerate() {
            fast_env.now += 100.0;
            val_env.now += 100.0;
            if expect_all_fast {
                assert!(
                    parse_fast(line).is_ok(),
                    "step {i} unexpectedly bailed out of fast path: {line}"
                );
            }
            let fx_fast = fast_state.on_message(line, &mut fast_env);
            let fx_val = match claudius_core::js_string::parse(line) {
                Ok(v) => val_state.apply(ServerEvent::from_value(v), &mut val_env),
                Err(message) => vec![Effect::BadPayload {
                    error: crate::JsThrow {
                        name: "SyntaxError",
                        message,
                    },
                }],
            };
            assert_eq!(fx_fast, fx_val, "effects diverged at step {i}: {line}");
            assert_eq!(fast_state, val_state, "state diverged at step {i}: {line}");
        }
    }

    #[test]
    fn fast_path_matches_value_path_across_all_hot_events() {
        let events: Vec<Value> = vec![
            json!({"type": "turn_status", "status": "running", "backgroundTasks": 1}),
            json!({"type": "sdk", "at": 1000.0, "message": {
                "type": "user", "uuid": "u-1", "parent_tool_use_id": null, "session_id": "s1",
                "message": {"role": "user", "content": "Hello world"}
            }}),
            // Streamed reply: text + thinking + redacted_thinking + tool_use + empty deltas + stop.
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-0", "parent_tool_use_id": null,
                "event": {"type": "message_start", "message": {"id": "msg-1", "role": "assistant", "content": []}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-1",
                "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-2",
                "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": ""}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-3",
                "event": {"type": "content_block_stop", "index": 0, "content_block": {"type": "thinking", "thinking": "short thought"}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-4",
                "event": {"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": "Hi "}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-5",
                "event": {"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": ""}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-6",
                "event": {"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "there!"}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-7",
                "event": {"type": "content_block_stop", "index": 1, "content_block": {"type": "text"}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-8",
                "event": {"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "t-1", "name": "Read", "input": {}}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-9",
                "event": {"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "{\"file_path\":\"/a.rs\"}"}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-10",
                "event": {"type": "content_block_stop", "index": 2, "content_block": {"type": "tool_use"}}
            }}),
            json!({"type": "sdk", "message": {
                "type": "stream_event", "uuid": "se-11",
                "event": {"type": "message_stop"}
            }}),
            // Terminal assistant split with usage, thinking, redacted_thinking, tool_use, extra unknown fields.
            json!({"type": "sdk", "at": 2000.0, "extra_outer": true, "message": {
                "type": "assistant", "uuid": "a-1", "parent_tool_use_id": null, "aborted": false,
                "session_id": "s1", "extra_msg": 42,
                "message": {
                    "id": "msg-1", "type": "message", "role": "assistant", "model": "claude-opus-4-5",
                    "stop_reason": "tool_use",
                    "usage": {"input_tokens": 100, "output_tokens": 25, "cache_read_input_tokens": 50, "cache_creation_input_tokens": 10, "service_tier": "standard"},
                    "content": [
                        {"type": "thinking", "thinking": "short thought", "signature": "sig"},
                        {"type": "redacted_thinking", "data": "enc"},
                        {"type": "text", "text": "Hi there!"},
                        {"type": "tool_use", "id": "t-1", "name": "Read", "input": {"file_path": "/a.rs"}},
                        {"type": "unknown_future_block", "foo": "bar"}
                    ]
                }
            }}),
            // Tool result (string content).
            json!({"type": "sdk", "message": {
                "type": "user", "uuid": "r-1", "parent_tool_use_id": null,
                "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "t-1", "content": "fn main() {}", "is_error": false}
                ]}
            }}),
            // Assistant with supersedes + subagent traffic + tool_result with array content.
            json!({"type": "sdk", "at": 3000.0, "message": {
                "type": "assistant", "uuid": "a-2", "supersedes": ["a-1"],
                "message": {"id": "msg-2", "model": "claude-opus-4-5", "content": [
                    {"type": "tool_use", "id": "t-task", "name": "Task", "input": {"description": "sub"}}
                ]}
            }}),
            json!({"type": "sdk", "at": 3100.0, "message": {
                "type": "user", "uuid": "u-sub", "parent_tool_use_id": "t-task",
                "message": {"role": "user", "content": [{"type": "text", "text": "Sub prompt"}]}
            }}),
            json!({"type": "sdk", "at": 3200.0, "message": {
                "type": "assistant", "uuid": "a-sub", "parent_tool_use_id": "t-task",
                "message": {"id": "msg-sub", "model": "claude-sonnet-4-5", "content": "Sub reply"}
            }}),
            json!({"type": "sdk", "message": {
                "type": "user", "uuid": "r-2",
                "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "t-task", "is_error": true,
                     "content": [{"type": "text", "text": "err 1 "}, {"type": "text", "text": "err 2"}]}
                ]}
            }}),
            // User special text filters (reminder, slash, compact summary, cli wrapper) via fast path.
            json!({"type": "sdk", "at": 3500.0, "message": {
                "type": "user", "uuid": "u-rem",
                "message": {"role": "user", "content": "<system-reminder>keep it brief</system-reminder>\nActual question"}
            }}),
            json!({"type": "sdk", "at": 3600.0, "message": {
                "type": "user", "uuid": "u-slash",
                "message": {"role": "user", "content": "/compact focus"}
            }}),
            // Result + duplicate result + budget error + turn_status idle.
            json!({"type": "sdk", "message": {
                "type": "result", "subtype": "success", "is_error": false, "uuid": "res-1",
                "duration_ms": 100, "num_turns": 1, "total_cost_usd": 0.02,
                "usage": {"input_tokens": 100, "output_tokens": 25}
            }}),
            json!({"type": "sdk", "message": {
                "type": "result", "subtype": "success", "uuid": "res-1"
            }}),
            json!({"type": "sdk", "message": {
                "type": "result", "subtype": "error_max_budget_usd", "uuid": "res-2", "total_cost_usd": 1.25
            }}),
            json!({"type": "turn_status", "status": "idle"}),
            json!({"type": "turn_status", "status": "needs_input", "backgroundTasks": null}),
            // Out-of-order `at` before `type` and `session_id` before sdk `type`.
            json!({"at": 4000.0, "type": "sdk", "message": {
                "session_id": "s1", "type": "result", "uuid": "res-3", "subtype": "success"
            }}),
        ];
        let lines: Vec<String> = events.into_iter().map(|v| v.to_string()).collect();
        assert_parity(&lines, true);
    }

    #[test]
    fn edge_cases_fall_back_and_match_value_path() {
        let lines: Vec<String> = vec![
            // Unknown event types and non-object JSON.
            r#"{"type":"brand_new","x":1}"#.into(),
            r#"{"type":5}"#.into(),
            r#"{}"#.into(),
            r#"null"#.into(),
            r#"42"#.into(),
            r#"[1,2,3]"#.into(),
            // Missing optional fields.
            r#"{"type":"turn_status"}"#.into(),
            r#"{"type":"ready"}"#.into(),
            r#"{"type":"sdk","message":{"type":"result"}}"#.into(),
            r#"{"type":"sdk","message":{"type":"assistant","message":{"content":[]}}}"#.into(),
            r#"{"type":"sdk","message":{"type":"stream_event","event":{"type":"message_stop"}}}"#
                .into(),
            // Duplicate keys (including duplicate `type`).
            r#"{"type":"turn_status","status":"running","status":"idle"}"#.into(),
            r#"{"type":"ready","sessionId":"a","extra":1,"type":"brand_new"}"#.into(),
            r#"{"type":"sdk","message":{"type":"result","uuid":"r1","type":"unknown"}}"#.into(),
            // Malformed JSON -> exact V8 SyntaxError.
            r#"{"#.into(),
            r#""#.into(),
            r#"{bad}"#.into(),
            r#"{}x"#.into(),
            // Lone-surrogate escapes & overflow numbers.
            r#"{"type":"session_title","title":"\ud800"}"#.into(),
            r#"{"type":"sdk","message":{"type":"user","uuid":"u-surr","message":{"role":"user","content":"\ud800"}}}"#.into(),
            r#"{"type":"turn_status","status":"idle","backgroundTasks":1e400}"#.into(),
            // Odd field types that must coerce or throw TypeError like JS.
            r#"{"type":"sdk","message":{"type":"assistant","message":null}}"#.into(),
            r#"{"type":"sdk","message":{"type":"assistant","message":{"id":"m-null","content":[null]}}}"#.into(),
            r#"{"type":"sdk","message":{"type":"stream_event","event":null}}"#.into(),
            r#"{"type":"sdk","message":{"type":"stream_event","uuid":"se-odd","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":123}}}}"#.into(),
            r#"{"type":"sdk","message":{"type":"user","uuid":"u-meta","isMeta":true,"message":{"role":"user","content":"hidden"}}}"#.into(),
            r#"{"type":"sdk","message":{"type":"result","uuid":"res-fm","fast_mode_state":"on"}}"#.into(),
        ];
        assert_parity(&lines, false);
    }
}
