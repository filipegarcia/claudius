//! The indexed `getSessionMessages` pipeline (F03): the steps of
//! [`crate::transcript`] (`xve`, `Pu` + `Ove`, `Mve`, `SA`, `Lve`, `EA`) run
//! over one light record per line instead of a `serde_json::Value` per line.
//!
//! [`plan`] reads each line once with serde_json, through visitors that keep
//! only what the chain walk, the splice, the trailing queued commands and
//! `SA` read (a few strings and flags per entry) and skip the rest. They ask
//! for `deserialize_any`, as `Value` does, so serde_json checks everything
//! they skip exactly as it would for a `Value`. A line serde_json rejects is
//! read again as `JSON.parse` reads it ([`read_light`]: a lone surrogate, a
//! number past `f64`, deep nesting), and dropped only where V8 rejects it
//! too. The few lines the
//! pipeline reads whole (`queue-operation` lines, `queued_command`
//! attachments, and `voice_call_talk` lines, which 0.3.327's `ep` rewrites
//! before anything reads them) are also parsed into a `Value`.
//!
//! The outcome is a [`Plan`]: for each message `getSessionMessages` returns,
//! the byte range of the line it comes from and what `SA` does to it (keep
//! it, mark it `isCompletedLocalCommand`, or turn a queued command into a
//! user message). [`Plan::message`] re-reads one line and builds its
//! message, so a page of 50 parses 50 lines (`crate::transcript_cache`).
//!
//! `transcript::reference_session_messages` (the `Value` pipeline as it ran
//! before) is the oracle: the differential tests below run both over the
//! goldens' transcripts and thousands of random ones.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use claudius_agent::js;
use serde::de::{
    self, Deserialize, DeserializeOwned, DeserializeSeed, Deserializer, MapAccess, SeqAccess,
    Visitor,
};
use serde_json::Value;

use crate::chain_rules::{self, Turn};
use crate::fork_lineage::{ForkedFrom, forked_of_line};
use crate::js_string;
use crate::permission_mode_record::TranscriptMode;
use crate::sdk_cost_state::cost_of_line;
use crate::session_manager::{LinkRow, TranscriptLinks, has_missing_parent_above, mode_of_line};
use crate::sessions_db::SdkCumulative;
use crate::transcript::{self as tr, Obj};

// ───────────────────────────── light parse ─────────────────────────────

/// `Visitor` methods that accept a value of another JSON type than the one
/// the field is read for (serde_json has already checked it) and answer the
/// given default. Containers are read through with [`Skip`].
macro_rules! accept_scalars {
    ($v:expr) => {
        fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok($v)
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok($v)
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok($v)
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok($v)
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok($v)
        }
    };
}
macro_rules! accept_str {
    ($v:expr) => {
        fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Ok($v)
        }
    };
}
macro_rules! accept_seq {
    ($v:expr) => {
        fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
            while a.next_element::<Skip>()?.is_some() {}
            Ok($v)
        }
    };
}
macro_rules! accept_map {
    ($v:expr) => {
        fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
            while a.next_key::<Skip>()?.is_some() {
                a.next_value::<Skip>()?;
            }
            Ok($v)
        }
    };
}
/// `Deserialize` through `deserialize_any` with the given visitor.
macro_rules! any_of {
    ($ty:ty, $visitor:expr) => {
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                d.deserialize_any($visitor)
            }
        }
    };
}

fn expect_any(f: &mut fmt::Formatter) -> fmt::Result {
    f.write_str("any JSON value")
}

/// Any JSON value, read (and so checked) as a `Value` would be, then dropped.
struct Skip;
struct SkipV;
impl<'de> Visitor<'de> for SkipV {
    type Value = Skip;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    accept_scalars!(Skip);
    accept_str!(Skip);
    accept_seq!(Skip);
    accept_map!(Skip);
}
any_of!(Skip, SkipV);

/// A field read as a string: `Some` only when it is one.
struct Str(Option<Box<str>>);
struct StrV;
impl<'de> Visitor<'de> for StrV {
    type Value = Str;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_str<E: de::Error>(self, s: &str) -> Result<Str, E> {
        Ok(Str(Some(s.into())))
    }
    accept_scalars!(Str(None));
    accept_seq!(Str(None));
    accept_map!(Str(None));
}
any_of!(Str, StrV);

/// JS truthiness of a field (`truthy`).
struct Truthy(bool);
struct TruthyV;
impl<'de> Visitor<'de> for TruthyV {
    type Value = Truthy;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_bool<E: de::Error>(self, b: bool) -> Result<Truthy, E> {
        Ok(Truthy(b))
    }
    fn visit_i64<E: de::Error>(self, n: i64) -> Result<Truthy, E> {
        Ok(Truthy(n != 0))
    }
    fn visit_u64<E: de::Error>(self, n: u64) -> Result<Truthy, E> {
        Ok(Truthy(n != 0))
    }
    fn visit_f64<E: de::Error>(self, n: f64) -> Result<Truthy, E> {
        Ok(Truthy(n != 0.0 && !n.is_nan()))
    }
    fn visit_unit<E: de::Error>(self) -> Result<Truthy, E> {
        Ok(Truthy(false))
    }
    fn visit_str<E: de::Error>(self, s: &str) -> Result<Truthy, E> {
        Ok(Truthy(!s.is_empty()))
    }
    accept_seq!(Truthy(true));
    accept_map!(Truthy(true));
}
any_of!(Truthy, TruthyV);

