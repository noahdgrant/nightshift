use serde_json::Value;

use super::tool_merge::words_split;
use super::written::PostInput;
use crate::forge::Posted;

pub fn read(name: &str, input: &Value) -> Option<Posted> {
    let (_, tool) = name.strip_prefix("mcp__")?.rsplit_once("__")?;
    let words = words_split(tool);
    let has = |word: &str| words.iter().any(|w| w == word);
    let of_forge =
        has("issue") || has("pr") || has("pullrequest") || (has("pull") && has("request"));
    if !of_forge || has("merge") {
        return None;
    }
    let input = PostInput::read(input);
    let text = input.body;
    if let Some(text) = text.filter(|text| !text.is_empty() || !has("review")) {
        return Some(Posted::Text(text));
    }
    // The review that holds them says it for all.
    let inline = input.comments.is_some_and(|c| !c.is_empty());
    inline.then(|| Posted::Text(String::new()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_tool_posts_the_body_it_gives_an_issue_or_a_pull_request() {
        let body = json!({ "body": "Hi" });
        let text = |text: &str| Some(Posted::Text(text.into()));
        for (tool, input, posted) in [
            ("mcp__t3-code__comment_on_issue", body.clone(), text("Hi")),
            (
                "mcp__t3-code__pull_request_create",
                body.clone(),
                text("Hi"),
            ),
            ("mcp__github__add_issue_comment", body.clone(), text("Hi")),
            ("mcp__x__createPullRequest", body.clone(), text("Hi")),
            (
                "mcp__t3-code__pull_request_review",
                json!({ "verdict": "comment", "comments": [{ "body": "Hi" }] }),
                text(""),
            ),
            (
                "mcp__t3-code__pull_request_review",
                json!({ "verdict": "approve", "body": "" }),
                None,
            ),
            ("mcp__t3-code__read_issue", json!({ "key": "4" }), None),
            ("mcp__github__merge_pull_request", body.clone(), None),
            ("mcp__mail__send", body.clone(), None),
            ("Write", body, None),
        ] {
            assert_eq!(read(tool, &input), posted, "{tool}");
        }
    }
}
