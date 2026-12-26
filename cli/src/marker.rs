//! The markers `ns` leaves in a unit's description to know the unit again, as
//! `<!-- ns:signal errors -->`.

/// The first marker in `body` that starts with `open`. A marker is a whole line, as `ns` writes it.
/// Within a line, after a `>` or indented it is text someone shows, and names nothing.
pub fn find<'a>(body: &'a str, open: &str) -> Option<&'a str> {
    body.lines()
        .map(str::trim_end)
        .find(|line| line.starts_with(open) && line.ends_with("-->"))
}
