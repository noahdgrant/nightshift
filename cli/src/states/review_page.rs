//! The repository's review page: where review looks hardest and what it leaves out. A review is
//! handed the page's text as it was before the unit's change, so a unit cannot loosen the review
//! that judges it.

/// Where the page is, from the repository root.
pub const PATH: &str = "docs/agents/review.md";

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
