//! The repository's `.nightshift/nightshift.toml`. `ns` reads and changes only the keys it knows,
//! and leaves the rest, comments included, as it found them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::NaiveTime;
use toml_edit::{value, Array, DocumentMut, Item};

use crate::harness::{Harness, Kind};
use crate::states::risk;
use crate::ui::{App, Ui};

/// Where the file is, from the repository root.
pub const PATH: &str = ".nightshift/nightshift.toml";

pub(crate) fn file_find(root: &Path) -> PathBuf {
    root.join(PATH)
}

pub(crate) fn document_read(root: &Path) -> Result<DocumentMut> {
    let file = file_find(root);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
    };
    text.parse()
        .with_context(|| format!("{} is not valid TOML", file.display()))
}

/// What the repository says about how it uses nightshift.
#[derive(Debug, PartialEq, Eq)]
pub struct Pin {
    /// The version of `ns` the repository uses. `None` before `ns init`.
    pub version: Option<String>,
    /// The harnesses whose skills the repository wants. `claude` when it names none.
    pub harness: Vec<Kind>,
}

pub fn pin_read(root: &Path) -> Result<Pin> {
    Ok(Pin {
        version: version_read(root)?,
        harness: harness_read(root)?,
    })
}

/// The version the repository is pinned to, without looking at its harnesses.
pub fn version_read(root: &Path) -> Result<Option<String>> {
    document_read(root)?
        .get("version")
        .map(|item| {
            item.as_str()
                .context("`version` in nightshift.toml is not a string")
                .map(str::to_string)
        })
        .transpose()
}

/// The harnesses the repository names, without looking at its version.
pub fn harness_read(root: &Path) -> Result<Vec<Kind>> {
    let document = document_read(root)?;
    match document.get("harness") {
        None => Ok(vec![Kind::Claude]),
        Some(item) => item
            .as_array()
            .context("`harness` in nightshift.toml is not a list")?
            .iter()
            .map(|name| Kind::parse(name.as_str().context("a harness name is not a string")?))
            .collect(),
    }
}

/// An error when the file still holds `[merge] human_review`, which `ns` read before `CODEOWNERS`
/// replaced it. The key is refused and not removed, so the list in it is moved and not lost.
pub fn human_review_refuse(root: &Path) -> Result<()> {
    let document = document_read(root)?;
    if document
        .get("merge")
        .and_then(|m| m.get("human_review"))
        .is_none()
    {
        return Ok(());
    }
    anyhow::bail!(
        "`[merge] human_review` in {} is no longer read: `CODEOWNERS` replaced it. Give each of its \
         paths an owner in `.github/CODEOWNERS` on the base branch, as in `/scripts/ @you`, and \
         delete the key. Its patterns mean something else there: `*` stops at a `/`, so write \
         `/docs/` for `docs/*` and `/src/**/*.rs` for `src/*.rs`, and `{{a,b}}` is no choice, so write \
         a line for each. If there is no such file, `ns init --factory` writes a first one once the \
         key is gone; until the base branch has one, every change waits for a person",
        file_find(root).display()
    )
}

/// The commands the repository's check and its agents' instructions need: `[check] tools`, or
/// `None` when the key is missing. A value that is not a list of names is an error.
pub fn check_tools_read(root: &Path) -> Result<Option<Vec<String>>> {
    let document = document_read(root)?;
    let Some(item) = document.get("check").and_then(|c| c.get("tools")) else {
        return Ok(None);
    };
    let file = file_find(root);
    item.as_array()
        .with_context(|| format!("`check.tools` in {} is not a list", file.display()))?
        .iter()
        .map(|tool| {
            tool.as_str()
                .filter(|tool| !tool.trim().is_empty())
                .map(str::to_string)
                .with_context(|| {
                    format!(
                        "`check.tools` in {} holds something that is not a command name",
                        file.display()
                    )
                })
        })
        .collect::<Result<_>>()
        .map(Some)
}

/// How many attempts a state may spend before the unit is stuck, when the person gives no number.
const MAX_ATTEMPTS_DEFAULT: u32 = 3;

/// The attempts a state gets: `[run] max_attempts`, or the built-in default when the key is
/// missing. A value that is not a whole number of at least 1 is an error.
pub fn max_attempts_read(root: &Path) -> Result<u32> {
    let document = document_read(root)?;
    let Some(item) = document.get("run").and_then(|r| r.get("max_attempts")) else {
        return Ok(MAX_ATTEMPTS_DEFAULT);
    };
    item.as_integer()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n >= 1)
        .with_context(|| {
            format!(
                "`run.max_attempts` in {} is not a whole number of at least 1",
                file_find(root).display()
            )
        })
}

/// How many review sessions a review runs, when the person gives no number.
const REVIEW_SESSIONS_DEFAULT: u32 = 3;

/// The review sessions a review runs: `[review] sessions`, or the built-in default when the key is
/// missing. Only 1, 3 and 6 are allowed; anything else is an error.
pub fn review_sessions_read(root: &Path) -> Result<u32> {
    let document = document_read(root)?;
    let Some(item) = document.get("review").and_then(|r| r.get("sessions")) else {
        return Ok(REVIEW_SESSIONS_DEFAULT);
    };
    item.as_integer()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| matches!(n, 1 | 3 | 6))
        .with_context(|| {
            format!(
                "`review.sessions` in {} is not 1, 3 or 6",
                file_find(root).display()
            )
        })
}

/// How many verifier sessions check each finding of a review, when the person gives no number.
const REVIEW_VERIFIERS_DEFAULT: u32 = 3;

/// The verifier sessions that check each finding of a review: `[review] verifiers`, or the
/// built-in default when the key is missing. `0` turns the check off. A value that is not a whole
/// number of at least 0 is an error.
pub fn review_verifiers_read(root: &Path) -> Result<u32> {
    let document = document_read(root)?;
    let Some(item) = document.get("review").and_then(|r| r.get("verifiers")) else {
        return Ok(REVIEW_VERIFIERS_DEFAULT);
    };
    item.as_integer()
        .and_then(|n| u32::try_from(n).ok())
        .with_context(|| {
            format!(
                "`review.verifiers` in {} is not a whole number of at least 0",
                file_find(root).display()
            )
        })
}

/// How many rounds a unit's review gets before its open findings go to a person, when the
/// person gives no number.
const REVIEW_MAX_ROUNDS_DEFAULT: u32 = 5;

/// The rounds a unit's review gets, counted over every run of the unit, before a review that
/// still fails stops the unit for a person: `[review] max_rounds`, or the built-in default when
/// the key is missing. A value that is not a whole number of at least 1 is an error.
pub fn review_max_rounds_read(root: &Path) -> Result<u32> {
    let document = document_read(root)?;
    let Some(item) = document.get("review").and_then(|r| r.get("max_rounds")) else {
        return Ok(REVIEW_MAX_ROUNDS_DEFAULT);
    };
    item.as_integer()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n >= 1)
        .with_context(|| {
            format!(
                "`review.max_rounds` in {} is not a whole number of at least 1",
                file_find(root).display()
            )
        })
}

/// The level of `ns grade list`' retrospective share, in percent, when the person gives none. A first
/// guess: revisit it once there is data.
const RETROSPECTIVE_SHARE_DEFAULT: f64 = 25.0;

/// The level `[grades] retrospective_share` sets, a percentage from 0 to 100, or the built-in
/// default when the key is missing. Anything else is an error.
pub fn retrospective_share_read(root: &Path) -> Result<f64> {
    let document = document_read(root)?;
    let Some(item) = document
        .get("grades")
        .and_then(|g| g.get("retrospective_share"))
    else {
        return Ok(RETROSPECTIVE_SHARE_DEFAULT);
    };
    item.as_float()
        .or_else(|| item.as_integer().map(|n| n as f64))
        .filter(|n| (0.0..=100.0).contains(n))
        .with_context(|| {
            format!(
                "`grades.retrospective_share` in {} is not a percentage from 0 to 100",
                file_find(root).display()
            )
        })
}

/// A place where a headless session starts, which `[model]` can give its own model and `[effort]`
/// its own effort.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Triage,
    Troubleshoot,
    Build,
    Review,
    Risk,
    /// Any other. It has no key of its own, so the default one names it.
    Other,
}

impl Place {
    /// Every place that has a key of its own.
    pub const ALL: [Place; 5] = [
        Place::Triage,
        Place::Troubleshoot,
        Place::Build,
        Place::Review,
        Place::Risk,
    ];

