use std::error::Error;
use std::fmt::Write;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(std::env::var("OUT_DIR")?);

    let skills = Path::new(env!("CARGO_MANIFEST_DIR")).join("../skills");
    println!("cargo:rerun-if-changed={}", skills.display());
    let mut found = entries_list(&skills)?;
    found.retain(|p| p.join("SKILL.md").is_file());
    let mut table = String::from("pub const EMBEDDED: &[(&str, &str)] = &[\n");
    for dir in found {
        let name = dir.file_name().ok_or("a skill has no name")?;
        let name = name.to_string_lossy();
        let file = dir.join("SKILL.md").canonicalize()?;
        writeln!(
            table,
            "    ({name:?}, include_str!({:?})),",
            file.display().to_string()
        )?;
    }
    table.push_str("];\n");
    std::fs::write(out.join("skills.rs"), table)?;

    let rubrics = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rubrics");
    println!("cargo:rerun-if-changed={}", rubrics.display());
    let mut found = entries_list(&rubrics)?;
    found.retain(|p| p.extension().is_some_and(|e| e == "md"));
    let mut table = String::from("pub const EMBEDDED: &[&str] = &[\n");
    for file in found {
        let file = file.canonicalize()?;
        writeln!(table, "    include_str!({:?}),", file.display().to_string())?;
    }
    table.push_str("];\n");
    std::fs::write(out.join("rubrics.rs"), table)?;
    Ok(())
}

/// In the order of their names.
fn entries_list(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let read = || {
        std::fs::read_dir(dir)?
            .map(|entry| Ok(entry?.path()))
            .collect::<std::io::Result<Vec<_>>>()
    };
    let mut found = read().map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    found.sort();
    Ok(found)
}
