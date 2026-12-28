//! The factory is added on top of the framework, and never the other way round.

use std::path::Path;

use anyhow::{bail, Context, Result};
use toml_edit::value;

use crate::manifest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Framework,
    Factory,
}

const KEY: &str = "layer";
const COMMENT: &str = "What ns set up here: \"framework\" for the checks, standards, pages and skills alone, or \"factory\" to also take units to a merged change; `ns init --factory` adds the factory.";

impl Layer {
    pub fn name(self) -> &'static str {
        match self {
            Layer::Framework => "framework",
            Layer::Factory => "factory",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    NotSetUp,
    /// An `ns` from before the layers wrote the file, and set up the factory.
    Unnamed,
    Named(Layer),
}

impl Recorded {
    pub fn layer(self) -> Layer {
        match self {
            Recorded::NotSetUp => Layer::Framework,
            Recorded::Unnamed => Layer::Factory,
            Recorded::Named(layer) => layer,
        }
    }

    fn has(self, needed: Layer) -> bool {
        match (needed, self) {
            (_, Recorded::NotSetUp) => false,
            (Layer::Framework, Recorded::Unnamed | Recorded::Named(_)) => true,
            (Layer::Factory, Recorded::Unnamed | Recorded::Named(_)) => {
                self.layer() == Layer::Factory
            }
        }
    }
}

pub fn read(root: &Path) -> Result<Recorded> {
    let file = manifest::file_find(root);
    if !file.exists() {
        return Ok(Recorded::NotSetUp);
    }
    let document = manifest::document_read(root)?;
    let Some(item) = document.get(KEY) else {
        return Ok(Recorded::Unnamed);
    };
    match item.as_str() {
        Some("framework") => Ok(Recorded::Named(Layer::Framework)),
        Some("factory") => Ok(Recorded::Named(Layer::Factory)),
        _ => bail!(
            "`{KEY}` in {} is not \"framework\" or \"factory\"",
            file.display()
        ),
    }
}

pub fn write(root: &Path, layer: Layer) -> Result<()> {
    let mut document = manifest::document_read(root)?;
    match document.get_mut(KEY) {
        // Replacing the item, not the key, keeps the comment above the key.
        Some(item) => *item = value(layer.name()),
        None => {
            document.insert(KEY, value(layer.name()));
            if let Some(mut key) = document.key_mut(KEY) {
                key.leaf_decor_mut().set_prefix(format!("# {COMMENT}\n"));
            }
        }
    }
    let file = manifest::file_find(root);
    std::fs::create_dir_all(file.parent().context("the manifest has no directory")?)?;
    std::fs::write(&file, document.to_string())
        .with_context(|| format!("cannot write {}", file.display()))
}

pub fn require(needed: Layer, root: &Path, checkout: &Path) -> Result<()> {
    if read(root)?.has(needed) {
        return Ok(());
    }
    let name = needed.name();
    if read(checkout)?.has(needed) {
        bail!(
            "this command needs the {name}, which {} has but the main checkout at {} does not, and ns reads the main checkout; commit .nightshift/nightshift.toml and bring the commit there",
            checkout.display(),
            root.display()
        );
    }
    let init = match needed {
        Layer::Framework => "ns init",
        Layer::Factory => "ns init --factory",
    };
    bail!(
        "this command needs the {name}, which the repository at {} does not have; run `{init}` to add it",
        root.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository(manifest: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".nightshift")).unwrap();
        std::fs::write(manifest::file_find(dir.path()), manifest).unwrap();
        dir
    }

    #[test]
    fn a_repository_never_set_up_has_no_factory() {
        let dir = tempfile::tempdir().unwrap();
        let recorded = read(dir.path()).unwrap();
        assert_eq!(recorded, Recorded::NotSetUp);
        assert_eq!(recorded.layer(), Layer::Framework);
    }

    #[test]
    fn a_manifest_that_names_no_layer_has_the_factory() {
        let recorded = read(repository("version = \"0.18.0\"\n").path()).unwrap();
        assert_eq!(recorded, Recorded::Unnamed);
        assert_eq!(recorded.layer(), Layer::Factory);
    }

    #[test]
    fn a_written_layer_is_read_back_and_its_own_comment_is_kept() {
        let dir = repository("version = \"1\"\n\n[run]\nmax_attempts = 2\n");
        write(dir.path(), Layer::Framework).unwrap();
        assert_eq!(read(dir.path()).unwrap(), Recorded::Named(Layer::Framework));
        let file = manifest::file_find(dir.path());
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            format!(
                "version = \"1\"\n# {COMMENT}\nlayer = \"framework\"\n\n[run]\nmax_attempts = 2\n"
            )
        );
        std::fs::write(&file, text.replace(COMMENT, "mine")).unwrap();
        write(dir.path(), Layer::Factory).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "version = \"1\"\n# mine\nlayer = \"factory\"\n\n[run]\nmax_attempts = 2\n"
        );
    }

    #[test]
    fn a_layer_ns_does_not_know_is_an_error_that_names_the_two() {
        for bad in ["\"all\"", "true"] {
            let dir = repository(&format!("layer = {bad}\n"));
            let error = format!("{:#}", read(dir.path()).unwrap_err());
            assert!(
                error.contains("nightshift.toml is not \"framework\" or \"factory\""),
                "{error}"
            );
        }
    }
}
