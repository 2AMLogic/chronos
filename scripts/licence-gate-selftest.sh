#!/usr/bin/env bash
set -euo pipefail

unset GITHUB_EVENT_NAME GITHUB_BASE_REF

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GATE="$HERE/licence-gate.sh"
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/licence-gate-selftest.XXXXXX")"
trap 'rm -rf "$SCRATCH"' EXIT

passed=0
failed=0
repo=''

pass() { printf 'ok    %s\n' "$1"; passed=$((passed + 1)); }
fail() { printf 'FAIL  %s\n' "$1"; failed=$((failed + 1)); }
show() { sed 's/^/        | /'; }

# expect <exit> <label> [--grep <fixed string>] -- <command...>
expect() {
  local want=$1 label=$2 needle=''
  shift 2
  if [[ ${1:-} == --grep ]]; then needle=$2; shift 2; fi
  if [[ ${1:-} != -- ]]; then fail "$label: expect: missing --"; return; fi
  shift
  local rc=0 out
  out="$("$@" 2>&1)" || rc=$?
  if [[ $rc -ne $want ]]; then
    fail "$label: want exit $want, got $rc"
    printf '%s\n' "$out" | show
  elif [[ -n $needle ]] && ! grep -qF -- "$needle" <<<"$out"; then
    fail "$label: output lacks '$needle'"
    printf '%s\n' "$out" | show
  else
    pass "$label"
  fi
}

in_repo() {
  local dir=$1
  shift
  (cd "$dir" && "$GATE" "$@")
}

# in_env <dir> <VAR=VAL>... -- <gate args...>
in_env() {
  local dir=$1
  shift
  local -a vars=()
  while [[ $1 != -- ]]; do vars+=("$1"); shift; done
  shift
  (cd "$dir" && env "${vars[@]}" "$GATE" "$@")
}

commit() {
  git -C "$1" add -A
  git -C "$1" -c user.name=selftest -c user.email=selftest@example.invalid commit -q -m "$2"
}

plant_header() {
  local file=$1
  mkdir -p "$(dirname "$file")"
  cat >"$file" <<'EOF'
// SPDX-License-Identifier: GPL-3.0
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
pub fn planted() {}
EOF
}

# new_repo <dir>: a clean MIT fixture carrying the two governance docs.
new_repo() {
  local dir=$1
  git init -q -b main "$dir"
  cat >"$dir/README.md" <<'EOF'
# Fixture
Released under the MIT licence; see LICENSE.
EOF
  cat >"$dir/CONTRIBUTING.md" <<'EOF'
| Source | Licence | Rule |
|---|---|---|
| OpenSTA, LibreCell (`lctime`) | GPL-3.0 | Run as external black-box programs only |
EOF
  cat >"$dir/CLAUDE.md" <<'EOF'
- **Licence boundary.** OpenSTA (GPL-3.0) source may be opened only on a
  `Spec:` issue.
EOF
  mkdir -p "$dir/chronos/src" "$dir/docs/specs"
  printf '%s\n' '//! chronos seed crate, MIT.' >"$dir/chronos/src/lib.rs"
  printf '%s\n' '# Specifications' >"$dir/docs/specs/README.md"
  commit "$dir" init
}

fresh() {
  repo="$SCRATCH/$1"
  new_repo "$repo"
}

echo "# notice"
fresh clean
expect 0 "notice: clean MIT tree with documented mentions passes" -- in_repo "$repo" notice

fresh planted
plant_header "$repo/chronos/src/planted.rs"
git -C "$repo" add -A
expect 1 "notice: planted GPL header fails" --grep chronos/src/planted.rs -- in_repo "$repo" notice

fresh spelled-out
cat >"$repo/docs/notes.md" <<'EOF'
This program is free software; you can redistribute it and/or modify
it under the terms of the GNU General Public License as published by
the Free Software Foundation; either version 2 of the License, or
(at your option) any later version.
EOF
git -C "$repo" add -A
expect 1 "notice: spelled-out GNU General Public License header fails" --grep docs/notes.md -- in_repo "$repo" notice

fresh bare-mention
printf '%s\n' 'The oracle is LGPL-2.1; run it as a black box.' >"$repo/docs/oracle.md"
git -C "$repo" add -A
expect 1 "notice: bare LGPL mention outside the governance docs fails" --grep docs/oracle.md -- in_repo "$repo" notice

fresh governance-declares
printf '%s\n' 'Licensed under the AGPL-3.0.' >>"$repo/CLAUDE.md"
git -C "$repo" add -A
expect 1 "notice: a governance doc may mention but not declare a copyleft licence" --grep CLAUDE.md -- in_repo "$repo" notice

