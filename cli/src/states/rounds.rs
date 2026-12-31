use std::path::Path;

use super::verdict::{self, Verdict};
use crate::artifact;

pub struct Rounds<'a> {
    dir: &'a Path,
    unit: &'a str,
    kind: &'a str,
}

impl<'a> Rounds<'a> {
    pub fn new(dir: &'a Path, unit: &'a str, kind: &'a str) -> Self {
        Rounds { dir, unit, kind }
    }

    fn file(&self, n: usize) -> String {
        format!("{}-{n}.md", self.kind)
    }

    pub fn so_far(&self) -> usize {
        (1..usize::MAX)
            .take_while(|n| artifact::read(self.dir, self.unit, &self.file(*n)).is_ok())
            .count()
    }

    pub fn next(&self) -> usize {
        self.so_far().saturating_add(1)
    }

    pub fn last(&self) -> Option<String> {
        self.nth(self.so_far())
    }

    pub fn nth(&self, n: usize) -> Option<String> {
        if n == 0 {
            return None;
        }
        artifact::read(self.dir, self.unit, &self.file(n)).ok()
    }

    pub fn last_unmet(&self) -> Option<String> {
        self.last().filter(|text| {
            matches!(
                verdict::parse(text),
                Some(Verdict::Fail | Verdict::Inconclusive)
            )
        })
    }

    pub fn keep(&self, text: &str) -> anyhow::Result<std::path::PathBuf> {
        artifact::write(self.dir, self.unit, &self.file(self.next()), text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unmet_last_run_is_carried_forward() {
        let tmp = tempfile::tempdir().unwrap();
        let rounds = Rounds::new(tmp.path(), "7", "review");
        assert_eq!(rounds.so_far(), 0);
        assert_eq!(rounds.last_unmet(), None);
        assert_eq!(rounds.last(), None);
        rounds.keep("bad\nVERDICT: FAIL\n").unwrap();
        assert_eq!(rounds.so_far(), 1);
        assert_eq!(rounds.last_unmet().as_deref(), Some("bad\nVERDICT: FAIL\n"));
        rounds.keep("hm\nVERDICT: INCONCLUSIVE\n").unwrap();
        assert_eq!(
            rounds.last_unmet().as_deref(),
            Some("hm\nVERDICT: INCONCLUSIVE\n")
        );
        rounds.keep("ok\nVERDICT: PASS\n").unwrap();
        assert_eq!(rounds.so_far(), 3);
        assert_eq!(rounds.last_unmet(), None);
        assert_eq!(rounds.last().as_deref(), Some("ok\nVERDICT: PASS\n"));
    }

    #[test]
    fn kinds_are_counted_apart() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "review").keep("x").unwrap();
        assert_eq!(Rounds::new(tmp.path(), "7", "proof").so_far(), 0);
        Rounds::new(tmp.path(), "7", "proof").keep("y").unwrap();
        assert!(artifact::read(tmp.path(), "7", "proof-1.md").is_ok());
    }
}
