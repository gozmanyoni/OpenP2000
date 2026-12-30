#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# scripts/update-livi.sh - merge a newer upstream LIVI into livi/:
#
#   sh scripts/update-livi.sh COMMIT        (a full commit hash of https://github.com/f-io/LIVI)
#
# Upstream comes in as one commit without its history, like `git subtree --squash` does it, on top
# of the last one imported. Git then merges what changed upstream into livi/ and keeps OpenP2000's
# changes. Conflicts are left in the working tree: solve them, `git add`, `git commit -s`.
# Run it on a branch. Merge the pull request with a merge commit: a squash or a rebase loses the
# imported commit, and the next update has nothing to start from.
set -eu
URL=${LIVI_URL:-https://github.com/f-io/LIVI}
NEW=${1:-}
printf '%s' "$NEW" | grep -qxE '[0-9a-f]{40}' || { echo "usage: sh scripts/update-livi.sh COMMIT (40 digits)" >&2; exit 2; }
cd "$(git rev-parse --show-toplevel)"
[ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "update-livi: commit your changes first" >&2; exit 1; }
LAST=$(git log -1 --format=%H --grep='^git-subtree-dir: livi$' HEAD)
[ -n "$LAST" ] || { echo "update-livi: no imported LIVI commit in this branch's history" >&2; exit 1; }
OLD=$(git log -1 --format='%(trailers:key=git-subtree-split,valueonly)' "$LAST" | tr -d '\n')
[ "$OLD" != "$NEW" ] || { echo "update-livi: livi/ is at $NEW already"; exit 0; }
NAME=$(git config user.name) && MAIL=$(git config user.email)

# fetched into a repository of its own, so that this one does not become a shallow clone
T=$(mktemp -d "${TMPDIR:-/tmp}/update-livi.XXXXXX"); trap 'rm -rf "$T"' EXIT
git init -q --bare "$T/up"
git -C "$T/up" fetch -q --depth 1 "$URL" "$NEW"
TREE=$(git -C "$T/up" rev-parse 'FETCH_HEAD^{tree}')
git -C "$T/up" update-ref refs/heads/tree "$(git -C "$T/up" -c user.name=t -c user.email=t@example.invalid commit-tree "$TREE" -m tree)"
git fetch -q --no-tags "$T/up" refs/heads/tree
IMPORT=$(printf '%s\n' "Squashed 'livi/' changes from LIVI commit $(echo "$OLD" | cut -c1-8) to $(echo "$NEW" | cut -c1-8)" "" \
	"git-subtree-dir: livi" "git-subtree-split: $NEW" "Signed-off-by: $NAME <$MAIL>" | git commit-tree "$TREE" -p "$LAST")

merged=1
git merge -q --no-ff --no-commit -Xsubtree=livi "$IMPORT" || merged=
[ -f "$(git rev-parse --git-path MERGE_HEAD)" ] || { echo "update-livi: the merge did not start" >&2; exit 1; }
echo "$NEW" > release/LIVI-UPSTREAM
git add release/LIVI-UPSTREAM
echo "Merge LIVI $(echo "$NEW" | cut -c1-8) into livi/" > "$(git rev-parse --git-path MERGE_MSG)"
if [ -n "$merged" ]; then
	git commit -q -s --no-edit
	echo "update-livi: merged $NEW. Run LIVI's tests and a build before you push."
else
	echo "update-livi: conflicts in:"; git diff --name-only --diff-filter=U | sed 's/^/  /'
	echo "Solve them, then: git add ... && git commit -s"; exit 1
fi
