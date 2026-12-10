#!/bin/sh
set -eu

if [ "$#" -ne 3 ]; then
    printf '%s\n' 'Usage: deploy.sh staging|production ARCHIVE_PATH FULL_SHA' >&2
    exit 64
fi
target=$1
archive=$2
sha=$3

case "$target" in
staging | production) ;;
*)
    printf 'Unknown deployment target: %s\n' "$target" >&2
    exit 64
    ;;
esac
case "$sha" in
'' | *[!0123456789abcdef]*)
    printf '%s\n' 'Expected a full lowercase Git SHA.' >&2
    exit 64
    ;;
esac
case "${#sha}" in
40 | 64) ;;
*)
    printf '%s\n' 'Expected a full lowercase Git SHA.' >&2
    exit 64
    ;;
esac
if [ ! -f "$archive" ] || [ ! -r "$archive" ]; then
    printf 'Cannot read deployment archive: %s\n' "$archive" >&2
    exit 66
fi

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
hook="$script_dir/hooks/$target/deploy"
if [ ! -x "$hook" ]; then
    printf 'Missing executable deployment hook: %s\n' "$hook" >&2
    exit 69
fi

# Project-owned hook installs and activates the release, then returns its status.
exec "$hook" "$archive" "$sha"
