#!/usr/bin/env bash
set -euo pipefail

repo_root="$(git rev-parse --show-toplevel)"
cd "$repo_root"

echo "==> Configuring Git core.hooksPath to .githooks"
git config core.hooksPath .githooks
chmod +x .githooks/pre-commit

configured="$(git config --get core.hooksPath)"
if [ "$configured" != ".githooks" ]; then
    echo "Unexpected core.hooksPath value: '$configured'" >&2
    exit 1
fi

echo "Git hooks enabled: core.hooksPath = $configured"
