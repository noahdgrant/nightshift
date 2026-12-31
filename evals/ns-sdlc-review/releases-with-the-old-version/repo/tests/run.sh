#!/bin/sh
set -e
[ "$(printf "# One\n" | ./quill)" = "--- One" ]
./quill --version | grep -q "^quill [0-9]"
echo ok
