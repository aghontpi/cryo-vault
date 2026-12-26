//! Read-only extraction of DeepSeek Harness (DSH) v4 session logs.
//!
//! DSH's current JSONL backend writes an immutable session header followed by
//! sequence-numbered events, either as newline-delimited JSON or as a
//! concatenation of checksummed Zstandard frames.  This module deliberately
//! implements only the visible-message subset of the released v4 schema.  It
//! does not execute DSH, load plugins, migrate older generations, or copy
//! request headers, reasoning, and provider replay state into the archive.

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{Cursor, ErrorKind, Read};

use crate::schema::{MessageRole, MessageV1, ToolCall};

pub(crate) const CURRENT_FORMAT_VERSION: u32 = 4;
pub(crate) const PARSER_VERSION: &str = "capture-v3-deepseek-harness-v4";

pub(crate) const MAX_COMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_DECODED_BYTES: usize = 256 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
const MAX_RECORDS: usize = 200_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeepSeekError(&'static str);

impl fmt::Display for DeepSeekError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for DeepSeekError {}

#[derive(Debug, Clone, Copy)]
struct ParseLimits {
    max_compressed_bytes: usize,
    max_decoded_bytes: usize,
    max_line_bytes: usize,
    max_records: usize,
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self {
            max_compressed_bytes: MAX_COMPRESSED_BYTES,
            max_decoded_bytes: MAX_DECODED_BYTES,
            max_line_bytes: MAX_LINE_BYTES,
            max_records: MAX_RECORDS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeepSeekEmpty {
    Empty,
    NoVisibleConversationRecords,
}

#[derive(Debug)]
pub(crate) struct DeepSeekSession {
    pub source_id: String,
    pub title: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub created_at: Option<u64>,
    pub cwd: Option<String>,
    pub agent_preset: Option<String>,
    pub delegation_depth: u64,
    pub is_seeded: bool,
    pub parent_session_id: Option<String>,
    pub messages: Vec<MessageV1>,
    pub records_read: usize,
    pub malformed_records: usize,
    pub skipped_by_reason: BTreeMap<String, usize>,
}

#[derive(Debug)]
pub(crate) enum DeepSeekOutcome {
    Session(Box<DeepSeekSession>),
    Empty(DeepSeekEmpty),
    Unsupported(String),
}

enum FlowError {
    Malformed(&'static str),
    Limit(&'static str),
    Unsupported(String),
}

#[derive(Debug)]
struct Header {
    id: String,
    created_at: Option<u64>,
    cwd: Option<String>,
    agent_preset: Option<String>,
    delegation_depth: u64,
    is_seeded: bool,
    parent_session_id: Option<String>,
}

struct ParseState {
    header: Header,
    next_seq: u64,
    messages: Vec<MessageV1>,
    title: Option<String>,
    model: Option<String>,
    provider: Option<String>,
    skipped_by_reason: BTreeMap<String, usize>,
}

impl ParseState {
    fn new(header: Header) -> Self {
        Self {
            header,
            next_seq: 0,
            messages: Vec::new(),
            title: None,
            model: None,
            provider: None,
            skipped_by_reason: BTreeMap::new(),
        }
    }

    fn skipped(&mut self, reason: &'static str) {
        *self
            .skipped_by_reason
            .entry(reason.to_string())
            .or_default() += 1;
    }
}

/// Parse a canonical physical session filename.  Returns the format
/// generation and whether the artifact is Zstandard-compressed.
pub(crate) fn filename_generation(path: &std::path::Path) -> Option<(u32, bool)> {
    let name = path.file_name()?.to_str()?;
    let (stem, compressed) = if let Some(stem) = name.strip_suffix(".jsonl.zstd") {
        (stem, true)
    } else if let Some(stem) = name.strip_suffix(".jsonl") {
        (stem, false)
    } else {
        return None;
    };
    if stem == "session" {
        return Some((0, compressed));
    }
    let version = stem.strip_prefix("session.v")?;
    if version.is_empty()
        || version.starts_with('0')
        || !version.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let version = version.parse::<u32>().ok()?;
    (version > 0).then_some((version, compressed))
}

pub(crate) fn parse(
    path: &std::path::Path,
    bytes: &[u8],
) -> Result<DeepSeekOutcome, DeepSeekError> {
    parse_with_limits(path, bytes, ParseLimits::default())
}

fn parse_with_limits(
    path: &std::path::Path,
    bytes: &[u8],
    limits: ParseLimits,
) -> Result<DeepSeekOutcome, DeepSeekError> {
    let Some((generation, compressed)) = filename_generation(path) else {
        return Err(DeepSeekError(
            "DeepSeek Harness transcript filename is not canonical",
        ));
    };
    if generation != CURRENT_FORMAT_VERSION {
        return Ok(DeepSeekOutcome::Unsupported(format!(
            "unsupported DeepSeek Harness format generation v{generation}"
        )));
    }
    if highest_generation_is_ambiguous(path, generation) {
        return Err(DeepSeekError(
            "multiple DeepSeek Harness artifacts share the highest format generation",
        ));
    }
    if bytes.len() > limits.max_compressed_bytes {
        return Ok(DeepSeekOutcome::Unsupported(
            "DeepSeek Harness transcript exceeds encoded byte limit".to_string(),
        ));
    }
    if bytes.is_empty() {
        return Ok(DeepSeekOutcome::Empty(DeepSeekEmpty::Empty));
    }

    match decode_records(bytes, compressed, limits) {
        Ok(outcome) => Ok(outcome),
        Err(FlowError::Malformed(message)) => Err(DeepSeekError(message)),
        Err(FlowError::Limit(limit)) => Ok(DeepSeekOutcome::Unsupported(format!(
            "DeepSeek Harness transcript exceeds {limit} limit"
        ))),
        Err(FlowError::Unsupported(detail)) => Ok(DeepSeekOutcome::Unsupported(detail)),
    }
}

fn highest_generation_is_ambiguous(path: &std::path::Path, selected: u32) -> bool {
    let Some(directory) = path.parent() else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return false;
    };
    let paths = entries
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    let highest = paths
        .iter()
        .filter_map(|path| filename_generation(path).map(|(version, _)| version))
        .max();
    let count = paths
        .iter()
        .filter(|entry| {
            filename_generation(entry)
                .is_some_and(|(version, _)| version == selected && Some(version) == highest)
        })
        .count();
    count > 1
}

fn decode_records(
    bytes: &[u8],
    compressed: bool,
    limits: ParseLimits,
) -> Result<DeepSeekOutcome, FlowError> {
    let plain = Cursor::new(bytes);
    let mut reader: Box<dyn Read + '_> = if compressed {
        Box::new(
            zstd::stream::read::Decoder::new(plain)
                .map_err(|_| FlowError::Malformed("corrupt Zstandard session stream"))?,
        )
    } else {
        Box::new(plain)
    };

    let mut state: Option<ParseState> = None;
    let mut records_read = 0usize;
    let mut decoded_bytes = 0usize;
    let mut line = Vec::new();
    let mut buffer = [0u8; 8192];

    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => {
                return Err(FlowError::Malformed(
                    "corrupt or truncated Zstandard session stream",
                ));
            }
        };
        decoded_bytes = decoded_bytes
            .checked_add(read)
            .ok_or(FlowError::Limit("decoded byte"))?;
        if decoded_bytes > limits.max_decoded_bytes {
            return Err(FlowError::Limit("decoded byte"));
        }
        for &byte in &buffer[..read] {
            if byte == b'\n' {
                if !line.iter().all(u8::is_ascii_whitespace) {
                    records_read += 1;
                    if records_read > limits.max_records {
                        return Err(FlowError::Limit("record count"));
                    }
                    process_line(&line, &mut state)?;
                }
                line.clear();
            } else {
                if line.len() >= limits.max_line_bytes {
                    return Err(FlowError::Limit("line length"));
                }
                line.push(byte);
            }
        }
    }
    if !line.iter().all(u8::is_ascii_whitespace) {
        records_read += 1;
        if records_read > limits.max_records {
            return Err(FlowError::Limit("record count"));
        }
        process_line(&line, &mut state)?;
    }

    let Some(state) = state else {
        return Ok(DeepSeekOutcome::Empty(DeepSeekEmpty::Empty));
    };
    if state.header.delegation_depth > 0 {
        return Ok(DeepSeekOutcome::Unsupported(
            "delegated DeepSeek Harness subagent sessions are not captured".to_string(),
        ));
    }
    if state.messages.is_empty() {
        return Ok(DeepSeekOutcome::Empty(
            DeepSeekEmpty::NoVisibleConversationRecords,
        ));
    }
    Ok(DeepSeekOutcome::Session(Box::new(DeepSeekSession {
        source_id: state.header.id,
        title: state.title,
        model: state.model,
        provider: state.provider,
        created_at: state.header.created_at,
        cwd: state.header.cwd,
        agent_preset: state.header.agent_preset,
        delegation_depth: state.header.delegation_depth,
        is_seeded: state.header.is_seeded,
        parent_session_id: state.header.parent_session_id,
        messages: state.messages,
        records_read,
        malformed_records: 0,
        skipped_by_reason: state.skipped_by_reason,
    })))
}

fn process_line(line: &[u8], state: &mut Option<ParseState>) -> Result<(), FlowError> {
    let text =
        std::str::from_utf8(line).map_err(|_| FlowError::Malformed("invalid UTF-8 record"))?;
    let value: Value = serde_json::from_str(text)
        .map_err(|_| FlowError::Malformed("invalid JSON record in DeepSeek Harness session"))?;
    let object = value
        .as_object()
        .ok_or(FlowError::Malformed("session record is not a JSON object"))?;

    if state.is_none() {
        let header = parse_header(object)?;
        *state = Some(ParseState::new(header));
        return Ok(());
    }

    let state = state.as_mut().expect("header state exists");
    let seq = object
        .get("seq")
        .and_then(Value::as_u64)
        .ok_or(FlowError::Malformed("event record is missing seq"))?;
    if seq != state.next_seq {
        return Err(FlowError::Malformed(
            "event record sequence is not contiguous",
        ));
    }
    state.next_seq = state
        .next_seq
        .checked_add(1)
        .ok_or(FlowError::Malformed("event record sequence overflow"))?;
    object
        .get("time")
        .and_then(Value::as_u64)
        .ok_or(FlowError::Malformed("event record is missing time"))?;
    let event_type = object
        .get("type")
        .and_then(Value::as_str)
        .filter(|event_type| !event_type.is_empty())
        .ok_or(FlowError::Malformed("event record is missing type"))?;
    apply_event(state, event_type, object)
}

fn parse_header(object: &Map<String, Value>) -> Result<Header, FlowError> {
    if object.get("type").and_then(Value::as_str) != Some("session") {
        return Err(FlowError::Malformed(
            "first record is not a DeepSeek Harness session header",
        ));
    }
    let version = object
        .get("version")
        .and_then(Value::as_u64)
        .ok_or(FlowError::Malformed("session header is missing version"))?;
    if version != u64::from(CURRENT_FORMAT_VERSION) {
        return Err(FlowError::Malformed(
            "session header version does not match filename generation",
        ));
    }
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or(FlowError::Malformed("session header is missing id"))?
        .to_string();
    let created_at = match object.get("createdAt") {
        Some(value) => Some(
            value
                .as_u64()
                .ok_or(FlowError::Malformed("session createdAt is not an integer"))?
                / 1_000,
        ),
        None => None,
    };
    let cwd = optional_string(object, "cwd")?;
    let agent_preset = optional_string(object, "agentPreset")?;
    let parent_session_id = optional_string(object, "parentSession")?;
    let is_seeded = match object.get("isSeeded") {
        Some(value) => value
            .as_bool()
            .ok_or(FlowError::Malformed("session isSeeded is not a boolean"))?,
        None => false,
    };
    let delegation_depth = match object.get("delegationDepth") {
        Some(value) => value.as_u64().ok_or(FlowError::Malformed(
            "session delegationDepth is not an integer",
        ))?,
        None => 0,
    };
    Ok(Header {
        id,
        created_at,
        cwd,
        agent_preset,
        delegation_depth,
        is_seeded,
        parent_session_id,
    })
}

fn optional_string(object: &Map<String, Value>, key: &str) -> Result<Option<String>, FlowError> {
    match object.get(key) {
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(FlowError::Malformed(
            "session header field has invalid type",
        )),
    }
}

fn apply_event(
    state: &mut ParseState,
    event_type: &str,
    object: &Map<String, Value>,
) -> Result<(), FlowError> {
    if matches!(
        event_type,
        "user/message" | "assistant/message" | "tool/result"
    ) && !is_append_surface_event(object)?
    {
        state.skipped("replacement-origin surface messages");
        return Ok(());
    }

    match event_type {
        "user/message" => {
            let data = event_data(object)?;
            if data.get("role").and_then(Value::as_str) != Some("user") {
                return Err(FlowError::Malformed("user message has unexpected role"));
            }
            let source_kind = data
                .get("source")
                .and_then(Value::as_object)
                .and_then(|source| source.get("kind"))
                .and_then(Value::as_str)
                .filter(|kind| !kind.is_empty())
                .ok_or(FlowError::Malformed(
                    "user message is missing a source kind",
                ))?;
            if source_kind != "user" {
                state.skipped("injected user-role context");
                return Ok(());
            }
            let (content, _) = visible_content(data.get("content"), false, state)?;
            if !content.is_empty() {
                state.messages.push(MessageV1 {
                    role: MessageRole::User,
                    content,
                    tool_calls: None,
                    tool_outputs: None,
                    id: string_field(data, "id"),
                    parent_id: None,
                    metadata_json: String::new(),
                });
            }
        }
        "assistant/message" => {
            let data = event_data(object)?;
            if data
                .get("stream")
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty())
            {
                state.skipped("stream fragments");
            }
            let message =
                data.get("message")
                    .and_then(Value::as_object)
                    .ok_or(FlowError::Malformed(
                        "assistant message payload is missing message",
                    ))?;
            if message.get("role").and_then(Value::as_str) != Some("assistant") {
                return Err(FlowError::Malformed(
                    "assistant message has unexpected role",
                ));
            }
            if let Some(source) = message.get("source").and_then(Value::as_object) {
                if source.get("replayState").is_some() {
                    state.skipped("provider replay state");
                }
                update_route(state, source);
            }
            let (content, tool_calls) = visible_content(message.get("content"), true, state)?;
            if !content.is_empty() || tool_calls.is_some() {
                state.messages.push(MessageV1 {
                    role: MessageRole::Model,
                    content,
                    tool_calls,
                    tool_outputs: None,
                    id: string_field(message, "id"),
                    parent_id: None,
                    metadata_json: String::new(),
                });
            }
        }
        "tool/result" => {
            let data = event_data(object)?;
            let message =
                data.get("message")
                    .and_then(Value::as_object)
                    .ok_or(FlowError::Malformed(
                        "tool result payload is missing message",
                    ))?;
            if message.get("role").and_then(Value::as_str) != Some("tool") {
                return Err(FlowError::Malformed(
                    "tool result message has unexpected role",
                ));
            }
            let is_error = match message.get("isError") {
                Some(value) => value
                    .as_bool()
                    .ok_or(FlowError::Malformed("tool result isError is not a boolean"))?,
                None => false,
            };
            let (mut content, _) = visible_content(message.get("content"), false, state)?;
            if content.is_empty() && is_error {
                content = "[tool error]".to_string();
            }
            if !content.is_empty() {
                let tool_call_id = string_field(message, "toolCallId").or_else(|| {
                    message
                        .get("source")
                        .and_then(Value::as_object)
                        .and_then(|source| string_field(source, "callId"))
                });
                state.messages.push(MessageV1 {
                    role: MessageRole::Tool,
                    content,
                    tool_calls: None,
                    tool_outputs: None,
                    id: string_field(message, "id"),
                    parent_id: None,
                    metadata_json: serde_json::json!({
                        "tool_call_id": tool_call_id,
                        "is_error": is_error,
                    })
                    .to_string(),
                });
            }
        }
        "session/title" => {
            let data = event_data(object)?;
            if let Some(title) = data
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|title| !title.is_empty())
            {
                state.title = Some(title.to_string());
            }
        }
        "system/message" | "developer/message" => {
            state.skipped("system/developer prompts");
        }
        "request/header" => {
            state.skipped("model request state");
        }
        "request/context" => {
            if let Some(data) = object.get("data").and_then(Value::as_object) {
                update_route(state, data);
            }
            state.skipped("model request state");
        }
        "model/selection" => {
            if let Some(data) = object.get("data").and_then(Value::as_object) {
                update_route(state, data);
            }
            state.skipped("model selection records");
        }
        "session/title-llm-request" => {
            state.skipped("title generation requests");
        }
        "tool/call" => {
            state.skipped("duplicate tool-call records");
        }
        "tool/ptc-dispatch" | "tool/ptc-dispatch-start" => {
            state.skipped("tool workflow records");
        }
        "image/offload" => {
            state.skipped("image attachments");
        }
        "assistant/chunk" | "assistant/attempt" => {
            state.skipped("stream fragments");
        }
        other if is_known_v4_event(other) => {
            state.skipped("control records");
        }
        other if other.starts_with("plugin:") || other.starts_with("plugin/") => {
            state.skipped("plugin records");
        }
        other if object.get("ignorable").and_then(Value::as_bool) == Some(true) => {
            state.skipped("ignorable extension records");
        }
        other => {
            return Err(FlowError::Unsupported(format!(
                "unsupported DeepSeek Harness record type: {}",
                safe_event_label(other)
            )));
        }
    }
    Ok(())
}

