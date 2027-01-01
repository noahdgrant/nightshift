# Nightshift

The words of the code, the docs and the skills. No word of one tool (GitHub's "pull request", git's "worktree") is used outside the module that talks to that tool.

## Language

**Unit**:
One piece of work, an issue on the forge, named by its number there. It has one workspace and one branch.
_Avoid_: Job, task, run

**Parent**:
A unit too large for one change, split into child units that carry the work. Nothing builds it.
_Avoid_: Epic, story, umbrella

**State**:
A step `ns unit run` takes a unit through: `setup`, `build`, `review`, `ship`, `retrospective`, `clean_up`, then `done` or `stuck`.
_Avoid_: Phase, stage

**Stage**:
A part of the way from an idea to a released change that has a skill of its own, `ns-sdlc-<stage>`: intent, spec, plan, build, review and ship, release in a project that deploys or publishes, and maintain in one that has what it runs watched. Any session can work through a stage, with a unit or without, while a state is where `ns unit run` has a unit. `build` and `review` are both, and the session of such a state works by the stage's skill. `ship` is both too, but `ns` does that state's work itself, without the skill.
_Avoid_: Phase, state

**Intent**:
What is wanted and why, in the words of the person who asked: a unit's description before anyone writes requirements. It holds no requirements and no design.
_Avoid_: Proto-spec

**Spec**:
What a change must do and the design a person agreed to. It is one comment on the unit, or a part of the file that holds the intent. The spec of a bug can be its diagnosis.
_Avoid_: PRD, design doc

**Plan**:
How a spec is built: the slices in their order with the proof of each, the code that changes, and the risks. It is one comment on the unit, or a part of the file that holds the spec. The plan of a unit too large for one change lists child units instead.
_Avoid_: Roadmap, breakdown

**Slice**:
One step of a plan: a thin working change through every layer it needs, proven alone.
_Avoid_: Step, subtask

**Session**:
One run of a harness on a state's work, from a prompt to a final reply. `ns` starts it headless, or, in a supervised run, a supervisor runs it from an offer.
_Avoid_: Conversation, job

**Effort**:
How much a session thinks and does before it answers, as one of its harness's levels, such as `high`.
_Avoid_: Thinking, budget

**Supervisor**:
A session a person drives that drives `ns` for them. In a supervised run (`ns unit run --supervised`) it runs each offer as a subagent of its own, which the person can watch.
_Avoid_: Host, orchestrator

**Offer**:
A session a supervised run waits for a supervisor to run, named `<unit>-<state>-<n>`.
_Avoid_: Request, ticket

**Approval**:
A person's word that something of a unit may go on. Say which one it is:

- The **approval of a spec** or **of a plan** lets `ns` plan the unit from that spec or build it from that plan. It is a comment on the unit, for exactly the text it was given for. A person approves every spec, and the plan of a risky change.
- The **approval of a merge** lets `ns` or a session merge a change request that waits for a person. `ns unit approve`, or a person's exact message to a session, records it on the machine, ahead of time, for named units or, until a time, for every unit, and when the person says so for change requests `ns` did not make. A repository with the framework alone has it only for those. It is not a review on the forge.
- The **approvals of two people** are reviews on the forge, which `[merge] two_approvals` asks for on the changes to some paths. They come on top of the approval of a merge, and count only for the commit they were given on.

_Avoid_: Grant, allow

**Clearance**:
A comment with which `ns` says that a plan waits for no person, or that a unit may be built with no spec, because the change is not risky. It is for exactly the text it was given for.
_Avoid_: Automatic approval

**Risky change**:
A change that touches a path with an owner in `CODEOWNERS`, or that the risk classifier says does what the review page calls a risk. A change whose files are not named, or cannot be judged, counts as one.
_Avoid_: Dangerous, sensitive

**Place**:
Room for one more unit to run in a repository, which has `[run] max_running` of them. A unit has one while a process runs it, whoever started it.
_Avoid_: Slot, worker

**Area**:
What a unit is about, as one of its `area:` labels names it; the repository chooses its areas. A unit that has started keeps its areas, whatever its state, until its change merges or it is closed, and no other unit that shares one starts meanwhile.
_Avoid_: Topic, component

