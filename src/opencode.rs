//! Read-only extraction of OpenCode local SQLite sessions.
//!
//! OpenCode stores current conversations in `opencode.db` (tables
//! `session_v2`, `session_message`, and `session_part`) and older CLI/TUI
//! sessions in `opencode-tui-v2.db` (the `session` table with message content
//! embedded in `data.content`). This module intentionally reads only the
//! allowlisted visible conversation fields and never writes to the source
//! database.

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;
use std::time::Duration;

use crate::schema::{MessageRole, MessageV1, ToolCall, ToolOutput};

pub(crate) const PARSER_VERSION: &str = "capture-v1-opencode-v2";
const SNAPSHOT_SCHEMA: u32 = 1;
const BUSY_TIMEOUT_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenCodeError(String);

impl OpenCodeError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for OpenCodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for OpenCodeError {}

#[derive(Debug, Clone)]
pub(crate) struct LoadedSnapshot {
    pub bytes: Vec<u8>,
    pub modified_at_ms: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct OpenCodeSession {
    pub source_id: String,
    pub title: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub variant: Option<String>,
    pub cwd: Option<String>,
    pub version: Option<String>,
    pub db_path: String,
    pub created_at: Option<u64>,
    pub messages: Vec<MessageV1>,
    pub records_read: usize,
    pub malformed_records: usize,
    pub skipped_by_reason: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenCodeEmpty {
    Empty,
    NoVisibleConversationRecords,
}

#[derive(Debug, Clone)]
pub(crate) enum OpenCodeOutcome {
    Session(Box<OpenCodeSession>),
    Empty(OpenCodeEmpty),
    Unsupported(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Snapshot {
    schema: u32,
    db_path: String,
    session: SnapshotSession,
    messages: Vec<SnapshotMessage>,
    metrics: SnapshotMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotSession {
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    variant: Option<String>,
    #[serde(default)]
    created_at: Option<u64>,
    #[serde(default)]
    directory: Option<String>,
    #[serde(default)]
    version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotMessage {
    #[serde(default)]
    id: Option<String>,
    role: String,
    #[serde(default)]
    content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<ToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_outputs: Option<Vec<ToolOutput>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotMetrics {
    records_read: usize,
    malformed_records: usize,
    skipped_by_reason: BTreeMap<String, usize>,
}

struct SessionRow {
    id: String,
    title: Option<String>,
    directory: Option<String>,
    model: Option<String>,
    version: Option<String>,
    time_created: i64,
    time_updated: i64,
}

struct StoredPart {
    part_type: String,
    call_id: Option<String>,
    data: String,
}

#[derive(Default)]
struct AssistantParts {
    texts: Vec<String>,
    tool_calls: Vec<ToolCall>,
    tool_outputs: Vec<ToolOutput>,
}

/// Discover top-level OpenCode sessions from a local database file.
pub(crate) fn discover_sessions(db_path: &Path) -> Result<Vec<String>, OpenCodeError> {
    let conn = open_read_only(db_path)?;
    let table = session_table(&conn)?;
    let sql = format!(
        "SELECT id FROM {table} \
         WHERE parent_id IS NULL OR trim(parent_id) = '' \
         ORDER BY time_created ASC, id ASC"
    );
    let mut statement = conn
        .prepare(&sql)
        .map_err(|_| OpenCodeError::new("could not inspect OpenCode sessions"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, Option<String>>(0))
        .map_err(|_| OpenCodeError::new("could not read OpenCode sessions"))?;
    let mut sessions = Vec::new();
    for row in rows {
        let id = row.map_err(|_| OpenCodeError::new("could not read OpenCode sessions"))?;
        if let Some(id) = id
            && !id.trim().is_empty()
        {
            sessions.push(id);
        }
    }
    Ok(sessions)
}

/// Load one session's visible content as a deterministic JSON snapshot.
pub(crate) fn load_snapshot(
    db_path: &Path,
    session_id: &str,
) -> Result<LoadedSnapshot, OpenCodeError> {
    let mut conn = open_read_only(db_path)?;
    let table = session_table(&conn)?;
    let has_parts = table_exists(&conn, "session_part")?;
    let tx = conn
        .transaction()
        .map_err(|_| OpenCodeError::new("could not read OpenCode database snapshot"))?;

    let session_sql = format!(
        "SELECT id, title, directory, model, version, time_created, time_updated \
         FROM {table} WHERE id = ?1"
    );
    let row = tx
        .query_row(&session_sql, params![session_id], |row| {
            Ok(SessionRow {
                id: row.get(0)?,
                title: row.get(1)?,
                directory: row.get(2)?,
                model: row.get(3)?,
                version: row.get(4)?,
                time_created: row.get(5)?,
                time_updated: row.get(6)?,
            })
        })
        .optional()
        .map_err(|_| OpenCodeError::new("could not read OpenCode session"))?
        .ok_or_else(|| OpenCodeError::new("OpenCode session not found"))?;

    let messages_sql = "SELECT id, type, data, time_updated FROM session_message \
                        WHERE session_id = ?1 ORDER BY seq ASC, id ASC";
    let mut max_activity_ms = u64::try_from(row.time_updated).unwrap_or(0);
    let message_rows = {
        let mut statement = tx
            .prepare(messages_sql)
            .map_err(|_| OpenCodeError::new("could not inspect OpenCode messages"))?;
        let rows = statement
            .query_map(params![session_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .map_err(|_| OpenCodeError::new("could not read OpenCode messages"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| OpenCodeError::new("could not read OpenCode messages"))?
    };
    for (_, _, _, updated_at) in &message_rows {
        max_activity_ms = max_activity_ms.max(u64::try_from(*updated_at).unwrap_or(0));
    }

    let mut parts_by_message = HashMap::<String, Vec<StoredPart>>::new();
    let mut total_parts = 0usize;
    if has_parts {
        let parts_sql = "SELECT p.message_id, p.type, p.call_id, p.data, p.time_updated \
                         FROM session_part p JOIN session_message m ON m.id = p.message_id \
                         WHERE p.session_id = ?1 ORDER BY m.seq ASC, p.ordinal ASC";
        let mut statement = tx
            .prepare(parts_sql)
            .map_err(|_| OpenCodeError::new("could not inspect OpenCode content parts"))?;
        let rows = statement
            .query_map(params![session_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(|_| OpenCodeError::new("could not read OpenCode content parts"))?;
        for row in rows {
            let (message_id, part_type, call_id, data, updated_at) =
                row.map_err(|_| OpenCodeError::new("could not read OpenCode content parts"))?;
            max_activity_ms = max_activity_ms.max(u64::try_from(updated_at).unwrap_or(0));
            total_parts += 1;
            parts_by_message
                .entry(message_id)
                .or_default()
                .push(StoredPart {
                    part_type,
                    call_id,
                    data,
                });
        }
    }

    let mut skipped_by_reason = BTreeMap::<String, usize>::new();
    let mut messages = Vec::new();
    let records_read = message_rows.len() + total_parts;

    for (message_id, message_type, raw_data, _) in message_rows {
        let data: Value = serde_json::from_str(&raw_data)
            .map_err(|_| OpenCodeError::new("malformed OpenCode message record"))?;
        let Some(object) = data.as_object() else {
            return Err(OpenCodeError::new("malformed OpenCode message record"));
        };
        match message_type.as_str() {
            "user" => {
                let text = object
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                let attachment_count = object
                    .get("files")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0);
                if attachment_count > 0 {
                    bump(
                        &mut skipped_by_reason,
                        "binary attachments omitted",
                        attachment_count,
                    );
                }
                if text.is_empty() {
                    bump(&mut skipped_by_reason, "empty messages", 1);
                    continue;
                }
                messages.push(SnapshotMessage {
                    id: Some(message_id),
                    role: "user".into(),
                    content: text.to_string(),
                    tool_calls: None,
                    tool_outputs: None,
                });
            }
            "assistant" => {
                let mut accumulator = AssistantParts::default();
                if let Some(stored_parts) = parts_by_message.remove(&message_id) {
                    for stored in stored_parts {
                        let part_data: Value = serde_json::from_str(&stored.data)
                            .map_err(|_| OpenCodeError::new("malformed OpenCode content part"))?;
                        let Some(part_object) = part_data.as_object() else {
                            bump(&mut skipped_by_reason, "malformed content blocks", 1);
                            continue;
                        };
                        let part_type = part_object
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or(stored.part_type.as_str());
                        extract_part(
                            part_object,
                            part_type,
                            stored.call_id.as_deref(),
                            &mut accumulator,
                            &mut skipped_by_reason,
                        )?;
                    }
                } else if let Some(content) = object.get("content") {
                    match content {
                        Value::Array(items) => {
                            for item in items {
                                let Some(part_object) = item.as_object() else {
                                    bump(&mut skipped_by_reason, "malformed content blocks", 1);
                                    continue;
                                };
                                let part_type = part_object
                                    .get("type")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                extract_part(
                                    part_object,
                                    part_type,
                                    None,
                                    &mut accumulator,
                                    &mut skipped_by_reason,
                                )?;
                            }
                        }
                        Value::String(text) if !text.trim().is_empty() => {
                            accumulator.texts.push(text.trim().to_string());
                        }
                        _ => {}
                    }
                }

                let content = accumulator.texts.join("\n").trim().to_string();
                let tool_calls =
                    (!accumulator.tool_calls.is_empty()).then_some(accumulator.tool_calls);
                let tool_outputs =
                    (!accumulator.tool_outputs.is_empty()).then_some(accumulator.tool_outputs);
                if content.is_empty() && tool_calls.is_none() && tool_outputs.is_none() {
                    bump(&mut skipped_by_reason, "empty messages", 1);
                    continue;
                }
                messages.push(SnapshotMessage {
                    id: Some(message_id),
                    role: "assistant".into(),
                    content,
                    tool_calls,
                    tool_outputs,
                });
            }
            "system" => bump(&mut skipped_by_reason, "system records", 1),
            "synthetic" => bump(&mut skipped_by_reason, "synthetic records", 1),
            "compaction" => bump(&mut skipped_by_reason, "compaction summaries", 1),
            "idle" | "model-switched" | "agent-switched" => {
                bump(&mut skipped_by_reason, "non-message events", 1);
            }
            other => {
                let reason = format!("unsupported message records: {}", safe_label(other));
                bump(&mut skipped_by_reason, &reason, 1);
            }
        }
    }

    let unattached_parts: usize = parts_by_message.values().map(Vec::len).sum();
    if unattached_parts > 0 {
        bump(
            &mut skipped_by_reason,
            "unattached content blocks",
            unattached_parts,
        );
    }

    let (model, provider, variant) = parse_model(row.model.as_deref());
    let snapshot = Snapshot {
        schema: SNAPSHOT_SCHEMA,
        db_path: db_path.to_string_lossy().into_owned(),
        session: SnapshotSession {
            id: row.id,
            title: row
                .title
                .map(|title| title.trim().to_string())
                .filter(|title| !title.is_empty()),
            model,
            provider,
            variant,
            created_at: u64::try_from(row.time_created)
                .ok()
                .filter(|timestamp| *timestamp > 0)
                .map(|timestamp| timestamp / 1000),
            directory: row
                .directory
                .map(|directory| directory.trim().to_string())
                .filter(|directory| !directory.is_empty()),
            version: row
                .version
                .map(|version| version.trim().to_string())
                .filter(|version| !version.is_empty()),
        },
        messages,
        metrics: SnapshotMetrics {
            records_read,
            malformed_records: 0,
            skipped_by_reason,
        },
    };
    let bytes = serde_json::to_vec(&snapshot)
        .map_err(|_| OpenCodeError::new("could not encode OpenCode snapshot"))?;
    Ok(LoadedSnapshot {
        bytes,
        modified_at_ms: max_activity_ms,
    })
}

/// Parse a canonical OpenCode snapshot produced by [`load_snapshot`].
pub(crate) fn parse_snapshot(bytes: &[u8]) -> Result<OpenCodeOutcome, OpenCodeError> {
    let snapshot: Snapshot = serde_json::from_slice(bytes)
        .map_err(|_| OpenCodeError::new("malformed OpenCode snapshot"))?;
    if snapshot.schema != SNAPSHOT_SCHEMA {
        return Ok(OpenCodeOutcome::Unsupported(format!(
            "unsupported OpenCode snapshot schema: {}",
            snapshot.schema
        )));
    }
    if snapshot.session.id.trim().is_empty() {
        return Err(OpenCodeError::new("OpenCode session id is missing"));
    }
    let mut messages = Vec::new();
    for message in snapshot.messages {
        let role = match message.role.as_str() {
            "user" => MessageRole::User,
            "assistant" => MessageRole::Model,
            _ => return Err(OpenCodeError::new("unsupported OpenCode message role")),
        };
        let content = message.content.trim().to_string();
        let tool_calls = message.tool_calls.filter(|calls| !calls.is_empty());
        let tool_outputs = message.tool_outputs.filter(|outputs| !outputs.is_empty());
        if content.is_empty() && tool_calls.is_none() && tool_outputs.is_none() {
            continue;
        }
        messages.push(MessageV1 {
            role,
            content,
            tool_calls,
            tool_outputs,
            id: message.id,
            parent_id: None,
            metadata_json: String::new(),
        });
    }
    if messages.is_empty() {
        let empty = if snapshot.metrics.records_read == 0 {
            OpenCodeEmpty::Empty
        } else {
            OpenCodeEmpty::NoVisibleConversationRecords
        };
        return Ok(OpenCodeOutcome::Empty(empty));
    }
    Ok(OpenCodeOutcome::Session(Box::new(OpenCodeSession {
        source_id: snapshot.session.id,
        title: snapshot.session.title,
        model: snapshot.session.model,
        provider: snapshot.session.provider,
        variant: snapshot.session.variant,
        cwd: snapshot.session.directory,
        version: snapshot.session.version,
        db_path: snapshot.db_path,
        created_at: snapshot.session.created_at,
        messages,
        records_read: snapshot.metrics.records_read,
        malformed_records: snapshot.metrics.malformed_records,
        skipped_by_reason: snapshot.metrics.skipped_by_reason,
    })))
}

fn open_read_only(db_path: &Path) -> Result<Connection, OpenCodeError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags)
        .map_err(|_| OpenCodeError::new("could not open OpenCode database"))?;
    conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))
        .map_err(|_| OpenCodeError::new("could not configure OpenCode database read"))?;
    Ok(conn)
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, OpenCodeError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        params![name],
        |row| row.get::<_, i64>(0),
    )
    .map(|found| found != 0)
    .map_err(|_| OpenCodeError::new("could not inspect OpenCode database schema"))
}

fn session_table(conn: &Connection) -> Result<&'static str, OpenCodeError> {
    if table_exists(conn, "session_v2")? {
        return Ok("session_v2");
    }
    if table_exists(conn, "session")? {
        return Ok("session");
    }
    Err(OpenCodeError::new(
        "unsupported OpenCode database: session tables missing",
    ))
}

fn parse_model(raw: Option<&str>) -> (Option<String>, Option<String>, Option<String>) {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return (None, None, None);
    };
    if let Ok(Value::Object(object)) = serde_json::from_str::<Value>(raw) {
        let string = |keys: &[&str]| {
            keys.iter().find_map(|key| {
                object
                    .get(*key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            })
        };
        return (
            string(&["id", "model"]),
            string(&["providerID", "provider"]),
            string(&["variant"]),
        );
    }
    if let Ok(Value::String(model)) = serde_json::from_str::<Value>(raw) {
        return (
            Some(model)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            None,
            None,
        );
    }
    (Some(raw.to_string()), None, None)
}

fn extract_part(
    part: &Map<String, Value>,
    part_type: &str,
    fallback_call_id: Option<&str>,
    accumulator: &mut AssistantParts,
    skipped: &mut BTreeMap<String, usize>,
) -> Result<(), OpenCodeError> {
    match part_type {
        "text" => {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                let text = text.trim();
                if !text.is_empty() {
                    accumulator.texts.push(text.to_string());
                }
            }
        }
        "reasoning" => bump(skipped, "opaque reasoning", 1),
        "tool" => extract_tool_part(part, fallback_call_id, accumulator, skipped)?,
        "" => bump(skipped, "malformed content blocks", 1),
        other => {
            let reason = format!("unsupported content blocks: {}", safe_label(other));
            bump(skipped, &reason, 1);
        }
    }
    Ok(())
}

fn extract_tool_part(
    part: &Map<String, Value>,
    fallback_call_id: Option<&str>,
    accumulator: &mut AssistantParts,
    skipped: &mut BTreeMap<String, usize>,
) -> Result<(), OpenCodeError> {
    let Some(name) = part
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
    else {
        bump(skipped, "malformed content blocks", 1);
        return Ok(());
    };
    let call_id = part
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| fallback_call_id.map(str::to_string));
    let state = part.get("state").and_then(Value::as_object);
    let input = state
        .and_then(|state| state.get("input"))
        .or_else(|| part.get("input"));
    let arguments = match input {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(value)) => value.clone(),
        Some(value) => serde_json::to_string(value)
            .map_err(|_| OpenCodeError::new("malformed OpenCode tool arguments"))?,
    };

    let mut output_parts = Vec::new();
    if let Some(content) = state
        .and_then(|state| state.get("content"))
        .or_else(|| part.get("content"))
    {
        append_tool_content(content, &mut output_parts, skipped);
    }
    if output_parts.is_empty() {
        if let Some(message) = state
            .and_then(|state| state.get("error"))
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .or_else(|| {
                part.get("error")
                    .and_then(|error| error.get("message"))
                    .and_then(Value::as_str)
            })
        {
            output_parts.push(format!("Error: {message}"));
        } else if let Some(output) = state
            .and_then(|state| state.get("metadata"))
            .and_then(|metadata| metadata.get("output"))
            .and_then(Value::as_str)
            .filter(|output| !output.trim().is_empty())
        {
            output_parts.push(output.to_string());
        }
    }
    let output = output_parts.join("\n").trim().to_string();
    accumulator.tool_calls.push(ToolCall {
        name: name.to_string(),
        arguments,
        id: call_id.clone(),
    });
    if !output.is_empty() {
        accumulator.tool_outputs.push(ToolOutput {
            tool_call_id: call_id,
            content: output,
        });
    }
    Ok(())
}

fn append_tool_content(
    content: &Value,
    output_parts: &mut Vec<String>,
    skipped: &mut BTreeMap<String, usize>,
) {
    match content {
        Value::String(text) => {
            if !text.trim().is_empty() {
                output_parts.push(text.clone());
            }
        }
        Value::Array(items) => {
            for item in items {
                append_tool_content_item(item, output_parts, skipped);
            }
        }
        Value::Object(_) => append_tool_content_item(content, output_parts, skipped),
        _ => {}
    }
}

fn append_tool_content_item(
    item: &Value,
    output_parts: &mut Vec<String>,
    skipped: &mut BTreeMap<String, usize>,
) {
    if let Some(text) = item.as_str() {
        if !text.trim().is_empty() {
            output_parts.push(text.to_string());
        }
        return;
    }
    let Some(object) = item.as_object() else {
        return;
    };
    let kind = object.get("type").and_then(Value::as_str).unwrap_or("text");
    match kind {
        "text" => {
            if let Some(text) = object.get("text").and_then(Value::as_str)
                && !text.trim().is_empty()
            {
                output_parts.push(text.to_string());
            }
        }
        "file" => {
            let mime = object
                .get("mime")
                .and_then(Value::as_str)
                .filter(|mime| !mime.trim().is_empty())
                .unwrap_or("file");
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty() && !name.contains('\n') && name.len() <= 512);
            let label = match name {
                Some(name) => format!("[file: {name} ({mime})]"),
                None => format!("[file: {mime}]"),
            };
            output_parts.push(label);
            bump(skipped, "binary attachments omitted", 1);
        }
        "thinking" | "reasoning" => bump(skipped, "opaque reasoning", 1),
        other => {
            let reason = format!("unsupported tool content blocks: {}", safe_label(other));
            bump(skipped, &reason, 1);
            output_parts.push(format!("[{}]", safe_label(other)));
        }
    }
}

fn bump(skipped: &mut BTreeMap<String, usize>, reason: &str, count: usize) {
    if count == 0 {
        return;
    }
    *skipped.entry(reason.to_string()).or_default() += count;
}

fn safe_label(label: &str) -> String {
    let mut safe = String::new();
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '/' | '.') {
            safe.push(ch);
        } else {
            safe.push('_');
        }
        if safe.len() >= 64 {
            break;
        }
    }
    if safe.is_empty() {
        "unknown".to_string()
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    fn create_db(parts_table: bool) -> (TempDir, std::path::PathBuf) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("opencode.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE session_v2 (
                id TEXT PRIMARY KEY,
                parent_id TEXT,
                title TEXT,
                directory TEXT,
                model TEXT,
                version TEXT,
                time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL
            );
            CREATE TABLE session_message (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                type TEXT NOT NULL,
                seq INTEGER NOT NULL,
                data TEXT NOT NULL,
                time_updated INTEGER NOT NULL
            );
            "#,
        )
        .unwrap();
        if parts_table {
            conn.execute_batch(
                r#"
                CREATE TABLE session_part (
                    message_id TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    ordinal INTEGER NOT NULL,
                    type TEXT NOT NULL,
                    call_id TEXT,
                    data TEXT NOT NULL,
                    time_updated INTEGER NOT NULL,
                    PRIMARY KEY (message_id, ordinal)
                );
                "#,
            )
            .unwrap();
        }
        (dir, path)
    }

    fn insert_session(
        conn: &Connection,
        id: &str,
        parent_id: Option<&str>,
        title: &str,
        updated: i64,
    ) {
        conn.execute(
            "INSERT INTO session_v2 (id, parent_id, title, directory, model, version, time_created, time_updated) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                parent_id,
                title,
                "/workspace/vimthread",
                json!({"id": "deepseek-v4.1-flash", "providerID": "opencode-go", "variant": "max"})
                    .to_string(),
                "2.6.7",
                1798577239076i64,
                updated
            ],
        )
        .unwrap();
    }

    fn insert_message(
        conn: &Connection,
        id: &str,
        session: &str,
        kind: &str,
        seq: i64,
        data: Value,
    ) {
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, data, time_updated) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                session,
                kind,
                seq,
                data.to_string(),
                1798579000000i64 + seq
            ],
        )
        .unwrap();
    }

    #[test]
    fn discovers_only_top_level_sessions() {
        let (_dir, path) = create_db(true);
        let conn = Connection::open(&path).unwrap();
        insert_session(&conn, "ses_top", None, "Top level", 10);
        insert_session(
            &conn,
            "ses_child",
            Some("ses_top"),
            "Explore (@explore subagent)",
            20,
        );
        drop(conn);
        assert_eq!(
            discover_sessions(&path).unwrap(),
            vec!["ses_top".to_string()]
        );
    }

    #[test]
    fn snapshot_extracts_visible_content_and_excludes_private_payloads() {
        let (_dir, path) = create_db(true);
        let conn = Connection::open(&path).unwrap();
        insert_session(
            &conn,
            "ses_test",
            None,
            "Continue prior ChatGPT conversation",
            1798579021152,
        );
        insert_message(
            &conn,
            "msg_user",
            "ses_test",
            "user",
            0,
            json!({
                "text": "visible user question",
                "files": [{"data": "BASE64 USER SECRET", "mime": "image/png"}]
            }),
        );
        let assistant = json!({
            "model": {"id": "deepseek-v4.1-flash", "providerID": "opencode-go"},
            "content": []
        });
        insert_message(
            &conn,
            "msg_assistant",
            "ses_test",
            "assistant",
            1,
            assistant,
        );
        insert_message(
            &conn,
            "msg_system",
            "ses_test",
            "system",
            2,
            json!({"text": "SYSTEM SECRET CANARY"}),
        );
        insert_message(
            &conn,
            "msg_idle",
            "ses_test",
            "idle",
            3,
            json!({"outcome": "succeeded"}),
        );
        let part_rows = [
            (
                "msg_assistant",
                0,
                "reasoning",
                None,
                json!({"type": "reasoning", "text": "REASONING SECRET CANARY"}),
            ),
            (
                "msg_assistant",
                1,
                "text",
                None,
                json!({"type": "text", "text": "visible assistant answer"}),
            ),
            (
                "msg_assistant",
                2,
                "tool",
                Some("call_1"),
                json!({
                    "type": "tool",
                    "id": "call_1",
                    "name": "shell",
                    "state": {
                        "status": "completed",
                        "input": {"command": "pwd"},
                        "content": [
                            {"type": "text", "text": "visible tool output"},
                            {"type": "file", "mime": "image/png", "name": "/tmp/shot.png", "uri": "data:image/png;base64,BASE64 FILE SECRET"}
                        ]
                    }
                }),
            ),
            (
                "msg_assistant",
                3,
                "tool",
                Some("call_2"),
                json!({
                    "type": "tool",
                    "id": "call_2",
                    "name": "webfetch",
                    "state": {
                        "status": "error",
                        "input": {"url": "https://example.invalid"},
                        "error": {"type": "unknown", "message": "tool failed safely"}
                    }
                }),
            ),
        ];
        for (message, ordinal, kind, call_id, data) in part_rows {
            conn.execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, data, time_updated) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    message,
                    "ses_test",
                    ordinal,
                    kind,
                    call_id,
                    data.to_string(),
                    1798579010000i64 + i64::from(ordinal)
                ],
            )
            .unwrap();
        }
        drop(conn);

        let loaded = load_snapshot(&path, "ses_test").unwrap();
        assert_eq!(loaded.modified_at_ms, 1798579021152);
        let snapshot_text = String::from_utf8(loaded.bytes.clone()).unwrap();
        for hidden in [
            "REASONING SECRET CANARY",
            "SYSTEM SECRET CANARY",
            "BASE64 USER SECRET",
            "BASE64 FILE SECRET",
        ] {
            assert!(!snapshot_text.contains(hidden), "leaked {hidden}");
        }
        let outcome = parse_snapshot(&loaded.bytes).unwrap();
        let OpenCodeOutcome::Session(session) = outcome else {
            panic!("expected session outcome");
        };
        assert_eq!(session.source_id, "ses_test");
        assert_eq!(
            session.title.as_deref(),
            Some("Continue prior ChatGPT conversation")
        );
        assert_eq!(session.model.as_deref(), Some("deepseek-v4.1-flash"));
        assert_eq!(session.provider.as_deref(), Some("opencode-go"));
        assert_eq!(session.variant.as_deref(), Some("max"));
        assert_eq!(session.cwd.as_deref(), Some("/workspace/vimthread"));
        assert_eq!(session.version.as_deref(), Some("2.6.7"));
        assert_eq!(session.created_at, Some(1798577239));
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[0].role, MessageRole::User);
        assert_eq!(session.messages[0].content, "visible user question");
        assert_eq!(session.messages[1].role, MessageRole::Model);
        assert_eq!(session.messages[1].content, "visible assistant answer");
        let calls = session.messages[1].tool_calls.as_ref().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "shell");
        assert_eq!(calls[0].arguments, r#"{"command":"pwd"}"#);
        assert_eq!(calls[0].id.as_deref(), Some("call_1"));
        let outputs = session.messages[1].tool_outputs.as_ref().unwrap();
        assert!(outputs[0].content.contains("visible tool output"));
        assert!(
            outputs[0]
                .content
                .contains("[file: /tmp/shot.png (image/png)]")
        );
        assert_eq!(outputs[1].content, "Error: tool failed safely");
        assert_eq!(session.skipped_by_reason["opaque reasoning"], 1);
        assert_eq!(session.skipped_by_reason["binary attachments omitted"], 2);
        assert_eq!(session.skipped_by_reason["system records"], 1);
        assert_eq!(session.skipped_by_reason["non-message events"], 1);
    }

    #[test]
    fn falls_back_to_embedded_content_arrays_and_legacy_session_table() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("opencode-tui-v2.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE session (
                id TEXT PRIMARY KEY,
                parent_id TEXT,
                title TEXT,
                directory TEXT,
                model TEXT,
                version TEXT,
                time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL
            );
            CREATE TABLE session_message (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                type TEXT NOT NULL,
                seq INTEGER NOT NULL,
                data TEXT NOT NULL,
                time_updated INTEGER NOT NULL
            );
            INSERT INTO session VALUES ('ses_legacy', NULL, 'Legacy session', '/tmp/project', '{"id":"old-model","providerID":"opencode-go"}', '2.4.0', 1784654059504, 1784654582818);
            "#,
        )
        .unwrap();
        insert_message(
            &conn,
            "m1",
            "ses_legacy",
            "user",
            0,
            json!({"text": "legacy user"}),
        );
        insert_message(
            &conn,
            "m2",
            "ses_legacy",
            "assistant",
            1,
            json!({
                "content": [
                    {"type": "reasoning", "text": "LEGACY REASONING SECRET"},
                    {"type": "text", "text": "legacy answer"},
                    {"type": "tool", "name": "bash", "state": {"status": "completed", "input": {"command": "ls"}, "content": [{"type": "text", "text": "file-a"}]}}
                ]
            }),
        );
        drop(conn);

        assert_eq!(
            discover_sessions(&path).unwrap(),
            vec!["ses_legacy".to_string()]
        );
        let loaded = load_snapshot(&path, "ses_legacy").unwrap();
        assert!(!String::from_utf8_lossy(&loaded.bytes).contains("LEGACY REASONING SECRET"));
        let OpenCodeOutcome::Session(session) = parse_snapshot(&loaded.bytes).unwrap() else {
            panic!("expected session");
        };
        assert_eq!(session.model.as_deref(), Some("old-model"));
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[1].content, "legacy answer");
        assert_eq!(
            session.messages[1].tool_calls.as_ref().unwrap()[0].name,
            "bash"
        );
        assert_eq!(
            session.messages[1].tool_outputs.as_ref().unwrap()[0].content,
            "file-a"
        );
    }

    #[test]
    fn rejects_malformed_and_unsupported_snapshots() {
        assert!(parse_snapshot(b"not json").is_err());
        let unsupported = serde_json::to_vec(&json!({
            "schema": 99,
            "db_path": "x",
            "session": {"id": "ses_x"},
            "messages": [],
            "metrics": {"records_read": 0, "malformed_records": 0, "skipped_by_reason": {}}
        }))
        .unwrap();
        assert!(matches!(
            parse_snapshot(&unsupported).unwrap(),
            OpenCodeOutcome::Unsupported(_)
        ));
        let empty = serde_json::to_vec(&json!({
            "schema": 1,
            "db_path": "x",
            "session": {"id": "ses_x"},
            "messages": [],
            "metrics": {"records_read": 0, "malformed_records": 0, "skipped_by_reason": {}}
        }))
        .unwrap();
        assert!(matches!(
            parse_snapshot(&empty).unwrap(),
            OpenCodeOutcome::Empty(OpenCodeEmpty::Empty)
        ));
    }

    #[test]
    fn missing_session_is_an_error() {
        let (_dir, path) = create_db(true);
        assert!(load_snapshot(&path, "ses_missing").is_err());
    }
}
