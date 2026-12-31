//! Repeats a call as `docs/CODING_STANDARDS.md` says. The caller decides which calls are safe to
//! repeat and which failures can pass.

use std::time::Duration;

use anyhow::Result;

pub const ATTEMPTS: u32 = 3;

pub const DELAY: Duration = Duration::from_secs(2);

/// `transient` returns why the result is worth another attempt, or `None` when it is not.
pub fn retry<T>(
    delay: Duration,
    mut call: impl FnMut() -> Result<T>,
    transient: impl Fn(&Result<T>) -> Option<String>,
) -> Result<T> {
    let mut delay = delay;
    let mut attempt = 1;
    loop {
        let result = call();
        match transient(&result) {
            Some(why) if attempt < ATTEMPTS => {
                eprintln!("ns: {why}; trying again in {}s", delay.as_secs());
                std::thread::sleep(delay);
                delay = delay.saturating_mul(2);
                attempt = attempt.saturating_add(1);
            }
            _ => return result,
        }
    }
}

pub fn error_says<T>(result: &Result<T>, known: &[&str]) -> Option<String> {
    let said = format!("{:#}", result.as_ref().err()?);
    says(&said, known).then_some(said)
}

/// `known` is in lowercase: the case of `text` does not count.
pub fn says(text: &str, known: &[&str]) -> bool {
    let text = text.to_lowercase();
    known.iter().any(|k| text.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_repeated_until_it_passes_or_the_attempts_run_out() {
        let mut calls = 0;
        let result = retry(
            Duration::ZERO,
            || {
                calls += 1;
                if calls < 3 {
                    anyhow::bail!("down")
                }
                Ok(calls)
            },
            |r| error_says(r, &["down"]),
        );
        assert_eq!(result.unwrap(), 3);

        let mut calls = 0;
        let result: Result<()> = retry(
            Duration::ZERO,
            || {
                calls += 1;
                anyhow::bail!("down")
            },
            |r| error_says(r, &["down"]),
        );
        assert!(result.is_err());
        assert_eq!(calls, ATTEMPTS);
    }

    #[test]
    fn an_error_that_cannot_pass_is_returned_at_once() {
        let mut calls = 0;
        let result: Result<()> = retry(
            Duration::ZERO,
            || {
                calls += 1;
                anyhow::bail!("not found")
            },
            |r| error_says(r, &["down"]),
        );
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }
}
