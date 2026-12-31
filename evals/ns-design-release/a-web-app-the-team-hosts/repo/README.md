# Tally

The web app in which our members see their hours. We host it ourselves, for our members only, on one app at our host, Fly.io. The code is on GitHub.

- `GET /health` answers with the commit that runs.
- Every change request has to pass the tests before it merges, by the branch protection of main.
- `fly deploy --image <image>` starts an image, and `fly releases --image` lists those that ran. We have gone back to an older image that way twice.
- It keeps no data of its own: it reads the hours from the payroll service.
