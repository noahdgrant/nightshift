//! The part of a change request's description that holds the unit's build summary. The marker that
//! opens it has the fingerprint of the summary it was written from, so `ship` can tell a summary that
//! has changed since from a section that someone has edited.

use std::ops::Range;

use super::risk;
use crate::marker::{
    BUILD_SUMMARY_END as END, BUILD_SUMMARY_OPEN as OPEN, SCREENSHOTS_END, SCREENSHOTS_START,
};
use crate::record_approval::fingerprint;

/// Goes above the section in a description that had none, whose own text may hold an older summary.
const ADDED: &str = "*`ns` keeps the summary below as it was last reviewed. A summary above it may be out of date.*";

const EDITED: &str = "An earlier summary, as someone edited it. The change was built again since.";

/// The section for `build`, a build summary.
pub fn section(build: &str) -> String {
    let build = text_of(build);
    format!("{OPEN}{} -->\n{build}\n{END}", fingerprint(&[&build]))
}

/// `build` with nothing in it that reads as a marker of a description.
fn text_of(build: &str) -> String {
    [SCREENSHOTS_START, SCREENSHOTS_END]
        .iter()
        .fold(risk::markers_off(build.trim()), |text, marker| {
            text.replace(marker, &marker.replace('<', "&lt;"))
        })
}

/// `body`, the description of an open change request, with the section for `build`. All outside the
/// section is kept as it is. A section written from this summary is left alone, edited or not. When
/// someone edited one that an earlier summary was written to, their text is kept, folded, below the
/// new section. A description with no section gets one ahead of the line that closes the unit, unless
/// it already holds the summary.
pub fn update(body: &str, build: &str) -> String {
    let new = section(build);
    let Some(have) = find(body) else {
        let plain = |text: &str| text.replace("\r\n", "\n");
        if plain(body).contains(&plain(&text_of(build))) {
            return body.to_string();
        }
        let (before, after) = body.split_at(body.rfind("\nCloses #").unwrap_or(body.len()));
        let above = match before.trim_end() {
            "" => String::new(),
            words => format!("{words}\n\n{ADDED}\n\n"),
        };
        let below = match after.trim_start() {
            "" => String::new(),
            line => format!("\n\n{line}"),
        };
        return format!("{above}{new}{below}");
    };
    if have.fingerprint == fingerprint(&[&text_of(build)]) {
        return body.to_string();
    }
    let text = have.text.trim();
    let edited = if text.is_empty() || have.fingerprint == fingerprint(&[text]) {
        String::new()
    } else {
        format!("\n\n<details>\n<summary>{EDITED}</summary>\n\n{text}\n\n</details>")
    };
    format!(
        "{}{new}{edited}{}",
        &body[..have.at.start],
        &body[have.at.end..]
    )
}

/// The section a description has.
struct Section<'a> {
    at: Range<usize>,
    /// Of the summary it was written from.
    fingerprint: &'a str,
    text: &'a str,
}

/// The last section of `body`: a marker someone left alone above it opens none.
fn find(body: &str) -> Option<Section<'_>> {
    let starts = body.rmatch_indices(OPEN).map(|(at, _)| at);
    // Within a line it is text that someone shows.
    let mut starts = starts.filter(|at| *at == 0 || body[..*at].ends_with('\n'));
    starts.find_map(|start| {
        let (fingerprint, rest) = body[start + OPEN.len()..].split_once(" -->")?;
        if !fingerprint.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let end = rest.find(END)?;
        let text_at = body.len() - rest.len();
        Some(Section {
            at: start..text_at + end + END.len(),
            fingerprint,
            text: &rest[..end],
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(section: &str) -> String {
        format!(
            "Mine.  \n\n{section}\n\n<!-- ns-risk -->\nheld\n<!-- /ns-risk -->\n\n\
             <!-- ns-approvals -->\nwaits\n<!-- /ns-approvals -->\n\nCloses #5\n"
        )
    }

    #[test]
    fn a_new_summary_replaces_the_old_one_and_nothing_else() {
        assert_eq!(
            update(&around(&section("old\n\nRevert it.\n")), "new\n"),
            around(&section("new"))
        );
        // A description saved in a browser has the line ends of a form.
        let saved = around(&section("old\n\nRevert it.")).replace('\n', "\r\n");
        let got = update(&saved, "new");
        assert!(
            !got.contains("Revert it.") && !got.contains("<details>"),
            "{got}"
        );
        assert!(got.starts_with("Mine.  \r\n\r\n") && got.ends_with("\r\n\r\nCloses #5\r\n"));
    }

    #[test]
    fn a_section_someone_edited_stays_until_the_summary_changes_and_is_then_kept_below_it() {
        let edited = around(&section("old").replace("old", "old, and my words"));
        assert_eq!(update(&edited, "old\n"), edited);
        let got = update(&edited, "new");
        assert_eq!(
            got,
            around(&format!(
                "{}\n\n<details>\n<summary>An earlier summary, as someone edited it. The change \
                 was built again since.</summary>\n\nold, and my words\n\n</details>",
                section("new")
            ))
        );
        assert_eq!(update(&got, "new"), got);
        assert!(update(&got, "newer").contains("old, and my words"));
    }

    #[test]
    fn a_description_with_no_section_keeps_its_text_and_is_given_one_once() {
        let got = update("Words.\n\nCloses #5\n", "new");
        assert_eq!(
            got,
            format!("Words.\n\n{ADDED}\n\n{}\n\nCloses #5\n", section("new"))
        );
        assert_eq!(update(&got, "new"), got);
        assert_eq!(update("", "new"), section("new"));
        // As an older `ns` wrote it, and still true.
        let old = "By ns.\r\n\r\none\r\ntwo\r\n\r\nCloses #5\r\n";
        assert_eq!(update(old, "one\ntwo\n"), old);
        // Someone deleted the line that ends the section.
        let broken = section("old").replace(END, "");
        let got = update(&broken, "new");
        assert!(
            got.starts_with(broken.trim_end()) && got.ends_with(&section("new")),
            "{got}"
        );
        assert!(update(&got, "newer").ends_with(&section("newer")));
    }

    #[test]
    fn a_summary_that_quotes_the_markers_does_not_end_its_section() {
        let quoting = crate::marker::ALL.join("\n");
        let body = around(&section(&quoting));
        assert_eq!(update(&body, "new"), around(&section("new")));
        assert_eq!(body.matches(SCREENSHOTS_START).count(), 0);
        assert_eq!(body.matches(risk::SECTION_START).count(), 1);
    }
}
