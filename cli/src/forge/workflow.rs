//! What a GitHub Actions workflow is sure to report. A branch rule that requires a check nobody
//! reports has every change request wait for ever, so anything not sure counts as not reported.

use yaml_rust2::yaml::Hash;
use yaml_rust2::{Yaml, YamlLoader};

/// What a check has to report on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Each commit pushed to a change request.
    ChangeRequest,
    /// The merge that a merge queue tries.
    MergeQueue,
}

impl Event {
    /// Its key under `on:`.
    fn key(self) -> &'static str {
        match self {
            Event::ChangeRequest => "pull_request",
            Event::MergeQueue => "merge_group",
        }
    }

    /// The activity types that a workflow which lists its own must have, or it misses some.
    fn types(self) -> &'static [&'static str] {
        match self {
            Event::ChangeRequest => &["opened", "synchronize", "reopened"],
            Event::MergeQueue => &["checks_requested"],
        }
    }
}

/// Why the workflow `text` is not sure to report `check` on every `event`, as the end of a sentence
/// about it; `None` when it is.
pub fn doubt(text: &str, check: &str, event: Event) -> Option<String> {
    let documents = match YamlLoader::load_from_str(text) {
        Ok(documents) => documents,
        Err(e) => return Some(format!("is not valid YAML ({e})")),
    };
    let [Yaml::Hash(workflow)] = documents.as_slice() else {
        return Some("is not a workflow".into());
    };
    job_doubt(workflow, check).or_else(|| event_doubt(get(workflow, "on"), event))
}

fn get<'a>(hash: &'a Hash, key: &str) -> Option<&'a Yaml> {
    hash.get(&Yaml::String(key.into()))
}

/// The strings of a list, or the one string that stands for a list of one.
fn strings(yaml: &Yaml) -> Vec<&str> {
    match yaml.as_vec() {
        Some(list) => list.iter().filter_map(Yaml::as_str).collect(),
        None => yaml.as_str().into_iter().collect(),
    }
}

/// A check has the name of its job, or the job's id when that has no name. The name of the workflow
/// is no part of it.
fn job_doubt(workflow: &Hash, check: &str) -> Option<String> {
    let jobs = get(workflow, "jobs").and_then(Yaml::as_hash);
    if let Some(stuck) = jobs.and_then(job_stuck) {
        return Some(format!(
            "has `needs` in the job `{stuck}` that names no job, or one that waits for it in turn"
        ));
    }
    let job = jobs.into_iter().flatten().find_map(|(id, job)| {
        let name = match job.as_hash().and_then(|job| get(job, "name")) {
            Some(name) => name,
            None => id,
        };
        (name.as_str() == Some(check)).then_some(job)
    });
    let Some(job) = job.and_then(Yaml::as_hash) else {
        return Some(format!("has no job with the name `{check}`"));
    };
    // A job skipped by its own `if` is reported as passed, so that one is no doubt.
    if get(job, "strategy").is_some() {
        return Some(format!(
            "has a matrix in the job `{check}`, which may report one check for each of its cases, under other names"
        ));
    }
    if get(job, "uses").is_some() {
        return Some(format!(
            "calls another workflow in the job `{check}`, whose checks have longer names"
        ));
    }
    if is_empty(get(job, "runs-on")) || is_empty(get(job, "steps")) {
        return Some(format!(
            "has no `runs-on` or no `steps` in the job `{check}`, or an empty one, so it cannot run"
        ));
    }
    None
}

/// Whether a key is missing or has no value.
fn is_empty(value: Option<&Yaml>) -> bool {
    match value {
        None | Some(Yaml::Null) => true,
        Some(Yaml::String(text)) => text.trim().is_empty(),
        Some(Yaml::Array(list)) => list.is_empty(),
        Some(Yaml::Hash(keys)) => keys.is_empty(),
        Some(_) => false,
    }
}

/// The first of `jobs` that could never start, since a job it needs is not there or needs it back.
fn job_stuck(jobs: &Hash) -> Option<&str> {
    let mut waiting: Vec<(&str, Vec<&str>)> = jobs
        .iter()
        .map(|(id, job)| {
            let needs = match job.as_hash().and_then(|job| get(job, "needs")) {
                None => Vec::new(),
                // One that is no name, such as a number or nothing, is no job's.
                Some(Yaml::Array(list)) => list.iter().map(|n| n.as_str().unwrap_or("")).collect(),
                Some(one) => vec![one.as_str().unwrap_or("")],
            };
            (id.as_str().unwrap_or("?"), needs)
        })
        .collect();
    let mut started: Vec<&str> = Vec::new();
    while !waiting.is_empty() {
        let (ready, rest): (Vec<_>, Vec<_>) = waiting
            .into_iter()
            .partition(|(_, needs)| needs.iter().all(|need| started.contains(need)));
        if ready.is_empty() {
            return rest.first().map(|(id, _)| *id);
        }
        started.extend(ready.iter().map(|(id, _)| *id));
        waiting = rest;
    }
    None
}

