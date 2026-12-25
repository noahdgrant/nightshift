//! The skills the states hand the harness. A state's prompt starts with its skill's text, so the
//! harness always gets the same instructions, whether or not it would have found the skill.
//!
//! The skills are in the binary, so every install runs the skills that came with it.

use anyhow::{bail, Result};

include!(concat!(env!("OUT_DIR"), "/skills.rs"));

pub const TRIAGE: &str = "ns-triage";
pub const BUILD: &str = "ns-build";
pub const TDD: &str = "ns-tdd";
pub const VERIFY: &str = "ns-verify";
pub const REVIEW: &str = "ns-review";
pub const GRILLING: &str = "ns-grilling";
pub const REQUIREMENTS: &str = "ns-requirements";
pub const DESIGN_DOC: &str = "ns-design-doc";
pub const TROUBLESHOOT: &str = "ns-troubleshoot";

/// The skills whose output the CLI parses, such as a route or a verdict line. In a session they
/// run only when the user types their name.
const STATE_ONLY: [&str; 3] = [TRIAGE, VERIFY, REVIEW];

/// The file of skill `name` as a harness's session should find it: the embedded file, and for a
/// state skill the frontmatter line that keeps the harness from starting it on its own.
pub fn file_for_session(name: &str, text: &str) -> String {
    if !STATE_ONLY.contains(&name) {
        return text.to_string();
    }
    match text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
    {
        Some((front, body)) => format!("---\n{front}\ndisable-model-invocation: true\n---\n{body}"),
        None => text.to_string(),
    }
}

/// Every skill that came with this `ns`, as its name and its file's text.
pub fn embedded() -> &'static [(&'static str, &'static str)] {
    EMBEDDED
}

/// The text of skill `name`, without its frontmatter.
pub fn load(name: &str) -> Result<String> {
    match embedded().iter().find(|(embedded, _)| *embedded == name) {
        Some((_, text)) => Ok(body(text).to_string()),
        None => bail!("there is no skill named {name}"),
    }
}

