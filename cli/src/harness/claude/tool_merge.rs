//! Merges a session makes with a tool of an MCP server.

use serde_json::Value;

use crate::forge::{
    ChangeRequestName, ChangeRequestPlace, MergeAsked, MergeRead, MergeTarget, MergeWhen,
};

const NAMES: [&str; 14] = [
    "pullNumber",
    "pull_number",
    "pullRequestNumber",
    "pull_request_number",
    "prNumber",
    "pr_number",
    "number",
    "pr",
    "pullRequest",
    "url",
    "pullRequestUrl",
    "pull_request_url",
    "prUrl",
    "pr_url",
];
const REPOSITORIES: [&str; 4] = ["repo", "repository", "repo_name", "repository_name"];
const HOWS: [&str; 6] = [
    "auto",
    "expectedHeadSha",
    "mergeMethod",
    "merge_method",
    "method",
    "stack",
];

/// The merge that the tool `name` makes with `input`, when the name says that it merges a pull
/// request.
pub fn read(name: &str, input: &Value) -> Option<MergeAsked> {
    let (_, tool) = name.strip_prefix("mcp__")?.rsplit_once("__")?;
    let words = words_split(tool);
    let has = |word: &str| words.iter().any(|w| w == word);
    // Those that read something of a merge, or take an automatic one back.
    const OTHERS: [&str; 10] = [
        "can",
        "cancel",
        "check",
        "conflicts",
        "disable",
        "get",
        "is",
        "list",
        "read",
        "status",
    ];
    let of_change = has("pr") || has("pullrequest") || (has("pull") && has("request"));
    if !has("merge") || !of_change || OTHERS.iter().any(|other| has(other)) {
        return None;
    }
    Some(MergeAsked {
        target: target_read(input).map_or(MergeTarget::Unknown, MergeTarget::Known),
        when: if has("auto") || input["auto"] == true {
            MergeWhen::RequirementsMet
        } else {
            MergeWhen::Now
        },
        commit: input["expectedHeadSha"].as_str().map(String::from),
        read: extent_read(input),
    })
}

/// Whether every field of `input` is known, says one thing and has a value that is understood.
fn extent_read(input: &Value) -> MergeRead {
    let given: Vec<&str> = input
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, _)| key.as_str())
        .collect();
    let count = |keys: &[&str]| given.iter().filter(|key| keys.contains(key)).count();
    let known = count(&NAMES) + count(&REPOSITORIES) + count(&HOWS) + count(&["owner"]);
    let switch = |key: &str| input[key].is_null() || input[key].is_boolean();
    if known == given.len()
        && count(&NAMES) <= 1
        && count(&REPOSITORIES) <= 1
        && switch("auto")
        && switch("stack")
    {
        MergeRead::Whole
    } else {
        MergeRead::InPart
    }
}

/// The one pull request `input` names, or that of the current branch when it has only fields that
/// say how to merge. `None` when it does not say for certain.
fn target_read(input: &Value) -> Option<ChangeRequestPlace> {
    // Words of a field that may say where the pull request is.
    const PLACES: [&str; 9] = [
        "environment",
        "host",
        "org",
        "organization",
        "owner",
        "project",
        "repo",
        "repository",
        "workspace",
    ];
    // Those below it in its stack are merged too.
    if input["stack"] == true {
        return None;
    }
    let given: Vec<(&str, &Value)> = input
        .as_object()?
        .iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| (key.as_str(), value))
        .collect();
    let find = |keys: &[&str]| given.iter().find(|(key, _)| keys.contains(key));
    let Some((_, named)) = find(&NAMES) else {
        let plain = given.iter().all(|(key, _)| HOWS.contains(key));
        return plain.then_some(ChangeRequestPlace {
            name: ChangeRequestName::CurrentBranch,
            repository: None,
        });
    };
    let named = match named {
        Value::String(text) if !text.is_empty() && !text.starts_with('-') => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    let unknown = given.iter().any(|(key, _)| {
        *key != "owner"
            && !REPOSITORIES.contains(key)
            && words_split(key)
                .iter()
                .any(|w| PLACES.contains(&w.as_str()))
    });
    if unknown {
        return None;
    }
    let owner = find(&["owner"]).map(|(_, owner)| owner.as_str());
    let repository = match (owner, find(&REPOSITORIES).map(|(_, repo)| repo.as_str())) {
        (None, None) => None,
        (Some(Some(owner)), Some(Some(repo))) if !repo.contains('/') => {
            Some(format!("{owner}/{repo}"))
        }
        (_, Some(Some(repo))) if repo.contains('/') => Some(repo.to_string()),
        _ => return None,
    };
    Some(ChangeRequestPlace {
        name: ChangeRequestName::Given(named),
        repository,
    })
}

