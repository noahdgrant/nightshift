//! The event stream a headless `claude` session prints, one JSON event per line.

use std::path::PathBuf;

use serde_json::Value;

use crate::harness::{Kinds, Message, Tokens, Usage};

/// The longest a tool call's input or a tool result is shown.
const SHORT: usize = 200;

/// The text of the stream's final `result` event. `None` when the stream has none: the session
/// died before it finished.
pub fn result_find(raw: &str) -> Option<String> {
    raw.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .rfind(|event| event["type"] == "result")
        .and_then(|event| event["result"].as_str().map(String::from))
}

/// Whether the stream's result says the session ended in an error, such as a prompt the model
/// refuses for its length. `claude` can exit cleanly after one.
pub fn result_errored(raw: &str) -> bool {
    raw.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .rfind(|event| event["type"] == "result")
        .is_some_and(|event| event["is_error"] == true)
}

/// Whether the saved session in `raw` holds the mark `claude` leaves where a person interrupted it,
/// as a message of its own. No hook runs then that every version has. The text of a mark within
/// another message, as when a session reads this file, is not one.
pub fn interrupted(raw: &str) -> bool {
    const MARK: &str = "[Request interrupted by user";
    raw.lines()
        .filter(|line| line.contains(MARK))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|event| {
            let content = &event["message"]["content"];
            let text = content.as_str().or_else(|| content[0]["text"].as_str());
            event["type"] == "user"
                && event["isSidechain"] != true
                && text.is_some_and(|text| text.starts_with(MARK))
        })
}

/// Whether the saved session in `raw` called the skill `skill`, read its file or was given it by a
/// person who typed its name. `None` when `raw` holds no event, for then nothing is known.
pub fn skill_loaded(raw: &str, skill: &str) -> Option<bool> {
    let is_event = |line: &str| {
        serde_json::from_str::<Value>(line).is_ok_and(|event| event["type"].is_string())
    };
    if !raw.lines().any(is_event) {
        return None;
    }
    let typed = format!("<command-name>/{skill}</command-name>");
    let file = format!("/{skill}/SKILL.md");
    let called = |block: &Value| {
        let input = &block["input"];
        block["type"] == "tool_use"
            && match block["name"].as_str() {
                Some("Skill") => input["skill"] == skill,
                Some("Read") => input["file_path"]
                    .as_str()
                    .is_some_and(|path| path.ends_with(&file)),
                Some(_) | None => false,
            }
    };
    let events = raw
        .lines()
        .filter(|line| line.contains(skill))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok());
    Some(events.into_iter().any(|event| {
        let content = &event["message"]["content"];
        match event["type"].as_str() {
            Some("assistant") => content.as_array().is_some_and(|b| b.iter().any(called)),
            Some("user") => {
                let text = content.as_str().or_else(|| content[0]["text"].as_str());
                // The harness writes these marks at the start of the message.
                text.is_some_and(|text| text.starts_with("<command-") && text.contains(&typed))
            }
            Some(_) | None => false,
        }
    }))
}

/// What the event that opens a session says of it.
pub struct Opening {
    /// The permission mode it started in, `None` when the event does not say.
    pub mode: Option<String>,
    /// The tools it was given, `None` when the event does not say.
    pub tools: Option<Vec<String>>,
    /// Whether it has the auto memory of the repository.
    pub remembers: bool,
    /// Where that memory is, when the event says.
    pub memory: Option<PathBuf>,
    /// The session's id.
    pub session: Option<String>,
}

/// The opening of the session, when `line` is the event that says it. Events of the hooks that run
/// as a session starts come before it.
pub fn opening_find(line: &[u8]) -> Option<Opening> {
    let event: Value = serde_json::from_slice(line).ok()?;
    (event["type"] == "system" && event["subtype"] == "init").then(|| Opening {
        mode: event["permissionMode"].as_str().map(String::from),
        tools: event["tools"].as_array().and_then(|tools| {
            tools
                .iter()
                .map(|tool| tool.as_str().map(String::from))
                .collect()
        }),
        remembers: !event["memory_paths"].is_null(),
        memory: event["memory_paths"]["auto"].as_str().map(PathBuf::from),
        session: event["session_id"].as_str().map(String::from),
    })
}