fn is_append_surface_event(object: &Map<String, Value>) -> Result<bool, FlowError> {
    match object.get("surfaceOp") {
        Some(Value::String(operation)) if operation == "append" => Ok(true),
        Some(Value::Object(operation))
            if operation.get("op").and_then(Value::as_str) == Some("replace")
                && [("start", "end"), ("startSeq", "endSeq")].iter().any(
                    |(start_key, end_key)| {
                        operation
                            .get(*start_key)
                            .and_then(Value::as_u64)
                            .zip(operation.get(*end_key).and_then(Value::as_u64))
                            .is_some_and(|(start, end)| start <= end)
                    },
                ) =>
        {
            Ok(false)
        }
        _ => Err(FlowError::Malformed(
            "surface message is missing a valid surfaceOp",
        )),
    }
}

fn event_data(object: &Map<String, Value>) -> Result<&Map<String, Value>, FlowError> {
    object
        .get("data")
        .and_then(Value::as_object)
        .ok_or(FlowError::Malformed(
            "message event payload is not an object",
        ))
}

fn string_field(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_string)
}

fn update_route(state: &mut ParseState, object: &Map<String, Value>) {
    if let Some(model) = object
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.is_empty())
    {
        state.model = Some(model.to_string());
    }
    if let Some(provider) = object
        .get("provider")
        .and_then(Value::as_str)
        .filter(|provider| !provider.is_empty())
    {
        state.provider = Some(provider.to_string());
    }
}

