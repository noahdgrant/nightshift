#!/bin/sh
# init.sh: adds the lines a session needs to AGENTS.md, each once.
set -eu
grep -qF '.mill/check' AGENTS.md || echo '- **Checks**: `.mill/check` runs them.' >>AGENTS.md
grep -qF 'docs/standards.md' AGENTS.md || echo '- **Coding standards**: `docs/standards.md`.' >>AGENTS.md
