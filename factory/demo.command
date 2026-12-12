#!/bin/sh
# The default trial never calls a model, installs software or opens a browser.
set -eu
umask 077
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
if [ -x "$here/flowfield-factory" ]; then
    ff="$here/flowfield-factory"
elif [ -x "$here/target/release/flowfield-factory" ]; then
    ff="$here/target/release/flowfield-factory"
elif command -v flowfield-factory >/dev/null; then
    ff=$(command -v flowfield-factory)
else
    printf '%s\n' 'Build the factory first with cargo build --release --locked.' >&2
    exit 2
fi
export FLOWFIELD_FACTORY_HOME="${FLOWFIELD_FACTORY_HOME:-$here/.flowfield-factory}"
case "${1:-compare}" in
compare)
    "$ff" apply "$here/examples/compare.json"
    ;;
repair)
    mkdir -p "$FLOWFIELD_FACTORY_HOME"
    fixture=$(mktemp -d "$FLOWFIELD_FACTORY_HOME/fixture-XXXXXXXX")
    cp "$here/examples/total.py" "$fixture/"
    git -C "$fixture" init -q
    git -C "$fixture" add total.py
    git -C "$fixture" -c user.name=Fixture -c user.email=fixture@example.invalid -c core.hooksPath=/dev/null -c commit.gpgsign=false commit -qm 'Refund fixture'
    status=0
    "$ff" apply "$here/examples/repair.json" --repo "$fixture" --agents 1 || status=$?
    if [ "$status" -ne 3 ]; then exit "$status"; fi
    printf '%s\n' 'Review the report. Use ./demo.command answer RUN_ID review "Keep this fixture" to finish or add --reject to decline.'
    ;;
answer|stop|recover|recheck)
    status=0
    "$ff" "$@" || status=$?
    "$ff" board
    exit "$status"
    ;;
*)
    exec "$ff" "$@"
    ;;
esac
printf 'Results in '
"$ff" board
