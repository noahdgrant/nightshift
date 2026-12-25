//! The repository's review page: what failure means there, and what a review checks and skips.
//! Claude Code's `/code-review` reads the same file. A review is handed the page's text as it was
//! before the unit's change, so a unit cannot loosen the review that judges it.

/// Where the page is, from the repository root.
pub const PATH: &str = "REVIEW.md";

/// Where the page was before it moved to `PATH`. Nothing reads it there.
pub const OLD_PATH: &str = "docs/agents/review.md";

/// The first version `ns init` writes. A review can use it as it is, and `ns doctor` fails until a
/// person has made it specific. How to review is in `ns-sdlc-review` and not here.
pub const TEMPLATE: &str = "# Review

What a review of a change here must know. Read by `ns-sdlc-review`, by the risk classifier that says whether a person must look at a change before it merges, and by Claude Code's `/code-review`.

## What this is

<!-- Say in a few sentences what the product is, who uses it and how a change reaches them. -->

## Where the risks are

<!-- Say in plain sentences which parts hurt somebody when they break: logins, money, people's data, what is released. A short description works better than a list of rules. -->

## What is costly to fix

<!-- Say what a later change cannot simply put right, such as lost data or a release already installed, and what is cheap to fix, so that safe changes are not held. -->

## What failure means here

<!-- Make this specific to the risks above. -->

A change fails here when it breaks something that works today, loses or leaks data, or cannot be undone.

## Evidence

Every finding names a file and a line, or the screenshot that shows it, and says what goes wrong there.

## What to skip

- Style, and anything else `.nightshift/check` already fails on.
- The contents of generated files, but not one that is stale or edited by hand.

## Nits

At most five, after everything else.
";

/// The part of a review's instructions that holds the page. A repository without one is said to
/// have none, so the session does not take a page the change adds for it.
pub fn section(page: Option<&str>) -> String {
    let page = page.map_or("The repository has none.", str::trim_end);
    format!("# The review page\n\n{page}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_section_holds_the_page_or_says_there_is_none() {
        assert_eq!(
            section(Some("# Review\n\nLook here.\n")),
            "# The review page\n\n# Review\n\nLook here."
        );
        assert_eq!(
            section(None),
            "# The review page\n\nThe repository has none."
        );
    }

    #[test]
    fn the_review_skill_reads_the_section_and_names_the_page() {
        let skill = crate::skill::load(crate::skill::REVIEW).unwrap();
        assert!(skill.contains("`# The review page`"));
        assert!(skill.contains(&format!("`git show <base>:{PATH}`")));
    }
}
