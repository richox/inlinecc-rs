#!/bin/bash
# Smoke test for tests/c-monolithic/bzip2.c: JIT-compile it and round-trip
# data through compress/decompress. Exits non-zero on any failure.
#
# usage: run-bzip2.sh [include-dir]
#
# The engine always searches the project's include/ first; the system
# headers fill in the POSIX bits it does not ship (fcntl.h, unistd.h,
# sys/*). Without an argument the script uses the platform's system
# headers (the macOS SDK via xcrun, /usr/include on Linux).

WORKDIR="$(realpath "$(dirname "$0")/../")"
INLINECC_BIN="$WORKDIR/target/release/inlinecc"
BZ_SRC="$WORKDIR/tests/c-monolithic/bzip2.c"

# The harness runs the release binary; keep it in sync with the sources.
cargo build --release --manifest-path "$WORKDIR/Cargo.toml" >/dev/null || exit 1

if [ "$#" -ge 1 ]; then
    INCLUDES=(-I "$1")
elif [ "$(uname)" = "Darwin" ]; then
    INCLUDES=(-I "$(xcrun --show-sdk-path)/usr/include")
else
    INCLUDES=(-I /usr/include)
    for d in /usr/include/"$(uname -m)"-linux-gnu; do
        [ -d "$d" ] && INCLUDES+=(-I "$d")
    done
fi

TEMPDIR="$(mktemp -d /tmp/inlinecc-bzip2.XXXXXX)"
trap 'rm -rf "$TEMPDIR"' EXIT
NUM_OK=0
NUM_ERROR=0

fail() {
    echo "[ERROR] $1"
    let NUM_ERROR+=1
}

ok() {
    echo "[OK] $1"
    let NUM_OK+=1
}

# --help exercises the whole compile path and the argument plumbing.
if "$INLINECC_BIN" "${INCLUDES[@]}" "$BZ_SRC" --help >"$TEMPDIR/help" 2>&1; then
    if grep -q "bzip2" "$TEMPDIR/help"; then
        ok "bzip2 --help"
    else
        cat "$TEMPDIR/help"
        fail "bzip2 --help printed no banner"
    fi
else
    cat "$TEMPDIR/help"
    fail "bzip2 --help"
fi

# Round-trip a small text file and a larger binary blob through the
# stdin/stdout paths (compress, then decompress, then compare).
for INPUT in "$WORKDIR/README.md" "$TEMPDIR/random.bin"; do
    if [ "$INPUT" = "$TEMPDIR/random.bin" ]; then
        head -c 1048576 /dev/urandom >"$INPUT"
    fi
    NAME="roundtrip $(basename "$INPUT")"

    if ! "$INLINECC_BIN" "${INCLUDES[@]}" "$BZ_SRC" \
            <"$INPUT" >"$TEMPDIR/out.bz2" 2>"$TEMPDIR/compress.err"; then
        cat "$TEMPDIR/compress.err"
        fail "$NAME (compress)"
        continue
    fi
    if ! "$INLINECC_BIN" "${INCLUDES[@]}" "$BZ_SRC" -d \
            <"$TEMPDIR/out.bz2" >"$TEMPDIR/back.bin" 2>"$TEMPDIR/decompress.err"; then
        cat "$TEMPDIR/decompress.err"
        fail "$NAME (decompress)"
        continue
    fi
    if cmp -s "$INPUT" "$TEMPDIR/back.bin"; then
        ok "$NAME"
    else
        fail "$NAME (output differs)"
    fi
done

echo "OK: $NUM_OK, ERROR: $NUM_ERROR"
exit "$NUM_ERROR"
