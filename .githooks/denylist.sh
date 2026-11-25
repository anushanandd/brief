#!/bin/sh
# Matches text against the private denylist, for the hooks and the release script. Hits name the
# file, line, and entry number, never the string.
#   denylist.sh <label> diff   reads `N <path>` lines (file names), then unified diffs, and checks
#                              the names and the added lines;
#   denylist.sh <label> text   checks every line of any text, such as a message or release notes.
# Fails when a line matches or the denylist is missing; an empty denylist passes with a note.
#
# The denylist lives outside the repo (one string per line, # for comments) so the strings it
# guards never enter history.
set -eu

label="$1"
mode="$2"
denylist="${BRIEF_DENYLIST:-$HOME/.brief-private/denylist.txt}"

if [ ! -f "$denylist" ]; then
  echo "$label: no denylist at $denylist; create it (one string per line, # for comments)." >&2
  exit 1
fi
# With no entries, awk would read the input itself as the denylist and check nothing.
if ! grep -qv -e '^[[:space:]]*$' -e '^#' "$denylist"; then
  echo "$label: the denylist at $denylist has no entries, so nothing was checked against it." >&2
  exit 0
fi

hits="$(
  awk -v mode="$mode" '
    # The denylist, lowercased; blank lines and # comments are ignored.
    NR == FNR {
      sub(/\r$/, "")
      if ($0 != "" && substr($0, 1, 1) != "#") { n++; deny[n] = tolower($0) }
      next
    }
    function entry(text,   i, lower) {
      lower = tolower(text)
      for (i = 1; i <= n; i++) if (index(lower, deny[i])) return i
      return 0
    }
    mode == "text" {
      line++
      if ((k = entry($0))) print "line " line ": denylist entry #" k
      next
    }
    /^N / {
      if ((k = entry(substr($0, 3)))) print "a file name contains denylist entry #" k
      next
    }
    /^diff --git / { header = 1; next }
    header && /^\+\+\+ / {
      path = substr($0, 5); sub(/^b\//, "", path)
      shown = entry(path) ? "(a file whose name is denied)" : path
      next
    }
    /^@@ / {
      header = 0
      split($3, range, ","); line = substr(range[1], 2) + 0
      next
    }
    !header && /^\+/ {
      if ((k = entry(substr($0, 2)))) print shown ":" line ": denylist entry #" k
      line++
    }
  ' "$denylist" -
)"
if [ -n "$hits" ]; then
  echo "$hits" | sort -u | while IFS= read -r hit; do echo "$label: $hit" >&2; done
  echo "$label: these contain strings from $denylist." >&2
  exit 1
fi
