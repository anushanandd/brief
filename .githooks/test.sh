#!/bin/sh
# Checks that the hooks fail when their inputs are missing, in a throwaway repo with a synthetic
# denylist: pre-commit without gitleaks or without the denylist, and commit-msg without the
# denylist; an empty denylist passes, and a hit names its entry, never the string. Pre-push runs it.
set -eu

hooks="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# A hook running this sets these for its own repo; the throwaway repo needs its own.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
failed=0

repo="$work/repo"
git init -q "$repo"
echo 'synthetic' >"$repo/file.txt"
git -C "$repo" add file.txt
printf '# synthetic\nexample-denied-word\n' >"$work/denylist"
: >"$work/empty"

# PATH without any directory that holds gitleaks.
bare=""
old_ifs="$IFS"
IFS=:
for dir in $PATH; do
  [ -x "$dir/gitleaks" ] || bare="${bare:+$bare:}$dir"
done
IFS="$old_ifs"

# expect <status> <text the output must hold, or -> <description> <command...>
expect() {
  want="$1" needle="$2" what="$3"
  shift 3
  status=0
  (cd "$repo" && "$@") >"$work/out" 2>&1 || status=$?
  if [ "$status" != "$want" ]; then
    echo "test.sh: $what exited $status, not $want:" >&2
    sed 's/^/  /' "$work/out" >&2
    failed=1
  elif [ "$needle" != - ] && ! grep -qF -- "$needle" "$work/out"; then
    echo "test.sh: $what didn't say \"$needle\":" >&2
    sed 's/^/  /' "$work/out" >&2
    failed=1
  fi
}

expect 1 'install gitleaks' 'pre-commit without gitleaks' \
  env PATH="$bare" BRIEF_DENYLIST="$work/denylist" sh "$hooks/pre-commit"
expect 1 "$work/missing" 'pre-commit without the denylist' \
  env BRIEF_DENYLIST="$work/missing" sh "$hooks/pre-commit"

echo 'a plain subject' >"$work/message"
expect 1 "$work/missing" 'commit-msg without the denylist' \
  env BRIEF_DENYLIST="$work/missing" sh "$hooks/commit-msg" "$work/message"
expect 0 'no entries' 'commit-msg with an empty denylist' \
  env BRIEF_DENYLIST="$work/empty" sh "$hooks/commit-msg" "$work/message"
expect 0 - 'commit-msg with a clean message' \
  env BRIEF_DENYLIST="$work/denylist" sh "$hooks/commit-msg" "$work/message"
echo 'a subject naming Example-Denied-Word' >"$work/message"
expect 1 'denylist entry #1' 'commit-msg with a denied string' \
  env BRIEF_DENYLIST="$work/denylist" sh "$hooks/commit-msg" "$work/message"
if grep -qi 'example-denied-word' "$work/out"; then
  echo 'test.sh: commit-msg printed the denied string.' >&2
  failed=1
fi

[ "$failed" = 0 ] && echo 'test.sh: the hooks fail without gitleaks or the denylist.' >&2
exit "$failed"