fresh excluded
for tree in .loom .claude .codex .agents; do plant_header "$repo/$tree/anything.rs"; done
plant_header "$repo/scripts/licence-gate.sh"
plant_header "$repo/scripts/licence-gate-selftest.sh"
mkdir -p "$repo/chronos/fixtures"
printf '\0\0GPL-3.0\0\0' >"$repo/chronos/fixtures/blob.bin"
git -C "$repo" add -A
expect 0 "notice: vendored toolkit trees, the gate itself and binary files are not scanned" -- in_repo "$repo" notice

fresh other-script
plant_header "$repo/scripts/anything.rs"
git -C "$repo" add -A
expect 1 "notice: a script outside the gate itself is still scanned" --grep scripts/anything.rs -- in_repo "$repo" notice

fresh agpl-title
printf '%s\n' '// Licensed under the GNU Affero General Public License.' >"$repo/chronos/src/agpl.rs"
git -C "$repo" add -A
expect 1 "notice: spelled-out GNU Affero General Public License fails" --grep chronos/src/agpl.rs -- in_repo "$repo" notice

fresh lgpl-title
printf '%s\n' '// Licensed under the GNU Lesser General Public License.' >"$repo/chronos/src/lgpl.rs"
git -C "$repo" add -A
expect 1 "notice: spelled-out GNU Lesser General Public License fails" --grep chronos/src/lgpl.rs -- in_repo "$repo" notice

for doc in CONTRIBUTING.md CLAUDE.md; do
  fresh "multiline-$doc"
  cat >>"$repo/$doc" <<'EOF'

This program is free software: you can redistribute it and/or modify
it under the terms of the GNU General Public License as published by
the Free Software Foundation, either version 3 of the License.
EOF
  git -C "$repo" add -A
  expect 1 "notice: multiline GPL notice in $doc fails" --grep "$doc" -- in_repo "$repo" notice
done

fresh spec-source-licence
printf '%s\n' 'Source:    OpenSTA' 'Revision:  v2.6.0' 'Licence:   GPL-3.0' 'Read on:   2026-12-15' 'Scope:     arrival propagation' '' 'Behavioural notes in prose.' >"$repo/docs/specs/opensta.md"
git -C "$repo" add -A
expect 0 "notice: a spec may record its source licence in the header block" -- in_repo "$repo" notice

fresh spec-body-licence
printf '%s\n' 'Source:    OpenSTA' 'Scope:     arrival propagation' '' 'Licence:   GPL-3.0' >"$repo/docs/specs/body.md"
git -C "$repo" add -A
expect 1 "notice: a Licence line in a spec body still fails" --grep docs/specs/body.md -- in_repo "$repo" notice

fresh spec-body-declaration
printf '%s\n' 'Source:    OpenSTA' 'Licence:   GPL-3.0' '' '// SPDX-License-Identifier: GPL-3.0' >"$repo/docs/specs/decl.md"
git -C "$repo" add -A
expect 1 "notice: a copyleft declaration in a spec body still fails" --grep docs/specs/decl.md -- in_repo "$repo" notice

fresh spec-header-declaration
printf '%s\n' 'Source:    OpenSTA' 'SPDX-License-Identifier: GPL-3.0' >"$repo/docs/specs/hdr.md"
git -C "$repo" add -A
expect 1 "notice: an SPDX declaration in a spec header still fails" --grep docs/specs/hdr.md -- in_repo "$repo" notice

fresh spec-header-two-licences
printf '%s\n' 'Source:    OpenSTA' 'Licence:   GPL-3.0' 'Licence:   AGPL-3.0' '' 'Behavioural notes in prose.' >"$repo/docs/specs/two.md"
git -C "$repo" add -A
expect 1 "notice: a second Licence field in a spec header fails" --grep docs/specs/two.md -- in_repo "$repo" notice

fresh spec-no-blank-line
printf '%s\n' 'Source: OpenSTA' 'Licence:   GPL-3.0' 'Licence:   AGPL-3.0' 'Licence:   LGPL-2.1' 'Notes with no blank line at all.' >"$repo/docs/specs/blankless.md"
git -C "$repo" add -A
expect 1 "notice: a spec with no blank line cannot exempt several Licence fields" --grep 'docs/specs/blankless.md:3:Licence:   AGPL-3.0' -- in_repo "$repo" notice

fresh spec-header-budget
{
  printf '%s\n' 'Source:    OpenSTA'
  printf 'Note %s: filler\n' {1..8}
  printf '%s\n' 'Licence:   GPL-3.0' '' 'Behavioural notes in prose.'
} >"$repo/docs/specs/budget.md"
git -C "$repo" add -A
expect 0 "notice: a Licence field on the tenth header line still passes" -- in_repo "$repo" notice

