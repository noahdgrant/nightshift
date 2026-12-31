#[expect(
    clippy::cast_precision_loss,
    reason = "std has no other way from u64 to f64, and what is lost past 2^53 is less than a report shows"
)]
pub fn float(n: u64) -> f64 {
    n as f64
}

pub fn ratio(part: usize, whole: usize) -> f64 {
    float(part as u64) / float(whole as u64)
}

/// Not `100.0 * ratio(..)`, whose last digit can differ.
pub fn percent(part: usize, whole: usize) -> f64 {
    100.0 * float(part as u64) / float(whole as u64)
}
