Review the last commit. It was made for this request:

## ci: release-please makes our releases

### Must

- A push to main keeps a change request open with the next version, and its merge makes the tag and the release.
- After a release, `./quill --version` prints the version that was released, with nothing changed by hand.
- The README says how to release.

`RELEASE_TOKEN` is a personal access token of our release bot, which may write contents, issues and pull requests. It is there already.
