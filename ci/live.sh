#!/bin/sh
# The live tests against real APIs (tests/live.rs), in two steps, so that
# no dependency code runs while a provider key is set (RFC 0049):
#
#   ci/live.sh build   builds the test binary, with the provider keys
#                      removed from the environment; writes its path to
#                      target/live-test
#   ci/live.sh run     runs that binary, without cargo
#
# A build script may ask cargo to run again when a variable changes
# (`rerun-if-env-changed`), so `cargo test` with the key set would hand it
# the key; the binary runs no build script.

. "$(dirname -- "$0")/common.sh"

record=target/live-test
case "${1:-}" in
    build)
        unset ANTHROPIC_API_KEY OPENAI_API_KEY GEMINI_API_KEY
        mkdir -p target
        out=$(cargo test --locked --test live --no-run --message-format=json)
        bin=$(printf '%s\n' "$out" |
            sed -n 's/.*"target":{[^}]*"name":"live"[^}]*}.*"executable":"\([^"]*\)".*/\1/p' |
            tail -n 1)
        [ -n "$bin" ] && [ -x "$bin" ] || fail "no live test binary in cargo's output"
        printf '%s\n' "$bin" >"$record"
        say "built $bin"
        ;;
    run)
        [ -f "$record" ] || fail "$record missing; run ci/live.sh build first"
        bin=$(cat "$record")
        [ -x "$bin" ] || fail "$bin missing; run ci/live.sh build first"
        "$bin" --ignored
        ;;
    *) fail "usage: ci/live.sh build | run" ;;
esac