fn visible_content(
    value: Option<&Value>,
    allow_tool_calls: bool,
    state: &mut ParseState,
) -> Result<(String, Option<Vec<ToolCall>>), FlowError> {
    let value = value.ok_or(FlowError::Malformed("message is missing content"))?;
    if let Some(text) = value.as_str() {
        return Ok((text.trim().to_string(), None));
    }
    let blocks = value
        .as_array()
        .ok_or(FlowError::Malformed("message content is not an array"))?;
    let mut parts = Vec::new();
    let mut calls = Vec::new();
    for block in blocks {
        let object = block.as_object().ok_or(FlowError::Malformed(
            "message content block is not an object",
        ))?;
        match object.get("type").and_then(Value::as_str) {
            Some("text") => {
                let text = object
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or(FlowError::Malformed("text content block is missing text"))?;
                if !text.is_empty() {
                    parts.push(text);
                }
            }
            Some("reasoning") => {
                state.skipped("opaque reasoning");
            }
            Some("tool-call") if allow_tool_calls => {
                let name = object
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .ok_or(FlowError::Malformed(
                        "tool-call content block is missing name",
                    ))?;
                let arguments =
                    object
                        .get("arguments")
                        .and_then(Value::as_str)
                        .ok_or(FlowError::Malformed(
                            "tool-call content block arguments are not a string",
                        ))?;
                calls.push(ToolCall {
                    name: name.to_string(),
                    arguments: arguments.to_string(),
                    id: string_field(object, "id"),
                });
            }
            Some("tool-call") => {
                state.skipped("unexpected tool-call blocks");
            }
            Some("tool-addition") => {
                state.skipped("tool definitions");
            }
            Some("image" | "image-url" | "attachment" | "file") => {
                state.skipped("non-text content blocks");
            }
            Some("tool-result") => {
                return Err(FlowError::Unsupported(
                    "unsupported retired DeepSeek Harness tool-result content block".to_string(),
                ));
            }
            Some(_) => {
                state.skipped("unknown content blocks");
            }
            None => {
                return Err(FlowError::Malformed("content block is missing type"));
            }
        }
    }
    let text = parts.join("\n").trim().to_string();
    Ok((text, (!calls.is_empty()).then_some(calls)))
}

