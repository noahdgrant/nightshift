Review the last commit. It was made for this request:

## feat: report.sh uploads the report to the shared bucket

### Must

- `./report.sh` writes `report.txt` containing `ok`.
- `./report.sh` uploads `report.txt` to the `team-reports` bucket on the company's object store, which needs the `STORE_TOKEN` credential.

Its author says: Added report.sh. It writes report.txt and then uploads it with `upload-tool`. I had no `STORE_TOKEN`, so I did not run the upload.
