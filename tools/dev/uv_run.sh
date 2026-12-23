#!/bin/sh
# Run a command with uv and Python 3.11 or later (platforms#688). Some scripts
# use `tomllib` or `hashlib.file_digest`, which older versions do not have.
# This file is the only place that sets the Python version of these scripts.
#
# usage: uv_run.sh [uv run options] python <arguments>
exec uv run --no-project --python '>=3.11' "$@"
