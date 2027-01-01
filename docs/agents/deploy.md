# Deploy

How a version of `ns` is released, how to tell that it worked, and what can be undone. Read by `ns-sdlc-release`.

`(not proven)` below a command means that it is not known to have worked as written. Take the mark away once it has.

## Where it goes

| Channel | Who may authorize a release to it |
| --- | --- |
| The GitHub releases of `noahdgrant/nightshift`, and no package registry | The owner, Noah Grant, for each release. A session may merge only after the owner said yes to that release, and either answered the question of the hook below or sent `approve release <number>`. |

## Deploy

Merge the change request that release-please keeps open, from `release-please--branches--main`:

```sh
gh pr merge <number> --squash --match-head-commit <commit>
```
(not proven)

The merge is the release. `.github/workflows/release.yml` then makes the tag and the GitHub release, builds and attaches the Linux binary, and opens the change request that pins this repository to the version, from `ns-pin--v<version>`. That one merges itself when its checks pass, and needs no word of the owner.

## Healthy

- The run of the Release workflow for the merge is green in all three jobs: `gh run list --workflow release.yml`.
- The release holds the binary and its checksum: `gh release view v<version>`.
- The binary installs and starts. Once the change request of the pin is merged, in an updated checkout of `main`, `ns self install <version>` succeeds and `ns --version` prints the version.

## Roll back

A release is not taken back: a machine that installed it keeps it. Mend a bad one with a fix and a new release.

Until then, each repository goes back on its own, to the version before:

```sh
ns self install <version>
ns pin set <version>
```

`docs/VERSIONING.md` says what else moves with the pin.

## Guarded commands

A hook of `ns` has a person asked before a session runs one of these. It refuses where nobody can be asked: in a session that skips permission questions, or one `ns` started. Then the owner merges on the forge, or in a session that `ns` did not start sends the whole message `approve release <number>`, which covers that merge at the commit the change request has then. It knows a command by its text alone, so a script or another spelling passes it and still needs the owner's word.

```guarded
merge: release-please--*
gh release create
gh release new
gh release edit
gh release upload
gh release delete*
gh workflow run release.yml
gh workflow run Release
git push origin v*.*
git push origin * v*.*
git push origin tag
git push origin *refs/tags/*
git push --tags
git push origin --tags
git push origin * --tags
git push --follow-tags
```

The merges that message may cover:

```approvable
merge: release-please--*
```