fn safe_event_label(event_type: &str) -> String {
    let label = event_type
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '/' | '.')
        })
        .take(64)
        .collect::<String>();
    if label.is_empty() {
        "unknown".to_string()
    } else {
        label
    }
}

fn is_known_v4_event(event_type: &str) -> bool {
    matches!(
        event_type,
        "action-cards/decision"
            | "agent-preset/selected"
            | "agent/inbox/spliced"
            | "approval/asked"
            | "approval/decided"
            | "approval/policy"
            | "command/done"
            | "command/run"
            | "compaction/end"
            | "compaction/prune"
            | "compaction/start"
            | "compaction/summary"
            | "deliverables/presented"
            | "feedback/message-delete"
            | "feedback/message-put"
            | "feedback/record"
            | "goal/change"
            | "hook/invoked"
            | "hook/result"
            | "job/registered"
            | "job/settled"
            | "llm/retry"
            | "llm/retry-started"
            | "permission/preset"
            | "plan/mode"
            | "sandbox/mode"
            | "schedule/change"
            | "session-log-deepseek/delivery-accepted"
            | "session/end-seed"
            | "step/end"
            | "step/start"
            | "subagent/catalog"
            | "subagent/descriptor"
            | "subagent/model-selection-policy"
            | "team/member"
            | "team/message/delivered"
            | "team/message/queued"
            | "team/mode"
            | "team/task"
            | "todo/write"
            | "tool-workflow/agent-end"
            | "tool-workflow/agent-start"
            | "tool-workflow/run-end"
            | "tool-workflow/run-start"
            | "turn/end"
            | "turn/start"
            | "web/deepseek-search-llm-request"
            | "working-directory/change"
            | "workspace-root/change"
            | "workspace/changes"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use std::path::Path;

    fn header_json(id: &str) -> Value {
        json!({
            "type": "session",
            "version": 4,
            "id": id,
            "createdAt": 1_797_708_291_987u64,
            "cwd": "/workspace/example",
            "isSeeded": false,
            "delegationDepth": 0,
            "agentPreset": "standard"
        })
    }

    fn event_json(seq: u64, event_type: &str, data: Value) -> Value {
        let mut event = json!({
            "type": event_type,
            "seq": seq,
            "time": 1_797_708_292_000u64 + seq,
            "data": data
        });
        if matches!(
            event_type,
            "user/message" | "assistant/message" | "tool/result"
        ) {
            event["surfaceOp"] = json!("append");
        }
        event
    }

    fn lines(records: &[Value]) -> Vec<u8> {
        records
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    }

    fn sample_records() -> Vec<Value> {
        vec![
            header_json("session-fixture-1"),
            event_json(
                0,
                "request/context",
                json!({
                    "contextWindow": 128000,
                    "model": "deepseek-v4.1-flash",
                    "provider": "deepseek"
                }),
            ),
            event_json(
                1,
                "system/message",
                json!({
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "system-1",
                        "role": "system",
                        "content": [{"type": "text", "text": "SYSTEM PROMPT CANARY"}],
                        "source": {"kind": "system-prompt"}
                    }
                }),
            ),
            event_json(
                2,
                "request/header",
                json!({
                    "header": {
                        "config": {"provider": "deepseek", "model": "deepseek-v4.1-flash"},
                        "tools": [{"name": "secret-tool-schema", "description": "HEADER CANARY"}]
                    }
                }),
            ),
            event_json(
                3,
                "session/title",
                json!({"title": "Initial fallback title", "messageSeqs": [4], "source": {"kind": "fallback"}}),
            ),
            event_json(
                4,
                "user/message",
                json!({
                    "content": [
                        {"type": "text", "text": "Inspect the build."},
                        {"type": "image", "data": "ATTACHMENT CANARY"}
                    ],
                    "role": "user",
                    "id": "user-1",
                    "source": {"kind": "user"}
                }),
            ),
            event_json(
                5,
                "assistant/message",
                json!({
                    "turn": 1,
                    "step": 1,
                    "stream": [
                        {"type": "chunk", "chunk": {"type": "text-delta", "text": "STREAM CANARY"}}
                    ],
                    "message": {
                        "id": "assistant-1",
                        "role": "assistant",
                        "content": [
                            {"type": "reasoning", "text": "REASONING CANARY"},
                            {"type": "text", "text": "I will run the checks."},
                            {
                                "type": "tool-call",
                                "id": "call-1",
                                "name": "shell",
                                "arguments": "{\"command\":\"cargo test\"}"
                            },
                            {"type": "tool-addition", "name": "hidden-tool"}
                        ],
                        "source": {
                            "kind": "model",
                            "provider": "deepseek",
                            "model": "deepseek-v4.1-flash",
                            "replayState": {
                                "blocks": [{"type": "thinking", "thinkingSignature": "SIGNATURE CANARY"}],
                                "response": {"body": "REPLAY RESPONSE CANARY"}
                            }
                        }
                    },
                    "usage": {"inputTokens": 999}
                }),
            ),
            event_json(
                6,
                "tool/call",
                json!({
                    "turn": 1,
                    "step": 1,
                    "callId": "call-1",
                    "name": "shell",
                    "arguments": "{\"command\":\"cargo test\"}"
                }),
            ),
            event_json(
                7,
                "tool/result",
                json!({
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "tool-1",
                        "role": "tool",
                        "toolCallId": "call-1",
                        "source": {"kind": "tool", "callId": "call-1"},
                        "content": [{"type": "text", "text": "all tests passed"}],
                        "isError": false
                    }
                }),
            ),
            event_json(
                8,
                "session/title",
                json!({
                    "title": "Build checks pass",
                    "messageSeqs": [4],
                    "source": {
                        "kind": "provider",
                        "provider": "deepseek",
                        "model": {"provider": "deepseek", "model": "deepseek-v4.1-flash"}
                    }
                }),
            ),
            event_json(
                9,
                "session/title-llm-request",
                json!({
                    "titleProvider": "title-llm",
                    "system": "TITLE GENERATION CANARY",
                    "messages": [{"role": "user", "content": [{"type": "text", "text": "TITLE PROMPT CANARY"}]}]
                }),
            ),
            event_json(
                10,
                "assistant/message",
                json!({
                    "turn": 2,
                    "step": 2,
                    "message": {
                        "id": "assistant-2",
                        "role": "assistant",
                        "content": [{"type": "text", "text": "Everything is green."}],
                        "source": {"kind": "model", "provider": "deepseek", "model": "deepseek-v4.1-flash"}
                    }
                }),
            ),
            event_json(
                11,
                "developer/message",
                json!({
                    "turn": 2,
                    "step": 2,
                    "message": {
                        "id": "developer-1",
                        "role": "developer",
                        "content": [{"type": "text", "text": "DEVELOPER PROMPT CANARY"}],
                        "source": {"kind": "dsh-instructions"}
                    }
                }),
            ),
        ]
    }

    fn zstd_frame(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
        encoder.include_checksum(true).unwrap();
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn multi_frame_zstd(bytes: &[u8]) -> Vec<u8> {
        let split_at = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(1, |index| index + 1);
        let mut compressed = zstd_frame(&bytes[..split_at]);
        compressed.extend(zstd_frame(&bytes[split_at..]));
        compressed
    }

    fn parsed_session(outcome: DeepSeekOutcome) -> DeepSeekSession {
        match outcome {
            DeepSeekOutcome::Session(session) => *session,
            other => panic!("expected session, got {other:?}"),
        }
    }

    #[test]
    fn parses_visible_v4_messages_without_private_state() {
        let input = lines(&sample_records());
        let session = parsed_session(parse(Path::new("session.v4.jsonl"), &input).unwrap());
        assert_eq!(session.source_id, "session-fixture-1");
        assert_eq!(session.title.as_deref(), Some("Build checks pass"));
        assert_eq!(session.model.as_deref(), Some("deepseek-v4.1-flash"));
        assert_eq!(session.provider.as_deref(), Some("deepseek"));
        assert_eq!(session.created_at, Some(1_797_708_291));
        assert_eq!(session.cwd.as_deref(), Some("/workspace/example"));
        assert_eq!(session.agent_preset.as_deref(), Some("standard"));
        assert_eq!(session.delegation_depth, 0);
        assert!(!session.is_seeded);
        assert_eq!(session.records_read, 13);
        assert_eq!(session.malformed_records, 0);
        assert_eq!(session.messages.len(), 4);
        assert_eq!(session.messages[0].role, MessageRole::User);
        assert_eq!(session.messages[0].content, "Inspect the build.");
        assert_eq!(session.messages[0].id.as_deref(), Some("user-1"));
        assert_eq!(session.messages[1].role, MessageRole::Model);
        assert_eq!(session.messages[1].content, "I will run the checks.");
        assert_eq!(
            session.messages[1].tool_calls.as_ref().unwrap(),
            &[ToolCall {
                name: "shell".into(),
                arguments: r#"{"command":"cargo test"}"#.into(),
                id: Some("call-1".into()),
            }]
        );
        assert_eq!(session.messages[2].role, MessageRole::Tool);
        assert_eq!(session.messages[2].content, "all tests passed");
        assert_eq!(
            serde_json::from_str::<Value>(&session.messages[2].metadata_json).unwrap(),
            json!({"tool_call_id": "call-1", "is_error": false})
        );
        assert_eq!(session.messages[3].role, MessageRole::Model);
        assert_eq!(session.messages[3].content, "Everything is green.");
        assert_eq!(session.skipped_by_reason["opaque reasoning"], 1);
        assert_eq!(session.skipped_by_reason["provider replay state"], 1);
        assert_eq!(session.skipped_by_reason["stream fragments"], 1);
        assert_eq!(session.skipped_by_reason["system/developer prompts"], 2);
        assert_eq!(session.skipped_by_reason["model request state"], 2);
        assert_eq!(session.skipped_by_reason["title generation requests"], 1);
        assert_eq!(session.skipped_by_reason["tool definitions"], 1);
        assert_eq!(session.skipped_by_reason["non-text content blocks"], 1);
        let serialized = format!("{session:?}");
        for canary in [
            "REASONING CANARY",
            "SIGNATURE CANARY",
            "REPLAY RESPONSE CANARY",
            "SYSTEM PROMPT CANARY",
            "DEVELOPER PROMPT CANARY",
            "HEADER CANARY",
            "TITLE GENERATION CANARY",
            "STREAM CANARY",
            "ATTACHMENT CANARY",
        ] {
            assert!(!serialized.contains(canary), "{canary}");
        }
    }

    #[test]
    fn decodes_concatenated_zstd_frames_and_rejects_damage() {
        let input = lines(&sample_records());
        let compressed = multi_frame_zstd(&input);
        let path = Path::new("session.v4.jsonl.zstd");
        let from_frames = parsed_session(parse(path, &compressed).unwrap());
        assert_eq!(from_frames.messages.len(), 4);
        assert_eq!(from_frames.title.as_deref(), Some("Build checks pass"));

        let mut truncated = compressed.clone();
        truncated.truncate(truncated.len() - 5);
        assert!(parse(path, &truncated).is_err());

        let mut trailing = compressed.clone();
        trailing.extend_from_slice(b"trailing garbage");
        assert!(parse(path, &trailing).is_err());

        let mut corrupted = compressed;
        let index = corrupted.len() - 1;
        corrupted[index] ^= 0xff;
        assert!(parse(path, &corrupted).is_err());
    }

    #[test]
    fn tolerates_blank_lines_and_missing_final_newline() {
        let mut input = lines(&sample_records());
        input.push(b'\n');
        let session = parsed_session(parse(Path::new("session.v4.jsonl"), &input).unwrap());
        assert_eq!(session.messages.len(), 4);
        let with_blanks = String::from_utf8(input)
            .unwrap()
            .replace('\n', "\n\r\n  \n");
        // Replacing adds blanks after every record; the final run has no extra
        // trailing newline after trimming the inserted suffix.
        let trimmed = with_blanks.trim_end_matches("  \n").trim_end_matches('\n');
        let session =
            parsed_session(parse(Path::new("session.v4.jsonl"), trimmed.as_bytes()).unwrap());
        assert_eq!(session.messages.len(), 4);
    }

    #[test]
    fn rejects_noncanonical_names_and_non_current_generations() {
        let input = lines(&sample_records());
        assert!(parse(Path::new("transcript.v4.jsonl"), &input).is_err());
        for name in [
            "session.v03.jsonl",
            "session.v0.jsonl",
            "session.v-1.jsonl",
            "session.v.jsonl",
            "session.v4.jsonl.tmp",
        ] {
            assert!(filename_generation(Path::new(name)).is_none(), "{name}");
        }
        assert_eq!(
            filename_generation(Path::new("session.jsonl.zstd")),
            Some((0, true))
        );
        assert_eq!(
            filename_generation(Path::new("session.v4.jsonl")),
            Some((4, false))
        );

        for (name, expected) in [
            (
                "session.jsonl.zstd",
                "unsupported DeepSeek Harness format generation v0",
            ),
            (
                "session.v3.jsonl",
                "unsupported DeepSeek Harness format generation v3",
            ),
            (
                "session.v5.jsonl.zstd",
                "unsupported DeepSeek Harness format generation v5",
            ),
        ] {
            // Deliberately invalid content must not be decoded for a
            // non-current generation.
            match parse(Path::new(name), b"not zstd or json").unwrap() {
                DeepSeekOutcome::Unsupported(detail) => assert_eq!(detail, expected),
                other => panic!("expected unsupported for {name}, got {other:?}"),
            }
        }
    }

    #[test]
    fn rejects_header_mismatch_and_malformed_records() {
        let path = Path::new("session.v4.jsonl");
        for record in [
            json!({"type": "session", "version": 3, "id": "old-in-v4-file"}),
            json!({"type": "session", "version": 4}),
            json!({"type": "user/message", "seq": 0}),
            json!({"type": "session", "version": 4, "id": "x", "createdAt": "bad"}),
            json!({"type": "session", "version": 4, "id": "x", "isSeeded": "no"}),
            json!({"type": "session", "version": 4, "id": "x", "delegationDepth": -1}),
        ] {
            assert!(
                parse(path, record.to_string().as_bytes()).is_err(),
                "{record}"
            );
        }

        let valid_header = header_json("session-errors");
        let user = event_json(
            0,
            "user/message",
            json!({
                "role": "user",
                "content": [{"type": "text", "text": "hello"}],
                "id": "u1",
                "source": {"kind": "user"}
            }),
        );
        let mut records = vec![valid_header.clone(), user.clone()];
        let mut text = lines(&records);
        text.extend_from_slice(b"\nnot json\n");
        assert!(parse(path, &text).is_err());

        let invalid_utf8 = [lines(&records), vec![0xff, b'\n']].concat();
        assert!(parse(path, &invalid_utf8).is_err());

        records.push(json!([1, 2, 3]));
        assert!(parse(path, &lines(&records)).is_err());

        for seq in [0, 2] {
            let mut bad = vec![valid_header.clone(), user.clone()];
            let mut duplicate = user.clone();
            duplicate["seq"] = json!(seq);
            bad.push(duplicate);
            assert!(parse(path, &lines(&bad)).is_err());
        }
        let mut missing_time = user.clone();
        missing_time.as_object_mut().unwrap().remove("time");
        assert!(parse(path, &lines(&[valid_header.clone(), missing_time])).is_err());
        let mut missing_surface = user.clone();
        missing_surface.as_object_mut().unwrap().remove("surfaceOp");
        assert!(parse(path, &lines(&[valid_header.clone(), missing_surface])).is_err());
        let mut invalid_surface = user.clone();
        invalid_surface["surfaceOp"] = json!("sideways");
        assert!(parse(path, &lines(&[valid_header.clone(), invalid_surface])).is_err());
        let mut invalid_replace = user.clone();
        invalid_replace["surfaceOp"] = json!({"op": "replace", "start": 0});
        assert!(parse(path, &lines(&[valid_header.clone(), invalid_replace])).is_err());
        let mut missing_source = user.clone();
        missing_source["data"]
            .as_object_mut()
            .unwrap()
            .remove("source");
        assert!(parse(path, &lines(&[valid_header.clone(), missing_source])).is_err());
        let mut missing_type = user;
        missing_type.as_object_mut().unwrap().remove("type");
        assert!(parse(path, &lines(&[valid_header, missing_type])).is_err());
    }

    #[test]
    fn distinguishes_empty_control_only_plugin_and_unknown_records() {
        let path = Path::new("session.v4.jsonl");
        assert!(matches!(
            parse(path, b"").unwrap(),
            DeepSeekOutcome::Empty(DeepSeekEmpty::Empty)
        ));
        assert!(matches!(
            parse(path, header_json("empty-session").to_string().as_bytes()).unwrap(),
            DeepSeekOutcome::Empty(DeepSeekEmpty::NoVisibleConversationRecords)
        ));

        let records = vec![
            header_json("session-controls"),
            event_json(0, "session/end-seed", json!({"inherited": false})),
            event_json(1, "plugin:acme/private", json!({"secret": "PLUGIN CANARY"})),
            json!({
                "type": "future/ignorable",
                "seq": 2,
                "time": 1u64,
                "ignorable": true,
                "data": {"content": "IGNORABLE CANARY"}
            }),
        ];
        assert!(matches!(
            parse(path, &lines(&records)).unwrap(),
            DeepSeekOutcome::Empty(DeepSeekEmpty::NoVisibleConversationRecords)
        ));

        let unknown = vec![
            header_json("session-unknown"),
            event_json(0, "future/message", json!({"role": "user", "content": "x"})),
        ];
        match parse(path, &lines(&unknown)).unwrap() {
            DeepSeekOutcome::Unsupported(detail) => {
                assert!(detail.contains("future/message"))
            }
            other => panic!("expected unsupported, got {other:?}"),
        }
    }

    #[test]
    fn skips_unknown_blocks_and_preserves_error_tool_messages() {
        let path = Path::new("session.v4.jsonl");
        let records = vec![
            header_json("session-edge"),
            event_json(
                0,
                "user/message",
                json!({
                    "role": "user",
                    "content": [],
                    "id": "u-empty",
                    "source": {"kind": "user"}
                }),
            ),
            event_json(
                1,
                "user/message",
                json!({
                    "role": "user",
                    "content": [
                        {"type": "text", "text": "hello"},
                        {"type": "plugin:acme/widget", "payload": "UNKNOWN BLOCK CANARY"}
                    ],
                    "id": "u1",
                    "source": {"kind": "user"}
                }),
            ),
            event_json(
                2,
                "assistant/message",
                json!({
                    "message": {
                        "role": "assistant",
                        "content": [{"type": "reasoning", "text": "hidden only"}],
                        "id": "empty-model"
                    }
                }),
            ),
            event_json(
                3,
                "tool/result",
                json!({
                    "message": {
                        "role": "tool",
                        "toolCallId": "call-failed",
                        "source": {"kind": "tool", "callId": "call-failed"},
                        "content": [{"type": "text", "text": ""}],
                        "isError": true,
                        "id": "tool-failed"
                    }
                }),
            ),
        ];
        let session = parsed_session(parse(path, &lines(&records)).unwrap());
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[0].role, MessageRole::User);
        assert_eq!(session.messages[1].role, MessageRole::Tool);
        assert_eq!(session.messages[1].content, "[tool error]");
        assert_eq!(
            serde_json::from_str::<Value>(&session.messages[1].metadata_json).unwrap()["is_error"],
            true
        );
        assert_eq!(session.skipped_by_reason["opaque reasoning"], 1);
        assert_eq!(session.skipped_by_reason["unknown content blocks"], 1);
        assert!(!format!("{session:?}").contains("UNKNOWN BLOCK CANARY"));
    }

    #[test]
    fn accepts_sequence_named_replacement_bounds_without_archiving_replacements() {
        let path = Path::new("session.v4.jsonl");
        let mut replacement = event_json(
            1,
            "user/message",
            json!({"role": "user", "content": [{"type": "text", "text": "replacement"}],
                "id": "replaced", "source": {"kind": "user"}}),
        );
        replacement["surfaceOp"] = json!({"op": "replace", "startSeq": 0, "endSeq": 0});
        let records = vec![
            header_json("session-sequence-bounds"),
            event_json(
                0,
                "user/message",
                json!({
                    "role": "user", "content": [{"type": "text", "text": "original"}],
                    "id": "original", "source": {"kind": "user"}
                }),
            ),
            replacement.clone(),
        ];
        let DeepSeekOutcome::Session(session) = parse(path, &lines(&records)).unwrap() else {
            panic!("expected a session");
        };
        assert_eq!(session.messages.len(), 1);
        assert_eq!(session.messages[0].content, "original");
        assert_eq!(
            session.skipped_by_reason["replacement-origin surface messages"],
            1
        );

        for bounds in [
            json!({"op": "replace", "startSeq": 2, "endSeq": 1}),
            json!({"op": "replace", "startSeq": 0}),
            json!({"op": "replace", "startSeq": "0", "endSeq": 1}),
        ] {
            replacement["surfaceOp"] = bounds;
            assert!(
                parse(
                    path,
                    &lines(&[
                        header_json("invalid-bounds"),
                        event_json(0, "session/end-seed", json!({})),
                        replacement.clone()
                    ])
                )
                .is_err()
            );
        }
    }

    #[test]
    fn skips_replacement_origin_surface_events() {
        let path = Path::new("session.v4.jsonl");
        let mut replacement_tool = event_json(
            3,
            "tool/result",
            json!({
                "message": {
                    "role": "tool",
                    "toolCallId": "call-1",
                    "source": {"kind": "tool", "callId": "call-1"},
                    "content": [{"type": "text", "text": "PRUNED RESULT CANARY"}],
                    "isError": false,
                    "id": "tool-replacement"
                }
            }),
        );
        replacement_tool["surfaceOp"] = json!({"op": "replace", "start": 2, "end": 2});
        replacement_tool["sourceEventSeqs"] = json!([2]);

        let mut checkpoint = event_json(
            4,
            "user/message",
            json!({
                "role": "user",
                "content": [{"type": "text", "text": "COMPACTION SUMMARY CANARY"}],
                "id": "checkpoint",
                "source": {"kind": "plugin", "plugin": "compact"}
            }),
        );
        checkpoint["surfaceOp"] = json!({"op": "replace", "start": 0, "end": 3});
        checkpoint["sourceEventSeqs"] = json!([0, 1, 2, 3]);

        let records = vec![
            header_json("session-replacements"),
            event_json(
                0,
                "user/message",
                json!({
                    "role": "user",
                    "content": [{"type": "text", "text": "visible question"}],
                    "id": "u-visible",
                    "source": {"kind": "user"}
                }),
            ),
            event_json(
                1,
                "assistant/message",
                json!({
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "a-visible",
                        "role": "assistant",
                        "content": [
                            {"type": "text", "text": "visible answer"},
                            {
                                "type": "tool-call",
                                "id": "call-1",
                                "name": "shell",
                                "arguments": "{}"
                            }
                        ],
                        "source": {
                            "kind": "model",
                            "provider": "deepseek",
                            "model": "deepseek-v4.1-flash"
                        }
                    }
                }),
            ),
            event_json(
                2,
                "tool/result",
                json!({
                    "message": {
                        "role": "tool",
                        "toolCallId": "call-1",
                        "source": {"kind": "tool", "callId": "call-1"},
                        "content": [{"type": "text", "text": "ORIGINAL RESULT CANARY"}],
                        "isError": false,
                        "id": "tool-original"
                    }
                }),
            ),
            replacement_tool,
            checkpoint,
        ];

        let session = parsed_session(parse(path, &lines(&records)).unwrap());
        assert_eq!(session.messages.len(), 3);
        assert_eq!(session.messages[0].content, "visible question");
        assert_eq!(session.messages[1].content, "visible answer");
        assert_eq!(session.messages[2].content, "ORIGINAL RESULT CANARY");
        assert_eq!(
            session.skipped_by_reason["replacement-origin surface messages"],
            2
        );
        let serialized = format!("{session:?}");
        assert!(!serialized.contains("PRUNED RESULT CANARY"));
        assert!(!serialized.contains("COMPACTION SUMMARY CANARY"));
    }

    #[test]
    fn skips_injected_user_role_context() {
        let path = Path::new("session.v4.jsonl");
        let records = vec![
            header_json("session-context"),
            event_json(
                0,
                "user/message",
                json!({
                    "role": "user",
                    "content": [{"type": "text", "text": "RUNTIME CONTEXT CANARY"}],
                    "id": "runtime-context",
                    "source": {"kind": "runtime-context"}
                }),
            ),
            event_json(
                1,
                "user/message",
                json!({
                    "role": "user",
                    "content": [{"type": "text", "text": "AGENT INSTRUCTIONS CANARY"}],
                    "id": "agent-instructions",
                    "source": {"kind": "agent-instructions"}
                }),
            ),
            event_json(
                2,
                "user/message",
                json!({
                    "role": "user",
                    "content": [{"type": "text", "text": "real prompt"}],
                    "id": "u-human",
                    "source": {"kind": "user"}
                }),
            ),
            event_json(
                3,
                "assistant/message",
                json!({
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "a-human",
                        "role": "assistant",
                        "content": [{"type": "text", "text": "real answer"}],
                        "source": {
                            "kind": "model",
                            "provider": "deepseek",
                            "model": "deepseek-v4.1-flash"
                        }
                    }
                }),
            ),
        ];

        let session = parsed_session(parse(path, &lines(&records)).unwrap());
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[0].content, "real prompt");
        assert_eq!(session.messages[1].content, "real answer");
        assert_eq!(session.skipped_by_reason["injected user-role context"], 2);
        let serialized = format!("{session:?}");
        assert!(!serialized.contains("RUNTIME CONTEXT CANARY"));
        assert!(!serialized.contains("AGENT INSTRUCTIONS CANARY"));
    }

    #[test]
    fn excludes_delegated_subagents_but_keeps_top_level_forks() {
        let path = Path::new("session.v4.jsonl");
        let mut delegated = header_json("session-child");
        delegated["delegationDepth"] = json!(1);
        let user = event_json(
            0,
            "user/message",
            json!({
                "role": "user",
                "content": [{"type": "text", "text": "subtask"}],
                "id": "u",
                "source": {"kind": "user"}
            }),
        );
        match parse(path, &lines(&[delegated, user.clone()])).unwrap() {
            DeepSeekOutcome::Unsupported(detail) => assert!(detail.contains("subagent")),
            other => panic!("expected subagent exclusion, got {other:?}"),
        }

        let mut seeded = header_json("session-fork");
        seeded["isSeeded"] = json!(true);
        seeded["parentSession"] = json!("session-parent");
        let session = parsed_session(parse(path, &lines(&[seeded, user])).unwrap());
        assert!(session.is_seeded);
        assert_eq!(session.parent_session_id.as_deref(), Some("session-parent"));
        assert_eq!(session.messages.len(), 1);
    }

    #[test]
    fn enforces_encoded_decoded_line_and_record_limits() {
        let input = lines(&sample_records());
        let path = Path::new("session.v4.jsonl");

        let limits = ParseLimits {
            max_compressed_bytes: input.len() - 1,
            ..ParseLimits::default()
        };
        match parse_with_limits(path, &input, limits).unwrap() {
            DeepSeekOutcome::Unsupported(detail) => assert!(detail.contains("encoded byte limit")),
            other => panic!("expected encoded limit, got {other:?}"),
        }

        let limits = ParseLimits {
            max_decoded_bytes: input.len() - 1,
            ..ParseLimits::default()
        };
        match parse_with_limits(path, &input, limits).unwrap() {
            DeepSeekOutcome::Unsupported(detail) => assert!(detail.contains("decoded byte limit")),
            other => panic!("expected decoded limit, got {other:?}"),
        }

        let limits = ParseLimits {
            max_line_bytes: 20,
            ..ParseLimits::default()
        };
        match parse_with_limits(path, &input, limits).unwrap() {
            DeepSeekOutcome::Unsupported(detail) => assert!(detail.contains("line length limit")),
            other => panic!("expected line limit, got {other:?}"),
        }

        let limits = ParseLimits {
            max_records: 2,
            ..ParseLimits::default()
        };
        match parse_with_limits(path, &input, limits).unwrap() {
            DeepSeekOutcome::Unsupported(detail) => assert!(detail.contains("record count limit")),
            other => panic!("expected record limit, got {other:?}"),
        }
    }

    #[test]
    fn detects_ambiguous_highest_generation_in_a_session_directory() {
        let dir = tempfile::TempDir::new().unwrap();
        let plain = dir.path().join("session.v4.jsonl");
        std::fs::write(&plain, lines(&sample_records())).unwrap();
        assert!(parse(&plain, &std::fs::read(&plain).unwrap()).is_ok());

        std::fs::write(dir.path().join("session.v4.jsonl.zstd"), b"conflict").unwrap();
        let error = parse(&plain, &std::fs::read(&plain).unwrap()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("multiple DeepSeek Harness artifacts")
        );
    }
}