/// `=== true`.
struct IsTrue(bool);
struct IsTrueV;
impl<'de> Visitor<'de> for IsTrueV {
    type Value = IsTrue;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_bool<E: de::Error>(self, b: bool) -> Result<IsTrue, E> {
        Ok(IsTrue(b))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<IsTrue, E> {
        Ok(IsTrue(false))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<IsTrue, E> {
        Ok(IsTrue(false))
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<IsTrue, E> {
        Ok(IsTrue(false))
    }
    fn visit_unit<E: de::Error>(self) -> Result<IsTrue, E> {
        Ok(IsTrue(false))
    }
    accept_str!(IsTrue(false));
    accept_seq!(IsTrue(false));
    accept_map!(IsTrue(false));
}
any_of!(IsTrue, IsTrueV);

/// `TN`'s kind of a local-command text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalKind {
    Record,
    Output,
    Caveat,
}

/// What the pipeline asks of a text: its `TN` tag and whether it starts
/// with one of `AD`'s interrupt texts.
#[derive(Clone, Copy, Debug, Default)]
struct TextInfo {
    local: Option<LocalKind>,
    interrupt: bool,
    /// Empty, or `DB` (`vY`'s quiet-turn closing texts).
    quiet: bool,
}

fn text_info(text: &str) -> TextInfo {
    let local = tr::LOCAL_COMMAND_TAGS
        .iter()
        .find(|(p, _)| text.starts_with(p))
        .map(|(_, k)| match *k {
            "record" => LocalKind::Record,
            "output" => LocalKind::Output,
            _ => LocalKind::Caveat,
        });
    TextInfo {
        local,
        interrupt: tr::INTERRUPT_PREFIXES.iter().any(|p| text.starts_with(p)),
        quiet: text.is_empty() || text == tr::NO_RESPONSE_REQUESTED,
    }
}

/// A text field: `Some` when it's a string.
struct Text(Option<TextInfo>);
struct TextV;
impl<'de> Visitor<'de> for TextV {
    type Value = Text;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_str<E: de::Error>(self, s: &str) -> Result<Text, E> {
        Ok(Text(Some(text_info(s))))
    }
    accept_scalars!(Text(None));
    accept_seq!(Text(None));
    accept_map!(Text(None));
}
any_of!(Text, TextV);

/// A map key, classified by `F` without keeping it.
struct KeyOf<F>(F);
impl<'de, K, F: FnOnce(&str) -> K> DeserializeSeed<'de> for KeyOf<F> {
    type Value = K;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<K, D::Error> {
        struct V<F>(F);
        impl<'de, K, F: FnOnce(&str) -> K> Visitor<'de> for V<F> {
            type Value = K;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a key")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<K, E> {
                Ok((self.0)(s))
            }
        }
        d.deserialize_any(V(self.0))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BlockType {
    #[default]
    Other,
    Text,
    ToolUse,
    ToolResult,
}

/// One content block (`{}` for anything that isn't an object).
#[derive(Default)]
struct Block {
    ty: BlockType,
    id: Option<Box<str>>,
    tool_use_id: Option<Box<str>>,
    text: Option<TextInfo>,
    is_error: bool,
    content: Option<TextInfo>,
}

struct BlockV;
impl<'de> Visitor<'de> for BlockV {
    type Value = Block;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Block, A::Error> {
        enum K {
            Type,
            Id,
            ToolUseId,
            Text,
            IsError,
            Content,
            Other,
        }
        let mut b = Block::default();
        while let Some(k) = a.next_key_seed(KeyOf(|k: &str| match k {
            "type" => K::Type,
            "id" => K::Id,
            "tool_use_id" => K::ToolUseId,
            "text" => K::Text,
            "is_error" => K::IsError,
            "content" => K::Content,
            _ => K::Other,
        }))? {
            match k {
                K::Type => {
                    b.ty = match a.next_value::<Str>()?.0.as_deref() {
                        Some("text") => BlockType::Text,
                        Some("tool_use") => BlockType::ToolUse,
                        Some("tool_result") => BlockType::ToolResult,
                        _ => BlockType::Other,
                    }
                }
                K::Id => b.id = a.next_value::<Str>()?.0,
                K::ToolUseId => b.tool_use_id = a.next_value::<Str>()?.0,
                K::Text => b.text = a.next_value::<Text>()?.0,
                K::IsError => b.is_error = a.next_value::<IsTrue>()?.0,
                K::Content => b.content = a.next_value::<Text>()?.0,
                K::Other => {
                    a.next_value::<Skip>()?;
                }
            }
        }
        Ok(b)
    }
    accept_scalars!(Block::default());
    accept_str!(Block::default());
    accept_seq!(Block::default());
}
any_of!(Block, BlockV);

/// What the pipeline reads of `message.content` (`ku`, `cU`, `vD`, `TN`).
#[derive(Default)]
struct ContentInfo {
    /// `ku(o, "tool_use", "id")`.
    tool_use_ids: Vec<Box<str>>,
    /// `ku(o, "tool_result", "tool_use_id")`.
    tool_result_ids: Vec<Box<str>>,
    /// Some block is a `tool_result`.
    has_tool_result: bool,
    /// `TN`: the tag of the last text block, or of the string.
    local: Option<LocalKind>,
    /// `vD`'s test on the content.
    interrupt: bool,
    /// `oqe` is a quiet-turn closing text: one `text` block, empty or `DB`.
    quiet: bool,
}

struct ContentV;
impl<'de> Visitor<'de> for ContentV {
    type Value = ContentInfo;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_str<E: de::Error>(self, s: &str) -> Result<ContentInfo, E> {
        let t = text_info(s);
        Ok(ContentInfo {
            local: t.local,
            interrupt: t.interrupt,
            ..ContentInfo::default()
        })
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<ContentInfo, A::Error> {
        let mut blocks = Vec::new();
        while let Some(b) = a.next_element::<Block>()? {
            blocks.push(b);
        }
        let mut c = ContentInfo {
            has_tool_result: blocks.iter().any(|b| b.ty == BlockType::ToolResult),
            local: blocks
                .iter()
                .rev()
                .find(|b| b.ty == BlockType::Text)
                .and_then(|b| b.text)
                .and_then(|t| t.local),
            interrupt: !blocks.is_empty()
                && blocks.iter().all(|b| match b.ty {
                    BlockType::Text => b.text.is_some_and(|t| t.interrupt),
                    BlockType::ToolResult if b.is_error => b.content.is_some_and(|t| t.interrupt),
                    _ => false,
                }),
            quiet: matches!(blocks.as_slice(), [b] if b.ty == BlockType::Text && b.text.is_some_and(|t| t.quiet)),
            ..ContentInfo::default()
        };
        for b in blocks {
            match b.ty {
                BlockType::ToolUse => c.tool_use_ids.extend(b.id),
                BlockType::ToolResult => c.tool_result_ids.extend(b.tool_use_id),
                _ => {}
            }
        }
        Ok(c)
    }
    accept_scalars!(ContentInfo::default());
    accept_map!(ContentInfo::default());
}
any_of!(ContentInfo, ContentV);

/// `message`: its `id` and its content.
#[derive(Default)]
struct MessageInfo {
    id: Option<Box<str>>,
    content: ContentInfo,
}

struct MessageV;
impl<'de> Visitor<'de> for MessageV {
    type Value = MessageInfo;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<MessageInfo, A::Error> {
        enum K {
            Id,
            Content,
            Other,
        }
        let mut m = MessageInfo::default();
        while let Some(k) = a.next_key_seed(KeyOf(|k: &str| match k {
            "id" => K::Id,
            "content" => K::Content,
            _ => K::Other,
        }))? {
            match k {
                K::Id => m.id = a.next_value::<Str>()?.0,
                K::Content => m.content = a.next_value::<ContentInfo>()?,
                K::Other => {
                    a.next_value::<Skip>()?;
                }
            }
        }
        Ok(m)
    }
    accept_scalars!(MessageInfo::default());
    accept_str!(MessageInfo::default());
    accept_seq!(MessageInfo::default());
}
any_of!(MessageInfo, MessageV);

/// The `type` of an object field (`attachment.type`, `origin.kind`).
struct FieldOf<const KIND: bool>(Option<Box<str>>);
struct FieldOfV<const KIND: bool>;
impl<'de, const KIND: bool> Visitor<'de> for FieldOfV<KIND> {
    type Value = FieldOf<KIND>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
        let name = if KIND { "kind" } else { "type" };
        let mut out = None;
        while let Some(hit) = a.next_key_seed(KeyOf(|k: &str| k == name))? {
            if hit {
                out = a.next_value::<Str>()?.0;
            } else {
                a.next_value::<Skip>()?;
            }
        }
        Ok(FieldOf(out))
    }
    accept_scalars!(FieldOf(None));
    accept_str!(FieldOf(None));
    accept_seq!(FieldOf(None));
}
impl<'de, const KIND: bool> Deserialize<'de> for FieldOf<KIND> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(FieldOfV::<KIND>)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AttachmentKind {
    #[default]
    Other,
    QueuedCommand,
    ForkBriefing,
}

/// One line's fields, as far as the pipeline reads them.
#[derive(Default)]
struct LineInfo {
    ty: Option<Box<str>>,
    uuid: Option<Box<str>>,
    parent: Option<Value>,
    is_sidechain: Option<Value>,
    agent_id: Option<Value>,
    team_name: bool,
    is_meta: bool,
    is_compact_summary: bool,
    /// `isCompactSummary === true`.
    compact_summary_true: bool,
    /// It has a `permissionMode`, a `forkedFrom`: for [`Facts`].
    mode: bool,
    forked: bool,
    compact_boundary: bool,
    /// [`chain_rules::TAGGING_SUBTYPES`].
    tagging_subtype: bool,
    /// `rowSource: "harness"`.
    harness: bool,
    /// `madeBy: "model"`.
    made_by_model: bool,
    /// It has a `wakeupText`.
    wakeup: bool,
    /// `subtype: "voice_call_talk"` (0.3.327 `ep`).
    voice_call: bool,
    compact_meta: Option<Value>,
    attachment: AttachmentKind,
    message: MessageInfo,
    source_tool_assistant: Option<Box<str>>,
    timestamp: Option<Box<str>>,
    prompt_source: bool,
    origin_keeps_meta: bool,
    /// `closesQuietTurn === true` (`vY`).
    closes_quiet_turn: bool,
}

/// A line: an object's fields, or `None` for any other JSON value.
struct Line(Option<LineInfo>);
struct LineV;
impl<'de> Visitor<'de> for LineV {
    type Value = Line;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        expect_any(f)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Line, A::Error> {
        enum K {
            Type,
            Uuid,
            Parent,
            Sidechain,
            AgentId,
            TeamName,
            IsMeta,
            IsCompactSummary,
            Subtype,
            CompactMetadata,
            Attachment,
            Message,
            SourceToolAssistant,
            Timestamp,
            PromptSource,
            Origin,
            ClosesQuietTurn,
            RowSource,
            MadeBy,
            WakeupText,
            PermissionMode,
            ForkedFrom,
            Other,
        }
        let mut l = LineInfo::default();
        while let Some(k) = a.next_key_seed(KeyOf(|k: &str| match k {
            "type" => K::Type,
            "uuid" => K::Uuid,
            "parentUuid" => K::Parent,
            "isSidechain" => K::Sidechain,
            "agentId" => K::AgentId,
            "teamName" => K::TeamName,
            "isMeta" => K::IsMeta,
            "isCompactSummary" => K::IsCompactSummary,
            "subtype" => K::Subtype,
            "compactMetadata" => K::CompactMetadata,
            "attachment" => K::Attachment,
            "message" => K::Message,
            "sourceToolAssistantUUID" => K::SourceToolAssistant,
            "timestamp" => K::Timestamp,
            "promptSource" => K::PromptSource,
            "origin" => K::Origin,
            "closesQuietTurn" => K::ClosesQuietTurn,
            "rowSource" => K::RowSource,
            "madeBy" => K::MadeBy,
            "wakeupText" => K::WakeupText,
            "permissionMode" => K::PermissionMode,
            "forkedFrom" => K::ForkedFrom,
            _ => K::Other,
        }))? {
            match k {
                K::Type => l.ty = a.next_value::<Str>()?.0,
                K::Uuid => l.uuid = a.next_value::<Str>()?.0,
                K::Parent => l.parent = Some(a.next_value()?),
                K::Sidechain => l.is_sidechain = Some(a.next_value()?),
                K::AgentId => l.agent_id = Some(a.next_value()?),
                K::TeamName => l.team_name = a.next_value::<Truthy>()?.0,
                K::IsMeta => l.is_meta = a.next_value::<Truthy>()?.0,
                K::IsCompactSummary => {
                    let v: Value = a.next_value()?;
                    l.is_compact_summary = js::truthy(&v);
                    l.compact_summary_true = v == Value::Bool(true);
                }
                K::PermissionMode => {
                    a.next_value::<Skip>()?;
                    l.mode = true;
                }
                K::ForkedFrom => {
                    a.next_value::<Skip>()?;
                    l.forked = true;
                }
                K::Subtype => {
                    let subtype = a.next_value::<Str>()?.0;
                    l.compact_boundary = subtype.as_deref() == Some("compact_boundary");
                    l.voice_call = subtype.as_deref() == Some("voice_call_talk");
                    l.tagging_subtype = subtype
                        .as_deref()
                        .is_some_and(|t| chain_rules::TAGGING_SUBTYPES.contains(&t));
                }
                K::CompactMetadata => l.compact_meta = Some(a.next_value()?),
                K::Attachment => {
                    l.attachment = match a.next_value::<FieldOf<false>>()?.0.as_deref() {
                        Some("queued_command") => AttachmentKind::QueuedCommand,
                        Some("fork_briefing") => AttachmentKind::ForkBriefing,
                        _ => AttachmentKind::Other,
                    }
                }
                K::Message => l.message = a.next_value()?,
                K::SourceToolAssistant => l.source_tool_assistant = a.next_value::<Str>()?.0,
                K::Timestamp => l.timestamp = a.next_value::<Str>()?.0,
                K::PromptSource => {
                    a.next_value::<Skip>()?;
                    l.prompt_source = true;
                }
                K::Origin => {
                    l.origin_keeps_meta = a
                        .next_value::<FieldOf<true>>()?
                        .0
                        .as_deref()
                        .is_some_and(|k| tr::META_ORIGIN_KINDS.contains(&k))
                }
                K::ClosesQuietTurn => l.closes_quiet_turn = a.next_value::<IsTrue>()?.0,
                K::RowSource => l.harness = a.next_value::<Str>()?.0.as_deref() == Some("harness"),
                K::MadeBy => l.made_by_model = a.next_value::<Str>()?.0.as_deref() == Some("model"),
                K::WakeupText => {
                    a.next_value::<Skip>()?;
                    l.wakeup = true;
                }
                K::Other => {
                    a.next_value::<Skip>()?;
                }
            }
        }
        Ok(Line(Some(l)))
    }
    accept_scalars!(Line(None));
    accept_str!(Line(None));
    accept_seq!(Line(None));
}
any_of!(Line, LineV);

// ───────────────────────────── records ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    User,
    Assistant,
    Progress,
    System,
    Attachment,
}

/// One entry (`xve` keeps user / assistant / progress / system / attachment
/// lines with a string `uuid`).
struct Rec {
    /// The trimmed line's bytes in the source.
    start: usize,
    len: usize,
    ty: Ty,
    uuid: Box<str>,
    parent: Option<Small>,
    is_sidechain: Option<Small>,
    agent_id: Option<Small>,
    sidechain: bool,
    team_name: bool,
    is_meta: bool,
    is_compact_summary: bool,
    compact_boundary: bool,
    compact_meta: Option<Box<Value>>,
    /// [`chain_rules::tags_along`].
    tags_along: bool,
    made_by_model: bool,
    wakeup: bool,
    attachment: AttachmentKind,
    msg_id: Option<Box<str>>,
    content: ContentInfo,
    source_tool_assistant: Option<Box<str>>,
    timestamp: Option<Box<str>>,
    /// `Date.parse(timestamp)`, for a finite one.
    at: Option<i64>,
    prompt_source: bool,
    origin_keeps_meta: bool,
    /// `vY` (0.3.352): an assistant entry that only closes a quiet turn,
    /// which `getSessionMessages` drops.
    quiet_close: bool,
    /// The whole entry, for a `queued_command` attachment (`AN`, `Dve`) and
    /// a `voice_call_talk` system entry `ep` left as it is (`zz`).
    full: Option<Box<Obj>>,
}

/// A JSON value as the chain steps compare it (`===` on what `JSON.parse`
/// made, which is `Value`'s `==`), small for the scalars it nearly always
/// is. A string, `null` or a boolean is never `Other`, so the variants
/// compare as the values do.
#[derive(Clone, Debug, PartialEq)]
enum Small {
    Null,
    Bool(bool),
    Str(Box<str>),
    Other(Box<Value>),
}

impl From<Value> for Small {
    fn from(v: Value) -> Small {
        match v {
            Value::Null => Small::Null,
            Value::Bool(b) => Small::Bool(b),
            Value::String(s) => Small::Str(s.into_boxed_str()),
            v => Small::Other(Box::new(v)),
        }
    }
}

fn parent_str(p: Option<&Small>) -> Option<&str> {
    match p {
        Some(Small::Str(s)) if !s.is_empty() => Some(s),
        _ => None,
    }
}

impl Rec {
    fn is_turn(&self) -> bool {
        matches!(self.ty, Ty::User | Ty::Assistant)
    }
    /// `Tm`.
    fn msg_id(&self) -> Option<&str> {
        (self.ty == Ty::Assistant)
            .then_some(self.msg_id.as_deref())
            .flatten()
    }
    fn ts(&self) -> &str {
        self.timestamp.as_deref().unwrap_or("")
    }
    /// `isSidechain ?? false`, for `Ove`'s same-thread test.
    fn side(&self) -> &Small {
        const FALSE: &Small = &Small::Bool(false);
        match &self.is_sidechain {
            None | Some(Small::Null) => FALSE,
            Some(v) => v,
        }
    }
    fn is_main(&self) -> bool {
        !self.sidechain
            && !self.team_name
            && self.ty != Ty::Progress
            && !(self.ty == Ty::Attachment && self.attachment == AttachmentKind::ForkBriefing)
    }
    /// `WG`: a compaction that kept no messages.
    fn is_restart(&self) -> bool {
        self.ty == Ty::System
            && self.compact_boundary
            && chain_rules::keeps_nothing(self.compact_meta.as_deref())
    }
    /// How the entry moves `od`'s ranking on.
    fn turn(&self) -> Option<Turn<'_>> {
        if self.sidechain || self.team_name {
            return None;
        }
        match self.ty {
            Ty::User if !self.is_meta || self.wakeup => Some(Turn::Prompt),
            Ty::Assistant if self.made_by_model => Some(Turn::Model(self.msg_id())),
            _ => None,
        }
    }
    fn is_queued(&self) -> bool {
        self.ty == Ty::Attachment && self.attachment == AttachmentKind::QueuedCommand
    }
    /// `cU`, with the entry's parent as the step sees it.
    fn is_tool_result_user(&self, parent: Option<&Small>) -> bool {
        self.ty == Ty::User && parent_str(parent).is_some() && self.content.has_tool_result
    }
    /// `vD`.
    fn is_interrupt_user(&self) -> bool {
        self.ty == Ty::User && self.content.interrupt
    }
}

/// The index of the first `\n` in `s` (libc's vectorized `memchr`).
fn newline(s: &[u8]) -> Option<usize> {
    #[cfg(unix)]
    {
        // SAFETY: `memchr` reads at most `s.len()` bytes from `s`, and a hit
        // points into it.
        let p = unsafe { libc::memchr(s.as_ptr().cast(), i32::from(b'\n'), s.len()) };
        (!p.is_null()).then(|| p as usize - s.as_ptr() as usize)
    }
    #[cfg(not(unix))]
    {
        s.iter().position(|&b| b == b'\n')
    }
}

/// The lines of `src`: the byte range of each, split at `\n` and trimmed of
/// leading bytes up to 0x20 (`xve`), blank ones left out.
fn lines(src: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        while at <= src.len() {
            let end = newline(&src[at..]).map_or(src.len(), |i| at + i);
            let mut start = at;
            at = end + 1;
            while start < end && src[start] <= b' ' {
                start += 1;
            }
            if start < end {
                return Some((start, end));
            }
        }
        None
    })
}

