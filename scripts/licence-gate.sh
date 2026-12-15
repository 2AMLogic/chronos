#!/usr/bin/env bash
set -euo pipefail

PROG=licence-gate

EXCLUDED=(
  ':(exclude).loom'
  ':(exclude).claude'
  ':(exclude).codex'
  ':(exclude).agents'
  ':(exclude)scripts/licence-gate.sh'
  ':(exclude)scripts/licence-gate-selftest.sh'
)

COPYLEFT_RE='(^|[^[:alnum:]_])(A?GPL|LGPL)|GNU +(Affero +|Lesser +|Library +)?General Public License'
DECLARATION_RE="SPDX[-_ ]?Licen[cs]e|Licen[cs]ed (under|as)|Licen[cs]e[\"']?[[:space:]]*[:=]|is free software|redistribut|Free Software Foundation"

usage() {
  cat <<EOF
usage: scripts/licence-gate.sh <command>

  notice                 Copyleft-notice scan. Fails when a tracked file outside
                         the vendored toolkit trees (.loom, .claude, .codex,
                         .agents) and this gate's own scripts carries GPL, AGPL
                         or LGPL licence header text, or names one of those
                         licences anywhere outside CONTRIBUTING.md and CLAUDE.md.
                         Those two documents define the boundary and may name a
                         copyleft licence, but never declare one, also not
                         across several lines. A docs/specs/*.md file may carry
                         a 'Licence: <id>' field in its leading header block.
  spec-route [--base R]  Spec-route PR isolation. Fails when the diff against R
                         touches docs/specs/ and any path other than docs/specs/
                         and docs/sources.md. Without --base, R is
                         origin/\$GITHUB_BASE_REF; on any event other than
                         pull_request the check is a no-op.

Exit status: 0 clean, 1 findings, 2 usage error.
Self-test: scripts/licence-gate-selftest.sh
EOF
}

note() { printf '%s: %s\n' "$PROG" "$*"; }
err() { printf '%s: %s\n' "$PROG" "$*" >&2; }
die() {
  local rc=$1
  shift
  err "$*"
  if [[ $rc -eq 2 ]]; then usage >&2; fi
  exit "$rc"
}

# A governance document may name a copyleft licence in its policy table or
# bullets, never declare one. A declaration phrase within DECLARATION_WINDOW
# lines of the mention (a notice spread over several lines) is not a mention.
DECLARATION_WINDOW=3

# A spec records the licence of the tool it describes in its leading
# `Key: value` header block (up to the first blank line). Only that single
# `Licence:` field is exempt, and only with a bare licence identifier as value.
is_spec_source_header() {
  local path=$1 lineno=$2 text=$3 blank
  grep -qE -- '^Licen[cs]e:[[:space:]]+[A-Za-z0-9.+() -]{1,60}$' <<<"$text" || return 1
  blank=$(awk 'NF == 0 { print NR; exit }' "$path")
  [[ -z $blank || $lineno -lt $blank ]]
}

is_documented_mention() {
  local path=$1 lineno=$2 text=$3 from
  case "$path" in
    CONTRIBUTING.md | CLAUDE.md)
      from=$((lineno > DECLARATION_WINDOW ? lineno - DECLARATION_WINDOW : 1))
      ! sed -n "${from},$((lineno + DECLARATION_WINDOW))p" -- "$path" | grep -qiE -- "$DECLARATION_RE"
      ;;
    docs/specs/*.md) is_spec_source_header "$path" "$lineno" "$text" ;;
    *) return 1 ;;
  esac
}

validate_patterns() {
  local re rc
  for re in "$COPYLEFT_RE" "$DECLARATION_RE"; do
    rc=0
    grep -qE -- "$re" </dev/null || rc=$?
    [[ $rc -eq 1 ]] || die 2 "invalid pattern: $re"
  done
}

cmd_notice() {
  local path hit lineno text findings=0
  while IFS= read -r -d '' path; do
    while IFS= read -r hit; do
      lineno=${hit%%:*}
      text=${hit#*:}
      if is_documented_mention "$path" "$lineno" "$text"; then continue; fi
      printf '%s:%s:%s\n' "$path" "$lineno" "$text"
      findings=$((findings + 1))
    done < <(grep -nIiE -e "$COPYLEFT_RE" -- "$path" || true)
  done < <(git ls-files -z -- . "${EXCLUDED[@]}")
  if ((findings)); then
    err "$findings copyleft-notice finding(s): every tracked file must be MIT-clean (CONTRIBUTING.md, \"The one hard rule\"); copyleft licences may be named only in CONTRIBUTING.md and CLAUDE.md, never declared"
    exit 1
  fi
  note "notice: no copyleft licence text in tracked files"
}

cmd_spec_route() {
  local base=$OPT_BASE
  if [[ -z $base ]]; then
    case "${GITHUB_EVENT_NAME:-}" in
      '' | pull_request) ;;
      *) note "spec-route: nothing to check on a $GITHUB_EVENT_NAME event"; return 0 ;;
    esac
    [[ -n "${GITHUB_BASE_REF:-}" ]] || die 2 "spec-route: --base REF is required outside a pull_request"
    base="origin/$GITHUB_BASE_REF"
  fi
  git rev-parse --verify --quiet "$base^{commit}" >/dev/null || die 2 "spec-route: cannot resolve base '$base'"
  local -a changed outside spec
  local path
  outside=()
  spec=()
  mapfile -d '' -t changed < <(git diff --name-only -z --no-renames "$base...HEAD")
  for path in "${changed[@]}"; do
    case "$path" in
      docs/specs/*) spec+=("$path") ;;
      docs/sources.md) ;;
      *) outside+=("$path") ;;
    esac
  done
  if ((${#spec[@]})) && ((${#outside[@]})); then
    err "spec-route: this pull request touches docs/specs/ and ${#outside[@]} path(s) outside docs/specs/ and docs/sources.md"
    err "spec-route: a spec-route PR writes only the spec, zero code, tests or fixtures (CONTRIBUTING.md, \"The spec route for copyleft sources\")"
    printf 'spec-route:   in docs/specs: %s\n' "${spec[@]}" >&2
    printf 'spec-route:   outside:       %s\n' "${outside[@]}" >&2
    exit 1
  fi
  note "spec-route: ok (${#changed[@]} changed path(s) against $base)"
}

main() {
  local cmd OPT_BASE=''
  [[ $# -ge 1 ]] || die 2 "missing command"
  cmd=$1
  shift
  case "$cmd" in
    -h | --help | help) usage; return 0 ;;
  esac
  git rev-parse --show-toplevel >/dev/null 2>&1 || die 2 "not inside a git repository"
  cd "$(git rev-parse --show-toplevel)"
  validate_patterns
  case "$cmd" in
    notice) [[ $# -eq 0 ]] || die 2 "notice: unknown argument '$1'"; cmd_notice ;;
    spec-route)
      while [[ $# -gt 0 ]]; do
        case "$1" in
          --base) [[ $# -ge 2 ]] || die 2 "--base needs a ref"; OPT_BASE=$2; shift 2 ;;
          --base=*) OPT_BASE=${1#--base=}; shift ;;
          -h | --help) usage; return 0 ;;
          *) die 2 "spec-route: unknown argument '$1'" ;;
        esac
      done
      cmd_spec_route
      ;;
    *) die 2 "unknown command '$cmd'" ;;
  esac
}

main "$@"