    /// The key of `[model]` and `[effort]` that names this place.
    fn key(self) -> &'static str {
        match self {
            Place::Triage => "triage",
            Place::Troubleshoot => "troubleshoot",
            Place::Build => "build",
            Place::Review => "review",
            Place::Risk => "risk",
            Place::Other => PLACE_DEFAULT_KEY,
        }
    }
}

/// The key of `[model]` and `[effort]` that applies to every place without a key of its own.
const PLACE_DEFAULT_KEY: &str = "default";

/// The table `name`, whose keys are places, as text values: empty when there is none. A key `ns`
/// does not know, or a value that is not a non-empty string, is an error.
fn place_table_read(root: &Path, name: &str) -> Result<BTreeMap<String, String>> {
    let document = document_read(root)?;
    let Some(item) = document.get(name) else {
        return Ok(BTreeMap::new());
    };
    let file = file_find(root);
    let table = item
        .as_table_like()
        .with_context(|| format!("`{name}` in {} is not a table", file.display()))?;
    let mut values = BTreeMap::new();
    for (key, item) in table.iter() {
        if key == "verify" {
            anyhow::bail!(
                "`{name}.verify` in {} is no longer read: the review runs the change now, with \
                 `{name}.review`. Delete the key, or rename it when there is no `{name}.review`",
                file.display()
            );
        }
        let known = key == PLACE_DEFAULT_KEY || Place::ALL.iter().any(|p| p.key() == key);
        if !known {
            let keys: Vec<_> = Place::ALL.iter().map(|p| p.key()).collect();
            anyhow::bail!(
                "`{name}.{key}` in {} is not a key ns knows: {PLACE_DEFAULT_KEY}, {}",
                file.display(),
                keys.join(", ")
            );
        }
        let Some(value) = item.as_str().filter(|v| !v.is_empty()) else {
            anyhow::bail!(
                "`{name}.{key}` in {} is not a non-empty string",
                file.display()
            );
        };
        values.insert(key.to_string(), value.to_string());
    }
    Ok(values)
}

/// The key of a place table that applies to `place`: its own, else the default one.
fn place_key_find(table: &BTreeMap<String, String>, place: Place) -> Option<&str> {
    [place.key(), PLACE_DEFAULT_KEY]
        .into_iter()
        .find(|key| table.contains_key(*key))
}

/// The model a session at `place` uses: `option` when the person gave one, else `[model]`'s key
/// for the place, else its `default`, else `None` for the harness's own default. The names are
/// the harness's and pass through as they are. A key `ns` does not know, or a value that is not a
/// non-empty string, is an error even when `option` wins.
pub fn model_read(root: &Path, place: Place, option: Option<&str>) -> Result<Option<String>> {
    let table = place_table_read(root, "model")?;
    Ok(option
        .map(str::to_string)
        .or_else(|| place_key_find(&table, place).map(|key| table[key].clone())))
}

/// The effort a session at `place` uses, found in `[effort]` as [`model_read`] finds the model. A
/// value `harness` does not take is an error whichever key holds it, and so is one that it knows
/// `model`, the one the session uses, does not take.
pub fn effort_read(
    root: &Path,
    place: Place,
    option: Option<&str>,
    harness: &dyn Harness,
    model: Option<&str>,
) -> Result<Option<String>> {
    let table = place_table_read(root, "effort")?;
    let named = |key: &str| format!("`effort.{key}` in {}", file_find(root).display());
    for (key, value) in &table {
        harness
            .effort_check(value, None)
            .with_context(|| format!("{} cannot be used", named(key)))?;
    }
    let (source, effort) = match (option, place_key_find(&table, place)) {
        (Some(option), _) => ("`--effort`".to_string(), option),
        (None, Some(key)) => (named(key), table[key].as_str()),
        (None, None) => return Ok(None),
    };
    harness
        .effort_check(effort, model)
        .with_context(|| format!("{source} cannot be used for {} sessions", place.key()))?;
    Ok(Some(effort.to_string()))
}

/// Reads the effort of each of `places`, with the model it goes with, `model` when the person gave
/// one, so that a bad one is an error before any session starts.
pub fn efforts_check(
    root: &Path,
    places: &[Place],
    harness: &dyn Harness,
    model: Option<&str>,
) -> Result<()> {
    for &place in places {
        let model = model_read(root, place, model)?;
        effort_read(root, place, None, harness, model.as_deref())?;
    }
    Ok(())
}

/// Whether `ship` tests a change request on the base branch's newest commit before it merges,
/// when the person says nothing.
const MERGE_QUEUE_DEFAULT: bool = true;

/// Whether `ship` serializes merges, bringing the branch up to date and merging under a lock:
/// `[merge] queue`, or the built-in default when the key is missing. A value that is not a boolean
/// is an error.
pub fn merge_queue_read(root: &Path) -> Result<bool> {
    let document = document_read(root)?;
    let Some(item) = document.get("merge").and_then(|m| m.get("queue")) else {
        return Ok(MERGE_QUEUE_DEFAULT);
    };
    item.as_bool().with_context(|| {
        format!(
            "`merge.queue` in {} is not true or false",
            file_find(root).display()
        )
    })
}

/// Whether a unit that a rebase conflict in `ship` sends back to `build` reserves the next merge:
/// `[merge] reserve_after_conflict`, or true when the key is missing. A value that is not a boolean
/// is an error.
pub fn reserve_after_conflict_read(root: &Path) -> Result<bool> {
    let document = document_read(root)?;
    let Some(item) = document
        .get("merge")
        .and_then(|m| m.get("reserve_after_conflict"))
    else {
        return Ok(true);
    };
    item.as_bool().with_context(|| {
        format!(
            "`merge.reserve_after_conflict` in {} is not true or false",
            file_find(root).display()
        )
    })
}

/// What the risk classifier's answer does: `[merge] risk`, or only recorded when the key is
/// missing. Any other value than a mode's word is an error.
pub fn risk_mode_read(root: &Path) -> Result<risk::Mode> {
    let document = document_read(root)?;
    let Some(item) = document.get("merge").and_then(|m| m.get("risk")) else {
        return Ok(risk::Mode::Record);
    };
    risk::Mode::ALL
        .into_iter()
        .find(|mode| item.as_str() == Some(mode.word()))
        .with_context(|| {
            format!(
                "`merge.risk` in {} is not \"off\", \"record\" or \"hold\"",
                file_find(root).display()
            )
        })
}

/// Whether `ns init --factory` and `ns repository sync` install the hooks that hold a session supervising `ns` to the
/// rules of `ns-supervise`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuperviseHooks {
    On,
    Off,
}

/// `[supervise] hooks`, or on when the key is missing. A value that is not a boolean is an error.
pub fn supervise_hooks_read(root: &Path) -> Result<SuperviseHooks> {
    let document = document_read(root)?;
    let Some(item) = document.get("supervise").and_then(|s| s.get("hooks")) else {
        return Ok(SuperviseHooks::On);
    };
    let on = item.as_bool().with_context(|| {
        format!(
            "`supervise.hooks` in {} is not true or false",
            file_find(root).display()
        )
    })?;
    Ok(if on {
        SuperviseHooks::On
    } else {
        SuperviseHooks::Off
    })
}

/// Whether a session that changed files is told to run the checks before it finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckBeforeFinish {
    On,
    Off,
}

/// `[check] before_finish`, or on when the key is missing. A value that is not a boolean is an
/// error.
pub fn check_before_finish_read(root: &Path) -> Result<CheckBeforeFinish> {
    let document = document_read(root)?;
    let Some(item) = document.get("check").and_then(|c| c.get("before_finish")) else {
        return Ok(CheckBeforeFinish::On);
    };
    let on = item.as_bool().with_context(|| {
        format!(
            "`check.before_finish` in {} is not true or false",
            file_find(root).display()
        )
    })?;
    Ok(if on {
        CheckBeforeFinish::On
    } else {
        CheckBeforeFinish::Off
    })
}

/// Whether a session is kept from merging a change request whose checks have not all passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckBeforeMerge {
    On,
    Off,
}

/// `[check] before_merge`, or on when the key is missing. A value that is not a boolean is an
/// error.
pub fn check_before_merge_read(root: &Path) -> Result<CheckBeforeMerge> {
    let document = document_read(root)?;
    let Some(item) = document.get("check").and_then(|c| c.get("before_merge")) else {
        return Ok(CheckBeforeMerge::On);
    };
    let on = item.as_bool().with_context(|| {
        format!(
            "`check.before_merge` in {} is not true or false",
            file_find(root).display()
        )
    })?;
    Ok(if on {
        CheckBeforeMerge::On
    } else {
        CheckBeforeMerge::Off
    })
}

/// Whether `ns init` writes the templates for change requests and issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitTemplates {
    On,
    Off,
}

