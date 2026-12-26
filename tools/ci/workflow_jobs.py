"""The jobs of a CI run: `ci.yml` and the board workflow that it calls."""
from pathlib import Path

import yaml

WORKFLOWS = Path(__file__).resolve().parents[2] / ".github/workflows"


def ci_jobs():
    jobs = {}
    for name in ("ci.yml", "boards.yml"):
        jobs |= yaml.safe_load((WORKFLOWS / name).read_text())["jobs"]
    return jobs


def board_jobs():
    """The variables of each Espressif job, with its mise tasks as a list."""
    return {
        name: job["env"] | {"TASKS": job["env"]["TASKS"].splitlines()}
        for name, job in ci_jobs().items() if "TASKS" in job.get("env", {})
    }