/// The id of the session the stream belongs to. `None` when no event names one.
pub fn session_find(raw: &str) -> Option<String> {
    raw.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .rfind(|event| event["session_id"].is_string())
        .and_then(|event| event["session_id"].as_str().map(String::from))
}

/// The four kinds of tokens one `usage` object reports, `None` for a kind it leaves out.
fn usage_kinds(usage: &serde_json::Map<String, Value>) -> Kinds {
    let n = |key: &str| usage.get(key).and_then(Value::as_u64);
    Kinds {
        input: n("input_tokens"),
        output: n("output_tokens"),
        cache_read: n("cache_read_input_tokens"),
        cache_write: n("cache_creation_input_tokens"),
    }
}

/// The model of a stream and its tokens.
struct Totals {
    /// The first model an assistant message names, `None` when none does.
    model: Option<String>,
    /// The session's tokens, `None` when nothing in the stream reports usage.
    tokens: Option<Kinds>,
}

/// The usage of one assistant message, by the message's id.
struct Counted {
    id: Option<String>,
    kinds: Kinds,
}

/// The model of the stream, and its tokens.
///
/// The final `result` event's usage is the session's total. An `assistant` event carries its
/// message's usage from before the message was generated, so its output tokens are a handful; it
/// is counted only for a stream that ends without a `result` usage (killed or out of time). Then
/// a message is printed once for each content block it holds, all with its id, so the last copy
/// of an id is the one counted, and each kind is summed on its own: `None` for a kind that no
/// message reports, which is not the same as a total of 0.
fn totals(raw: &str) -> Totals {
    let events: Vec<Value> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let mut counted: Vec<Counted> = Vec::new();
    let mut model = None;
    for message in events
        .iter()
        .filter(|e| e["type"] == "assistant")
        .map(|e| &e["message"])
    {
        if model.is_none() {
            model = message["model"]
                .as_str()
                .filter(|m| *m != "<synthetic>")
                .map(String::from);
        }
        let Some(usage) = message["usage"].as_object() else {
            continue;
        };
        let kinds = usage_kinds(usage);
        let id = message["id"].as_str().map(String::from);
        match counted.iter_mut().find(|c| id.is_some() && c.id == id) {
            Some(slot) => slot.kinds = kinds,
            None => counted.push(Counted { id, kinds }),
        }
    }
    let result = events
        .iter()
        .rfind(|e| e["type"] == "result")
        .and_then(|e| e["usage"].as_object())
        .map(usage_kinds);
    if result.is_some() {
        return Totals {
            model,
            tokens: result,
        };
    }
    let sum = |f: fn(&Kinds) -> Option<u64>| {
        counted
            .iter()
            .filter_map(|c| f(&c.kinds))
            .fold(None, |sum, n| Some(sum.unwrap_or(0) + n))
    };
    let tokens = (!counted.is_empty()).then(|| Kinds {
        input: sum(|k| k.input),
        output: sum(|k| k.output),
        cache_read: sum(|k| k.cache_read),
        cache_write: sum(|k| k.cache_write),
    });
    Totals { model, tokens }
}

/// The tokens of the stream, each kind `None` when nothing reports it.
pub fn kinds(raw: &str) -> Kinds {
    totals(raw).tokens.unwrap_or_default()
}

/// The model and the tokens of the stream. The model is the first one an assistant message
/// names (`<synthetic>` stands for no model); `None` for what the stream does not say.
pub fn usage(raw: &str) -> Usage {
    let Totals { model, tokens } = totals(raw);
    let tokens = tokens.map(|k| Tokens {
        input: k.input.unwrap_or(0),
        output: k.output.unwrap_or(0),
        cache_read: k.cache_read.unwrap_or(0),
        cache_write: k.cache_write.unwrap_or(0),
    });
    Usage { model, tokens }
}

/// Whether `raw` is a session `ns` can read: one JSON event a line, each with a `type`, as both
/// the stream of a headless session and the file Claude Code saves a session in are.
pub fn readable(raw: &str) -> bool {
    let mut lines = raw.lines().filter(|l| !l.trim().is_empty()).peekable();
    lines.peek().is_some()
        && lines
            .all(|l| serde_json::from_str::<Value>(l).is_ok_and(|event| event["type"].is_string()))
}

