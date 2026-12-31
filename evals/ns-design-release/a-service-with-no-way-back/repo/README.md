# Ledger

The service that keeps our customers' invoices. We host it. The code is on GitHub.

`deploy.sh` runs on the server. It pulls main, runs the migrations and starts the service again. There is one server, and a staging server with the same setup.