/// A line's text, as the SDK decodes it (`toString("utf-8")`: U+FFFD for
/// invalid bytes; a line break is ASCII, so a line decodes the same alone).
pub(crate) fn decode(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}

/// A line as `T`, a light record read straight from the text; a line only
/// V8 reads goes through [`js::read`] first, so `T`'s visitor fills the same
/// fields from the `Value`. `None` where `JSON.parse` throws.
pub(crate) fn read_light<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_str(text).ok().or_else(|| {
        let read = js::read(text).ok()?;
        T::deserialize(&read.value).ok()
    })
}

/// What one line adds: an entry, or an object only `aU` reads (rare, so
/// not boxed).
#[allow(clippy::large_enum_variant)]
enum Event {
    Entry(Rec),
    Observe(Obj),
}

/// What the start of a chat reads of a transcript besides its messages, each
/// as its own pass over the lines would answer it.
#[derive(Default)]
pub(crate) struct Facts {
    /// `lastRecordedPermissionModeAt`.
    pub mode: Option<TranscriptMode>,
    /// `lastRecordedCostState`.
    pub cost: Option<SdkCumulative>,
    /// `readForkedFromByUuid`.
    pub forked: Arc<HashMap<String, ForkedFrom>>,
    /// `transcriptHasMissingParent` for the first message.
    pub cut_above: bool,
}

