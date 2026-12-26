#!/usr/bin/env bash
# Runs the mise tasks of a continuous integration job: one task with its
# arguments on each line of TASKS. A failure does not stop the next task, so one
# run shows all the faults. The script fails when one task fails.
set -uo pipefail

failed=0
while read -r -a task; do
    (( ${#task[@]} )) || continue
    echo "::group::mise run ${task[*]}"
    mise run "${task[@]}" < /dev/null || {
        echo "::error::mise run ${task[*]} failed"
        failed=1
    }
    echo "::endgroup::"
done <<< "${TASKS:?set TASKS to the tasks of the job}"
exit "$failed"