**Reservation**:
A unit's hold on the next merge, which it earns when a rebase conflict sends it from `ship` back to `build`. The other units wait for it in `ship`, until it merges, gets stuck, stops or is left to a person.
_Avoid_: Priority, turn, slot

**Retrospective**:
The state after `ship`: one read-only session looks back at how the merged unit went and grades it by each rubric.
_Avoid_: Postmortem

**Rubric**:
A markdown file that says what to judge and how to grade it: a `name`, a `pass` line and a scale of values from 0 to 1.
_Avoid_: Criterion

**Grade**:
One rubric's result for one unit: a score from 0 to 1, pass or not, and a reason.
_Avoid_: Rating

**Escaped defect**:
A defect a unit's change merged with, that a later unit fixed. It belongs to the week the unit that introduced it merged. These are none: a defect fixed inside its own unit, one no merged change introduced, one whose origin nobody could name, and one from a change that was no unit's.
_Avoid_: Regression, leak

**Review area**:
One thing a review looks at: correctness, security, spec, tests, architecture, or docs and comments. A reviewer covers one, two or all six of them, as `[review] sessions` says.
_Avoid_: Axis, aspect, dimension

**Finding name**:
What `ns` calls one finding of a review, such as `F1-mgt`, over all rounds of the unit.
_Avoid_: Finding number, finding ID

**Finding outcome**:
What came of a review's finding: `fixed`, `wrong`, `accepted` by a person who had the change ship with it, or `unknown`.
_Avoid_: Resolution, disposition

**Verifier**:
A session, or an agent that a session starts, that checks one finding of a review that it did not raise, and answers confirmed or not confirmed, with evidence or as an opinion. The majority of those with evidence decides whether the finding fails the review, and the opinions count only when that is level.
_Avoid_: Judge, voter

**Proof**:
What the review session that covers the area spec saw when it ran the change: a verdict for each requirement with the command and its output. A full proof covers every requirement. A **narrowed proof** proves again only what a change since an earlier one could affect, and carries the others forward.

**Risk classifier**:
The session that reads the review page and a change it did not build, or what a change is to be built from, and answers whether a person must look at it. It can add a hold and never remove one. On a change about to merge its answer is only recorded, unless `[merge] risk` is `hold`.
_Avoid_: Risk review, gatekeeper

**Attempt**:
One go at a state. A failed state is tried again until its attempts run out.
_Avoid_: Retry, try

**Stuck**:
The state of a unit `ns` gave up on. A person looks first.
_Avoid_: Failed, blocked

**Waiting for a human**:
The state of a unit that a person must act on and that is not stuck: a change request waiting for a merge, or work that needs hardware, credentials or a decision.
_Avoid_: Ready for human

**Filter**:
What narrows a night to some of the units: a milestone of the forge, some types and some labels.
_Avoid_: Target, scope

**On hold**:
The state of a unit that is ready to build but that a person holds back for now, with `ns unit hold`.
_Avoid_: Paused, snoozed

**Workspace**:
A directory where one unit's work happens, kept apart from the main checkout and from other units' workspaces.
_Avoid_: Worktree, sandbox, checkout

**Branch**:
The line of changes a unit's workspace is on, named `ns/<unit>`.

**Brief**:
The text a unit's `build` works from: what to change and how to know it is done. It is the unit's intent with its spec and its plan, when it has them.
_Avoid_: Prompt

**Change request**:
A proposal on the forge to merge a unit's branch into the main one, reviewed and checked before it merges.
_Avoid_: Pull request, merge request, PR, MR

**Artifact**:
A file a state writes into the unit's workspace under `.ns/<unit>/`, for the next state to read.
_Avoid_: Output, report

**Layer**:
How much of `ns` a repository has: the framework alone, or the framework and the factory.
_Avoid_: Mode, profile, tier

**Framework**:
What any session in a repository follows, whether or not `ns` started it: the checks command, the coding standards, `AGENTS.md`, `REVIEW.md`, the pages of `docs/agents/` and the skills. It needs git and no forge, and never depends on the factory.
_Avoid_: Base, core, template

**Factory**:
What takes a unit to a merged change: the states, the runner, and the labels, workflows, hooks, settings and skills they need. A repository has it only on top of the framework.
_Avoid_: Pipeline, unit loop