/// The words of `mergePullRequest`, `merge_pull_request` or `merge-pull-request`, in small letters.
fn words_split(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut small = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && small) {
            words.push(String::new());
        }
        if c.is_ascii_alphanumeric() {
            if let Some(word) = words.last_mut() {
                word.push(c.to_ascii_lowercase());
            }
        }
        small = c.is_ascii_lowercase();
    }
    words
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_tool_that_merges_a_pull_request_is_read_with_the_one_its_input_names() {
        let known = |name: &str, repository: Option<&str>, when| {
            let place = ChangeRequestPlace {
                name: ChangeRequestName::Given(name.into()),
                repository: repository.map(String::from),
            };
            Some((MergeTarget::Known(place), when))
        };
        let unknown = || Some((MergeTarget::Unknown, MergeWhen::Now));
        let here = json!({ "owner": "o", "repo": "r", "pullNumber": 34 });
        for (tool, input, expected) in [
            (
                "mcp__github__merge_pull_request",
                here.clone(),
                known("34", Some("o/r"), MergeWhen::Now),
            ),
            (
                "mcp__plugin_gh_gh__mergePullRequest",
                json!({ "url": "https://github.com/o/r/pull/34" }),
                known("https://github.com/o/r/pull/34", None, MergeWhen::Now),
            ),
            (
                "mcp__t3-code__pull_request_merge",
                json!({ "number": 34, "repository": "o/r", "auto": true }),
                known("34", Some("o/r"), MergeWhen::RequirementsMet),
            ),
            (
                "mcp__x__merge-pr",
                json!({ "number": "34", "repo": "r" }),
                unknown(),
            ),
            (
                "mcp__x__merge_pr",
                json!({ "pr": 34, "repo": "o/r" }),
                known("34", Some("o/r"), MergeWhen::Now),
            ),
            (
                "mcp__x__merge_pr",
                json!({ "pullRequest": "34" }),
                known("34", None, MergeWhen::Now),
            ),
            (
                "mcp__x__merge_pr",
                json!({ "method": "squash" }),
                Some((
                    MergeTarget::Known(ChangeRequestPlace {
                        name: ChangeRequestName::CurrentBranch,
                        repository: None,
                    }),
                    MergeWhen::Now,
                )),
            ),
            // What it merges is not said, or in a way that is not known.
            ("mcp__x__merge_pr", json!({ "title": "x" }), unknown()),
            ("mcp__x__merge_pr", json!({ "repo": "o/r" }), unknown()),
            (
                "mcp__x__merge_pr",
                json!({ "pullRequest": { "id": 34 } }),
                unknown(),
            ),
            (
                "mcp__x__merge_pr",
                json!({ "number": 34, "repoName": "r" }),
                unknown(),
            ),
            (
                "mcp__x__merge_pr",
                json!({ "number": 34, "repositoryFullName": "o/r" }),
                unknown(),
            ),
            (
                "mcp__x__merge_pr",
                json!({ "number": 34, "owner": "o" }),
                unknown(),
            ),
            ("mcp__x__get_pull_request_merge_status", here.clone(), None),
            ("mcp__x__disable_pr_auto_merge", here.clone(), None),
            ("mcp__x__merge_branches", here.clone(), None),
            ("merge_pull_request", here, None),
        ] {
            let asked = read(tool, &input).map(|asked| (asked.target, asked.when));
            assert_eq!(asked, expected, "{tool}");
        }
    }
}
