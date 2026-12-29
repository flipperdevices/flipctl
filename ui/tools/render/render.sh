#!/bin/sh
# Render every picture in docs/ui/ and write docs/ui/ui_index.md.
#   ui/tools/render/render.sh           once
#   ui/tools/render/render.sh --watch   again after every save
cd "$(dirname "$0")/../../.." && exec cargo run -q --release --manifest-path ui/tools/render/Cargo.toml -- "$@"