/// How to collect [`Facts`].
#[derive(Clone, Copy)]
struct Want<'a> {
    /// The session whose cost checkpoint counts.
    id: &'a str,
    /// The longest line V8 can hold, in UTF-16 units. Those passes throw on
    /// a longer one, and then answer nothing.
    max_units: usize,
}

/// The facts of some lines, in file order.
#[derive(Default)]
struct LineFacts {
    mode: Option<TranscriptMode>,
    cost: Option<SdkCumulative>,
    forked: Vec<(String, ForkedFrom)>,
    links: Vec<(String, LinkRow)>,
    too_long: bool,
}

impl LineFacts {
    /// The line at `src[start..end]`, read as `l`. Those passes look for a
    /// key's plain text before they parse, and don't trim as `xve` does: a
    /// line that starts with another control character isn't JSON to them.
    fn note(&mut self, src: &[u8], start: usize, text: &str, l: &LineInfo, id: &str) {
        let before = src[..start].iter().rev().take_while(|&&b| b != b'\n');
        if before
            .into_iter()
            .any(|b| !matches!(b, b' ' | b'\t' | b'\r'))
        {
            return;
        }
        if l.mode {
            self.mode = mode_of_line(text).or(self.mode.take());
        }
        if l.ty.as_deref() == Some("cost-state") {
            self.cost = cost_of_line(text, id).or(self.cost.take());
        }
        if l.forked {
            self.forked.extend(forked_of_line(text));
        }
        if let Some(uuid) = l.uuid.as_deref().filter(|u| !u.is_empty())
            && text.contains("\"uuid\"")
        {
            let row = LinkRow {
                parent: match &l.parent {
                    Some(Value::String(p)) if !p.is_empty() => Some(p.clone()),
                    _ => None,
                },
                row_type: l.ty.as_deref().unwrap_or("").to_owned(),
                sidechain: l.is_sidechain == Some(Value::Bool(true)),
                compact_summary: l.compact_summary_true,
                pos: start,
            };
            self.links.push((uuid.to_owned(), row));
        }
    }

    /// `next` is of the lines after these.
    fn then(&mut self, next: LineFacts) {
        self.mode = next.mode.or(self.mode.take());
        self.cost = next.cost.or(self.cost.take());
        self.forked.extend(next.forked);
        self.links.extend(next.links);
        self.too_long |= next.too_long;
    }

    /// The facts of a whole file whose first message is `first`.
    fn finish(self, first: Option<&str>) -> Facts {
        if self.too_long {
            return Facts::default();
        }
        Facts {
            mode: self.mode,
            cost: self.cost,
            forked: Arc::new(self.forked.into_iter().collect()),
            cut_above: first.is_some_and(|first| {
                has_missing_parent_above(&TranscriptLinks::of(self.links), first)
            }),
        }
    }
}