/// `[init] templates`, or on when the key is missing. A value that is not a boolean is an error.
pub fn init_templates_read(root: &Path) -> Result<InitTemplates> {
    let document = document_read(root)?;
    let Some(item) = document.get("init").and_then(|i| i.get("templates")) else {
        return Ok(InitTemplates::On);
    };
    let on = item.as_bool().with_context(|| {
        format!(
            "`init.templates` in {} is not true or false",
            file_find(root).display()
        )
    })?;
    Ok(if on {
        InitTemplates::On
    } else {
        InitTemplates::Off
    })
}

/// How many times the base branch may move while one change request is merged, when the person
/// gives no number.
const MAX_BASE_MOVES_DEFAULT: u32 = 3;

/// The moves of the base branch a unit survives: `[merge] max_base_moves`, or the built-in default
/// when the key is missing. A value that is not a whole number of at least 1 is an error.
pub fn max_base_moves_read(root: &Path) -> Result<u32> {
    let document = document_read(root)?;
    let Some(item) = document.get("merge").and_then(|m| m.get("max_base_moves")) else {
        return Ok(MAX_BASE_MOVES_DEFAULT);
    };
    item.as_integer()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n >= 1)
        .with_context(|| {
            format!(
                "`merge.max_base_moves` in {} is not a whole number of at least 1",
                file_find(root).display()
            )
        })
}

/// How many days a transcript is kept, when the person gives no number.
const TRANSCRIPT_DAYS_DEFAULT: u32 = 7;

/// How long `ns` keeps a transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    Forever,
    Days(u32),
}

/// The units that run at once in a repository, when the person gives no number.
const MAX_RUNNING_DEFAULT: usize = 1;

/// How many units may run at once in the repository: `[run] max_running`, or 1 when the key is
/// missing. A value that is not a whole number of at least 1 is an error.
pub fn max_running_read(root: &Path) -> Result<usize> {
    let document = document_read(root)?;
    let Some(item) = document.get("run").and_then(|r| r.get("max_running")) else {
        return Ok(MAX_RUNNING_DEFAULT);
    };
    item.as_integer()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n >= 1)
        .with_context(|| {
            format!(
                "`run.max_running` in {} is not a whole number of at least 1",
                file_find(root).display()
            )
        })
}

/// The free disk space, in bytes, below which no unit starts: `[run] min_free_disk`, or `None`,
/// which does not look at the disk, when the key is missing. A value that is not a size is an
/// error.
pub fn min_free_disk_read(root: &Path) -> Result<Option<u64>> {
    let document = document_read(root)?;
    let Some(item) = document.get("run").and_then(|r| r.get("min_free_disk")) else {
        return Ok(None);
    };
    item.as_str()
        .and_then(size_parse)
        .map(Some)
        .with_context(|| {
            format!(
                "`run.min_free_disk` in {} is not a size such as \"20G\": a whole number of at \
                 least 1 and K, M, G or T",
                file_find(root).display()
            )
        })
}

/// The bytes of a size such as `20G`, in powers of 1024.
fn size_parse(text: &str) -> Option<u64> {
    let (last, _) = text.char_indices().last()?;
    let (number, unit) = text.split_at(last);
    let power = match unit {
        "K" => 1,
        "M" => 2,
        "G" => 3,
        "T" => 4,
        _ => return None,
    };
    // `parse` takes a leading `+`, which is no part of a size.
    if !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number
        .parse::<u64>()
        .ok()
        .filter(|n| *n >= 1)?
        .checked_mul(1024_u64.pow(power))
}

/// The transcripts' keep time: `[run] transcript_days`, or the built-in default when the key is
/// missing. `0` is for ever. A value that is not a whole number of at least 0 is an error.
pub fn transcript_days_read(root: &Path) -> Result<Keep> {
    let document = document_read(root)?;
    let Some(item) = document.get("run").and_then(|r| r.get("transcript_days")) else {
        return Ok(Keep::Days(TRANSCRIPT_DAYS_DEFAULT));
    };
    item.as_integer()
        .and_then(|n| u32::try_from(n).ok())
        .map(|n| if n == 0 { Keep::Forever } else { Keep::Days(n) })
        .with_context(|| {
            format!(
                "`run.transcript_days` in {} is not a whole number of at least 0",
                file_find(root).display()
            )
        })
}

/// The environment a repository gives each unit's sessions and checks: `[run.env]`, by variable
/// name, each value a template that may name `{unit}`, `{workspace}` and `{env:NAME}`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct UnitEnv {
    templates: BTreeMap<String, String>,
}

/// What a unit's environment templates are filled in with.
pub struct UnitPlace<'a> {
    pub unit: &'a str,
    pub workspace: &'a Path,
    /// A variable of the environment `ns` was started with; `None` when it is unset.
    pub outer: &'a dyn Fn(&str) -> Option<String>,
}

/// `[run.env]` of the repository at `root`, empty when it is missing. A value that is not a table
/// of strings is an error. Its placeholders are checked when it is filled in.
pub fn unit_env_read(root: &Path) -> Result<UnitEnv> {
    let document = document_read(root)?;
    let Some(item) = document.get("run").and_then(|r| r.get("env")) else {
        return Ok(UnitEnv::default());
    };
    let file = file_find(root);
    let table = item
        .as_table_like()
        .with_context(|| format!("`run.env` in {} is not a table", file.display()))?;
    let templates = table
        .iter()
        .map(|(name, value)| {
            value
                .as_str()
                .map(|v| (name.to_string(), v.to_string()))
                .with_context(|| format!("`run.env.{name}` in {} is not a string", file.display()))
        })
        .collect::<Result<_>>()?;
    Ok(UnitEnv { templates })
}

impl UnitEnv {
    /// Each variable with its placeholders filled in from `at`. A placeholder that is not one of
    /// the three is an error naming the variable.
    pub fn expand(&self, at: &UnitPlace) -> Result<BTreeMap<String, String>> {
        self.templates
            .iter()
            .map(|(name, template)| {
                template_fill(template, at)
                    .map(|value| (name.clone(), value))
                    .map_err(|unknown| anyhow::anyhow!(unknown_say(name, &unknown)))
            })
            .collect()
    }

    /// One line for each variable whose value names an unknown placeholder.
    pub fn problems(&self) -> Vec<String> {
        let at = UnitPlace {
            unit: "",
            workspace: Path::new(""),
            outer: &|_| None,
        };
        self.templates
            .iter()
            .filter_map(|(name, template)| {
                template_fill(template, &at)
                    .err()
                    .map(|unknown| unknown_say(name, &unknown))
            })
            .collect()
    }
}

fn unknown_say(name: &str, unknown: &str) -> String {
    format!(
        "`run.env.{name}` names `{{{unknown}}}`, which is not `{{unit}}`, `{{workspace}}` or \
         `{{env:NAME}}`"
    )
}

