#!/bin/sh
set -e
git pull
npm ci
npm run migrate
systemctl restart ledger