fresh spec-late-licence
{
  printf '%s\n' 'Source:    OpenSTA'
  printf 'Note %s: filler\n' {1..9}
  printf '%s\n' 'Licence:   GPL-3.0' '' 'Behavioural notes in prose.'
} >"$repo/docs/specs/late.md"
git -C "$repo" add -A
expect 1 "notice: a Licence field past the header line budget fails" --grep docs/specs/late.md -- in_repo "$repo" notice

fresh sources-licence
printf '%s\n' 'Source:    OpenSTA' 'Revision:  v2.6.0' 'Licence:   GPL-3.0' '' '| Source | Revision | Spec |' '|---|---|---|' '| OpenSTA | v2.6.0 | specs/opensta.md |' >"$repo/docs/sources.md"
git -C "$repo" add -A
expect 0 "notice: docs/sources.md may record a source licence in its header block" -- in_repo "$repo" notice

fresh sources-body-licence
printf '%s\n' 'Source:    OpenSTA' 'Scope:     arrival propagation' '' 'Licence:   GPL-3.0' >"$repo/docs/sources.md"
git -C "$repo" add -A
expect 1 "notice: a Licence line in the docs/sources.md body still fails" --grep docs/sources.md -- in_repo "$repo" notice

fresh sources-body-declaration
printf '%s\n' 'Source:    OpenSTA' 'Licence:   GPL-3.0' '' '// SPDX-License-Identifier: GPL-3.0' >"$repo/docs/sources.md"
git -C "$repo" add -A
expect 1 "notice: a copyleft declaration in the docs/sources.md body still fails" --grep docs/sources.md -- in_repo "$repo" notice

fresh sources-sentence-value
printf '%s\n' 'Source:    OpenSTA' 'Licence: This document is licensed under GPL-3.0' '' 'Register body.' >"$repo/docs/sources.md"
git -C "$repo" add -A
expect 1 "notice: a sentence as the sources.md Licence value fails" --grep docs/sources.md -- in_repo "$repo" notice

fresh spec-sentence-value
printf '%s\n' 'Source:    OpenSTA' 'Licence: This document is licensed under GPL-3.0' '' 'Behavioural notes.' >"$repo/docs/specs/sentence.md"
git -C "$repo" add -A
expect 1 "notice: a sentence as a spec Licence value fails" --grep docs/specs/sentence.md -- in_repo "$repo" notice

fresh sources-uncounted-first-field
printf '%s\n' 'Source:    OpenSTA' 'Licence: MIT, see LICENSE' 'Licence: GPL-3.0' '' 'Register body.' >"$repo/docs/sources.md"
git -C "$repo" add -A
expect 1 "notice: a non-identifier first Licence field still counts toward the duplicate check" --grep 'docs/sources.md:3:Licence: GPL-3.0' -- in_repo "$repo" notice

fresh spec-uncounted-first-field
printf '%s\n' 'Source:    OpenSTA' 'Licence: MIT, see LICENSE' 'Licence: GPL-3.0' '' 'Behavioural notes.' >"$repo/docs/specs/uncounted.md"
git -C "$repo" add -A
expect 1 "notice: a non-identifier first spec Licence field still counts toward the duplicate check" --grep 'docs/specs/uncounted.md:3:Licence: GPL-3.0' -- in_repo "$repo" notice

for doc in docs/sources.md docs/specs/sample.md; do
  fresh "crlf-${doc##*/}"
  printf '%s\r\n' 'Source: OpenSTA' '' 'Licence: GPL-3.0' >"$repo/$doc"
  git -C "$repo" add -- "$doc"
  expect 1 "notice: a Licence field after a CRLF blank line in $doc fails" --grep "$doc:3:Licence: GPL-3.0" -- in_repo "$repo" notice

  printf '%s\r\n' 'Source: OpenSTA' 'Licence: GPL-3.0' '' 'Body text.' >"$repo/$doc"
  git -C "$repo" add -- "$doc"
  expect 0 "notice: a single Licence field in the CRLF header of $doc passes" -- in_repo "$repo" notice
done

for doc in CONTRIBUTING.md CLAUDE.md; do
  fresh "stepped-over-$doc"
  {
    printf '\n\nPolicy note about the GNU General Public License follows.\n'
    printf 'filler line %s\n' {1..4}
    printf '%s\n' 'This program is free software; you can redistribute it under the Free Software Foundation terms.'
  } >>"$repo/$doc"
  git -C "$repo" add -A
  expect 1 "notice: a $doc notice whose licence name and declaration sit far apart fails" --grep "$doc" -- in_repo "$repo" notice
done

