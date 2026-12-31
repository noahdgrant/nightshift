//! The settings of Claude Code: the file of a repository, in which `ns` changes its own hooks and
//! keeps everything else, and those `ns` gives a session it starts.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{ensure, Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// A part of the file as `ns` knows it, or whatever else is there, which is written back as it was.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Part<T> {
    Known(T),
    Other(Value),
}

impl<T> Part<T> {
    fn known(&self) -> Option<&T> {
        match self {
            Part::Known(known) => Some(known),
            Part::Other(_) => None,
        }
    }

    fn known_mut(&mut self) -> Option<&mut T> {
        match self {
            Part::Known(known) => Some(known),
            Part::Other(_) => None,
        }
    }
}

type Groups = Vec<Part<HookGroup>>;
type Events = BTreeMap<String, Part<Groups>>;

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Settings {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    hooks: Option<Part<Events>>,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

/// A null is not the same as no field, for the file is written back.
fn present<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Option<Part<T>>, D::Error> {
    Part::deserialize(from).map(Some)
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct HookGroup {
    hooks: Vec<Part<HookCommand>>,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct HookCommand {
    command: String,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

const HOOKS_WRONG: &str = "`hooks` in settings.json is not an object";

fn event_wrong(event: &str) -> String {
    format!("`{event}` in settings.json is not a list")
}

impl Settings {
    pub fn read(value: Value) -> Result<Settings> {
        ensure!(value.is_object(), "settings.json is not an object");
        Ok(serde_json::from_value(value)?)
    }

    fn groups_mut(&mut self, event: &str) -> Result<&mut Groups> {
        self.hooks
            .get_or_insert_with(|| Part::Known(Events::new()))
            .known_mut()
            .context(HOOKS_WRONG)?
            .entry(event.to_string())
            .or_insert_with(|| Part::Known(Groups::new()))
            .known_mut()
            .with_context(|| event_wrong(event))
    }

    pub fn hook_add(&mut self, event: &str, matcher: Option<&str>, command: &str) -> Result<()> {
        let hook = HookCommand {
            command: command.to_string(),
            rest: Map::from_iter([("type".to_string(), "command".into())]),
        };
        let matcher = matcher.map(|matcher| ("matcher".to_string(), matcher.into()));
        self.groups_mut(event)?.push(Part::Known(HookGroup {
            hooks: vec![Part::Known(hook)],
            rest: matcher.into_iter().collect(),
        }));
        Ok(())
    }

    /// Returns whether there was none.
    pub fn hook_ensure(&mut self, event: &str, command: &str) -> Result<bool> {
        let mut hooks = self
            .groups_mut(event)?
            .iter()
            .filter_map(Part::known)
            .flat_map(|group| &group.hooks)
            .filter_map(Part::known);
        if hooks.any(|hook| hook.command == command) {
            return Ok(false);
        }
        self.hook_add(event, None, command)?;
        Ok(true)
    }

    /// Returns whether it replaced any.
    pub fn hook_replace(&mut self, event: &str, old: &str, new: &str) -> Result<bool> {
        let events = match &mut self.hooks {
            None | Some(Part::Other(Value::Null)) => return Ok(false),
            Some(hooks) => hooks.known_mut().context(HOOKS_WRONG)?,
        };
        let groups = events.get_mut(event).and_then(Part::known_mut);
        let mut replaced = false;
        for hook in groups
            .into_iter()
            .flatten()
            .filter_map(Part::known_mut)
            .flat_map(|group| &mut group.hooks)
            .filter_map(Part::known_mut)
        {
            if hook.command == old {
                hook.command = new.to_string();
                replaced = true;
            }
        }
        Ok(replaced)
    }

    /// Takes out the hooks whose command contains `owned`. A group or event left empty by that goes
    /// too, so settings that never had ours come back unchanged.
    pub fn hooks_remove(&mut self, owned: &str) -> Result<()> {
        let Some(hooks) = &mut self.hooks else {
            return Ok(());
        };
        let events = hooks.known_mut().context(HOOKS_WRONG)?;
        let mut emptied = Vec::new();
        for (name, groups) in events.iter_mut() {
            let groups = groups.known_mut().with_context(|| event_wrong(name))?;
            let before = groups.len();
            groups.retain_mut(|group| {
                let Some(group) = group.known_mut() else {
                    return true;
                };
                let had = group.hooks.len();
                let ours = |hook: &HookCommand| hook.command.contains(owned);
                group.hooks.retain(|hook| !hook.known().is_some_and(ours));
                group.hooks.len() == had || !group.hooks.is_empty()
            });
            if groups.is_empty() && before > 0 {
                emptied.push(name.clone());
            }
        }
        for name in emptied {
            events.remove(&name);
        }
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSettings {
    pub permissions: Permissions,
    pub auto_mode: AutoMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<Sandbox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disable_all_hooks: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Permissions {
    pub deny: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_reads_outside_working_directories: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_writes_outside_working_directories: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoMode {
    pub classify_all_shell: bool,
    #[serde(rename = "hard_deny")]
    pub hard_deny: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow: Option<&'static [&'static str]>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sandbox {
    pub enabled: bool,
    pub fail_if_unavailable: bool,
    pub allow_unsandboxed_commands: bool,
    pub network: SandboxNetwork,
    pub filesystem: SandboxFilesystem,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxNetwork {
    pub strict_allowlist: bool,
    pub allow_all_unix_sockets: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxFilesystem {
    pub deny_read: Vec<PathBuf>,
    pub allow_read: Vec<PathBuf>,
}