fn event_doubt(on: Option<&Yaml>, event: Event) -> Option<String> {
    let key = event.key();
    let settings = match on {
        Some(Yaml::Hash(events)) => get(events, key),
        Some(on) if strings(on).contains(&key) => return None,
        Some(_) | None => None,
    };
    let settings = match settings {
        None => return Some(format!("does not run on `{key}`")),
        Some(Yaml::Null) => return None,
        Some(settings) => settings,
    };
    let Some(settings) = settings.as_hash() else {
        return Some(format!("has settings of `{key}` that ns cannot read"));
    };
    for (name, value) in settings {
        let name = name.as_str().unwrap_or_default();
        if name != "types" {
            return Some(format!(
                "has `{name}` under `{key}`, so it may not run on each one"
            ));
        }
        let types = strings(value);
        if let Some(lacks) = event.types().iter().find(|t| !types.contains(t)) {
            return Some(format!("does not have `{lacks}` in the types of `{key}`"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const JOB: &str = "    runs-on: x\n    steps: [{ run: a }]\n";

    fn on(events: &str) -> Option<String> {
        let text = format!("on: {events}\njobs:\n  a:\n    name: One\n{JOB}");
        doubt(&text, "One", Event::ChangeRequest)
    }

    fn job(job: &str) -> Option<String> {
        let text = format!("name: One\non: pull_request\njobs:\n{job}");
        doubt(&text, "One", Event::ChangeRequest)
    }

    #[test]
    fn a_job_reports_its_name_or_its_id_when_it_has_none() {
        for (sure, text) in [
            (true, "  a:\n    name: One\n"),
            (true, "  a:\n    name: \"One\" # its name\n"),
            (true, "  One:\n"),
            (true, "  a:\n    name: One\n    if: github.actor != 'x'\n"),
            // The name of the workflow, of a step and of a job that has another.
            (false, "  a:\n"),
            (false, "  One:\n    name: Two\n"),
            (false, "  a:\n    name: One more\n"),
            (false, "  a:\n    env: { name: One }\n"),
            (false, "  a:\n    name: ${{ 'One' }}\n"),
        ] {
            assert_eq!(job(&format!("{text}{JOB}")).is_none(), sure, "{text}");
        }
        let step = "  a:\n    runs-on: x\n    steps:\n      - name: One\n        run: a\n";
        assert!(job(step).unwrap().contains("no job with the name `One`"));
    }

    #[test]
    fn a_job_that_may_report_other_names_or_not_run_is_in_doubt() {
        for (text, why) in [
            (
                format!("  One:\n    strategy: {{ matrix: {{ a: [1] }} }}\n{JOB}"),
                "a matrix",
            ),
            ("  One:\n    uses: ./a.yml\n".into(), "another workflow"),
            ("  One:\n    steps: [{ run: a }]\n".into(), "cannot run"),
            (
                "  One:\n    runs-on:\n    steps: [{ run: a }]\n".into(),
                "cannot run",
            ),
            (
                "  One:\n    runs-on: ''\n    steps: [{ run: a }]\n".into(),
                "cannot run",
            ),
            ("  One:\n    runs-on: x\n    steps:\n".into(), "cannot run"),
            (
                "  One:\n    runs-on: x\n    steps: []\n".into(),
                "cannot run",
            ),
        ] {
            assert!(job(&text).unwrap().contains(why), "{text}");
        }
    }

    #[test]
    fn a_job_that_needs_one_that_never_starts_spoils_the_whole_file() {
        let jobs = |one: &str, two: &str| {
            job(&format!(
                "  One:\n{one}{JOB}  two:\n{two}{JOB}  three:\n{JOB}"
            ))
        };
        for (one, two) in [
            ("", ""),
            ("    needs: two\n", "    needs: [three]\n"),
            ("    needs: [two, three]\n", ""),
        ] {
            assert_eq!(jobs(one, two), None, "{one}{two}");
        }
        for (one, two, stuck) in [
            ("    needs: gone\n", "", "`One`"),
            ("    needs: [two, gone]\n", "", "`One`"),
            ("    needs: One\n", "", "`One`"),
            ("    needs:\n", "", "`One`"),
            ("", "    needs: gone\n", "`two`"),
            ("    needs: two\n", "    needs: One\n", "`One`"),
        ] {
            let said = jobs(one, two).unwrap();
            assert!(said.contains(stuck), "{one}{two}: {said}");
        }
    }

    #[test]
    fn a_workflow_has_to_run_on_each_push_to_each_change_request() {
        for sure in [
            "pull_request",
            "[push, pull_request]",
            "{ pull_request: }",
            "{ pull_request: { types: [reopened, opened, synchronize, edited] } }",
        ] {
            assert_eq!(on(sure), None, "{sure}");
        }
        for (events, why) in [
            ("push", "does not run on `pull_request`"),
            ("[pull_request_target]", "does not run on `pull_request`"),
            ("{ push: }", "does not run on `pull_request`"),
            ("{ pull_request: { paths: [a] } }", "`paths`"),
            ("{ pull_request: { branches: [main] } }", "`branches`"),
            ("{ pull_request: { types: opened } }", "`synchronize`"),
            ("{ pull_request: 3 }", "cannot read"),
        ] {
            let said = on(events).unwrap();
            assert!(said.contains(why), "{events}: {said}");
        }
    }

    #[test]
    fn a_merge_queue_needs_an_event_of_its_own() {
        let queue = |events: &str| {
            let text = format!("on: {events}\njobs:\n  One:\n{JOB}");
            doubt(&text, "One", Event::MergeQueue)
        };
        assert_eq!(queue("[pull_request, merge_group]"), None);
        assert_eq!(queue("{ merge_group: { types: checks_requested } }"), None);
        assert!(queue("pull_request").unwrap().contains("`merge_group`"));
        assert!(queue("{ merge_group: { branches: [a] } }").is_some());
    }

    #[test]
    fn what_is_not_one_workflow_reports_nothing() {
        for text in ["", "mine\n", "a: [", "a: 1\n---\nb: 2\n", "jobs: 3\n"] {
            assert!(doubt(text, "One", Event::ChangeRequest).is_some(), "{text}");
        }
    }
}