echo "# spec-route"
repo="$SCRATCH/spec-route"
new_repo "$repo"
git -C "$repo" update-ref refs/remotes/origin/main main

git -C "$repo" checkout -q -b feature/spec-plus-code
printf 'Source: OpenSTA\n' >"$repo/docs/specs/foo.md"
printf '// engine change\n' >>"$repo/chronos/src/lib.rs"
commit "$repo" "spec plus code"
expect 1 "spec-route: docs/specs/foo.md + chronos/src/lib.rs fails" --grep chronos/src/lib.rs -- in_repo "$repo" spec-route --base main
expect 1 "spec-route: GITHUB_BASE_REF resolves the base on a pull_request" --grep chronos/src/lib.rs -- in_env "$repo" GITHUB_EVENT_NAME=pull_request GITHUB_BASE_REF=main -- spec-route

git -C "$repo" checkout -q -b feature/spec-plus-sources main
printf 'Source: OpenSTA\n' >"$repo/docs/specs/foo.md"
printf '%s\n' '# Sources' >"$repo/docs/sources.md"
commit "$repo" "spec plus sources"
expect 0 "spec-route: docs/specs/foo.md + new docs/sources.md passes" -- in_repo "$repo" spec-route --base main

git -C "$repo" checkout -q -b feature/spec-plus-docs main
printf 'Source: OpenSTA\n' >"$repo/docs/specs/foo.md"
printf '%s\n' 'edit' >>"$repo/CONTRIBUTING.md"
commit "$repo" "spec plus governance doc"
expect 1 "spec-route: docs/specs/foo.md + CONTRIBUTING.md fails" --grep CONTRIBUTING.md -- in_repo "$repo" spec-route --base main

git -C "$repo" checkout -q -b feature/spec-only main
mkdir -p "$repo/docs/specs/nested"
printf 'Source: OpenSTA\n' >"$repo/docs/specs/nested/foo.md"
commit "$repo" "spec only"
expect 0 "spec-route: nested docs/specs/nested/foo.md alone passes" -- in_repo "$repo" spec-route --base main

git -C "$repo" checkout -q -b feature/code-only main
printf '// engine change\n' >>"$repo/chronos/src/lib.rs"
commit "$repo" "code only"
expect 0 "spec-route: chronos/src/lib.rs alone passes" -- in_repo "$repo" spec-route --base main

git -C "$repo" checkout -q -b feature/spec-quoted-path main
printf 'Source: OpenSTA\n' >"$repo/docs/specs/délai.md"
printf '// engine change\n' >>"$repo/chronos/src/lib.rs"
commit "$repo" "quoted spec path plus code"
expect 1 "spec-route: a non-ASCII spec filename plus code fails" --grep chronos/src/lib.rs -- in_repo "$repo" spec-route --base main

git -C "$repo" checkout -q -b feature/spec-quoted-only main
printf 'Source: OpenSTA\n' >"$repo/docs/specs/délai.md"
commit "$repo" "quoted spec path only"
expect 0 "spec-route: a non-ASCII spec filename alone passes" -- in_repo "$repo" spec-route --base main

git -C "$repo" checkout -q main
printf 'Source: OpenSTA\n' >"$repo/docs/specs/foo.md"
commit "$repo" "spec on main"
git -C "$repo" checkout -q -b feature/move-out main
git -C "$repo" mv docs/specs/foo.md chronos/foo.md
commit "$repo" "move spec out"
expect 1 "spec-route: moving a spec out of docs/specs/ counts as touching both" --grep docs/specs/foo.md -- in_repo "$repo" spec-route --base main

expect 0 "spec-route: push event without a base is a no-op" -- in_env "$repo" GITHUB_EVENT_NAME=push -- spec-route
expect 0 "spec-route: merge_group event without a base is a no-op" -- in_env "$repo" GITHUB_EVENT_NAME=merge_group -- spec-route
expect 2 "spec-route: no base outside CI is a usage error" -- in_repo "$repo" spec-route
expect 2 "spec-route: unresolvable base is a usage error" -- in_repo "$repo" spec-route --base no-such-ref

git -C "$repo" checkout -q --orphan feature/orphan
printf 'Source: OpenSTA\n' >"$repo/docs/specs/foo.md"
commit "$repo" "orphan root"
expect 2 "spec-route: an unrelated history cannot be diffed, a usage error" --grep "git diff against 'main' failed" -- in_repo "$repo" spec-route --base main
expect 2 "licence-gate: unknown command is a usage error" -- in_repo "$repo" no-such-command
expect 2 "licence-gate: no command is a usage error" -- in_repo "$repo"

printf '%d passed, %d failed\n' "$passed" "$failed"
[[ $failed -eq 0 ]]
