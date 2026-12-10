#!/bin/sh
set -eu

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
fixture=$(mktemp -d "${TMPDIR:-/tmp}/tagwake-smoke.XXXXXX")
trap 'rm -r -- "$fixture"' EXIT
trap 'exit 1' HUP INT TERM

cp "$script_dir/deploy.sh" "$script_dir/verify.sh" "$fixture/"
mkdir "$fixture/source"
printf '%s\n' 'tagwake-smoke' >"$fixture/source/payload"
archive="$fixture/release's archive.tar"
tar -cf "$archive" -C "$fixture/source" payload
staging_sha=0123456789abcdef0123456789abcdef01234567
production_sha=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
old_sha=ffffffffffffffffffffffffffffffffffffffff

expect_status() {
    expected_status=$1
    shift
    actual_status=0
    "$@" >"$fixture/stdout" 2>"$fixture/stderr" || actual_status=$?
    if [ "$actual_status" -ne "$expected_status" ]; then
        printf 'Expected status %s, got %s from %s\n' "$expected_status" "$actual_status" "$*" >&2
        cat "$fixture/stdout" "$fixture/stderr" >&2
        exit 1
    fi
}

for target in staging production; do
    hook_dir="$fixture/hooks/$target"
    mkdir -p "$hook_dir"
    cat >"$hook_dir/deploy" <<'HOOK'
#!/bin/sh
set -eu
[ "$#" -eq 2 ]
payload=$(tar -xOf "$1" payload) || exit 66
if [ "$payload" != tagwake-smoke ]; then
    printf '%s\n' 'Unexpected archive contents.' >&2
    exit 66
fi
# This file simulates a service exposing the SHA of the fixture it activated.
printf '%s\n' "$2" > "$(dirname -- "$0")/active-sha"
HOOK
    cat >"$hook_dir/served-sha" <<'HOOK'
#!/bin/sh
set -eu
[ "$#" -eq 0 ]
cat "$(dirname -- "$0")/active-sha"
HOOK
    chmod +x "$hook_dir/deploy" "$hook_dir/served-sha"
done

for target in staging production; do
    case "$target" in
    staging) expected_sha=$staging_sha ;;
    production) expected_sha=$production_sha ;;
    esac

    # These are the argument lists after Tagwake appends the archive and SHA.
    expect_status 0 sh "$fixture/deploy.sh" "$target" "$archive" "$expected_sha"
    expect_status 0 sh "$fixture/verify.sh" "$target" "$expected_sha"
    printf '%s\n' "$expected_sha" | cmp - "$fixture/stdout"
    test ! -s "$fixture/stderr"

    expect_status 66 sh "$fixture/deploy.sh" "$target" "$fixture/missing.tar" "$expected_sha"
    grep -F 'Cannot read deployment archive' "$fixture/stderr" >/dev/null

    active="$fixture/hooks/$target/active-sha"
    printf '%s\n' "$old_sha" >"$active"
    expect_status 65 sh "$fixture/verify.sh" "$target" "$expected_sha"
    printf '%s\n' "$old_sha" | cmp - "$fixture/stdout"
    grep -F "$target SHA mismatch: expected $expected_sha, served $old_sha" "$fixture/stderr" >/dev/null

    rm -- "$active"
    expect_status 69 sh "$fixture/verify.sh" "$target" "$expected_sha"
    test ! -s "$fixture/stdout"
    grep -F "Could not read the SHA served by $target" "$fixture/stderr" >/dev/null

    printf 'PASS %s (deploy, match, mismatch, unavailable SHA)\n' "$target"
done
