//! What Claude Code writes, as types. It changes this without notice, so every field may be
//! missing, and one that holds something else than it did counts as missing instead of making the
//! rest unreadable. What cannot go on without a field says so where it uses it.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::loose::{object, object_read, objects, objects_read, plain};

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Assistant,
    RateLimitEvent,
    Result,
    System,
    User,
    #[serde(other)]
    Other,
}

/// One line of a session, as a headless one prints it or as Claude Code saves it.
#[derive(Deserialize)]
pub struct Event {
    #[serde(default, rename = "type", deserialize_with = "plain")]
    pub kind: Option<EventKind>,
    #[serde(default, deserialize_with = "plain")]
    pub subtype: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub session_id: Option<String>,
    #[serde(default, deserialize_with = "object")]
    pub message: Option<EventMessage>,
    #[serde(default, rename = "isSidechain", deserialize_with = "plain")]
    pub is_sidechain: Option<bool>,
    #[serde(default)]
    pub parent_tool_use_id: Option<Value>,

    #[serde(default, deserialize_with = "plain")]
    pub result: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub is_error: Option<bool>,
    #[serde(default, deserialize_with = "object")]
    pub usage: Option<TokenUsage>,

    #[serde(default, rename = "permissionMode", deserialize_with = "plain")]
    pub permission_mode: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub tools: Option<Vec<String>>,
    #[serde(default, deserialize_with = "plain")]
    pub slash_commands: Option<Vec<Value>>,
    /// That it is there at all tells how the session started.
    #[serde(default)]
    pub memory_paths: Option<Value>,

    #[serde(default, deserialize_with = "object")]
    pub rate_limit_info: Option<RateLimit>,
}

impl Event {
    pub fn is_opening(&self) -> bool {
        self.kind == Some(EventKind::System) && self.subtype.as_deref() == Some("init")
    }

    pub fn content(&self) -> &Content {
        self.message.as_ref().map_or(&Content::None, |m| &m.content)
    }

    pub fn into_blocks(self) -> Vec<Block> {
        match self.message.unwrap_or_default().content {
            Content::Blocks(blocks) => blocks,
            Content::Text(_) | Content::None => Vec::new(),
        }
    }
}

#[derive(Deserialize, Default)]
pub struct EventMessage {
    #[serde(default, deserialize_with = "plain")]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub model: Option<String>,
    #[serde(default, deserialize_with = "object")]
    pub usage: Option<TokenUsage>,
    #[serde(default)]
    pub content: Content,
}

#[derive(Deserialize, Default)]
#[serde(from = "Value")]
pub enum Content {
    #[default]
    None,
    Text(String),
    Blocks(Vec<Block>),
}

impl From<Value> for Content {
    fn from(value: Value) -> Content {
        match value {
            Value::String(text) => Content::Text(text),
            Value::Array(items) => Content::Blocks(objects_read(items)),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => Content::None,
        }
    }
}

impl Content {
    pub fn blocks(&self) -> &[Block] {
        match self {
            Content::Blocks(blocks) => blocks,
            Content::Text(_) | Content::None => &[],
        }
    }

    pub fn first_text(&self) -> Option<&str> {
        match self {
            Content::Text(text) => Some(text),
            Content::Blocks(blocks) => blocks.first()?.text.as_deref(),
            Content::None => None,
        }
    }

    pub fn whole_text(&self) -> String {
        match self {
            Content::Text(text) => text.clone(),
            Content::Blocks(blocks) => blocks
                .iter()
                .filter_map(|block| block.text.as_deref())
                .collect::<Vec<_>>()
                .join(" "),
            Content::None => String::new(),
        }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Text,
    ToolResult,
    ToolUse,
    #[serde(other)]
    Other,
}

#[derive(Deserialize, Default)]
pub struct Block {
    #[serde(default, rename = "type", deserialize_with = "plain")]
    pub kind: Option<BlockKind>,
    #[serde(default, deserialize_with = "plain")]
    pub text: Option<String>,

    #[serde(default, deserialize_with = "plain")]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub name: Option<String>,
    #[serde(default)]
    pub input: Value,

    #[serde(default, deserialize_with = "plain")]
    pub tool_use_id: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub is_error: Option<bool>,
    #[serde(default)]
    pub content: Content,
}

#[derive(Deserialize)]
pub struct TokenUsage {
    #[serde(default, rename = "input_tokens", deserialize_with = "plain")]
    pub input: Option<u64>,
    #[serde(default, rename = "output_tokens", deserialize_with = "plain")]
    pub output: Option<u64>,
    #[serde(
        default,
        rename = "cache_read_input_tokens",
        deserialize_with = "plain"
    )]
    pub cache_read: Option<u64>,
    #[serde(
        default,
        rename = "cache_creation_input_tokens",
        deserialize_with = "plain"
    )]
    pub cache_write: Option<u64>,
}