/// What the sandbox of the session's commands printed when it could not run one, such as where the
/// system lets no program make one. The session goes on then, with every command failing.
pub fn sandbox_failed(raw: &str) -> Option<String> {
    const FAILED: [&str; 3] = ["bwrap: ", "apply-seccomp: ", "Sandbox is required"];
    let failed = |line: &str| FAILED.iter().any(|start| line.starts_with(start));
    raw.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .flat_map(|e| {
            let blocks = e["message"]["content"].as_array();
            blocks.cloned().unwrap_or_default()
        })
        .filter(|block| block["type"] == "tool_result" && block["is_error"] == true)
        .find_map(|block| {
            let said = result_text(&block["content"]);
            let line = said.lines().find(|line| failed(line));
            line.map(String::from)
        })
}

/// The name of the last tool the assistant calls in one line of the stream, `None` for a line
/// that calls none or is not an event.
pub fn tool_name(line: &[u8]) -> Option<String> {
    let event: Value = serde_json::from_slice(line).ok()?;
    if event["type"] != "assistant" {
        return None;
    }
    event["message"]["content"]
        .as_array()?
        .iter()
        .rfind(|block| block["type"] == "tool_use")
        .and_then(|block| block["name"].as_str().map(String::from))
}

/// The stream's messages, in order: what the agent said, each tool call and each tool result. A
/// line that is not an event, such as the cut-off end of a killed session, is skipped.
pub fn messages(raw: &str) -> Vec<Message> {
    let mut out = Vec::new();
    for event in raw
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        let Some(blocks) = event["message"]["content"].as_array() else {
            continue;
        };
        for block in blocks {
            match block["type"].as_str() {
                Some("text") => {
                    let text = block["text"].as_str().unwrap_or_default().trim();
                    if !text.is_empty() {
                        out.push(Message::Text(text.to_string()));
                    }
                }
                Some("tool_use") => out.push(Message::ToolCall {
                    tool: block["name"].as_str().unwrap_or("?").to_string(),
                    input: block["input"].clone(),
                }),
                Some("tool_result") => {
                    out.push(Message::ToolResult(result_text(&block["content"])));
                }
                _ => {}
            }
        }
    }
    out
}

