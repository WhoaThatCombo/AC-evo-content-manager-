#!/bin/sh
# Whole-tree word check (CI, and tools/sync_converter.sh on an incoming copy).
#   sh .githooks/check-tree.sh            the tracked files of this repository
#   sh .githooks/check-tree.sh <dir>      every file under <dir>
here="$(cd "$(dirname "$0")" && pwd)"
pat=$(sh "$here/forbidden.sh")
allow=$(grep -v '^#' "$here/allow.txt" | grep -v '^$')
if [ -n "$1" ]; then
    hits=$(grep -r -I -n -i -E "$pat" "$1" 2>/dev/null)
    names=$(cd "$1" && find . | grep -i -E "$pat")
else
    cd "$here/.."
    hits=$(git grep -I -n -i -E "$pat" -- . $(for f in $allow; do printf ':(exclude)%s ' "$f"; done) 2>/dev/null)
    names=$(git ls-files | grep -i -E "$pat")
fi
if [ -n "$hits$names" ]; then
    echo "forbidden words found:" >&2
    [ -n "$hits" ] && echo "$hits" >&2
    [ -n "$names" ] && echo "file names: $names" >&2
    exit 1
fi
echo "word check: clean"

# The app's pages: one name declared twice in a script takes its page down, and
# nothing else here would say so.
if [ -z "$1" ] && command -v node >/dev/null 2>&1; then
    bad=0
    for f in acecm/web/js/*.js; do node --check "$f" || bad=1; done
    [ "$bad" = 0 ] || { echo "a script does not even parse" >&2; exit 1; }
    echo "scripts: all parse"
    node tools/check_locales.mjs
fi
exit 0
