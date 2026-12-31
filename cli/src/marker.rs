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
    SIGNAL_OPEN = "<!-- ns:signal ";
    SCAN_OPEN = "<!-- ns:scan ";
    IMPROVE_OPEN = "<!-- ns:improve ";
    SPEC = "<!-- ns:spec -->";
    PLAN = "<!-- ns:plan -->";
    /// On the line with which `ns` says that an agent posted a comment. A session writes that line too,
    /// for a person as well, and only this tells the comments of `ns` itself from those.
    POSTED = "<!-- ns:posted -->";
    /// A session writes this one: the build skill tells it to.
    SUMMARY = "<!-- ns:summary -->";
    /// The first goes on with the fingerprint of the summary.
    BUILD_SUMMARY_OPEN = "<!-- ns-build-summary ";
    BUILD_SUMMARY_END = "<!-- /ns-build-summary -->";
    RISK_START = "<!-- ns-risk -->";
    RISK_END = "<!-- /ns-risk -->";
    APPROVALS_START = "<!-- ns-approvals -->";
    APPROVALS_END = "<!-- /ns-approvals -->";
    SCREENSHOTS_START = "<!-- ns-screenshots -->";
    SCREENSHOTS_END = "<!-- /ns-screenshots -->";
}

pub fn scanned_file(body: &str) -> Option<&str> {
    find(body, SCAN_OPEN)?
        .strip_prefix(SCAN_OPEN)?
        .strip_suffix(" -->")
}

/// Only a whole line counts, as `ns` writes it. Within a line, after a `>` or indented it is text
/// someone shows.
pub fn find<'a>(body: &'a str, open: &str) -> Option<&'a str> {
    body.lines()
        .map(str::trim_end)
        .find(|line| line.starts_with(open) && line.ends_with("-->"))
}
