#!/bin/sh
set -eu

is_full_sha() {
    case "$1" in
    '' | *[!0123456789abcdef]*) return 1 ;;
    esac
    case "${#1}" in
    40 | 64) return 0 ;;
    *) return 1 ;;
    esac
}

if [ "$#" -ne 2 ]; then
    printf '%s\n' 'Usage: verify.sh staging|production EXPECTED_FULL_SHA' >&2
    exit 64
fi
target=$1
expected=$2

case "$target" in
staging | production) ;;
*)
    printf 'Unknown verification target: %s\n' "$target" >&2
    exit 64
    ;;
esac
if ! is_full_sha "$expected"; then
    printf '%s\n' 'Expected a full lowercase Git SHA.' >&2
    exit 64
fi

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
hook="$script_dir/hooks/$target/served-sha"
if [ ! -x "$hook" ]; then
    printf 'Missing executable served-SHA hook: %s\n' "$hook" >&2
    exit 69
fi
# Project-owned hook queries the running service for its release SHA.
if ! served=$("$hook"); then
    printf 'Could not read the SHA served by %s.\n' "$target" >&2
    exit 69
fi
if ! is_full_sha "$served"; then
    printf 'The %s service did not report a full lowercase Git SHA.\n' "$target" >&2
    exit 69
fi

printf '%s\n' "$served"
if [ "$served" != "$expected" ]; then
    printf '%s SHA mismatch: expected %s, served %s\n' "$target" "$expected" "$served" >&2
    exit 65
fi
