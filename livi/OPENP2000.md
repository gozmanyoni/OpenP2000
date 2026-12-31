# The OpenP2000 fork of LIVI

This folder is [LIVI](https://github.com/f-io/LIVI) by Lasse Heitgres and the
LIVI authors, with OpenP2000's changes. It is the user interface and the CarPlay
and Android Auto stack of OpenP2000. Licence: GPL-3.0-or-later with LIVI's
attribution term ([NOTICE](NOTICE)).

## Changing it

Edit the files and commit, as anywhere else in this repository. One pull request
can change the UI, the system and the changelog together.

- See a screen on the computer, or build a test image:
  [docs/BUILDING.md](../docs/BUILDING.md#which-build-for-ui-work).
- The P2000 parts: `platform/p2000/` and
  `native/crates/openp2000-ui/`.
- Our code goes beside LIVI's files, not into them. The rules, and where what goes:
  [AGENTS.md](../AGENTS.md#working-in-livi). They hold for people too.

## What differs from LIVI

```sh
git log --oneline -- livi                      # each change, with its author
BASE=$(git log -1 --format=%H --grep='^git-subtree-dir: livi$')
git diff --stat "$BASE" HEAD:livi              # everything, against the LIVI it is based on
```

Changes made before 2026-12-31 carry their old patch number as `LIVI-patch:` in
the commit message
([list](../kernel-boot/k612/research/patches-proposed/README.md)).

## Updating to a newer LIVI

`release/LIVI-UPSTREAM` names the LIVI commit this folder is based on. On a new
branch:

```sh
sh scripts/update-livi.sh <full LIVI commit hash>
```

It merges what changed in LIVI since then and stops at conflicts. Merge the pull
request with **a merge commit**, not a squash or rebase: the next update starts
from the commit imported here.
