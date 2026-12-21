"""Check that each release task requests one Rust toolchain.

A release task runs its dependencies in one mise invocation. When two of them
request the same Rust version with different options, mise stops with
"conflicting options". The pull request checks do not run the dependencies
together, so this test checks them.
"""
from pathlib import Path
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]


def load(name):
    return tomllib.loads((ROOT / name).read_text())


def read_definitions():
    tasks = {}
    templates = {}
    for name in ('mise.toml', 'mise.ci.toml'):
        document = load(name)
        tasks |= document.get('tasks', {})
        templates |= document.get('task_templates', {})
    return tasks, templates


def tools_of(task, templates):
    tools = {}
    if 'extends' in task:
        tools |= templates[task['extends']].get('tools', {})
    return tools | task.get('tools', {})


def closure(name, tasks):
    seen = set()
    pending = [name]
    while pending:
        current = pending.pop().split()[0]
        if current in seen:
            continue
        seen.add(current)
        pending += tasks[current].get('depends', [])
    return seen


class ReleaseToolchainPolicy(unittest.TestCase):
    def test_release_tasks_request_one_rust_toolchain(self):
        tasks, templates = read_definitions()
        release = [name for name in tasks if name.startswith('release:')]
        self.assertIn('release:esp32-c3-generic', release)
        for name in release:
            requests = {
                repr(tools_of(tasks[member], templates)['rust'])
                for member in closure(name, tasks)
                if 'rust' in tools_of(tasks[member], templates)
            }
            self.assertLessEqual(
                len(requests), 1,
                f'{name} and its dependencies request different Rust toolchains: {sorted(requests)}',
            )


if __name__ == '__main__':
    unittest.main()