/// `template` with each `{...}` filled in from `at`, or the first placeholder it does not know.
/// A `{` with no `}` after it is kept as it is.
fn template_fill(template: &str, at: &UnitPlace) -> std::result::Result<String, String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|c| open + c) else {
            break;
        };
        out.push_str(&rest[..open]);
        let name = &rest[open + 1..close];
        match name {
            "unit" => out.push_str(at.unit),
            "workspace" => out.push_str(&at.workspace.to_string_lossy()),
            _ => match name.strip_prefix("env:").filter(|n| !n.is_empty()) {
                Some(var) => out.push_str(&(at.outer)(var).unwrap_or_default()),
                None => return Err(name.to_string()),
            },
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// How long `ship` waits for the change request's checks, when the person gives no number.
const CI_TIMEOUT_SECONDS_DEFAULT: u64 = 1800;

/// Seconds `ship` waits for the checks: `[ship] ci_timeout_seconds`, or 1800 when the key is
/// missing. A value that is not a whole number above 0 is an error.
pub fn ci_timeout_read(root: &Path) -> Result<u64> {
    seconds_read(
        root,
        "ship",
        "ci_timeout_seconds",
        CI_TIMEOUT_SECONDS_DEFAULT,
    )
}

/// Whether `ship` runs the repository's checks itself on a branch it rebased, when the person
/// says nothing.
const RECHECK_LOCALLY_DEFAULT: bool = true;

/// Whether `ship` runs the repository's checks on a branch it rebased before it pushes:
/// `[ship] recheck_locally`, or true when the key is missing. False leaves the rebased branch to
/// the change request's checks. A value that is not a boolean is an error.
pub fn recheck_locally_read(root: &Path) -> Result<bool> {
    let document = document_read(root)?;
    let Some(item) = document.get("ship").and_then(|s| s.get("recheck_locally")) else {
        return Ok(RECHECK_LOCALLY_DEFAULT);
    };
    item.as_bool().with_context(|| {
        format!(
            "`ship.recheck_locally` in {} is not true or false",
            file_find(root).display()
        )
    })
}

/// Whether two units that share an area are kept from running at once, when the person says nothing.
const ONE_UNIT_PER_AREA_DEFAULT: bool = true;

/// Whether a unit does not start while another has taken one of its areas: `[run]
/// one_unit_per_area`, or true when the key is missing. A value that is not a boolean is an error.
pub fn one_unit_per_area_read(root: &Path) -> Result<bool> {
    let document = document_read(root)?;
    let Some(item) = document.get("run").and_then(|r| r.get("one_unit_per_area")) else {
        return Ok(ONE_UNIT_PER_AREA_DEFAULT);
    };
    item.as_bool().with_context(|| {
        format!(
            "`run.one_unit_per_area` in {} is not true or false",
            file_find(root).display()
        )
    })
}

/// Whether a unit is rebased onto a base branch that moved before its state runs, when the person
/// says nothing.
const REBASE_ON_RESUME_DEFAULT: bool = true;

/// Whether a unit is rebased onto a base branch that moved when it resumes in `build` or
/// `review`, and before each `review`: `[run] rebase_on_resume`, or true when the key is missing. A value that is not a boolean
/// is an error.
pub fn rebase_on_resume_read(root: &Path) -> Result<bool> {
    let document = document_read(root)?;
    let Some(item) = document.get("run").and_then(|r| r.get("rebase_on_resume")) else {
        return Ok(REBASE_ON_RESUME_DEFAULT);
    };
    item.as_bool().with_context(|| {
        format!(
            "`run.rebase_on_resume` in {} is not true or false",
            file_find(root).display()
        )
    })
}

/// How long `ns doctor` waits for `<tool> --version`, when the person gives no number.
const TOOLS_TIMEOUT_SECONDS_DEFAULT: u64 = 30;

/// Seconds `ns doctor` waits for each tool's `--version`: `[check] tools_timeout_seconds`, or 30
/// when the key is missing. A value that is not a whole number above 0 is an error.
pub fn check_tools_timeout_read(root: &Path) -> Result<u64> {
    seconds_read(
        root,
        "check",
        "tools_timeout_seconds",
        TOOLS_TIMEOUT_SECONDS_DEFAULT,
    )
}

/// `[table] key` as a whole number of seconds above 0, or `default` when the key is missing.
fn seconds_read(root: &Path, table: &str, key: &str, default: u64) -> Result<u64> {
    let document = document_read(root)?;
    let Some(item) = document.get(table).and_then(|t| t.get(key)) else {
        return Ok(default);
    };
    item.as_integer()
        .and_then(|n| u64::try_from(n).ok())
        .filter(|&n| n > 0)
        .with_context(|| {
            format!(
                "`{table}.{key}` in {} is not a whole number above 0",
                file_find(root).display()
            )
        })
}

/// What `[retrospective]` says about grading a merged unit.
#[derive(Debug, PartialEq, Eq)]
pub struct Retrospective {
    /// Whether the state runs. True when the key is missing.
    pub enabled: bool,
    /// The model its session uses. `None` takes the harness's own default.
    pub model: Option<String>,
}

/// The `[retrospective]` table, with `enabled` true and no model when a key is missing. A value of
/// the wrong type is an error that names the key and the file.
pub fn retrospective_read(root: &Path) -> Result<Retrospective> {
    let document = document_read(root)?;
    let table = document.get("retrospective");
    let enabled = match table.and_then(|t| t.get("enabled")) {
        None => true,
        Some(item) => item.as_bool().with_context(|| {
            format!(
                "`retrospective.enabled` in {} is not true or false",
                file_find(root).display()
            )
        })?,
    };
    let model = match table.and_then(|t| t.get("model")) {
        None => None,
        Some(item) => Some(item.as_str().map(str::to_string).with_context(|| {
            format!(
                "`retrospective.model` in {} is not a string",
                file_find(root).display()
            )
        })?),
    };
    Ok(Retrospective { enabled, model })
}

/// The repository's UI: `[ui]`, or `None` when it declares none, which is when the table is
/// missing or empty or `paths` is an empty list. A table with keys but no `paths`, a value of the
/// wrong type, `start` without `url` or the other way round, and paths with neither the app nor
/// `tests` to show them by, are errors that name the key and the file.
pub fn ui_read(root: &Path) -> Result<Option<Ui>> {
    let document = document_read(root)?;
    let file = file_find(root);
    let Some(item) = document.get("ui") else {
        return Ok(None);
    };
    let table = item
        .as_table_like()
        .with_context(|| format!("`ui` in {} is not a table", file.display()))?;
    if table.is_empty() {
        return Ok(None);
    }
    let text = |key: &str| -> Result<Option<String>> {
        table
            .get(key)
            .map(|item| {
                item.as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .with_context(|| {
                        format!("`ui.{key}` in {} is not a non-empty string", file.display())
                    })
            })
            .transpose()
    };
    let paths: Vec<String> = table
        .get("paths")
        .with_context(|| {
            format!(
                "`ui.paths` in {} is missing: the other `ui` keys need it",
                file.display()
            )
        })?
        .as_array()
        .with_context(|| format!("`ui.paths` in {} is not a list", file.display()))?
        .iter()
        .map(|g| {
            g.as_str()
                .map(str::to_string)
                .with_context(|| format!("a `ui.paths` glob in {} is not a string", file.display()))
        })
        .collect::<Result<_>>()?;
    let (start, url, setup, tests) = (text("start")?, text("url")?, text("setup")?, text("tests")?);
    if paths.is_empty() {
        return Ok(None);
    }
    let app = match (start, url) {
        (Some(start), Some(url)) => Some(App { start, url, setup }),
        (None, None) if setup.is_none() => None,
        (None, None) => anyhow::bail!(
            "`ui.setup` in {} needs `ui.start` and `ui.url`",
            file.display()
        ),
        (Some(_), None) | (None, Some(_)) => anyhow::bail!(
            "`ui.start` and `ui.url` in {} go together: set both or neither",
            file.display()
        ),
    };
    if app.is_none() && tests.is_none() {
        anyhow::bail!(
            "`ui.paths` in {} needs `ui.start` and `ui.url`, or `ui.tests`, to show the pages by",
            file.display()
        );
    }
    Ok(Some(Ui { paths, app, tests }))
}

/// When the runner starts `ns runner start` and when `ns runner start` stops starting units.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct RunnerTimes {
    pub start: NaiveTime,
    pub until: NaiveTime,
}

/// The runner's times: `[runner] start` and `[runner] until`, as a time of day like `22:00`. They
/// are 22:00 and 06:00 when a key is missing. A value that is not a time of day is an error.
pub fn runner_read(root: &Path) -> Result<RunnerTimes> {
    let document = document_read(root)?;
    let time = |key: &str, default: &str| -> Result<NaiveTime> {
        let text = match document.get("runner").and_then(|r| r.get(key)) {
            None => default,
            Some(item) => item.as_str().with_context(|| {
                format!(
                    "`runner.{key}` in {} is not a time of day like 06:30",
                    file_find(root).display()
                )
            })?,
        };
        crate::until::time_parse(text)
            .map_err(|e| anyhow::anyhow!("`runner.{key}` in {}: {e}", file_find(root).display()))
    };
    Ok(RunnerTimes {
        start: time("start", "22:00")?,
        until: time("until", "06:00")?,
    })
}

/// A command that watches what the project runs, as `[signals]` names it.
#[derive(Debug, PartialEq, Eq)]
pub struct Signal {
    pub name: String,
    /// A command line for the system's shell.
    pub command: String,
}

/// The signals of the repository at `root`, in the order of the file: each key of `[signals]`, whose
/// value is its command. None when the table is missing. A name that is not one word, or a value
/// that is not a command line, is an error.
pub fn signals_read(root: &Path) -> Result<Vec<Signal>> {
    let document = document_read(root)?;
    let Some(item) = document.get("signals") else {
        return Ok(Vec::new());
    };
    let file = file_find(root);
    item.as_table_like()
        .with_context(|| format!("`signals` in {} is not a table", file.display()))?
        .iter()
        .map(|(name, command)| {
            // A filed unit carries the name in a marker.
            if !crate::improve::is_word(name) {
                anyhow::bail!(
                    "the signal {name:?} in {} is not named with letters, digits, - and _ alone",
                    file.display()
                );
            }
            let command = command
                .as_str()
                .filter(|command| !command.trim().is_empty())
                .with_context(|| {
                    format!(
                        "`signals.{name}` in {} is not a command line",
                        file.display()
                    )
                })?;
            Ok(Signal {
                name: name.to_string(),
                command: command.to_string(),
            })
        })
        .collect()
}

