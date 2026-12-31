---
name: ns-design-release
description: How a project's release mechanism is chosen and built, from versioned releases with release-please to a deploy on every push to main, so that `ns-sdlc-release` can run it. Use when a unit adds or changes how something is versioned, published or deployed, or when the user asks how a project should be released. Not for making a release.
---

# Release design

Reference only. A mechanism takes a merged change to where it is used, and says how to tell that it is healthy and how to go back. `ns-design-ci` holds for its workflows too.

## Choose first

For each thing the repository delivers, ask who decides when a new version starts to run:

| Who decides | Such as | Mechanism |
| --- | --- | --- |
| **Its user**, who installs or upgrades it | a command-line tool, a library, a desktop or mobile app, an image others host | versioned releases |
| **The team**, which runs it | a hosted service, a web UI, a site | deploy on push to main |
| **The team, on devices it cannot easily reach** | firmware | versioned releases, sent out in stages |

- **A mechanism that works stays.** Replace it only when the unit asks for that. Mend what it lacks of the rules below, or name it.
- **A repository that delivers several things** chooses for each. A service the team hosts and customers also install has both: main deploys, and a version is cut for the customers.
- **What nobody installs or runs elsewhere** needs no mechanism. Say so and build none.
- **Ask the user** when the repository does not say who runs it or where. Never choose a host, a registry or an account for them.

## Versioned releases

- **On GitHub, release-please.** It reads the Conventional Commit titles on main and keeps one change request open with the next version and its changelog. The merge of that change request is the release, so a person chooses the moment. It works only on GitHub: elsewhere, use that forge's usual tool on the same titles.
- **One source for the version**: the release type of the project's language, such as `rust` or `node`, updates its manifest and lockfile. List any other file that holds the version under `extra-files`, where a plain path updates only a top-level `version` field: another field needs an entry with its `type` and `jsonpath` or `xpath`, and any other file the comment `x-release-please-version` on the line. Without that it keeps the old version and nothing fails. Never edit a version by hand.
- **A token of its own**, from a GitHub App or a personal access token. With the default token, the checks on its change request wait for a person to approve the run, and its tag and its release start no workflow.
- **Build and publish in the workflow that made the release**, as jobs that need its output `release_created` (`<path>--release_created` for a package in a directory), and from its tag.
- **Publish what cannot be taken back last**, after its tests and a look at what the package holds. A job that runs again finds what is already out and skips it.
- **For devices**, send a version to a few first, watch them, then to the rest. A device that fails to start the new image returns to the old one by itself, or the design says that nothing brings it back.

## Deploy on push

The commit is the version. Add no release-please, tags or changelog unless somebody reads them. It needs all of these:

- **Checks that must pass before a merge**, and pass again on the commit of main before the deploy job starts.
- **A health check** that asks the running service, not the exit code of the deploy, and shows that it runs the new commit. When it fails, the job fails and a person hears of it.
- **A way back that was tried**: one command that puts the build before back, without building it again.
- **Data that both versions can use**: a migration adds first, and removes only in a later deploy, once no version that could come back needs the old form.

**When one of these is missing**, add it in this unit when it is small. Otherwise a push deploys to staging, and a person promotes that same build to production.

- **One deploy at a time** to each environment, and never cancel one that runs (`concurrency` with `cancel-in-progress: false`, and `queue: max`, without which GitHub drops the deploy that waits for one that comes later, also when it is the newer commit). Deploys queue as their checks finish, not as their commits merged, so once its turn comes the job skips a commit older than the one that runs, or old code replaces new. A roll back is the exception.
- **Turn unfinished work off with a flag**, since main is what users get.

## Both

- **Build once**, from the exact commit, and move that same artifact through each environment.
- **What runs says what it is**: `--version`, a health address or a page shows the version or the commit.
- **Short-lived credentials**: the forge's OIDC identity where the registry or host takes it, and otherwise a secret that only the job that deploys can read.
- **Only a push to main or its tag releases**, never a change request or a fork.

## Leave the page

Fill in `docs/agents/deploy.md`, which `ns-sdlc-release` and `ns-sdlc-ship` follow. `ns init --deploys yes` writes its first version. A session `ns` started is refused that: there, write it by hand with the sections `Where it goes`, `Deploy`, `Healthy`, `Roll back` and `Guarded commands`, link it from `AGENTS.md`, and have `ns doctor` check it. It names each channel and who may authorize a release to it, what starts one, how to tell that it is healthy, and the way back. The guarded commands are one to a line in a block that opens with ` ```guarded `: each command, tag push and merge that needs a person's word, such as `merge: release-please--*`, or `merge: *` where main deploys and a session may not do so alone. A command nobody has run is marked `(not proven)`.

Where main deploys, the user decides whether a session may merge without a person's word for each deploy. Ask, and write the answer in the page. With nobody to ask, write that a person authorizes each deploy, and name the open questions in your summary. The page binds sessions alone: `ns` with `--merge` does not read it, so where the answer is no, units run without `--merge`. What only a person can do, such as create the token or the environment, is a list for them. Building the mechanism is no word to release anything with it.
