#!/bin/sh
# Write UI Catalog into demo_apps/catalog/ from ui/components/, then build it for Flipper One.
#   ui/tools/catalog/build.sh          write the app, build demo_apps/catalog/target/ui_catalog-aarch64.fap.AppImage
#   ui/tools/catalog/build.sh test     write the app, draw every screen into demo_apps/catalog/target/screens/
#
# Needs Docker with the flipctl-cross and flipctl-bundle images. Packing the AppImage needs
# the bundle tools, which left this repository: APPIMAGE_TOOLS is a checkout that has
# tools/appimage/bundle.py and target/appimage/tools/runtime-aarch64, ../flipctl-slint by default.
set -eu
REPO=$(cd "$(dirname "$0")/../../.." && pwd)
APP=$REPO/demo_apps/catalog
FILE=ui_catalog-aarch64.fap.AppImage

# The app's sources, made from the template and the components
(cd "$REPO" && cargo run -q --release --manifest-path ui/tools/catalog/Cargo.toml)
mkdir -p "$APP/target"

# The build cache is a Docker volume: in a Mac folder every build starts from zero.
in_docker() {
    docker run --rm -v "$REPO:/src/flipctl" -v ui-catalog-flipctl-target:/cache \
        -w /src/flipctl/demo_apps/catalog -e CARGO_TARGET_DIR=/cache -e CARGO_HOME=/cache/cargo "$@"
}

if [ "${1:-}" = test ]; then
    in_docker flipctl-cross cargo test
    exit
fi

in_docker flipctl-cross cargo build --release --target aarch64-unknown-linux-gnu

# An AppImage is the AppImage runtime followed by the app's folder as a squashfs.
TOOLS=$(cd "${APPIMAGE_TOOLS:-$REPO/../flipctl-slint}" && pwd)
docker run --rm -v "$REPO:/src/flipctl" -v "$TOOLS:/src/tools:ro" -v ui-catalog-flipctl-target:/cache \
    -w /src/flipctl/demo_apps/catalog flipctl-bundle sh -ec '
    python3 /src/tools/tools/appimage/bundle.py stage "$PWD" /tmp/AppDir --version dev --repo /src/flipctl \
        --binary /cache/aarch64-unknown-linux-gnu/release/ui-catalog
    mksquashfs /tmp/AppDir /tmp/app.squashfs -comp zstd -root-owned -noappend -quiet -no-progress
    cat /src/tools/target/appimage/tools/runtime-aarch64 /tmp/app.squashfs > target/$1
    chmod 755 target/$1' pack "$FILE"
echo "built $APP/target/$FILE"