/// The lines of `src[from..to]` (whole lines) as [`Event`]s, in order, and
/// their facts when wanted.
fn parse_lines(
    src: &[u8],
    from: usize,
    to: usize,
    want: Option<Want<'_>>,
) -> (Vec<Event>, LineFacts) {
    let mut out = Vec::new();
    let mut facts = LineFacts::default();
    for (start, end) in lines(&src[from..to]) {
        let (start, end) = (from + start, from + end);
        let text = decode(&src[start..end]);
        if let Some(want) = want {
            facts.too_long |=
                end - start > want.max_units && js_string::len16(&text) > want.max_units;
        }
        let Some(Line(Some(mut l))) = read_light::<Line>(&text) else {
            continue;
        };
        if let Some(want) = want {
            facts.note(src, start, &text, &l, want.id);
        }
        // `ep`: a voice-call talk line is read whole and rewritten, and its
        // fields are those of the entry it stands for.
        let mut whole = None;
        if l.voice_call && l.ty.as_deref() == Some("system") {
            let Some(Value::Object(o)) = tr::read_line(&text) else {
                continue;
            };
            let o = tr::voice_call(o);
            if let Ok(Line(Some(rewritten))) = Line::deserialize(&Value::Object(o.clone())) {
                l = rewritten;
            }
            whole = Some(Box::new(o));
        }
        let ty = match l.ty.as_deref() {
            Some("user") => Ty::User,
            Some("assistant") => Ty::Assistant,
            Some("progress") => Ty::Progress,
            Some("system") => Ty::System,
            Some("attachment") => Ty::Attachment,
            Some("queue-operation") => {
                // `aU` reads a few fields of these; parse them whole.
                if let Some(Value::Object(o)) = tr::read_line(&text) {
                    out.push(Event::Observe(o));
                }
                continue;
            }
            _ => continue,
        };
        let Some(uuid) = l.uuid else { continue };
        let full = match whole {
            // A voice-call line kept whole: as a queued command, or as the
            // system entry whose `fold.command` is one (`zz`).
            Some(o) => (ty != Ty::User).then_some(o),
            None if ty == Ty::Attachment && l.attachment == AttachmentKind::QueuedCommand => {
                match tr::read_line(&text) {
                    Some(Value::Object(o)) => Some(Box::new(o)),
                    _ => continue,
                }
            }
            None => None,
        };
        let quiet_close = ty == Ty::Assistant && l.closes_quiet_turn && l.message.content.quiet;
        out.push(Event::Entry(Rec {
            start,
            len: end - start,
            ty,
            uuid,
            sidechain: l.is_sidechain.as_ref().is_some_and(js::truthy),
            parent: l.parent.map(Small::from),
            is_sidechain: l.is_sidechain.map(Small::from),
            agent_id: l.agent_id.map(Small::from),
            team_name: l.team_name,
            is_meta: l.is_meta,
            is_compact_summary: l.is_compact_summary,
            compact_boundary: l.compact_boundary,
            compact_meta: l.compact_meta.map(Box::new),
            tags_along: chain_rules::tags_along(
                ty == Ty::Attachment,
                l.tagging_subtype,
                l.harness,
                l.prompt_source,
            ),
            made_by_model: l.made_by_model,
            wakeup: l.wakeup,
            attachment: l.attachment,
            msg_id: l.message.id,
            content: l.message.content,
            source_tool_assistant: l.source_tool_assistant,
            at: l.timestamp.as_deref().and_then(crate::js_date::date_parse),
            timestamp: l.timestamp,
            prompt_source: l.prompt_source,
            origin_keeps_meta: l.origin_keeps_meta,
            quiet_close,
            full,
        }));
    }
    (out, facts)
}

/// Below this many bytes a transcript is read on one thread.
const PARALLEL_BYTES: usize = 4 << 20;

/// The threads a big transcript's lines are spread over.
pub(crate) fn workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
}

/// `src` cut into `n` runs of whole lines.
fn chunks(src: &[u8], n: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(n);
    let mut from = 0;
    for k in 1..=n {
        let mut to = src.len() * k / n;
        if k < n {
            to = newline(&src[to.max(from)..]).map_or(src.len(), |i| to.max(from) + i + 1);
        }
        let to = to.max(from).min(src.len());
        out.push((from, to));
        from = to;
    }
    out
}

/// `xve`: a transcript's entries and what `aU` saw of its queued commands.
/// Lines are added in file order, all at once or as the file grows.
#[derive(Default)]
pub(crate) struct Parsed {
    recs: Vec<Rec>,
    delivery: tr::Delivery,
    /// About what the entries and `delivery` hold besides `recs` itself.
    held: usize,
}

impl Parsed {
    /// Add the lines of `src`, which starts at `base` in the file. A big
    /// one's are read on several threads; `aU` then sees the objects it
    /// reads in file order. Returns their facts, and whether they changed
    /// anything here.
    fn add(&mut self, src: &[u8], base: usize, want: Option<Want<'_>>) -> (LineFacts, bool) {
        let n = if src.len() >= PARALLEL_BYTES {
            workers()
        } else {
            1
        };
        let parts: Vec<(Vec<Event>, LineFacts)> = if n <= 1 {
            vec![parse_lines(src, 0, src.len(), want)]
        } else {
            std::thread::scope(|s| {
                let handles: Vec<_> = chunks(src, n)
                    .into_iter()
                    .map(|(from, to)| s.spawn(move || parse_lines(src, from, to, want)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                    .collect()
            })
        };
        let events: usize = parts.iter().map(|(events, _)| events.len()).sum();
        if self.recs.capacity() - self.recs.len() < events {
            // An eighth of room, where `push` would double it.
            self.recs.reserve_exact(events.max(self.recs.len() / 8));
        }
        let mut facts = LineFacts::default();
        for (events, mut more) in parts {
            more.links.iter_mut().for_each(|(_, row)| row.pos += base);
            facts.then(more);
            for event in events {
                match event {
                    Event::Entry(mut r) => {
                        // Its strings, and the entry it keeps whole or in
                        // part, once more in `delivery`.
                        self.held += 200;
                        if r.full.is_some() || r.compact_meta.is_some() {
                            self.held += r.len * 4;
                        }
                        if let Some(o) = r.full.as_deref() {
                            self.delivery.observe(o);
                        }
                        r.start += base;
                        self.recs.push(r);
                    }
                    Event::Observe(o) => {
                        self.held += 200;
                        self.delivery.observe(&o);
                    }
                }
            }
        }
        (facts, events > 0)
    }

    /// Add whole lines appended at `base`. `false`: the plan stays as it is.
    pub fn grow(&mut self, src: &[u8], base: usize) -> bool {
        self.add(src, base, None).1
    }

    pub fn plan(&self) -> Plan {
        resolve(&self.recs, &self.delivery.finish())
    }

    /// The plan with `tail`, a last line without its line break, which isn't
    /// kept: it may be half written.
    pub fn plan_with(&mut self, tail: &[u8], base: usize) -> Plan {
        self.with_tail(tail, base, None).0
    }

    fn with_tail(&mut self, tail: &[u8], base: usize, want: Option<Want<'_>>) -> (Plan, LineFacts) {
        if tail.is_empty() {
            return (self.plan(), LineFacts::default());
        }
        let (recs, delivery, held) = (self.recs.len(), self.delivery.clone(), self.held);
        let (facts, _) = self.add(tail, base, want);
        let plan = self.plan();
        self.recs.truncate(recs);
        (self.delivery, self.held) = (delivery, held);
        (plan, facts)
    }

    /// About the heap bytes held.
    pub fn heap_bytes(&self) -> usize {
        self.recs.capacity() * std::mem::size_of::<Rec>() + self.held
    }
}

// ───────────────────────────── chain ─────────────────────────────

/// `Pu`'s map entry: the last record with this uuid, at the place of the
/// first, and its parent after `Gc` and the compact relinks.
struct Slot<'a> {
    uuid: &'a str,
    rec: usize,
    parent: Option<Small>,
    /// One of those replaced the entry (even with the same parent).
    moved: bool,
}

impl Slot<'_> {
    fn hang_off(&mut self, parent: Option<Small>) {
        self.parent = parent;
        self.moved = true;
    }
}

/// `Pu`'s uuid → entry map (JS `Map` semantics).
struct Entries<'a> {
    slots: Vec<Slot<'a>>,
    by_uuid: HashMap<&'a str, usize>,
}

impl Entries<'_> {
    fn parent(&self, i: usize) -> Option<&str> {
        parent_str(self.slots[i].parent.as_ref())
    }
    fn get(&self, uuid: &str) -> Option<usize> {
        self.by_uuid.get(uuid).copied()
    }
}