/// The nights on which `ns runner start` scans a part of the code of the repository at `root`:
/// `[scan] nights`, a list of days of the week. None when the table is missing, for the scan is off
/// until a repository asks for it. Another key, or a value that is not such a list, is an error.
pub fn scan_nights_read(root: &Path) -> Result<Vec<chrono::Weekday>> {
    let document = document_read(root)?;
    let Some(item) = document.get("scan") else {
        return Ok(Vec::new());
    };
    let file = file_find(root);
    let table = item
        .as_table_like()
        .with_context(|| format!("`scan` in {} is not a table", file.display()))?;
    if let Some((key, _)) = table.iter().find(|(key, _)| *key != "nights") {
        anyhow::bail!(
            "`scan.{key}` in {} is not a key ns knows: nights",
            file.display()
        );
    }
    table
        .get("nights")
        .and_then(|nights| nights.as_array())
        .and_then(|nights| {
            let days = nights.iter().map(|night| night.as_str()?.parse().ok());
            days.collect::<Option<Vec<_>>>()
        })
        .with_context(|| {
            format!(
                "`scan.nights` in {} is not a list of days of the week, like [\"sun\", \"wed\"]",
                file.display()
            )
        })
}

/// Records the version of `ns` the repository uses, and its harnesses. A `[skills]` table from an
/// `ns` that copied skills into the repository is dropped.
pub fn pin_write(root: &Path, pin: &Pin) -> Result<()> {
    let mut document = document_read(root)?;
    // Replacing the item, not the key, keeps the comment above the key.
    let mut set = |key: &str, new: Item| match document.get_mut(key) {
        Some(item) => *item = new,
        None => {
            document.insert(key, new);
        }
    };
    if let Some(version) = &pin.version {
        set("version", value(version));
    }
    let names: Array = pin.harness.iter().map(|kind| kind.name()).collect();
    set("harness", value(names));
    document.remove("skills");
    let file = file_find(root);
    std::fs::create_dir_all(file.parent().context("the manifest has no directory")?)?;
    std::fs::write(&file, document.to_string())
        .with_context(|| format!("cannot write {}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_file(text: &str) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        std::fs::write(file_find(tmp.path()), text).unwrap();
        tmp
    }

    fn outer(name: &str) -> Option<String> {
        (name == "OUTER").then(|| "/opt/bin:/usr/bin".to_string())
    }

    #[test]
    fn a_unit_env_fills_in_the_unit_its_workspace_and_ns_own_environment() {
        let tmp = env_file(
            "[run.env]\nSCCACHE_BASEDIRS = \"{workspace}\"\nIOF_UNIT = \"u-{unit}\"\n\
             PATH = \"/opt/jdk/bin:{env:OUTER}\"\nGONE = \"[{env:UNSET}]\"\nOPEN = \"a{b\"\n",
        );
        let env = unit_env_read(tmp.path())
            .unwrap()
            .expand(&UnitPlace {
                unit: "12",
                workspace: Path::new("/w/repo.workspaces/12"),
                outer: &outer,
            })
            .unwrap();
        assert_eq!(
            env,
            BTreeMap::from([
                ("GONE".to_string(), "[]".to_string()),
                ("IOF_UNIT".to_string(), "u-12".to_string()),
                ("OPEN".to_string(), "a{b".to_string()),
                (
                    "PATH".to_string(),
                    "/opt/jdk/bin:/opt/bin:/usr/bin".to_string()
                ),
                (
                    "SCCACHE_BASEDIRS".to_string(),
                    "/w/repo.workspaces/12".to_string()
                ),
            ])
        );
    }

    #[test]
    fn a_unit_env_written_inline_under_run_is_read_too() {
        let tmp = env_file("[run]\nenv = { A = \"{unit}\" }\n");
        let env = unit_env_read(tmp.path())
            .unwrap()
            .expand(&UnitPlace {
                unit: "3",
                workspace: Path::new("/w"),
                outer: &outer,
            })
            .unwrap();
        assert_eq!(env, BTreeMap::from([("A".to_string(), "3".to_string())]));
    }

    #[test]
    fn no_unit_env_is_an_empty_one() {
        let tmp = env_file("[run]\nmax_attempts = 2\n");
        assert_eq!(unit_env_read(tmp.path()).unwrap(), UnitEnv::default());
    }

    #[test]
    fn an_unknown_placeholder_is_a_problem_and_an_error_naming_the_variable() {
        let tmp = env_file("[run.env]\nA = \"{unit}\"\nB = \"x{wokspace}\"\nC = \"{env:}\"\n");
        let env = unit_env_read(tmp.path()).unwrap();
        assert_eq!(
            env.problems(),
            [
                "`run.env.B` names `{wokspace}`, which is not `{unit}`, `{workspace}` or `{env:NAME}`",
                "`run.env.C` names `{env:}`, which is not `{unit}`, `{workspace}` or `{env:NAME}`",
            ]
        );
        let error = env
            .expand(&UnitPlace {
                unit: "3",
                workspace: Path::new("/w"),
                outer: &outer,
            })
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "`run.env.B` names `{wokspace}`, which is not `{unit}`, `{workspace}` or `{env:NAME}`"
        );
    }

    #[test]
    fn a_unit_env_that_is_not_a_table_of_strings_is_an_error() {
        for (text, says) in [
            ("[run]\nenv = 3\n", "`run.env` in"),
            ("[run.env]\nA = 3\n", "`run.env.A` in"),
        ] {
            let tmp = env_file(text);
            let error = format!("{:#}", unit_env_read(tmp.path()).unwrap_err());
            assert!(error.contains(says), "{text}: {error}");
        }
    }

    fn pin(version: &str) -> Pin {
        Pin {
            version: Some(version.into()),
            harness: vec![Kind::Claude],
        }
    }

    fn model_file(text: &str) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        std::fs::write(file_find(tmp.path()), text).unwrap();
        tmp
    }

    #[test]
    fn a_new_pin_keeps_the_comment_above_the_harness_key() {
        let tmp = model_file("version = \"0.1.0\"\n# what it is\nharness = [\"claude\"]\n");
        pin_write(tmp.path(), &pin("0.2.0")).unwrap();
        assert_eq!(
            std::fs::read_to_string(file_find(tmp.path())).unwrap(),
            "version = \"0.2.0\"\n# what it is\nharness = [\"claude\"]\n"
        );
    }

    #[test]
    fn a_new_pin_keeps_the_comment_above_the_version_key() {
        let tmp = model_file("# ask before bumping\nversion = \"0.1.0\"\nharness = [\"claude\"]\n");
        pin_write(tmp.path(), &pin("0.2.0")).unwrap();
        assert_eq!(
            std::fs::read_to_string(file_find(tmp.path())).unwrap(),
            "# ask before bumping\nversion = \"0.2.0\"\nharness = [\"claude\"]\n"
        );
    }

    #[test]
    fn the_runner_times_default_to_22_00_and_06_00_and_come_from_the_settings() {
        let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        let got = runner_read(model_file("").path()).unwrap();
        assert_eq!(
            got,
            RunnerTimes {
                start: t(22, 0),
                until: t(6, 0)
            }
        );
        let got = runner_read(model_file("[runner]\nstart = \"23:15\"\n").path()).unwrap();
        assert_eq!(
            got,
            RunnerTimes {
                start: t(23, 15),
                until: t(6, 0)
            }
        );
        let got = runner_read(model_file("[runner]\nuntil = \"05:30\"\n").path()).unwrap();
        assert_eq!(
            got,
            RunnerTimes {
                start: t(22, 0),
                until: t(5, 30)
            }
        );
    }

    #[test]
    fn a_runner_time_that_is_not_a_time_of_day_is_an_error_naming_the_key_and_the_file() {
        for (text, key) in [
            ("[runner]\nstart = \"25:00\"\n", "runner.start"),
            ("[runner]\nuntil = \"dawn\"\n", "runner.until"),
            ("[runner]\nstart = 22\n", "runner.start"),
        ] {
            let err = runner_read(model_file(text).path())
                .unwrap_err()
                .to_string();
            assert!(err.contains(key), "{text}: {err}");
            assert!(err.contains("nightshift.toml"), "{text}: {err}");
        }
    }

    #[test]
    fn with_no_model_table_every_place_takes_the_harness_default() {
        let tmp = model_file("version = \"1\"\n");
        for place in Place::ALL {
            assert_eq!(model_read(tmp.path(), place, None).unwrap(), None);
        }
    }

    #[test]
    fn the_default_key_applies_to_every_place() {
        let tmp = model_file("[model]\ndefault = \"sonnet\"\n");
        for place in Place::ALL {
            assert_eq!(
                model_read(tmp.path(), place, None).unwrap().as_deref(),
                Some("sonnet")
            );
        }
    }

    #[test]
    fn a_places_key_beats_the_default_and_others_keep_the_default() {
        let tmp = model_file("[model]\ndefault = \"sonnet\"\nbuild = \"opus\"\n");
        let read = |place| model_read(tmp.path(), place, None).unwrap();
        assert_eq!(read(Place::Build).as_deref(), Some("opus"));
        assert_eq!(read(Place::Review).as_deref(), Some("sonnet"));
    }

    #[test]
    fn a_place_with_a_key_and_no_default_leaves_the_others_on_the_harness_default() {
        let tmp = model_file("[model]\nreview = \"opus\"\n");
        assert_eq!(
            model_read(tmp.path(), Place::Review, None)
                .unwrap()
                .as_deref(),
            Some("opus")
        );
        assert_eq!(model_read(tmp.path(), Place::Triage, None).unwrap(), None);
    }

    #[test]
    fn an_option_beats_every_key_and_stands_without_a_table() {
        let tmp = model_file("[model]\ndefault = \"sonnet\"\nbuild = \"opus\"\n");
        let got = model_read(tmp.path(), Place::Build, Some("haiku")).unwrap();
        assert_eq!(got.as_deref(), Some("haiku"));
        let bare = model_file("");
        let got = model_read(bare.path(), Place::Build, Some("haiku")).unwrap();
        assert_eq!(got.as_deref(), Some("haiku"));
    }

    #[test]
    fn a_bad_model_table_is_an_error_naming_the_key_and_the_file() {
        for (text, key) in [
            ("[model]\nbuidl = \"opus\"\n", "model.buidl"),
            ("[model]\nbuild = \"\"\n", "model.build"),
            ("[model]\ndefault = 3\n", "model.default"),
        ] {
            let tmp = model_file(text);
            // Even an option, or a place the bad key does not touch, does not hide it.
            let err = model_read(tmp.path(), Place::Triage, Some("x"))
                .unwrap_err()
                .to_string();
            assert!(err.contains(key), "{text}: {err}");
            assert!(err.contains("nightshift.toml"), "{text}: {err}");
        }
    }

    fn effort_of(root: &Path, place: Place, option: Option<&str>) -> Result<Option<String>> {
        effort_read(root, place, option, &*crate::harness::get(), None)
    }

    #[test]
    fn an_effort_is_the_option_then_the_places_key_then_the_default_then_none() {
        let tmp = model_file("[effort]\ndefault = \"low\"\nreview = \"max\"\n");
        let read = |place, option| effort_of(tmp.path(), place, option).unwrap();
        assert_eq!(read(Place::Review, None).as_deref(), Some("max"));
        assert_eq!(read(Place::Triage, None).as_deref(), Some("low"));
        assert_eq!(read(Place::Review, Some("high")).as_deref(), Some("high"));
        let bare = model_file("");
        for place in Place::ALL {
            assert_eq!(effort_of(bare.path(), place, None).unwrap(), None);
        }
    }

    #[test]
    fn a_bad_effort_table_is_an_error_whichever_key_and_place_and_even_with_an_option() {
        for (text, says) in [
            ("[effort]\nbuidl = \"high\"\n", "effort.buidl"),
            ("[effort]\nbuild = \"\"\n", "effort.build"),
            ("[effort]\ndefault = 3\n", "effort.default"),
            ("[effort]\nbuild = \"hgih\"\n", "effort.build"),
            ("effort = \"high\"\n", "`effort`"),
        ] {
            let tmp = model_file(text);
            let err = effort_of(tmp.path(), Place::Triage, Some("low")).unwrap_err();
            let err = format!("{err:#}");
            assert!(
                err.contains(says) && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn an_effort_the_places_model_does_not_take_is_an_error_naming_both() {
        let tmp =
            model_file("[model]\nbuild = \"claude-opus-4-6\"\n[effort]\ndefault = \"xhigh\"\n");
        let check = |places: &[Place], model| {
            efforts_check(tmp.path(), places, &*crate::harness::get(), model)
        };
        check(&[Place::Review], None).unwrap();
        check(&[Place::Build], Some("claude-opus-5-5")).unwrap();
        let err = format!("{:#}", check(&Place::ALL, None).unwrap_err());
        for says in ["effort.default", "build sessions", "claude-opus-4-6"] {
            assert!(err.contains(says), "{err}");
        }
    }

    #[test]
    fn a_model_that_is_not_a_table_is_an_error() {
        let tmp = model_file("model = \"opus\"\n");
        let err = model_read(tmp.path(), Place::Build, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("`model`"), "{err}");
    }

    #[test]
    fn the_pin_is_recorded_and_the_rest_of_the_file_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        let original = "# my factory\nname = \"mine\"\n\n[queue]\nsource = \"github\" # why\n";
        std::fs::write(file_find(tmp.path()), original).unwrap();
        pin_write(tmp.path(), &pin("0.2.0")).unwrap();
        let text = std::fs::read_to_string(file_find(tmp.path())).unwrap();
        assert!(text.contains("# my factory"), "{text}");
        assert!(
            text.contains("[queue]\nsource = \"github\" # why"),
            "{text}"
        );
        assert!(text.contains("version = \"0.2.0\""), "{text}");
        assert!(text.contains("harness = [\"claude\"]"), "{text}");
        assert_eq!(pin_read(tmp.path()).unwrap(), pin("0.2.0"));
    }

    #[test]
    fn a_repository_with_no_manifest_has_no_version_and_uses_claude() {
        let tmp = tempfile::tempdir().unwrap();
        let read = pin_read(tmp.path()).unwrap();
        assert_eq!(read.version, None);
        assert_eq!(read.harness, vec![Kind::Claude]);
    }

    #[test]
    fn writing_the_pin_drops_the_skills_table_an_older_ns_left() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        std::fs::write(
            file_find(tmp.path()),
            "[skills]\nversion = \"0.1.0\"\nns-build = \"sha256:x\"\n",
        )
        .unwrap();
        pin_write(tmp.path(), &pin("0.2.0")).unwrap();
        let text = std::fs::read_to_string(file_find(tmp.path())).unwrap();
        assert!(
            !text.contains("[skills]") && !text.contains("sha256"),
            "{text}"
        );
    }

    #[test]
    fn a_file_that_still_holds_human_review_is_refused_and_told_what_replaced_it() {
        let tmp = tempfile::tempdir().unwrap();
        human_review_refuse(tmp.path()).unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        std::fs::write(file_find(tmp.path()), "[merge]\nqueue = true\n").unwrap();
        human_review_refuse(tmp.path()).unwrap();
        for text in [
            "[merge]\nhuman_review = [\"a/**\"]\n",
            "[merge]\nhuman_review = []\n",
            "merge = { human_review = 1 }\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = human_review_refuse(tmp.path()).unwrap_err().to_string();
            assert!(err.contains("`.github/CODEOWNERS`"), "{err}");
            assert!(err.contains("`*` stops at a `/`") && err.contains("`{a,b}` is no choice"));
        }
    }

    fn ui_of(text: &str) -> Result<Option<Ui>> {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        std::fs::write(file_find(tmp.path()), text).unwrap();
        ui_read(tmp.path())
    }

    #[test]
    fn a_repository_that_declares_no_ui_has_none() {
        for text in ["", "[ui]\n", "[ui]\npaths = []\ntests = \"npm test\"\n"] {
            assert_eq!(ui_of(text).unwrap(), None, "{text}");
        }
    }

    #[test]
    fn the_ui_is_its_paths_with_the_app_or_the_tests() {
        assert_eq!(
            ui_of("[ui]\npaths = [\"web/**\"]\nstart = \"npm start\"\nurl = \"http://localhost:3000\"\nsetup = \"npm run seed\"\n")
                .unwrap(),
            Some(Ui {
                paths: vec!["web/**".into()],
                app: Some(App {
                    start: "npm start".into(),
                    url: "http://localhost:3000".into(),
                    setup: Some("npm run seed".into()),
                }),
                tests: None,
            })
        );
        assert_eq!(
            ui_of("[ui]\npaths = [\"web/**\"]\ntests = \"npx playwright test\"\n").unwrap(),
            Some(Ui {
                paths: vec!["web/**".into()],
                app: None,
                tests: Some("npx playwright test".into()),
            })
        );
    }

    #[test]
    fn a_ui_ns_cannot_use_is_an_error_naming_the_key() {
        for (text, key) in [
            ("ui = 1\n", "`ui`"),
            ("[ui]\ntests = \"t\"\n", "`ui.paths`"),
            ("[ui]\npaths = \"web/**\"\ntests = \"t\"\n", "`ui.paths`"),
            ("[ui]\npaths = [1]\ntests = \"t\"\n", "`ui.paths`"),
            ("[ui]\npaths = [\"w\"]\n", "`ui.paths`"),
            (
                "[ui]\npaths = [\"w\"]\nstart = \"s\"\n",
                "`ui.start` and `ui.url`",
            ),
            (
                "[ui]\npaths = [\"w\"]\nurl = \"u\"\n",
                "`ui.start` and `ui.url`",
            ),
            (
                "[ui]\npaths = [\"w\"]\nsetup = \"s\"\ntests = \"t\"\n",
                "`ui.setup`",
            ),
            ("[ui]\npaths = [\"w\"]\ntests = 3\n", "`ui.tests`"),
            ("[ui]\npaths = [\"w\"]\ntests = \" \"\n", "`ui.tests`"),
        ] {
            let err = ui_of(text).unwrap_err().to_string();
            assert!(err.contains(key), "{text}: {err}");
        }
    }

    #[test]
    fn max_attempts_is_the_setting_or_the_default() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(max_attempts_read(tmp.path()).unwrap(), 3);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        std::fs::write(file_find(tmp.path()), "[run]\nmax_attempts = 5\n").unwrap();
        assert_eq!(max_attempts_read(tmp.path()).unwrap(), 5);
        std::fs::write(file_find(tmp.path()), "[run]\nmax_attempts = 1\n").unwrap();
        assert_eq!(max_attempts_read(tmp.path()).unwrap(), 1);
        std::fs::write(file_find(tmp.path()), "[merge]\nqueue = true\n").unwrap();
        assert_eq!(max_attempts_read(tmp.path()).unwrap(), 3);
    }

    #[test]
    fn max_attempts_that_is_not_a_whole_number_of_at_least_one_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[run]\nmax_attempts = 0\n",
            "[run]\nmax_attempts = -2\n",
            "[run]\nmax_attempts = \"3\"\n",
            "[run]\nmax_attempts = 2.5\n",
            "[run]\nmax_attempts = 4294967296\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = max_attempts_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("run.max_attempts") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn review_sessions_is_the_setting_or_the_default() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(review_sessions_read(tmp.path()).unwrap(), 3);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, sessions) in [
            ("[review]\nsessions = 1\n", 1),
            ("[review]\nsessions = 3\n", 3),
            ("[review]\nsessions = 6\n", 6),
            ("[run]\nmax_attempts = 2\n", 3),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(
                review_sessions_read(tmp.path()).unwrap(),
                sessions,
                "{text}"
            );
        }
    }

    #[test]
    fn review_sessions_that_is_not_1_3_or_6_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[review]\nsessions = 0\n",
            "[review]\nsessions = 2\n",
            "[review]\nsessions = 4\n",
            "[review]\nsessions = 7\n",
            "[review]\nsessions = -3\n",
            "[review]\nsessions = \"3\"\n",
            "[review]\nsessions = 2.5\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = review_sessions_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("review.sessions") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn review_verifiers_is_the_setting_or_3() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(review_verifiers_read(tmp.path()).unwrap(), 3);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, verifiers) in [
            ("[review]\nverifiers = 0\n", 0),
            ("[review]\nverifiers = 1\n", 1),
            ("[review]\nverifiers = 5\n", 5),
            ("[review]\nsessions = 6\n", 3),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(
                review_verifiers_read(tmp.path()).unwrap(),
                verifiers,
                "{text}"
            );
        }
    }

    #[test]
    fn review_max_rounds_is_the_setting_or_5() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(review_max_rounds_read(tmp.path()).unwrap(), 5);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, rounds) in [
            ("[review]\nmax_rounds = 1\n", 1),
            ("[review]\nmax_rounds = 8\n", 8),
            ("[run]\nmax_attempts = 2\n", 5),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(
                review_max_rounds_read(tmp.path()).unwrap(),
                rounds,
                "{text}"
            );
        }
    }

    #[test]
    fn review_max_rounds_that_is_not_a_whole_number_of_at_least_1_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[review]\nmax_rounds = 0\n",
            "[review]\nmax_rounds = -1\n",
            "[review]\nmax_rounds = \"5\"\n",
            "[review]\nmax_rounds = 2.5\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = review_max_rounds_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("review.max_rounds") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn review_verifiers_that_is_not_a_whole_number_of_at_least_0_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[review]\nverifiers = -1\n",
            "[review]\nverifiers = \"3\"\n",
            "[review]\nverifiers = 1.5\n",
            "[review]\nverifiers = 4294967296\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = review_verifiers_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("review.verifiers") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn retrospective_share_is_the_setting_or_25() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(retrospective_share_read(tmp.path()).unwrap(), 25.0);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, level) in [
            ("[grades]\nretrospective_share = 10\n", 10.0),
            ("[grades]\nretrospective_share = 0\n", 0.0),
            ("[grades]\nretrospective_share = 100\n", 100.0),
            ("[grades]\nretrospective_share = 12.5\n", 12.5),
            ("[run]\nmax_attempts = 2\n", 25.0),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(
                retrospective_share_read(tmp.path()).unwrap(),
                level,
                "{text}"
            );
        }
    }

    #[test]
    fn retrospective_share_outside_0_to_100_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[grades]\nretrospective_share = -1\n",
            "[grades]\nretrospective_share = 101\n",
            "[grades]\nretrospective_share = 100.5\n",
            "[grades]\nretrospective_share = nan\n",
            "[grades]\nretrospective_share = \"25\"\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = retrospective_share_read(tmp.path())
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("grades.retrospective_share") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn the_supervise_hooks_are_on_unless_the_setting_turns_them_off() {
        assert_eq!(
            supervise_hooks_read(model_file("").path()).unwrap(),
            SuperviseHooks::On
        );
        for (text, want) in [
            ("[supervise]\nhooks = true\n", SuperviseHooks::On),
            ("[supervise]\nhooks = false\n", SuperviseHooks::Off),
        ] {
            assert_eq!(
                supervise_hooks_read(model_file(text).path()).unwrap(),
                want,
                "{text}"
            );
        }
        let tmp = model_file("[supervise]\nhooks = \"no\"\n");
        let err = supervise_hooks_read(tmp.path()).unwrap_err().to_string();
        assert!(err.contains("`supervise.hooks`"), "{err}");
        assert!(err.contains("is not true or false"), "{err}");
    }

    #[test]
    fn merge_queue_is_the_setting_or_on() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(merge_queue_read(tmp.path()).unwrap());
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, queue) in [
            ("[merge]\nqueue = false\n", false),
            ("[merge]\nqueue = true\n", true),
            ("[merge]\nmax_base_moves = 2\n", true),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(merge_queue_read(tmp.path()).unwrap(), queue, "{text}");
        }
    }

    #[test]
    fn reserve_after_conflict_is_the_setting_or_true_and_anything_but_a_boolean_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(reserve_after_conflict_read(tmp.path()).unwrap());
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, reserve) in [
            ("[merge]\nreserve_after_conflict = false\n", false),
            ("[merge]\nreserve_after_conflict = true\n", true),
            ("[merge]\nqueue = true\n", true),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(
                reserve_after_conflict_read(tmp.path()).unwrap(),
                reserve,
                "{text}"
            );
        }
        std::fs::write(
            file_find(tmp.path()),
            "[merge]\nreserve_after_conflict = \"no\"\n",
        )
        .unwrap();
        let err = reserve_after_conflict_read(tmp.path())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("merge.reserve_after_conflict") && err.contains("nightshift.toml"),
            "{err}"
        );
    }

    #[test]
    fn merge_queue_that_is_not_a_boolean_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[merge]\nqueue = \"true\"\n",
            "[merge]\nqueue = 1\n",
            "[merge]\nqueue = 2.5\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = merge_queue_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("merge.queue") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn max_base_moves_is_the_setting_or_the_default() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(max_base_moves_read(tmp.path()).unwrap(), 3);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, moves) in [
            ("[merge]\nmax_base_moves = 1\n", 1),
            ("[merge]\nmax_base_moves = 7\n", 7),
            ("[merge]\nqueue = true\n", 3),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(max_base_moves_read(tmp.path()).unwrap(), moves, "{text}");
        }
    }

    #[test]
    fn max_base_moves_that_is_not_a_whole_number_of_at_least_one_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[merge]\nmax_base_moves = 0\n",
            "[merge]\nmax_base_moves = -1\n",
            "[merge]\nmax_base_moves = \"3\"\n",
            "[merge]\nmax_base_moves = 2.5\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = max_base_moves_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("merge.max_base_moves") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn max_running_is_the_setting_or_one() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(max_running_read(tmp.path()).unwrap(), 1);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, max) in [
            ("[run]\nmax_running = 1\n", 1),
            ("[run]\nmax_running = 3\n", 3),
            ("[run]\nmax_attempts = 2\n", 1),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(max_running_read(tmp.path()).unwrap(), max, "{text}");
        }
    }

    #[test]
    fn max_running_that_is_not_a_whole_number_of_at_least_one_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for value in ["0", "-1", "\"x\"", "\"3\"", "2.5"] {
            let text = format!("[run]\nmax_running = {value}\n");
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = max_running_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("run.max_running") && err.contains("nightshift.toml"),
                "{value}: {err}"
            );
        }
    }

    #[test]
    fn min_free_disk_is_the_size_in_bytes_or_none() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(min_free_disk_read(tmp.path()).unwrap(), None);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (value, bytes) in [
            ("1K", 1_024),
            ("500M", 524_288_000),
            ("20G", 21_474_836_480),
            ("2T", 2_199_023_255_552),
        ] {
            let text = format!("[run]\nmin_free_disk = \"{value}\"\n");
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(min_free_disk_read(tmp.path()).unwrap(), Some(bytes));
        }
    }

    #[test]
    fn min_free_disk_that_is_not_a_size_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for value in [
            "\"20X\"",
            "\"\"",
            "\"G\"",
            "\"20\"",
            "20",
            "\"0G\"",
            "\"-1G\"",
            "\"+1G\"",
            "\"1.5G\"",
            "\"20é\"",
            "\"99999999999T\"",
        ] {
            let text = format!("[run]\nmin_free_disk = {value}\n");
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = min_free_disk_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("run.min_free_disk") && err.contains("nightshift.toml"),
                "{value}: {err}"
            );
        }
    }

    #[test]
    fn transcript_days_is_the_setting_or_the_default() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(transcript_days_read(tmp.path()).unwrap(), Keep::Days(7));
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, keep) in [
            ("[run]\ntranscript_days = 0\n", Keep::Forever),
            ("[run]\ntranscript_days = 7\n", Keep::Days(7)),
            ("[run]\ntranscript_days = 30\n", Keep::Days(30)),
            ("[run]\nmax_attempts = 2\n", Keep::Days(7)),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(transcript_days_read(tmp.path()).unwrap(), keep, "{text}");
        }
    }

    #[test]
    fn transcript_days_that_is_not_a_whole_number_of_at_least_zero_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[run]\ntranscript_days = -1\n",
            "[run]\ntranscript_days = \"7\"\n",
            "[run]\ntranscript_days = 2.5\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = transcript_days_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("run.transcript_days") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn ci_timeout_is_the_setting_or_1800_seconds() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(ci_timeout_read(tmp.path()).unwrap(), 1800);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, seconds) in [
            ("[ship]\nci_timeout_seconds = 1\n", 1),
            ("[ship]\nci_timeout_seconds = 2400\n", 2400),
            ("[run]\nmax_attempts = 2\n", 1800),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(ci_timeout_read(tmp.path()).unwrap(), seconds, "{text}");
        }
    }

    #[test]
    fn ci_timeout_that_is_not_a_whole_number_above_zero_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[ship]\nci_timeout_seconds = 0\n",
            "[ship]\nci_timeout_seconds = -5\n",
            "[ship]\nci_timeout_seconds = \"60\"\n",
            "[ship]\nci_timeout_seconds = 2.5\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = ci_timeout_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("ship.ci_timeout_seconds") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn one_unit_per_area_is_the_setting_or_true_and_anything_but_a_boolean_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(one_unit_per_area_read(tmp.path()).unwrap());
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, on) in [
            ("[run]\none_unit_per_area = false\n", false),
            ("[run]\none_unit_per_area = true\n", true),
            ("[run]\nmax_attempts = 2\n", true),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(one_unit_per_area_read(tmp.path()).unwrap(), on, "{text}");
        }
        std::fs::write(file_find(tmp.path()), "[run]\none_unit_per_area = \"no\"\n").unwrap();
        let err = one_unit_per_area_read(tmp.path()).unwrap_err().to_string();
        assert!(
            err.contains("run.one_unit_per_area") && err.contains("nightshift.toml"),
            "{err}"
        );
    }

    #[test]
    fn rebase_on_resume_is_the_setting_or_true_and_anything_but_a_boolean_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(rebase_on_resume_read(tmp.path()).unwrap());
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, rebase) in [
            ("[run]\nrebase_on_resume = false\n", false),
            ("[run]\nrebase_on_resume = true\n", true),
            ("[run]\nmax_attempts = 2\n", true),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(rebase_on_resume_read(tmp.path()).unwrap(), rebase, "{text}");
        }
        std::fs::write(file_find(tmp.path()), "[run]\nrebase_on_resume = \"no\"\n").unwrap();
        let err = rebase_on_resume_read(tmp.path()).unwrap_err().to_string();
        assert!(
            err.contains("run.rebase_on_resume") && err.contains("nightshift.toml"),
            "{err}"
        );
    }

    #[test]
    fn recheck_locally_is_the_setting_or_true() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(recheck_locally_read(tmp.path()).unwrap());
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, recheck) in [
            ("[ship]\nrecheck_locally = false\n", false),
            ("[ship]\nrecheck_locally = true\n", true),
            ("[ship]\nci_timeout_seconds = 60\n", true),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(recheck_locally_read(tmp.path()).unwrap(), recheck, "{text}");
        }
    }

    #[test]
    fn recheck_locally_that_is_not_a_boolean_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for text in [
            "[ship]\nrecheck_locally = \"false\"\n",
            "[ship]\nrecheck_locally = 0\n",
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = recheck_locally_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains("ship.recheck_locally") && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn check_tools_timeout_is_the_setting_or_30_seconds() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(check_tools_timeout_read(tmp.path()).unwrap(), 30);
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, seconds) in [
            ("[check]\ntools_timeout_seconds = 1\n", 1),
            ("[check]\ntools = [\"cargo\"]\n", 30),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(
                check_tools_timeout_read(tmp.path()).unwrap(),
                seconds,
                "{text}"
            );
        }
        std::fs::write(
            file_find(tmp.path()),
            "[check]\ntools_timeout_seconds = 0\n",
        )
        .unwrap();
        let err = check_tools_timeout_read(tmp.path())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("`check.tools_timeout_seconds` in")
                && err.contains("is not a whole number above 0"),
            "{err}"
        );
    }

    #[test]
    fn retrospective_is_enabled_with_no_model_unless_the_file_says_otherwise() {
        let tmp = tempfile::tempdir().unwrap();
        let want = |enabled, model: Option<&str>| Retrospective {
            enabled,
            model: model.map(String::from),
        };
        assert_eq!(retrospective_read(tmp.path()).unwrap(), want(true, None));
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, expected) in [
            ("[retrospective]\nenabled = false\n", want(false, None)),
            (
                "[retrospective]\nmodel = \"opus\"\n",
                want(true, Some("opus")),
            ),
            ("[run]\nmax_attempts = 2\n", want(true, None)),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            assert_eq!(retrospective_read(tmp.path()).unwrap(), expected, "{text}");
        }
    }

    #[test]
    fn a_retrospective_value_of_the_wrong_type_is_an_error_naming_the_key_and_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (text, key) in [
            (
                "[retrospective]\nenabled = \"no\"\n",
                "retrospective.enabled",
            ),
            ("[retrospective]\nenabled = 0\n", "retrospective.enabled"),
            ("[retrospective]\nmodel = 3\n", "retrospective.model"),
        ] {
            std::fs::write(file_find(tmp.path()), text).unwrap();
            let err = retrospective_read(tmp.path()).unwrap_err().to_string();
            assert!(
                err.contains(key) && err.contains("nightshift.toml"),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn an_unknown_harness_is_an_error_and_codex_is_not_supported_yet() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        for (name, message) in [
            ("codex", "not supported yet"),
            ("vim", "no harness named vim"),
        ] {
            std::fs::write(file_find(tmp.path()), format!("harness = [\"{name}\"]\n")).unwrap();
            let err = pin_read(tmp.path()).unwrap_err();
            assert!(err.to_string().contains(message), "{err}");
        }
    }
}