**Convention**:
A rule for a repository's commits and change requests that `ns init` asks about, such as one commit for each change request. One chosen is a line of `AGENTS.md` and a check on the forge.
_Avoid_: Preference

**Policy**:
A project's own rules on one subject, such as privacy or dependencies: one page in `docs/policies/` that names its owner and the stages that work to it. It changes only with its owner's word. It is about what is built, while a convention is about commits and change requests.
_Avoid_: Guideline, control

**Pin**:
The version of `ns` a repository says it uses, in `.nightshift/nightshift.toml`. See `docs/VERSIONING.md`.

**Sync**:
Writing the skills of the running `ns` where a harness finds them, for a session the user takes part in. See `docs/VERSIONING.md`.

**Event**:
One JSON line `ns` prints for something a unit or a run did, such as a move. See `docs/EVENTS.md`.
_Avoid_: Message, record

**Repository**:
The code a unit changes, with its main checkout and its `.nightshift/` settings.

**Release**:
A version of a project that has gone to where it is used: deployed, published or put on devices. A release of `ns` is a published version that a machine can install and a repository can be pinned to.

**Guarded command**:
A command, or the merge of a change request, that deploys, publishes or rolls back, listed in `docs/agents/deploy.md`. A hook has a person asked before a session runs one. Where the page allows it, a person approves such a merge beforehand with the whole message `approve release <number>`. It knows a command by its text alone, and also sees a merge by a tool. `ns` itself leaves a guarded merge to a person.
_Avoid_: Blocked command, protected command

**Signal**:
A command the repository names in `[signals]` to watch what it runs. Its exit status alone says whether a threshold is crossed. One that crossed files a bug's intent for a person to triage.
_Avoid_: Monitor, alert, alarm

**Scan**:
One look at a part of the code that merged long ago, for security faults and drift from the coding standards. The worst confirmed findings are filed as bugs' intents for a person to triage. The secret and dependency scans that CI runs are always called by those names.
_Avoid_: Audit, sweep

**Withheld finding**:
A finding of a scan that is not filed, since it may be a security fault and the repository is not known to be private. It is a file on the machine that made the scan, and deleting the file settles it.
_Avoid_: Hidden finding, embargoed finding

**Eval**:
A measure of a skill, or of a command of the project, on cases whose right output is known.

**Judge**:
A session of an eval that answers a case's questions about an output, from that output alone.
_Avoid_: Verifier, grader

**Replay**:
Running a past unit again on some models and efforts, to compare how many pass against the tokens they cost; or, with `--risk`, asking the risk classifier about past units' merged changes.

**Hook**:
A command a harness runs on an event of a session, such as a session start or a tool call. `ns` owns the hooks whose command starts with `ns hook` or is the sync hook.

**Containment**:
What keeps an unattended session that writes from doing harm: the harness's own review of its actions, and the commands and files it is refused. It is no sandbox.
_Avoid_: Permissions, jail

**Scenario**:
What a review session runs on the code before a change and on the change, to show in the change request what the change does.
_Avoid_: Demo

**Whiteboard defence**:
Explaining a change as a whole, and standing behind its decisions, when asked. The `## Defend this` section of the build summary is its written start.
_Avoid_: Walkthrough

## Commands

A command is `ns <noun> <verb>`. A noun is a term of this page, but for `self` and the bare `init`, `check` and `doctor`. A verb, such as `approve`, means one thing under every noun, so look at those `ns <noun> --help` lists before you add one.

## Tools behind a seam

Each is a trait with one implementation chosen in one place. The rest of the code uses the trait's words.

**Harness**:
A coding agent that does a state's work from a prompt, headless. Claude Code is the first.
_Avoid_: Agent, model, LLM

**Forge**:
The service that hosts the units and change requests. GitHub is the first, GitLab the next.
_Avoid_: Tracker, host, platform

**VCS**:
The version control that holds the code, branches and workspaces. Git is the first.
_Avoid_: SCM, repo tool

**OS**:
The operating system `ns` runs on: processes, the shell, links and where the user's files live. Linux is the first.
_Avoid_: Platform, system

**Language pack**:
The lint rules and checks for one programming language. Rust is the first.
_Avoid_: Plugin, ruleset

**Runner**:
What works through the repository's units unattended: `ns runner start` runs it now, and `ns runner install` starts it each night.
_Avoid_: Scheduler, daemon