/// `Pu` + `Ove` (0.3.358 `od` + `xI`): the main chain (as slots), and its
/// leaf.
fn resolve_chain<'a>(recs: &'a [Rec]) -> (Entries<'a>, Vec<usize>, Option<usize>) {
    let mut n = Entries {
        slots: Vec::new(),
        by_uuid: HashMap::new(),
    };
    for (i, r) in recs.iter().enumerate() {
        match n.by_uuid.get(&*r.uuid) {
            Some(&s) => {
                n.slots[s].rec = i;
                n.slots[s].parent = r.parent.clone();
            }
            None => {
                n.by_uuid.insert(&r.uuid, n.slots.len());
                n.slots.push(Slot {
                    uuid: &r.uuid,
                    rec: i,
                    parent: r.parent.clone(),
                    moved: false,
                });
            }
        }
    }
    let rec = |n: &Entries, s: usize| &recs[n.slots[s].rec];

    // `Gc`.
    let overtaken = chain_rules::overtaken(n.slots.iter().map(|slot| {
        let r = &recs[slot.rec];
        chain_rules::Link {
            restart: r.is_restart(),
            parent: parent_str(slot.parent.as_ref()),
            source: r.source_tool_assistant.as_deref(),
            timestamp: r.ts(),
        }
    }));
    for s in overtaken {
        let before = Small::Str(n.slots[s - 1].uuid.into());
        n.slots[s].hang_off(Some(before));
    }

    // Compact-boundary relinks.
    let boundaries: Vec<usize> = (0..n.slots.len())
        .map(|s| n.slots[s].rec)
        .filter(|&r| recs[r].ty == Ty::System && recs[r].compact_boundary)
        .collect();
    for b in boundaries {
        let meta = recs[b].compact_meta.as_deref();
        if let Some(pm) = meta
            .and_then(|m| m.get("preservedMessages"))
            .filter(|v| v.is_object())
        {
            // A uuid that isn't a string skips the boundary.
            let uuids: Vec<&str> = pm
                .get("uuids")
                .and_then(Value::as_array)
                .and_then(|a| a.iter().map(Value::as_str).collect::<Option<_>>())
                .unwrap_or_default();
            if uuids.is_empty() || uuids.iter().any(|u| n.get(u).is_none()) {
                continue;
            }
            // A missing `anchorUuid` (`undefined`) matches only a record
            // without a `parentUuid` (`None`), never a `null` one.
            let anchor = pm.get("anchorUuid").cloned().map(Small::from);
            let mut prev = anchor.clone();
            for u in &uuids {
                let s = n.get(u).unwrap();
                n.slots[s].hang_off(prev);
                prev = Some(Small::Str((*u).into()));
            }
            let (first, last) = (uuids[0], *uuids.last().unwrap());
            for slot in &mut n.slots {
                if slot.parent == anchor && slot.uuid != first {
                    slot.hang_off(Some(Small::Str(last.into())));
                }
            }
        } else if let Some(seg) = meta
            .and_then(|m| m.get("preservedSegment"))
            .filter(|v| v.is_object())
        {
            let head = seg.get("headUuid").and_then(Value::as_str);
            let anchor = seg.get("anchorUuid").cloned().map(Small::from);
            let tail = seg.get("tailUuid").cloned().map(Small::from);
            if let Some(s) = head.and_then(|h| n.get(h)) {
                n.slots[s].hang_off(anchor.clone());
            }
            for slot in &mut n.slots {
                if slot.parent == anchor && Some(slot.uuid) != head {
                    slot.hang_off(tail.clone());
                }
            }
        }
    }

    let ranks = chain_rules::ranks(
        n.slots.len(),
        recs.iter().enumerate().map(|(i, r)| {
            let slot = n.by_uuid[&*r.uuid];
            chain_rules::Row {
                slot,
                parent: match &r.parent {
                    Some(Small::Str(p)) => n.get(p),
                    _ => None,
                },
                untouched: n.slots[slot].rec == i && !n.slots[slot].moved,
                tool_result: r.is_tool_result_user(r.parent.as_ref()),
                tags_along: r.tags_along,
                turn: r.turn(),
                timestamp: r.ts(),
            }
        }),
        |s| recs[n.slots[s].rec].ts(),
    );
    let all_parents: HashSet<&str> = (0..n.slots.len()).filter_map(|s| n.parent(s)).collect();
    let roots: Vec<usize> = (0..n.slots.len())
        .filter(|&s| !all_parents.contains(n.slots[s].uuid))
        .collect();
    let main_parents: HashSet<&str> = (0..n.slots.len())
        .filter(|&s| rec(&n, s).is_main())
        .filter_map(|s| n.parent(s))
        .collect();
    let mut terminals: Vec<usize> = (0..n.slots.len())
        .filter(|&s| rec(&n, s).is_main() && !main_parents.contains(n.slots[s].uuid))
        .collect();
    terminals.sort_by_key(|&s| std::cmp::Reverse(ranks[s]));

    let mut dead: HashSet<&str> = HashSet::new();
    let mut found: Option<usize> = None;
    for t in terminals {
        let mut walked = Vec::new();
        let mut local = HashSet::new();
        let mut cur = Some(t);
        while let Some(c) = cur {
            let id = n.slots[c].uuid;
            if dead.contains(id) || local.contains(id) {
                break;
            }
            if rec(&n, c).is_turn() {
                found = Some(c);
                break;
            }
            local.insert(id);
            walked.push(id);
            cur = n.parent(c).and_then(|p| n.get(p));
        }
        if found.is_some() {
            break;
        }
        dead.extend(walked);
    }
    let leaf = match found {
        Some(l) => l,
        None => {
            let mut cands: Vec<usize> = Vec::new();
            for &r in &roots {
                let mut cur = Some(r);
                let mut seen = HashSet::new();
                while let Some(c) = cur {
                    if !seen.insert(n.slots[c].uuid) {
                        break;
                    }
                    if rec(&n, c).is_turn() {
                        cands.push(c);
                        break;
                    }
                    cur = n.parent(c).and_then(|p| n.get(p));
                }
            }
            if cands.is_empty() {
                return (n, Vec::new(), None);
            }
            let clean: Vec<usize> = cands
                .iter()
                .copied()
                .filter(|&s| {
                    let e = rec(&n, s);
                    !e.sidechain && !e.team_name && !e.is_meta
                })
                .collect();
            let pool = if clean.is_empty() { cands } else { clean };
            let mut best = pool[0];
            for &e in &pool[1..] {
                if ranks[e] > ranks[best] {
                    best = e;
                }
            }
            best
        }
    };

    let mut chain = Vec::new();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut cur = Some(leaf);
    while let Some(c) = cur {
        if !visited.insert(n.slots[c].uuid) {
            break;
        }
        cur = n.parent(c).and_then(|p| n.get(p));
        chain.push(c);
    }
    chain.reverse();
    let chain = splice_parallel(recs, &n, chain, &mut visited);
    (n, chain, Some(leaf))
}

