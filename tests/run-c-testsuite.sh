#!/bin/bash

WORKDIR="$(realpath "$(dirname "$0")")/../"
INLINECC_BIN="$WORKDIR/target/release/inlinecc"

# The harness runs the release binary; keep it in sync with the sources.
cargo build --release --manifest-path "$WORKDIR/Cargo.toml" >/dev/null || exit 1

if [ "$#" -gt 1 ]; then
    echo "usage: run-test.sh [specified-case.c]"
    exit -1
elif [ "$#" -eq 1 ]; then
    CASES=($1)
    DETAILED=1
    SUMMARY=0
else
    CASES=("$WORKDIR/tests/c-testsuite"/*.c)
    DETAILED=0
    SUMMARY=1
fi

NUM_OK=0
NUM_ERROR=0
NUM_UNMATCHED=0

run_one() {
    CASE_NAME="$(basename $1)"
    CASE_SRC="$1"
    CASE_EXPECTED="$1.expected"
    TEMPDIR="/tmp/inlinecc-test/$CASE_NAME"

    if [ -d "$TEMPDIR" ]; then
        rm -rf "$TEMPDIR"
    fi
    mkdir -p "$TEMPDIR"

    if [ "$DETAILED" -eq 1 ]; then
        echo "running case: $CASE_SRC"
        echo "  stdout: $TEMPDIR/stdout"
        echo "  stderr: $TEMPDIR/stderr"
    fi

    if ! "$INLINECC_BIN" "$CASE_SRC" 1>"$TEMPDIR/stdout" 2>"$TEMPDIR/stderr"; then
        let NUM_ERROR+=1
        if [ "$DETAILED" -eq 1 ]; then
            echo "actual stdout:"
            echo "========================================"
            echo "$(cat "$TEMPDIR/stdout")"
            echo
            echo "actual stderr:"
            echo "========================================"
            echo "$(cat "$TEMPDIR/stderr")"
            echo
        fi
        echo "[ERROR] $CASE_SRC"
        return 1
    fi

    if [ -f "$CASE_EXPECTED" ] && [ "$(cat "$TEMPDIR/stdout")" != "$(cat "$CASE_EXPECTED")" ]; then
        let NUM_UNMATCHED+=1
        if [ "$DETAILED" -eq 1 ]; then
            echo "expected stdout:"
            echo "========================================"
            echo "$(cat "$CASE_EXPECTED")"
            echo
            echo "actual stdout:"
            echo "========================================"
            echo "$(cat "$TEMPDIR/stdout")"
            echo
        fi
        echo "[UNMATCHED] $CASE_SRC"
        return 2
    fi

    let NUM_OK+=1
    echo "[OK] $CASE_SRC"
    return 0
}

for CASE in ${CASES[@]}; do
    run_one "$CASE"
done

if [ "$SUMMARY" -eq 1 ]; then
    echo "OK: $NUM_OK, ERROR: $NUM_ERROR, UNMATCHED: $NUM_UNMATCHED"
fi

# The harness exit code is the failure count, so CI can gate on it.
exit $((NUM_ERROR + NUM_UNMATCHED))
