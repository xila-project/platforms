"""The jobs of a CI run: `ci.yml` and the board workflow that it calls."""
from pathlib import Path

import yaml

WORKFLOWS = Path(__file__).resolve().parents[2] / ".github/workflows"


def ci_jobs():
    jobs = {}
    for name in ("ci.yml", "boards.yml"):
        jobs |= yaml.safe_load((WORKFLOWS / name).read_text())["jobs"]
    return jobs