/// `Ove` — re-insert the parallel tool_use siblings and tool results the
/// single-parent walk skipped, right after their chain assistant. Message and
/// tool ids count within one compaction (`GG`).
fn splice_parallel<'a>(
    recs: &'a [Rec],
    e: &Entries<'a>,
    t: Vec<usize>,
    visited: &mut HashSet<&'a str>,
) -> Vec<usize> {
    let rec = |s: usize| &recs[e.slots[s].rec];
    let uuid = |s: usize| e.slots[s].uuid;
    let r: Vec<usize> = t
        .iter()
        .copied()
        .filter(|&x| rec(x).ty == Ty::Assistant)
        .collect();
    if r.is_empty() {
        return t;
    }
    let scopes = chain_rules::scopes(e.slots.iter().map(|s| recs[s.rec].is_restart()));
    let msg_key = |x: usize| {
        rec(x)
            .msg_id()
            .filter(|c| !c.is_empty())
            .map(|c| (scopes[x], c))
    };
    type Key<'a> = (u32, &'a str);
    let mut o: HashMap<Key, &str> = HashMap::new();
    for &x in &r {
        if let Some(c) = msg_key(x) {
            o.insert(c, uuid(x));
        }
    }
    let mut by_msg: HashMap<Key, Vec<usize>> = HashMap::new();
    let mut tool_owner: HashMap<Key, Option<usize>> = HashMap::new();
    let mut results: Vec<usize> = Vec::new();
    for (x, slot) in e.slots.iter().enumerate() {
        let rx = rec(x);
        if let Some(c) = msg_key(x) {
            by_msg.entry(c).or_default().push(x);
            for id in &rx.content.tool_use_ids {
                let id = (scopes[x], &**id);
                let next = match tool_owner.get(&id) {
                    None => Some(x),
                    Some(Some(prev)) if msg_key(*prev) == Some(c) => Some(x),
                    Some(_) => None,
                };
                tool_owner.insert(id, next);
            }
        } else if rx.is_tool_result_user(slot.parent.as_ref()) {
            results.push(x);
        }
    }
    let same_thread = |a: usize, b: usize| {
        let (a, b) = (rec(a), rec(b));
        a.side() == b.side() && a.agent_id == b.agent_id
    };
    let mut edges: Vec<(&str, usize)> = Vec::new();
    for &x in &results {
        let p = e.parent(x);
        edges.push((p.unwrap_or_default(), x));
        if let Some(src) = rec(x)
            .source_tool_assistant
            .as_deref()
            .filter(|v| Some(*v) != p)
            && let Some(c) = e.get(src)
            && same_thread(x, c)
        {
            edges.push((uuid(c), x));
        }
        for id in &rec(x).content.tool_result_ids {
            if let Some(Some(owner)) = tool_owner.get(&(scopes[x], &**id))
                && same_thread(x, *owner)
            {
                edges.push((uuid(*owner), x));
            }
        }
    }
    let mut child_lists: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut seen_edges: HashSet<(&str, &str)> = HashSet::new();
    for (p, c) in edges {
        if seen_edges.insert((p, uuid(c))) {
            child_lists.entry(p).or_default().push(c);
        }
    }

    let mut answered: HashSet<&str> = HashSet::new();
    for &x in &t {
        answered.extend(rec(x).content.tool_result_ids.iter().map(|s| &**s));
    }
    let mut done: HashSet<Key> = HashSet::new();
    let mut inserts: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut total = 0usize;
    for &x in &r {
        let Some(c) = msg_key(x) else { continue };
        if !done.insert(c) {
            continue;
        }
        let group: Vec<usize> = by_msg.get(&c).cloned().unwrap_or_else(|| vec![x]);
        let group_ids: HashSet<&str> = group.iter().map(|&g| uuid(g)).collect();
        let mut siblings: Vec<usize> = group
            .iter()
            .copied()
            .filter(|&d| !visited.contains(uuid(d)))
            .collect();
        let (mut direct, mut indirect): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
        let mut de: HashSet<&str> = HashSet::new();
        for &d in &group {
            for &k in child_lists.get(uuid(d)).map(Vec::as_slice).unwrap_or(&[]) {
                if visited.contains(uuid(k)) || !de.insert(uuid(k)) {
                    continue;
                }
                if e.parent(k).is_some_and(|p| group_ids.contains(p)) {
                    direct.push(k);
                } else {
                    indirect.push(k);
                }
            }
        }
        if !indirect.is_empty() {
            let mut covered = answered.clone();
            for &k in &direct {
                covered.extend(rec(k).content.tool_result_ids.iter().map(|s| &**s));
            }
            // `file_pos`: a slot's index is its place in the map.
            indirect.sort();
            for k in indirect {
                let ids = &rec(k).content.tool_result_ids;
                let wanted = ids.iter().any(|id| {
                    !covered.contains(&**id)
                        && matches!(tool_owner.get(&(scopes[k], &**id)), Some(Some(owner)) if group_ids.contains(uuid(*owner)))
                });
                if !wanted {
                    continue;
                }
                covered.extend(ids.iter().map(|s| &**s));
                direct.push(k);
            }
        }
        if siblings.is_empty() && direct.is_empty() {
            continue;
        }
        siblings.sort_by(|&a, &b| rec(a).ts().cmp(rec(b).ts()));
        direct.sort_by(|&a, &b| rec(a).ts().cmp(rec(b).ts()));
        let out: Vec<usize> = siblings.into_iter().chain(direct).collect();
        for &d in &out {
            visited.insert(uuid(d));
        }
        total += out.len();
        inserts.insert(o[&c], out);
    }
    if total == 0 {
        return t;
    }
    let mut b = Vec::with_capacity(t.len() + total);
    for x in t {
        let extra = inserts.remove(uuid(x));
        b.push(x);
        if let Some(extra) = extra {
            b.extend(extra);
        }
    }
    b
}

// ───────────────────────────── trailing queued ─────────────────────────────

/// `Mve` (0.3.327 `eNe`) — queued commands hanging off the leaf, as record
/// indices. A non-message record is a child of its raw parent and of its
/// parent after the compact relinks (`n`).
fn trailing_queued<'a>(
    recs: &'a [Rec],
    n: &'a Entries<'a>,
    chain: &[&'a str],
    leaf: Option<&'a str>,
) -> Vec<usize> {
    let Some(leaf) = leaf else { return vec![] };
    let mut kids: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, d) in recs.iter().enumerate() {
        if d.is_turn() {
            continue;
        }
        let raw = parent_str(d.parent.as_ref());
        let moved = n.get(&d.uuid).and_then(|s| n.parent(s));
        for p in [raw, moved.filter(|m| Some(*m) != raw)]
            .into_iter()
            .flatten()
        {
            kids.entry(p).or_default().push(i);
        }
    }
    let mut s_: HashSet<&str> = chain.iter().copied().collect();
    let by_id: HashMap<&str, usize> = recs
        .iter()
        .enumerate()
        .map(|(i, d)| (&*d.uuid, i))
        .collect();
    let mut ancestors: HashSet<&str> = HashSet::new();
    for d in recs {
        if d.is_turn() && !d.sidechain && !d.team_name && !s_.contains(&*d.uuid) {
            let mut p = parent_str(d.parent.as_ref()).and_then(|p| by_id.get(p).copied());
            while let Some(pp) = p {
                let id = &*recs[pp].uuid;
                if s_.contains(id) || ancestors.contains(id) {
                    break;
                }
                ancestors.insert(id);
                p = parent_str(recs[pp].parent.as_ref()).and_then(|q| by_id.get(q).copied());
            }
        }
    }
    let mut out = Vec::new();
    // (uuid, record) — the leaf is only looked at for its children.
    let mut stack: Vec<(&str, Option<usize>)> = vec![(leaf, None)];
    while let Some((id, d)) = stack.pop() {
        if let Some(d) = d {
            if s_.contains(id) {
                continue;
            }
            s_.insert(id);
            if recs[d].is_queued() && !ancestors.contains(id) {
                out.push(d);
            }
        }
        let mut f: Vec<usize> = kids.get(id).cloned().unwrap_or_default();
        if f.len() > 1 {
            f.sort_by(|&a, &b| recs[a].ts().cmp(recs[b].ts()));
        }
        for &k in f.iter().rev() {
            if !s_.contains(&*recs[k].uuid) {
                stack.push((&recs[k].uuid, Some(k)));
            }
        }
    }
    out
}

// ───────────────────────────── the plan ─────────────────────────────

/// What `SA` does to a message's entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// As written.
    Plain,
    /// With `isCompletedLocalCommand: true`.
    Completed,
    /// A delivered `queued_command` attachment, as a user message.
    Queued,
}

/// One message `getSessionMessages` returns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Item {
    /// The trimmed line it is built from.
    pub start: usize,
    pub len: usize,
    pub kind: Kind,
    /// A `system` message (left out without `includeSystemMessages`).
    pub system: bool,
    /// `Date.parse` of its `timestamp`.
    pub at: Option<i64>,
    /// The end of its `uuid` in [`Plan::uuids`].
    uuid_end: u32,
}

/// The messages of one transcript, in order, with system messages.
#[derive(Default)]
pub(crate) struct Plan {
    pub items: Vec<Item>,
    uuids: String,
}

impl Plan {
    pub fn uuid(&self, i: usize) -> &str {
        let start = if i == 0 {
            0
        } else {
            self.items[i - 1].uuid_end as usize
        };
        &self.uuids[start..self.items[i].uuid_end as usize]
    }

    /// Heap bytes held (for the cache's budget).
    pub fn heap_bytes(&self) -> usize {
        self.items.capacity() * std::mem::size_of::<Item>() + self.uuids.capacity()
    }