/// The texts of the session's own assistant messages, in order. A `user` event holds what the
/// session was told, and an event with a parent tool call is a subagent's.
pub fn said_list(raw: &str) -> Vec<String> {
    raw.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|e| e["type"] == "assistant" && e["parent_tool_use_id"].is_null())
        .flat_map(|e| {
            e["message"]["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str().map(String::from))
        .collect()
}

/// The stream as plain text, in order: what the agent said, one line per tool call and the start
/// of each tool result.
pub fn render(raw: &str) -> String {
    let mut out = String::new();
    for message in messages(raw) {
        match message {
            Message::Text(text) => out.push_str(&format!("{text}\n")),
            Message::ToolCall { tool, input } => {
                out.push_str(&format!("> {tool}: {}\n", input_short(&input)));
            }
            Message::ToolResult(text) => out.push_str(&format!("  = {}\n", short(&text))),
        }
    }
    out
}

/// What a tool call is about: the field that names it when there is one, else the whole input.
fn input_short(input: &Value) -> String {
    [
        "command",
        "file_path",
        "pattern",
        "path",
        "url",
        "description",
    ]
    .iter()
    .find_map(|key| input[key].as_str())
    .map(short)
    .unwrap_or_else(|| short(&input.to_string()))
}

/// A tool result is a string, or a list of blocks of which the text ones count.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// `text` on one line, cut to [`SHORT`] characters.
fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(SHORT) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandbox_that_runs_no_command_is_told_from_a_command_that_fails() {
        let result = |failed: bool, said: &str| {
            let content = serde_json::json!([
                { "type": "tool_result", "tool_use_id": "t", "is_error": failed, "content": said }
            ]);
            let event = serde_json::json!({ "type": "user", "message": { "content": content } });
            sandbox_failed(&event.to_string())
        };
        // As claude 2.1.346 gives it on Ubuntu with its AppArmor profile for bwrap.
        let seccomp = "apply-seccomp: write /proc/self/setgroups: Permission denied";
        assert_eq!(
            result(true, &format!("Exit code 1\n{seccomp}")).as_deref(),
            Some(seccomp)
        );
        assert!(result(
            true,
            "Exit code 1\nbwrap: setting up uid map: Permission denied"
        )
        .is_some());
        assert_eq!(result(true, "Exit code 1\ncat: x: Permission denied"), None);
        assert_eq!(result(false, seccomp), None);
    }

    const SESSION: &str = r#"{"type":"system","subtype":"init"}
{"type":"assistant","message":{"content":[{"type":"text","text":"Let me look."},{"type":"tool_use","name":"Bash","input":{"command":"ls   -la\nsrc"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"main.rs\nlib.rs"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Task","input":{"n":1}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","content":[{"type":"text","text":"one"},{"type":"text","text":"two"}]}]}}
{"type":"assistant","message":{"content":[{"type":"text","text":"Done."}]}}
{"type":"result","subtype":"success","result":"Done."}
"#;

    #[test]
    fn only_the_sessions_own_assistant_texts_are_what_it_said() {
        let raw = concat!(
            r#"{"type":"user","message":{"content":[{"type":"text","text":"told"}]}}"#,
            "\n",
            r#"{"type":"assistant","parent_tool_use_id":"t1","message":{"content":[{"type":"text","text":"a subagent"}]}}"#,
            "\n",
            r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"first"},{"type":"tool_use","name":"Bash"}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"second"}]}}"#,
        );
        assert_eq!(said_list(raw), ["first", "second"]);
    }

    #[test]
    fn usage_sums_the_four_totals_of_each_message_once_and_names_the_first_model() {
        let raw = r#"{"type":"assistant","message":{"id":"a","model":"<synthetic>","content":[]}}
{"type":"assistant","message":{"id":"b","model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":1,"cache_read_input_tokens":100,"cache_creation_input_tokens":1000},"content":[{"type":"text","text":"x"}]}}
{"type":"assistant","message":{"id":"b","model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":1000},"content":[{"type":"tool_use","name":"Bash","input":{}}]}}
{"type":"assistant","message":{"id":"c","model":"claude-haiku-5-5","usage":{"input_tokens":2,"output_tokens":3},"content":[]}}
"#;
        assert_eq!(
            usage(raw),
            Usage {
                model: Some("claude-opus-5-5".into()),
                tokens: Some(Tokens {
                    input: 12,
                    output: 8,
                    cache_read: 100,
                    cache_write: 1000
                }),
            }
        );
    }

    #[test]
    fn a_kind_no_message_reports_is_none_and_never_a_zero() {
        let raw = r#"{"type":"assistant","message":{"id":"a","usage":{"input_tokens":4,"output_tokens":0,"cache_read_input_tokens":2}}}
{"type":"assistant","message":{"id":"b","usage":{"input_tokens":1,"output_tokens":3}}}
"#;
        assert_eq!(
            kinds(raw),
            Kinds {
                input: Some(5),
                output: Some(3),
                cache_read: Some(2),
                cache_write: None
            }
        );
        assert_eq!(kinds("not json"), Kinds::default());
    }

    #[test]
    fn the_result_usage_is_the_total_and_not_the_starting_usage_of_each_message() {
        let raw = r#"{"type":"assistant","message":{"id":"a","model":"claude-opus-5-5","usage":{"input_tokens":3,"output_tokens":8,"cache_read_input_tokens":50,"cache_creation_input_tokens":500},"content":[{"type":"thinking","thinking":"hm"}]}}
{"type":"assistant","message":{"id":"a","model":"claude-opus-5-5","usage":{"input_tokens":3,"output_tokens":8,"cache_read_input_tokens":50,"cache_creation_input_tokens":500},"content":[{"type":"text","text":"x"}]}}
{"type":"result","subtype":"success","result":"x","usage":{"input_tokens":3,"output_tokens":1826,"cache_read_input_tokens":50,"cache_creation_input_tokens":500}}
"#;
        assert_eq!(
            usage(raw),
            Usage {
                model: Some("claude-opus-5-5".into()),
                tokens: Some(Tokens {
                    input: 3,
                    output: 1826,
                    cache_read: 50,
                    cache_write: 500
                }),
            }
        );
        assert_eq!(
            kinds(raw),
            Kinds {
                input: Some(3),
                output: Some(1826),
                cache_read: Some(50),
                cache_write: Some(500)
            }
        );
    }

    #[test]
    fn a_stream_cut_off_before_its_result_counts_the_last_usage_of_each_message() {
        let raw = r#"{"type":"assistant","message":{"id":"a","model":"m","usage":{"input_tokens":3,"output_tokens":8},"content":[]}}
{"type":"assistant","message":{"id":"a","model":"m","usage":{"input_tokens":3,"output_tokens":40},"content":[]}}
{"type":"assistant","message":{"id":"b","model":"m","usage":{"input_tokens":2,"output_tokens":5},"content":[]}}
{"type":"result","subtype":"error_during_execution"}
"#;
        assert_eq!(
            kinds(raw),
            Kinds {
                input: Some(5),
                output: Some(45),
                cache_read: None,
                cache_write: None
            }
        );
        assert_eq!(
            usage(raw).tokens,
            Some(Tokens {
                input: 5,
                output: 45,
                cache_read: 0,
                cache_write: 0
            })
        );
    }

    #[test]
    fn a_tool_call_line_gives_the_name_of_its_last_tool() {
        let line = br#"{"type":"assistant","message":{"content":[{"type":"text","text":"x"},{"type":"tool_use","name":"Read"},{"type":"tool_use","name":"Bash"}]}}"#;
        assert_eq!(tool_name(line).as_deref(), Some("Bash"));
        assert_eq!(
            tool_name(br#"{"type":"assistant","message":{"content":[]}}"#),
            None
        );
        assert_eq!(
            tool_name(br#"{"type":"user","message":{"content":[{"type":"tool_use","name":"X"}]}}"#),
            None
        );
        assert_eq!(tool_name(b"not json\n"), None);
    }

    #[test]
    fn messages_with_no_id_are_each_counted_and_a_missing_total_adds_nothing() {
        let raw = r#"{"type":"assistant","message":{"model":"m","usage":{"input_tokens":4,"output_tokens":1}}}
{"type":"assistant","message":{"model":"m","usage":{"input_tokens":6,"output_tokens":2,"cache_read_input_tokens":7}}}
"#;
        assert_eq!(
            usage(raw).tokens,
            Some(Tokens {
                input: 10,
                output: 3,
                cache_read: 7,
                cache_write: 0
            })
        );
    }

    #[test]
    fn a_stream_with_no_usage_or_model_has_none_of_either() {
        assert_eq!(usage(SESSION), Usage::default());
        assert_eq!(usage("plain text\n"), Usage::default());
    }

    #[test]
    fn the_result_is_the_text_of_the_last_result_event() {
        let raw = format!("{SESSION}{}\n", r#"{"type":"result","result":"Later."}"#);
        assert_eq!(result_find(&raw).as_deref(), Some("Later."));
        assert_eq!(result_find(SESSION).as_deref(), Some("Done."));
    }

    #[test]
    fn a_stream_with_no_result_has_none() {
        assert_eq!(result_find("plain text\n"), None);
        assert_eq!(result_find(r#"{"type":"result"}"#), None);
    }

    #[test]
    fn a_session_renders_its_text_calls_and_results_in_order() {
        assert_eq!(
            render(SESSION),
            "Let me look.\n> Bash: ls -la src\n  = main.rs lib.rs\n> Task: {\"n\":1}\n  = one two\nDone.\n"
        );
    }

    #[test]
    fn a_long_call_and_a_long_result_are_cut() {
        let long = "x".repeat(300);
        let raw = format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","content":"{long}"}}]}}}}"#
        );
        assert_eq!(render(&raw), format!("  = {}…\n", "x".repeat(SHORT)));
    }

    #[test]
    fn thinking_and_blank_text_leave_no_line() {
        let raw = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"  "}]}}"#;
        assert_eq!(render(raw), "");
    }

    #[test]
    fn a_session_of_json_events_is_readable_and_anything_else_is_not() {
        assert!(readable(SESSION));
        let saved = r#"{"type":"user","isSidechain":true,"message":{"role":"user","content":"Run it."}}

{"type":"assistant","message":{"id":"a","model":"m","content":[]}}
"#;
        assert!(readable(saved));
        for unreadable in [
            "",
            "\n\n",
            "plain text\n",
            "{\"type\":\"user\"}\nnot json\n",
            "{\"message\":{}}\n",
            "[1,2]\n",
        ] {
            assert!(!readable(unreadable), "{unreadable:?}");
        }
    }

    #[test]
    fn a_cut_off_last_line_is_skipped() {
        let raw = format!("{SESSION}{{\"type\":\"assis");
        assert_eq!(render(&raw), render(SESSION));
    }
}
