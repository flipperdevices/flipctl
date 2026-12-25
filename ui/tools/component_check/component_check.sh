#!/bin/sh
# Check every component: description, design rules, links. Changes nothing.
#   ui/tools/component_check/component_check.sh
cd "$(dirname "$0")/../../.." && exec cargo run -q --release --manifest-path ui/tools/component_check/Cargo.toml
