# Rota

The web page on which our volunteers see their shifts. It runs on one server, `rota.example`, that we look after.

To put a new version live: log in to the server, pull main, and run `docker compose up --build -d`.

The tests run with `python3 -m unittest`, on each change request too.
