//! The markers `ns` leaves in a text on the forge to know the text, or a part of it, again.

/// Every marker is declared here, so that the test that plants each one in a session's text knows
/// them all.
macro_rules! markers {
    ($($(#[$doc:meta])* $name:ident = $text:literal;)*) => {
        $($(#[$doc])* pub const $name: &str = $text;)*
        #[cfg(test)]
        pub const ALL: &[&str] = &[$($text),*];
    };
}

markers! {
    /// Opens the marker of a unit a signal filed, as `<!-- ns:signal errors -->`.
    SIGNAL_OPEN = "<!-- ns:signal ";
    /// Opens the marker of a unit a scan filed, which names the file the finding belongs to.
    SCAN_OPEN = "<!-- ns:scan ";
    /// Opens the marker of a proposal, which names a rubric and a cause.
    IMPROVE_OPEN = "<!-- ns:improve ";
    /// The line that opens a unit's spec in its comment.
    SPEC = "<!-- ns:spec -->";
    /// The line that opens a unit's plan in its comment.
    PLAN = "<!-- ns:plan -->";
    /// The line a session starts its build summary with. The build skill tells it to.
    SUMMARY = "<!-- ns:summary -->";
    /// The lines around the section of a description that holds the build summary. The first goes on
    /// with the fingerprint of the summary.
    BUILD_SUMMARY_OPEN = "<!-- ns-build-summary ";
    BUILD_SUMMARY_END = "<!-- /ns-build-summary -->";
    /// The lines around the section of a description that says why the classifier held the change.
    RISK_START = "<!-- ns-risk -->";
    RISK_END = "<!-- /ns-risk -->";
    /// The lines around the section of a description that says how many approvals the change waits for.
    APPROVALS_START = "<!-- ns-approvals -->";
    APPROVALS_END = "<!-- /ns-approvals -->";
    /// The lines around the section of a description that shows the screenshots.
    SCREENSHOTS_START = "<!-- ns-screenshots -->";
    SCREENSHOTS_END = "<!-- /ns-screenshots -->";
}

/// The file that the first marker of a scan in `body` names.
pub fn scanned_file(body: &str) -> Option<&str> {
    find(body, SCAN_OPEN)?
        .strip_prefix(SCAN_OPEN)?
        .strip_suffix(" -->")
}

/// The first marker in `body` that starts with `open`. A marker is a whole line, as `ns` writes it.
/// Within a line, after a `>` or indented it is text someone shows, and names nothing.
pub fn find<'a>(body: &'a str, open: &str) -> Option<&'a str> {
    body.lines()
        .map(str::trim_end)
        .find(|line| line.starts_with(open) && line.ends_with("-->"))
}