#[derive(Deserialize)]
pub struct MemoryPaths {
    #[serde(default, deserialize_with = "plain")]
    pub auto: Option<PathBuf>,
}

#[derive(Deserialize)]
pub struct RateLimit {
    #[serde(default, deserialize_with = "plain")]
    pub status: Option<String>,
    #[serde(default, rename = "resetsAt", deserialize_with = "plain")]
    pub resets_at: Option<i64>,
}

/// The fields `ns` looks at in the input of any of Claude Code's own tools.
#[derive(Deserialize, Default)]
pub struct ToolInput {
    #[serde(default, deserialize_with = "plain")]
    pub command: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub file_path: Option<String>,
    #[serde(default, rename = "filePath", deserialize_with = "plain")]
    pub file_path_camel: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub notebook_path: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub path: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub pattern: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub skill: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub url: Option<String>,
}

impl ToolInput {
    pub fn read(input: &Value) -> ToolInput {
        object_read(input.clone()).unwrap_or_default()
    }
}

/// How a tool that merges a change request is told to do it. The tool is not Claude Code's own.
#[derive(Deserialize, Default)]
pub struct MergeInput {
    #[serde(default)]
    pub auto: Option<Value>,
    #[serde(default)]
    pub stack: Option<Value>,
    #[serde(default, rename = "expectedHeadSha", deserialize_with = "plain")]
    pub expected_head_sha: Option<String>,
}

impl MergeInput {
    pub fn read(input: &Value) -> MergeInput {
        object_read(input.clone()).unwrap_or_default()
    }
}

/// What a tool that posts on a forge is told to post. The tool is not Claude Code's own.
#[derive(Deserialize, Default)]
pub struct PostInput {
    #[serde(default, deserialize_with = "plain")]
    pub body: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub comments: Option<Vec<Value>>,
}

impl PostInput {
    pub fn read(input: &Value) -> PostInput {
        object_read(input.clone()).unwrap_or_default()
    }
}

/// What a hook gets on stdin.
#[derive(Deserialize)]
pub struct HookInput {
    #[serde(default, deserialize_with = "plain")]
    pub session_id: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub transcript_path: Option<PathBuf>,
    #[serde(default, deserialize_with = "plain")]
    pub cwd: Option<PathBuf>,
    #[serde(default, deserialize_with = "plain")]
    pub permission_mode: Option<String>,
    /// That it is there at all tells a subagent.
    #[serde(default)]
    pub agent_id: Option<Value>,
    #[serde(default, deserialize_with = "plain")]
    pub prompt: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub tool_input: Value,
    /// An older version does not list them.
    #[serde(default, deserialize_with = "objects")]
    pub background_tasks: Vec<BackgroundTask>,
}

#[derive(Deserialize, Default)]
pub struct BackgroundTask {
    #[serde(default, rename = "type", deserialize_with = "plain")]
    pub kind: Option<BackgroundKind>,
    #[serde(default, deserialize_with = "plain")]
    pub command: Option<String>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundKind {
    Monitor,
    Shell,
    Subagent,
    Workflow,
    #[serde(other)]
    Other,
}

/// The file Claude Code keeps of a session while it runs.
#[derive(Deserialize)]
pub struct RunningSession {
    #[serde(default, rename = "sessionId", deserialize_with = "plain")]
    pub session_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loose::parse;

    fn event(raw: &str) -> Event {
        parse(raw).unwrap()
    }

    #[test]
    fn a_field_that_holds_something_else_counts_as_missing_and_the_rest_is_read() {
        let read = event(
            r#"{"type":"result","result":7,"is_error":"yes","usage":[1,2],"message":["id"],
                "tools":["Read",1],"session_id":"s","session_id":"t","new":{"a":1}}"#,
        );
        assert!(read.kind == Some(EventKind::Result));
        assert_eq!(read.result, None);
        assert_eq!(read.is_error, None);
        assert!(read.usage.is_none() && read.message.is_none());
        assert_eq!(read.tools, None);
        assert_eq!(read.session_id.as_deref(), Some("t"));
    }

    #[test]
    fn a_kind_ns_does_not_know_is_told_from_none() {
        assert!(event(r#"{"type":"new_kind"}"#).kind == Some(EventKind::Other));
        assert!(event(r#"{"type":1}"#).kind.is_none());
        assert!(event("{}").kind.is_none());
        assert!(parse::<Event>(r#"["result"]"#).is_none());
    }

    #[test]
    fn a_block_that_is_no_object_keeps_its_place() {
        let read = event(r#"{"message":{"content":["x",{"type":"text","text":"y"}]}}"#);
        assert_eq!(read.content().first_text(), None);
        assert_eq!(read.content().whole_text(), "y");
        assert_eq!(read.into_blocks().len(), 2);
    }
}
