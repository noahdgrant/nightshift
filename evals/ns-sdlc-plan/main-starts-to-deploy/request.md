feat: what we merge goes live by itself

Whoever merges a change to Rota also has to log in to the server and start the new version. People forget, and the change waits for days.

# Spec

**Approved**: Ada, 2026-11-20

## Requirements

- Must: a push to main builds an image named after its commit and starts it on the server, once the tests have passed on that commit.
- Must: after a deploy, the job asks `/health` until it answers with the new commit, and fails when it does not within two minutes.
- Must: `./deploy.sh <commit>` starts any image that was built before, without building it.

## Design

Rota keeps no data of its own. Two deploys never run at once. The server is reached with the key in the secret `ROTA_DEPLOY_KEY`, which is there already.
