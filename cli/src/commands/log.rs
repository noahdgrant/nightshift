use anyhow::{bail, Result};
use clap::Args as ClapArgs;

use serde::Serialize;
use serde_json::{json, Value};

use crate::harness::Message;
use crate::state::State;
use crate::transcripts::{self, Transcripts};
use crate::{harness, vcs};

#[derive(ClapArgs)]
pub struct Args {
    /// The unit whose sessions to show.
    unit: u64,
    /// Show only the sessions of this state.
    #[arg(long)]
    state: Option<String>,
    /// Show only the most recent session.
    #[arg(long)]
    last: bool,
    /// Print each message as one JSON line, with the session's state and number.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Line {
    state: String,
    n: usize,
    #[serde(flatten)]
    said: Said,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Said {
    Missing,
    Text { text: String },
    ToolCall { tool: String, input: Value },
    ToolResult { text: String },
}

impl From<Message> for Said {
    fn from(message: Message) -> Said {
        match message {
            Message::Text(text) => Said::Text { text },
            Message::ToolCall { tool, input } => Said::ToolCall { tool, input },
            Message::ToolResult(text) => Said::ToolResult { text },
        }
    }
}

pub fn run(args: Args) -> Result<()> {
    let state = match &args.state {
        None => None,
        Some(name) => match State::parse(name) {
            Some(state) => Some(state),
            None => bail!("there is no state named {name}"),
        },
    };
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let kept = Transcripts::open(vcs.as_ref(), &root)?;
    let sessions = transcripts::select(kept.sessions(&args.unit.to_string())?, state, args.last);
    let harness = harness::get();
    for session in sessions {
        let raw = std::fs::read(&session.path)?;
        // A supervised session is kept empty when no transcript of it was found.
        let missing = raw.is_empty();
        if args.json {
            let line = |said| {
                json!(Line {
                    state: session.state.to_string(),
                    n: session.n,
                    said,
                })
            };
            if missing {
                println!("{}", line(Said::Missing));
            }
            for message in harness.transcript_messages(&String::from_utf8_lossy(&raw)) {
                println!("{}", line(message.into()));
            }
            continue;
        }
        let text = if missing {
            "The transcript is missing: the session ran under a supervisor and was not kept.\n"
                .to_string()
        } else {
            harness.transcript_render(&String::from_utf8_lossy(&raw))
        };
        println!(
            "== {} {} ({}{}) ==\n{text}",
            session.state,
            session.n,
            session.model.as_deref().unwrap_or("harness default model"),
            session
                .effort
                .as_ref()
                .map_or(String::new(), |effort| format!(", {effort} effort")),
        );
    }
    Ok(())
}
