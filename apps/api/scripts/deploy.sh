#!/bin/sh
set -eu
exec "$(cd "$(dirname "$0")" && pwd)/setup.sh" --deploy "$@"