/// A skill's text without its frontmatter.
pub fn body(skill: &str) -> &str {
    skill
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(skill, |(_, body)| body.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;
    use yaml_rust2::{Yaml, YamlLoader};

    /// The longest description a harness accepts for a skill.
    const DESCRIPTION_MAX_CHARS: usize = 1024;

    /// The frontmatter of the skill in folder `name`, or what is wrong with it, naming the file.
    fn frontmatter(name: &str, text: &str) -> Result<Yaml> {
        let file = format!("skills/{name}/SKILL.md");
        let Some((front, _)) = text
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
        else {
            bail!("{file}: no frontmatter between `---` lines");
        };
        let front = match YamlLoader::load_from_str(front) {
            Ok(mut documents) if documents.len() == 1 => documents.remove(0),
            Ok(documents) => bail!("{file}: {} YAML documents, not one", documents.len()),
            Err(e) => bail!("{file}: the frontmatter is not valid YAML: {e}"),
        };
        if front["name"].as_str() != Some(name) {
            bail!("{file}: `name` is not the folder's name");
        }
        let description = front["description"].as_str().unwrap_or_default().trim();
        if description.is_empty() {
            bail!("{file}: `description` is empty or not a string");
        }
        let chars = description.chars().count();
        if chars > DESCRIPTION_MAX_CHARS {
            bail!("{file}: `description` has {chars} characters, over {DESCRIPTION_MAX_CHARS}");
        }
        Ok(front)
    }

    #[test]
    fn every_skills_frontmatter_is_valid_as_written_and_as_synced() {
        let mut faults = Vec::new();
        for (name, text) in embedded() {
            if let Err(e) = frontmatter(name, text) {
                faults.push(e.to_string());
                continue;
            }
            let synced = frontmatter(name, &file_for_session(name, text)).unwrap();
            assert_eq!(
                synced["disable-model-invocation"].as_bool(),
                STATE_ONLY.contains(name).then_some(true),
                "{name}"
            );
        }
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }

    #[test]
    fn a_fault_in_the_frontmatter_names_the_file() {
        let long = "é".repeat(DESCRIPTION_MAX_CHARS + 1);
        for (front, fault) in [
            (
                "name: x\ndescription: How it is built: fast",
                "not valid YAML",
            ),
            ("name: x\nname: x\ndescription: y", "not valid YAML"),
            ("name: z\ndescription: y", "not the folder's name"),
            ("name: x", "is empty"),
            ("name: x\ndescription:", "is empty"),
            ("name: x\ndescription: \" \"", "is empty"),
            (
                &format!("name: x\ndescription: {long}"),
                "has 1025 characters",
            ),
        ] {
            let err = frontmatter("x", &format!("---\n{front}\n---\n# X\n"))
                .unwrap_err()
                .to_string();
            assert!(err.starts_with("skills/x/SKILL.md: "), "{err}");
            assert!(err.contains(fault), "{err}");
        }
        let err = frontmatter("x", "# X\n").unwrap_err().to_string();
        assert!(err.contains("skills/x/SKILL.md: no frontmatter"), "{err}");

        let longest = "é".repeat(DESCRIPTION_MAX_CHARS);
        let text = format!("---\nname: x\ndescription: \"{longest}\"\n---\n# X\n");
        assert!(frontmatter("x", &text).is_ok());
    }

    #[test]
    fn every_skill_in_the_skills_directory_is_embedded() {
        let dir = format!("{}/../skills", env!("CARGO_MANIFEST_DIR"));
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        on_disk.sort();
        let embedded: Vec<&str> = embedded().iter().map(|(name, _)| *name).collect();
        assert_eq!(embedded, on_disk);
    }

    #[test]
    fn a_skill_is_the_embedded_one() {
        assert!(load(BUILD).unwrap().starts_with("# Build"));
    }

    #[test]
    fn a_skill_nobody_wrote_is_an_error() {
        let err = load("ns-nothing").unwrap_err();
        assert!(err.to_string().contains("no skill named ns-nothing"));
    }

    #[test]
    fn only_a_state_skill_is_kept_from_starting_on_its_own_in_a_session() {
        let text = "---\nname: x\ndescription: y\n---\n# X\n";
        assert_eq!(file_for_session("ns-grilling", text), text);
        assert_eq!(
            file_for_session(TRIAGE, text),
            "---\nname: x\ndescription: y\ndisable-model-invocation: true\n---\n# X\n"
        );
    }

    #[test]
    fn every_state_skill_is_embedded_and_has_frontmatter_to_add_to() {
        for name in STATE_ONLY {
            let text = embedded().iter().find(|(n, _)| *n == name).unwrap().1;
            assert!(file_for_session(name, text).contains("\ndisable-model-invocation: true\n"));
        }
    }

    #[test]
    fn the_verify_skill_reads_the_how_to_run_page() {
        assert!(load(VERIFY).unwrap().contains("docs/agents/how-to-run.md"));
    }

    #[test]
    fn the_review_skill_never_leaves_out_a_critical_finding() {
        let text = load(REVIEW).unwrap();
        assert!(text.contains("except a Critical finding"));
    }

    #[test]
    fn the_review_skill_asks_where_each_fix_belongs_and_how_to_tell() {
        let text = load(REVIEW).unwrap();
        assert!(text.contains("- `Fix in:` `repository` or `summary`"));
        assert!(text.contains("`summary` only when"));
        assert!(text.contains("`## Defend this`"));
    }

    #[test]
    fn the_frontmatter_is_left_out() {
        assert_eq!(body("---\nname: x\n---\n\n# X\n\ntext\n"), "# X\n\ntext\n");
        assert_eq!(body("no frontmatter"), "no frontmatter");
    }

    #[test]
    fn the_checking_skills_ask_for_the_verdict_lines_the_cli_reads() {
        use crate::states::verdict::{FAIL_LINE, INCONCLUSIVE_LINE, PASS_LINE};
        for name in [VERIFY, REVIEW] {
            let file = format!("{}/../skills/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
            let skill = std::fs::read_to_string(file).unwrap();
            assert!(
                skill.contains(PASS_LINE) && skill.contains(FAIL_LINE),
                "{name}"
            );
            assert_eq!(skill.contains(INCONCLUSIVE_LINE), name == VERIFY, "{name}");
        }
    }

    #[test]
    fn the_verify_skill_keeps_a_copys_build_output_out_of_the_workspace() {
        let skill = load(VERIFY).unwrap();
        assert!(skill.contains("keep the build's output outside the workspace too"));
        assert!(skill.contains("Never point a build's output directory"));
        assert!(skill.contains("`CARGO_TARGET_DIR`"));
        assert!(skill.contains("breaks the workspace's next build"));
    }

    #[test]
    fn the_verify_skill_reruns_the_earlier_failed_requirements_and_carries_a_pass_only_on_proof() {
        let file = format!("{}/../skills/{VERIFY}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
        let skill = std::fs::read_to_string(file).unwrap();
        assert!(skill.contains("Findings from the previous verification"));
        assert!(skill.contains("re-run each requirement that was FAIL or INCONCLUSIVE"));
        // The diff is taken from the commit ns names on the earlier report's first line.
        assert!(skill.contains("`Judged commit: <sha>`"));
        // Without --no-renames, a renamed file's old path, which a proof may read, is not listed.
        assert!(skill.contains("git diff --name-only --no-renames <sha> HEAD"));
        // Any rework, not only one after a failed verification.
        assert!(!skill.contains("that verification failed"));
        assert!(skill.contains("touches none of the files its proof read"));
        assert!(skill.contains("Doubt means re-prove"));
        assert!(!skill.contains("An earlier PASS is not carried forward"));
        // What a carried PASS states, on a line still read as PASS.
        assert!(skill.contains(
            "`PASS (carried forward from the verification of <sha>): <command>. <why the diff cannot affect it>`"
        ));
    }

    #[test]
    fn build_verify_and_review_search_the_workspace_and_path_never_the_whole_filesystem() {
        for name in [BUILD, VERIFY, REVIEW] {
            let skill = load(name).unwrap();
            assert!(
                skill.contains("search the workspace and `PATH` (`command -v <tool>`)"),
                "{name}"
            );
            assert!(
                skill.contains("never the whole filesystem, such as `find /`"),
                "{name}"
            );
        }
    }

    #[test]
    fn the_verify_skill_reuses_the_evidence_for_what_has_not_changed() {
        let skill = load(VERIFY).unwrap();
        // Carrying forward is what the session does, not a choice it may skip.
        assert!(skill.contains("An earlier PASS is carried forward instead of proven again"));
        assert!(!skill.contains("An earlier PASS may be carried forward"));
        assert!(skill.contains("When the diff is empty, the code has not changed"));
        assert!(skill.contains(
            "Re-running a proof the diff cannot affect spends turns and proves nothing new."
        ));
    }

    #[test]
    fn the_review_skill_does_not_read_an_unchanged_diff_again() {
        let skill = load(REVIEW).unwrap();
        assert!(skill.contains("When that diff is empty and you are given earlier findings"));
    }

    #[test]
    fn the_review_skill_names_the_three_statuses() {
        let file = format!("{}/../skills/{REVIEW}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
        let skill = std::fs::read_to_string(file).unwrap();
        for status in ["**Fixed**", "**Still open**", "**Withdrawn**"] {
            assert!(skill.contains(status), "{status}");
        }
    }

    #[test]
    fn the_service_design_skill_is_short_and_reference_only() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-service-design")
            .unwrap()
            .1;
        assert!(text.lines().count() <= 60);
        assert!(!file_for_session("ns-service-design", text).contains("disable-model-invocation"));
        assert!(text.contains("`AGENTS.md` and the documents it names"));
    }

    /// The prompts are in the sources, where only the constant may spell such a path.
    #[test]
    fn no_skill_or_prompt_names_a_file_ns_no_longer_writes() {
        fn sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources(&path, found);
                } else {
                    found.push(path);
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&src, &mut files);
        for (retired, defined_in) in [
            (
                crate::instructions::STANDARDS_RETIRED_PATH,
                "instructions.rs",
            ),
            (
                crate::states::review_page::OLD_PATH,
                "states/review_page.rs",
            ),
        ] {
            for (name, text) in embedded() {
                assert!(!text.contains(retired), "{name} names {retired}");
            }
            let naming: Vec<_> = files
                .iter()
                .filter(|file| std::fs::read_to_string(file).unwrap().contains(retired))
                .collect();
            assert_eq!(naming, [&src.join(defined_in)], "{retired}");
        }
    }

    #[test]
    fn the_ci_design_skill_is_short_may_start_on_its_own_and_states_each_rule() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-ci-design")
            .unwrap()
            .1;
        assert!(text.lines().count() <= 60);
        assert!(!file_for_session("ns-ci-design", text).contains("disable-model-invocation"));
        for needed in [
            "`.nightshift/check`",
            "Conventional Commit",
            "`Closes #<unit>`",
            "no `needs`",
            "full commit SHA",
            "`ubuntu-latest`",
            "--locked",
            "`timeout-minutes`",
            "`pull_request_target`",
            "Check parts are found, not listed",
            "`check --list`",
            "(a job-level `if`)",
            "Only a push to main saves a cache",
            "side by side on one runner",
            "**Distribution packages**",
            "from its upstream release",
            "A skip never hides a failure",
            "**Secret scan**",
            "**Dependency scan**",
            "**Accepted findings**",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
    }

    #[test]
    fn build_and_review_name_the_ci_design_skill() {
        for name in [BUILD, REVIEW] {
            let file = format!("{}/../skills/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
            let skill = std::fs::read_to_string(file).unwrap();
            assert!(skill.contains("`ns-ci-design`"), "{name}");
        }
    }

    #[test]
    fn the_architecture_design_skill_is_short_may_start_on_its_own_and_states_each_rule() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-architecture-design")
            .unwrap()
            .1;
        assert!(text.lines().count() <= 60);
        assert!(
            !file_for_session("ns-architecture-design", text).contains("disable-model-invocation")
        );
        for needed in [
            "## Trodden path",
            "## Industry-standard tools",
            "## Testable seams",
            "## Driven by an API",
            "Every action has an API",
            "## Harness-friendly layout",
            "One way per need",
            "**Assumptions**",
            "A new dependency",
            "A **seam**",
            "`.nightshift/check`",
            "Fix at the highest layer",
            "## Features register themselves",
            "one entry per line, sorted",
            "`check --list`",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
    }

    #[test]
    fn design_build_and_review_name_the_architecture_design_skill() {
        for name in [DESIGN_DOC, BUILD, REVIEW] {
            let file = format!("{}/../skills/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
            let skill = std::fs::read_to_string(file).unwrap();
            assert!(skill.contains("`ns-architecture-design`"), "{name}");
        }
    }

    #[test]
    fn the_api_design_skill_is_short_may_start_on_its_own_and_states_each_rule() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-api-design")
            .unwrap()
            .1;
        assert!(text.lines().count() <= 60);
        assert!(!file_for_session("ns-api-design", text).contains("disable-model-invocation"));
        for needed in [
            "## Contract first",
            "## One way, everywhere",
            "## Validate at the edge",
            "## Change by addition",
            "## Safe to retry",
            "## Proof",
            "Hyrum's law",
            "**One error shape**",
            "**Add, do not change.**",
            "idempotency key",
            "`ns-cli-design`",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
    }

    #[test]
    fn design_build_and_review_name_the_api_design_skill() {
        for name in [DESIGN_DOC, BUILD, REVIEW] {
            let file = format!("{}/../skills/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
            let skill = std::fs::read_to_string(file).unwrap();
            assert!(skill.contains("`ns-api-design`"), "{name}");
        }
    }

    #[test]
    fn whether_a_list_is_bounded_is_settled_at_triage_and_define() {
        for name in [TRIAGE, REQUIREMENTS, "ns-api-design"] {
            let skill = load(name).unwrap();
            assert!(skill.contains("can grow without bound"), "{name}");
        }
    }

    #[test]
    fn the_cli_design_skill_is_short_may_start_on_its_own_and_states_each_rule() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-cli-design")
            .unwrap()
            .1;
        assert!(text.lines().count() <= 60);
        assert!(!file_for_session("ns-cli-design", text).contains("disable-model-invocation"));
        for needed in [
            "## Architecture",
            "## Shape: noun verb",
            "## Output",
            "## Exit codes",
            "## Usage",
            "## Changing a command",
            "`tool noun verb [object] [flags]`",
            "stdout is the answer",
            "A flag changes how, never what.",
            "**A flag is never required.**",
            "`NO_COLOR`",
            "`--dry-run`",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
    }

    #[test]
    fn build_and_review_name_the_cli_design_skill() {
        for name in [BUILD, REVIEW] {
            let file = format!("{}/../skills/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
            let skill = std::fs::read_to_string(file).unwrap();
            assert!(skill.contains("`ns-cli-design`"), "{name}");
        }
    }

    #[test]
    fn the_whiteboard_defence_skill_is_short_may_start_on_its_own_and_answers_from_the_record() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-whiteboard-defence")
            .unwrap()
            .1;
        assert!(text.lines().count() <= 60);
        assert!(text.contains("Use when the user asks why"));
        assert!(
            !file_for_session("ns-whiteboard-defence", text).contains("disable-model-invocation")
        );
        for needed in [
            "git blame",
            "git log -S",
            "ns unit log <unit>",
            "`recorded`",
            "`inferred`",
            "the record does not say",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
    }

    #[test]
    fn the_moonshot_skill_is_short_and_never_claims_what_it_did_not_measure() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-moonshot")
            .unwrap()
            .1;
        assert!(text.lines().count() <= 60);
        assert!(text.contains("Use only when the user"));
        for needed in [
            "## 1. Build the meter",
            "Never call a goal met that the meter does not show",
            "When the user approves",
            "`status:needs-triage`",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
    }

    #[test]
    fn build_and_review_name_the_whiteboard_defence_skill() {
        for name in [BUILD, REVIEW] {
            let file = format!("{}/../skills/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
            let skill = std::fs::read_to_string(file).unwrap();
            assert!(skill.contains("`ns-whiteboard-defence`"), "{name}");
        }
    }

    #[test]
    fn design_build_and_review_name_the_service_design_skill() {
        for name in [DESIGN_DOC, BUILD, REVIEW] {
            let file = format!("{}/../skills/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
            let skill = std::fs::read_to_string(file).unwrap();
            assert!(skill.contains("`ns-service-design`"), "{name}");
        }
    }

    #[test]
    fn design_build_and_review_name_the_permission_design_skill() {
        for name in [DESIGN_DOC, BUILD, REVIEW] {
            let file = format!("{}/../skills/{name}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
            let skill = std::fs::read_to_string(file).unwrap();
            assert!(skill.contains("`ns-permission-design`"), "{name}");
        }
    }

    #[test]
    fn the_triage_skill_names_every_route_and_asks_for_the_lines_the_cli_reads() {
        let file = format!("{}/../skills/{TRIAGE}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
        let skill = std::fs::read_to_string(file).unwrap();
        assert!(skill.contains("\nLABELS: ") && skill.contains("\nROUTE: "));
        for route in crate::triage::Route::ALL {
            assert!(
                skill.contains(&format!("**{}**", route.name())),
                "{route:?}"
            );
        }
    }

    #[test]
    fn the_triage_skill_says_that_areas_decide_which_units_run_at_once() {
        let file = format!("{}/../skills/{TRIAGE}/SKILL.md", env!("CARGO_MANIFEST_DIR"));
        let skill = std::fs::read_to_string(file).unwrap();
        assert!(skill.contains("`area:` labels decide which units run at once"));
        assert!(skill.contains("every area the unit is about, and no more"));
    }

    /// The `ns` commands and `--flags` that `text` names in backticks and the real `ns` does
    /// not have. Each line or quoted part of a span is read on its own, so an `ns` command
    /// inside another program's, such as `systemd-run ... -lc 'ns runner start --merge'`, is
    /// checked and the other program's own flags are not. A noun named alone is known when the
    /// real `ns` has it. A part that starts with a bare `--flag` is read as `ns unit run` or
    /// `ns unit log`'s.
    fn unknown_ns_names(text: &str) -> Vec<String> {
        use clap::CommandFactory;
        let cli = crate::Cli::command();
        let flags_of = |(noun, verb): &(&str, &str)| -> Vec<String> {
            cli.find_subcommand(noun)
                .and_then(|c| c.find_subcommand(verb))
                .map(|c| {
                    c.get_arguments()
                        .filter_map(|a| a.get_long().map(|l| format!("--{l}")))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut unknown = Vec::new();
        let spans = text.split('`').skip(1).step_by(2);
        for part in spans.flat_map(|span| span.split(['\n', '\'', '"'])) {
            let words: Vec<&str> = part.split_whitespace().collect();
            let (subs, rest): (Vec<(&str, &str)>, &[&str]) =
                match words.iter().position(|w| *w == "ns") {
                    Some(at) if at + 1 < words.len() => {
                        let noun = words[at + 1];
                        let Some(command) = cli.find_subcommand(noun) else {
                            unknown.push(format!("ns {noun}"));
                            continue;
                        };
                        let Some(verb) = words.get(at + 2) else {
                            continue;
                        };
                        if command.find_subcommand(verb).is_none() {
                            unknown.push(format!("ns {noun} {verb}"));
                            continue;
                        }
                        (vec![(noun, *verb)], &words[at + 3..])
                    }
                    _ if words.first().is_some_and(|w| w.starts_with("--")) => {
                        (vec![("unit", "run"), ("unit", "log")], &words[..])
                    }
                    _ => continue,
                };
            for flag in rest.iter().filter(|w| w.starts_with("--")) {
                if !subs.iter().any(|s| flags_of(s).contains(&flag.to_string())) {
                    unknown.push((*flag).to_string());
                }
            }
        }
        unknown
    }

    #[test]
    fn the_idea_to_units_skill_files_only_what_was_approved_with_commands_ns_has() {
        let name = "ns-idea-to-units";
        let text = embedded().iter().find(|(n, _)| *n == name).unwrap().1;
        assert!(text.lines().count() <= 80);
        assert!(!file_for_session(name, text).contains("disable-model-invocation"));
        assert_eq!(unknown_ns_names(text), Vec::<String>::new());
        for needed in [
            "until the user has approved the titles, the cut and the order",
            "`ns-grilling`",
            "`docs/agents/labels.md`",
            "--dry-run",
            "--parent",
            "--blocked-by",
            "lacks the factory or that it cannot reach a forge",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
    }

    #[test]
    fn grilling_ends_with_the_case_against_the_idea() {
        let text = load(GRILLING).unwrap();
        let end = text.trim_end().lines().last().unwrap();
        assert!(end.contains("strongest case for not doing this at all"));
    }

    #[test]
    fn the_supervise_skill_is_short_may_start_on_its_own_and_states_each_rule() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-supervise")
            .unwrap()
            .1;
        assert!(text.lines().count() <= 70);
        assert!(!file_for_session("ns-supervise", text).contains("disable-model-invocation"));
        let front = frontmatter("ns-supervise", text).unwrap();
        let description = front["description"].as_str().unwrap();
        assert!(description.contains("driving `ns`"));
        for needed in [
            "main checkout",
            "`NS_DEV",
            "`PATH`",
            "--fresh",
            "`ns unit run <unit>`",
            "`ns/<unit>`",
            "--gates stop",
            "`.ns/<unit>/`",
            "`ns unit log <unit>`",
            "`needs-human-merge`",
            "`failed`",
            "`went_wrong`",
            "`inconclusive`",
            "`base_moved`",
            "{\"waiting\":",
            "{\"stopped\":\"usage_limit\"}",
            "{\"blocked_by\":",
            "{\"from\",\"to\"}",
            "--ignore-blockers",
            "`status:waiting-for-human`",
            "is merged only when the person says to",
            "systemd-run --user",
            "/bin/bash -lc",
            "loginctl enable-linger",
            "`ns event list --follow`",
            "\"stale\": true",
            "`refresh`",
            "Never push to an `ns/<unit>` branch",
            "Start any number of `ns unit run`",
            "`waits_for_place`",
            "`waits_for_disk`",
            "sessions of several units at once",
            "--supervised",
            "fresh subagent named after the offer",
            "Never run an offer in your own session",
            "`ns session stop <id> --usage-limit",
            "`ns runner start --supervised` as a user service",
            "schedule no wake-up of your own",
            "`night_ended`",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
    }

    #[test]
    fn the_supervise_skill_names_only_ns_commands_and_flags_that_exist() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-supervise")
            .unwrap()
            .1;
        assert_eq!(unknown_ns_names(text), Vec::<String>::new());
    }

    #[test]
    fn the_supervise_skill_says_any_number_of_offers_may_run_at_once() {
        let text = embedded()
            .iter()
            .find(|(n, _)| *n == "ns-supervise")
            .unwrap()
            .1;
        assert!(text.contains("you may run any number of offers at once, each in its own subagent"));
    }

    #[test]
    fn the_checker_finds_a_made_up_command_and_a_made_up_flag() {
        assert_eq!(unknown_ns_names("`ns frobnicate`"), ["ns frobnicate"]);
        assert_eq!(unknown_ns_names("`ns run 3`"), ["ns run"]);
        assert_eq!(unknown_ns_names("`ns unit frob 3`"), ["ns unit frob"]);
        assert_eq!(unknown_ns_names("`ns unit`"), Vec::<String>::new());
        assert_eq!(unknown_ns_names("`ns unit run 3 --bogus`"), ["--bogus"]);
        assert_eq!(
            unknown_ns_names("`ns unit run 3 --fresh` `--last`"),
            Vec::<String>::new()
        );
        assert_eq!(
            unknown_ns_names("`systemd-run --user --collect true`"),
            Vec::<String>::new()
        );
        assert_eq!(
            unknown_ns_names("`systemd-run --user /bin/bash -lc 'ns unit run 1 --bogus'`"),
            ["--bogus"]
        );
        assert_eq!(
            unknown_ns_names(
                "`a --unit=x /bin/bash -lc 'ns runner start --merge'\nb -lc 'ns frob --merge'`"
            ),
            ["ns frob"]
        );
    }
}
