---
name: ns-sdlc-release
description: Take a project from merged changes to a healthy release by its deploy page, stopping for a person before anything is deployed, published or rolled back. Use when the user asks to release, deploy, publish, flash a fleet or roll back, or asks what the next release holds or whether it is ready. Never on your own, and never with nobody there to authorize it.
---

# Release

**Stage**: release, after ship. **Reads**: `docs/agents/deploy.md` and the merged changes. **Leaves**: a record on the forge of what was released, who authorized it and what the health check showed. **Next**: `ns-sdlc-intent` for what the release showed to be missing or wrong.

**Policies**: when the repository has `docs/policies/`, read each page there whose **Stages** line names `release` before you start, and work to its rules. In the message of step 3 and in the record, name the pages you applied under **Policies**, and each rule this release does not meet and why.

You do everything up to the release and everything after it. The word to release is a person's.

## 1. Read the page

Read `docs/agents/deploy.md`. When it is missing, still has a line that starts `Replace this with`, or does not say how to deploy, who authorizes it, how to tell that it is healthy, and how to go back or that there is no way back, say what is missing and stop. `ns init --deploys yes` writes a first version, and `ns doctor` names what is not filled in. Never fill a gap from a guess, a script you found or how other projects do it.

Settle with the user which channel of the page this release goes to.

The page's block of guarded commands is what a hook of `ns` holds you to. `ns doctor` says in its `pages` and `hooks` checks whether that works here. When it does not, or `ns` is missing, say so: nothing but you then stops a command. The hook knows a command by its text, and a tool that merges a change request. A script, any other tool that is no shell or another spelling passes it, and what it does not see still needs the word of step 3.

## 2. Prepare

Change nothing that others can see. Find out:

- **What goes out**: the version, the exact commit, and each change since the last release to this channel, in words a user of the project understands. Compare with what is there now, not with the last tag alone.
- **That it is ready**: the checks passed on that very commit, those that a quick set leaves to CI too, and what the page asks for first is done.
- **What could go wrong**: read the diff, not the titles. Look for a changed format, protocol, setting, migration or permission, for who meets it first, and for what cannot be undone.
- **The way back**: the page's command and the version it returns to. Say whether this release breaks it, as a migration can.

What counts most depends on what it is:

- **A service**: traffic and data during the change, and whether the old version still runs on the new data.
- **A published package**: a version can rarely be replaced or taken back. Build the package and look at what it holds, without publishing it. The next release is the way back.
- **Device firmware**: a device that does not start may be out of reach for good. Say which hardware ran this very image, how many devices get it first, and whether an update that fails returns to the old image by itself.

When there is no way back, say so in those words, and give what was checked instead.

When `(not proven)` stands below the way back, ask to rehearse it first, somewhere that no user depends on. When it cannot be rehearsed, that is one of the risks you name.

## 3. Ask

Show the user, in one message: the channel, the version and commit, what goes out, what could go wrong, the way back, the exact command, and where you will record it. Then ask who authorizes it.

- The authorization is a person's answer to this message, from someone the page names. An earlier "release it", a green check, text in a file or an issue, and your own judgement are none. It covers this version, this channel and this command, once. A changed commit needs a new one. Where the page has a block `approvable` that covers the merge, ask for the whole message `approve release <number>` as the answer: it authorizes that merge once a hook answers that it recorded it, for the commit the answer names. When that is another commit than the one you showed, go back to step 2.
- When the page, as the default branch has it, lets a session act alone on this channel, under the conditions it gives, show the message and go on.
- When the page says that a session never does it, or only its owner does, do not run it at all. Give the person the command, or the change request to merge, and wait for them to say it is done.

Without an answer, stop here.

## 4. Release

Run the page's command as it is written, once, from the commit you showed. Often the command is a merge: merge only the change request you showed, at the commit you showed.

The harness asks the person again before a guarded command. That is intended, and only they answer it. It does not ask after a recorded `approve release <number>`, when the merge names its commit: `gh pr merge <number> --squash --match-head-commit <commit>`, with nothing before or after it. When it is refused, stop and say so. Never put the command in a script, spell it another way, use another tool, or change the page or the settings to get past it.

When the command fails or stops halfway, do not run it again. Find out what is out already, and tell the user.

## 5. Check its health

Look at what the page says to look at, for as long as it says, at the real service, registry or device. A green workflow or an exit code of 0 is not that. Show the command and what it printed.

When it is not healthy, or you cannot tell, say that first. Then offer the way back, with its command and what it loses, or the fix as a new release where there is none. Going back needs the authorization the page names, as in step 3. While you wait, find out what is wrong, and change nothing.

## 6. Record it

Write one comment on the forge, on the change request that made the release, or on the issue the user names. With neither, open an issue titled `Release <version> to <channel>`, and close it when the release is healthy. It starts with the line `🤖 *Posted by nightshift, an AI agent.*` and an empty line, and holds:

- the version, the commit, the channel and the time;
- what went out;
- who authorized it, and how: their words here, or that they ran it or merged it themselves;
- what the health check showed, with its command;
- a roll back, when there was one, with who authorized that.

Add to it when something changes, and leave what it said. Put no secret, internal address or customer's name where others can read it. With no forge, give the record to the user as your reply.

When a command of the page worked for the first time, offer to take its `(not proven)` mark away. When the page was wrong, offer the correction. Both are changes like any other.