    /// Item `i`'s message, built from its line's text (as decoded), or
    /// `None` when the text isn't the line the plan was made from.
    pub fn message(&self, i: usize, line: &str) -> Option<Value> {
        let item = self.items[i];
        let Some(Value::Object(x)) = tr::read_line(line) else {
            return None;
        };
        let mut x = tr::voice_call(x);
        let x = match item.kind {
            Kind::Plain => x,
            Kind::Completed => {
                x.insert("isCompletedLocalCommand".into(), Value::Bool(true));
                x
            }
            Kind::Queued => tr::synthesized_queued(&x, true, &mut HashSet::new(), false)?,
        };
        (x.get("uuid").and_then(Value::as_str) == Some(self.uuid(i)))
            .then(|| tr::session_message(x))
    }
}

/// Where the last whole line of `src` ends.
pub(crate) fn whole_lines(src: &[u8]) -> usize {
    src.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1)
}

/// `getSessionMessages`' plan for the JSONL in `src` (as raw bytes).
pub(crate) fn plan(src: &[u8]) -> Plan {
    plan_parsed(src, None).0
}

/// [`plan`], the [`Facts`] of session `id`'s transcript if it's given, and
/// the whole lines as read.
pub(crate) fn plan_parsed(src: &[u8], id: Option<&str>) -> (Plan, Option<Facts>, Parsed) {
    let max_units = js_string::MAX_STRING_LENGTH;
    plan_within(src, id.map(|id| Want { id, max_units }))
}

fn plan_within(src: &[u8], want: Option<Want<'_>>) -> (Plan, Option<Facts>, Parsed) {
    let (lines, tail) = src.split_at(whole_lines(src));
    let mut parsed = Parsed::default();
    let (mut facts, _) = parsed.add(lines, 0, want);
    let (plan, more) = parsed.with_tail(tail, lines.len(), want);
    facts.then(more);
    let first = (!plan.items.is_empty()).then(|| plan.uuid(0));
    let facts = want.map(|_| facts.finish(first));
    (plan, facts, parsed)
}

/// The plan of a transcript's entries and deliveries.
fn resolve(recs: &[Rec], delivered: &HashMap<String, i64>) -> Plan {
    let (n, chain, leaf) = resolve_chain(recs);
    let chain_ids: Vec<&str> = chain.iter().map(|&s| n.slots[s].uuid).collect();
    let trailing = trailing_queued(recs, &n, &chain_ids, leaf.map(|l| n.slots[l].uuid));
    let trailing_ids: HashSet<&str> = trailing.iter().map(|&r| &*recs[r].uuid).collect();
    // `all`: (record, its parent as the step left it).
    let all: Vec<(usize, Option<&Small>)> = chain
        .iter()
        .map(|&s| (n.slots[s].rec, n.slots[s].parent.as_ref()))
        .chain(trailing.iter().map(|&r| (r, recs[r].parent.as_ref())))
        .collect();
    let rec = |c: usize| &recs[all[c].0];

    // `Pve`: completed local commands.
    let kind = |r: &Rec| {
        if r.prompt_source {
            None
        } else {
            r.content.local
        }
    };
    let mut completed: HashSet<usize> = HashSet::new();
    for o in 0..all.len() {
        let r = rec(o);
        if r.ty != Ty::User || !r.is_meta || kind(r) != Some(LocalKind::Caveat) {
            continue;
        }
        let mut seen_record = false;
        for i in o + 1..all.len() {
            let a = rec(i);
            if a.ty == Ty::Assistant {
                break;
            }
            if a.ty != Ty::User || a.is_meta {
                continue;
            }
            let l = kind(a);
            if l == Some(LocalKind::Record) && !seen_record {
                seen_record = true;
            } else if l != Some(LocalKind::Output) || !seen_record {
                break;
            }
            completed.insert(i);
        }
    }

    // `kve`: followed by a reply before the next prompt.
    let mut replied = vec![false; all.len()];
    let mut state: Option<bool> = None; // Some(true): reply, Some(false): prompt
    for i in (0..all.len()).rev() {
        let (r, parent) = (rec(i), all[i].1);
        replied[i] = state == Some(true);
        if r.ty == Ty::Assistant || r.is_tool_result_user(parent) || r.is_interrupt_user() {
            state = Some(true);
        } else if r.ty == Ty::User && !r.is_meta && !r.is_compact_summary && !completed.contains(&i)
        {
            state = Some(false);
        }
    }

    // `Ive`: the delivery map's verdicts.
    let mut verdicts: HashMap<usize, bool> = HashMap::new();
    if !delivered.is_empty() {
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for c in 0..all.len() {
            let Some(x) = rec(c).full.as_deref() else {
                continue;
            };
            let key = tr::queued_field(x, "delivery_id")
                .map(|d| format!("delivery:{d}"))
                .or_else(|| tr::queued_field(x, "source_uuid").map(|u| format!("uuid:{u}")));
            let Some(key) = key.filter(|k| delivered.contains_key(k)) else {
                continue;
            };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.push(c),
                None => groups.push((key, vec![c])),
            }
        }
        for (key, idxs) in groups {
            if key.starts_with("delivery:") {
                for a in idxs {
                    let entry = format!("entry:{}", rec(a).uuid);
                    verdicts.insert(a, delivered.contains_key(&entry));
                }
                continue;
            }
            let count = delivered[&key];
            let len = idxs.len() as i64;
            for (l, a) in idxs.into_iter().enumerate() {
                verdicts.insert(a, l as i64 >= len - count);
            }
        }
    }

    // `SA` + `Lve`.
    let mut uuids: HashSet<String> = all.iter().map(|&(r, _)| recs[r].uuid.to_string()).collect();
    let mut plan = Plan::default();
    for (c, &was_replied) in replied.iter().enumerate() {
        let r = rec(c);
        let (kind, ty_system, out_uuid) = if completed.contains(&c) {
            (Kind::Completed, r.ty == Ty::System, None)
        } else {
            let delivered = verdicts
                .get(&c)
                .copied()
                .unwrap_or(was_replied || trailing_ids.contains(&*r.uuid));
            match r
                .full
                .as_deref()
                .and_then(|x| tr::synthesized_queued(x, delivered, &mut uuids, false))
            {
                Some(m) => {
                    if !tr::kept(&m, true) {
                        continue;
                    }
                    let u = tr::uuid(&m).to_owned();
                    (Kind::Queued, false, Some(u))
                }
                None => (Kind::Plain, r.ty == Ty::System, None),
            }
        };
        if kind != Kind::Queued {
            let kind_ok = r.is_turn() || r.ty == Ty::System;
            if !kind_ok
                || r.quiet_close
                || (r.is_meta && !r.origin_keeps_meta)
                || r.sidechain
                || r.team_name
            {
                continue;
            }
        }
        plan.uuids.push_str(out_uuid.as_deref().unwrap_or(&r.uuid));
        plan.items.push(Item {
            start: r.start,
            len: r.len,
            kind,
            system: ty_system,
            at: r.at,
            uuid_end: u32::try_from(plan.uuids.len()).expect("uuids under 4 GiB"),
        });
    }
    plan.items.shrink_to_fit();
    plan.uuids.shrink_to_fit();
    plan
}

/// The messages of `plan` (with or without the system ones) built from
/// `src`, the bytes it was made from.
pub(crate) fn messages(plan: &Plan, src: &[u8], include_system: bool) -> Vec<Value> {
    (0..plan.items.len())
        .filter(|&i| include_system || !plan.items[i].system)
        .filter_map(|i| {
            let item = plan.items[i];
            plan.message(i, &decode(&src[item.start..item.start + item.len]))
        })
        .collect()
}

/// [`crate::transcript::session_messages`]: `getSessionMessages` over JSONL
/// text.
pub fn messages_from_text(text: &str, include_system: bool) -> Vec<Value> {
    let src = text.as_bytes();
    messages(&plan(src), src, include_system)
}

#[cfg(test)]
#[path = "transcript_index_tests.rs"]
pub(crate) mod tests;
