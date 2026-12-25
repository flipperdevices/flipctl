#!/bin/sh
# Everything CI runs. Use this rather than a bare `cargo test`.
#
# The rendering tests are gated on the `screens` feature, which is not a default, so
# a bare `cargo test` compiles none of them and reports success while they are
# broken. That happened: a change to the ListItem struct left three of them
# failing to compile and the suite still went green.
set -e

echo "== token and font tests (no renderer) =="
cargo test --quiet

echo "== rendering tests (needs the compiled components) =="
cargo test --quiet -p flipper-gfx --features slint
cargo test --quiet -p flipper-ui --features screens

echo "== the terminal front end (needs the tui feature) =="
# --examples for the same reason the other probes are built: tui_probe is the only
# way the drawing gets looked at off the device, so it must not break silently.
cargo test --quiet -p flipper-ui --features tui --examples

echo "== the shell (needs the panel loop's features) =="
cargo test --quiet -p flipctl-shell --features "slint device wayland gpu remote"

echo "== app bundles and scripts (needs the bundle feature) =="
cargo test --quiet -p flipper-host --features bundle

echo "== the app framework's device selectors (needs their features) =="
cargo test --quiet -p flipctl-app --features "audio storage network input serial bluetooth"

echo "== shell scripts =="
if command -v shellcheck >/dev/null 2>&1; then
    # Two lines, not `check && echo`. set -e does not fire for a command that is
    # not the last in an AND-OR list, so the `&&` form swallowed a failing check
    # entirely: nothing printed, nothing failed, and the suite went on to say it
    # was all green. Whatever runs here has to stand on its own.
    shellcheck ci/*.sh scripts/*.sh run_me.sh
    echo "shellcheck: clean"
else
    echo "shellcheck: skipped"
fi

echo "== the panel binary (the only build that compiles main.rs) =="
# Every other pass here is a library test, and none of them compile the binary at
# all: a duplicate function in main.rs survived a rebase, a reformat and several
# green runs because nothing ever built it. panel() exists only under device+slint,
# and the deploy uses the full set, so that is what is built.
cargo build --quiet -p flipctl --features "slint device wayland gpu remote"

echo "== formatting =="
# rustfmt.toml is the argument about style; this is what keeps it true. A table that
# is deliberately wider than the limit carries #[rustfmt::skip].
cargo fmt --all --check

echo "== no raw colours or panel dimensions =="
./ci/no-raw-colours.sh

echo "== the screen showing is the router's =="
# A screen set past the router leaves it naming one screen while the window shows
# another, and nothing fails: the next key goes to the wrong screen. png.rs renders
# single frames with no shell, so it has no router to go through.
if grep -rn 'get_screen\|set_screen' crates/flipctl-shell/src | grep -v 'src/router.rs:\|src/png.rs:'; then
    echo "the screen is read or set past crate::router"
    exit 1
fi
echo "router: the only way to the screen"

echo "== the shell tells the window, never asks it =="
# State read back from the window is state with two owners, and the view models
# are the one that counts. links_h is the exception: a height the idle layout
# works out, which is a measurement rather than state.
if grep -rn 'screen\.get_' crates/flipctl-shell/src | grep -v 'get_links_h()'; then
    echo "the shell reads the window: keep that state in Rust"
    exit 1
fi
echo "window: written, not read"

echo "== the view models are given data, never read it =="
# flipper-vmodel sees the machine only through flipper-data's records, which the
# shell fills in. A dependency on sys or host would hand it the means to read for
# itself, and flipper-data stays plain records by having nothing to read with.
if cargo tree --quiet -p flipper-vmodel -e normal,dev --prefix none | grep -E '^flipper-(sys|host) '; then
    echo "flipper-vmodel depends on a crate that does I/O"
    exit 1
fi
if grep -rnE 'std::(fs|process|env|net|os)|libc::|Command::new|File::' crates/flipper-data/src; then
    echo "flipper-data reads or runs something: that belongs in flipper-sys or flipper-host"
    exit 1
fi
echo "view models: data in, nothing read"

# Both of these need a tool that is not part of the build, so they say what is
# missing rather than failing the suite on a machine that has not installed it.
# CI installs both, so there they are checks and not notices.
echo "== licensing =="
if command -v reuse >/dev/null 2>&1; then
    reuse lint --quiet
    echo "REUSE: compliant"
else
    echo "REUSE: skipped, no reuse (pipx install reuse)"
fi
if cargo about --version >/dev/null 2>&1; then
    # Regenerate into a temporary file and compare: the point is that the
    # committed attribution still matches Cargo.lock, and --fail catches a
    # dependency whose license is not in about.toml's accepted list.
    tmp=$(mktemp)
    cargo about generate --fail --manifest-path bin/flipctl/Cargo.toml \
        --features device,slint,remote,wayland,gpu \
        -c about.toml about.hbs -o "$tmp" >/dev/null 2>&1
    if cmp -s "$tmp" THIRD-PARTY-LICENSES.md; then
        echo "THIRD-PARTY-LICENSES.md: up to date"
        rm -f "$tmp"
    else
        echo "THIRD-PARTY-LICENSES.md is stale: run scripts/gen-third-party-licenses.sh" >&2
        rm -f "$tmp"
        exit 1
    fi
else
    echo "third-party licenses: skipped, no cargo-about"
fi

echo "== all green =="
