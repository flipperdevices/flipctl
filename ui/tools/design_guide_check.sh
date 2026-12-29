#!/bin/sh
# Run after changing a component: check it, render the docs, build UI Catalog. Stops at the first failure.
#   ui/tools/design_guide_check.sh                          check, render, build the catalog
#   ui/tools/design_guide_check.sh --no-catalog             check and render only, without Docker
set -eu
TOOLS=$(cd "$(dirname "$0")" && pwd)

echo "== 1. Check"
"$TOOLS/component_check/component_check.sh"

printf "\n== 2. Render\n"
"$TOOLS/render/render.sh"

if [ "${1:-}" = --no-catalog ]; then
    printf "\n== 3. UI Catalog: skipped\n"
    exit
fi
printf "\n== 3. UI Catalog\n"
"$TOOLS/catalog/build.sh"
