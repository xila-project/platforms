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


def task_name(dependency):
    """The task of a dependency, without its leading `NAME=value` words."""
    return next(word for word in dependency.split() if '=' not in word)


def closure(name, tasks):
    seen = set()
    pending = [name]
    while pending:
        current = task_name(pending.pop())
        if current in seen:
            continue
        seen.add(current)
        pending += tasks[current].get('depends', [])
    return seen


class ReleaseToolchainPolicy(unittest.TestCase):
    def test_release_tasks_request_one_rust_toolchain(self):
        tasks, templates = read_definitions()
        release = [name for name in tasks if name.startswith('release:')]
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

    def test_riscv_generic_boards_request_both_targets(self):
        tasks, templates = read_definitions()
        requests = []
        for board in ('esp32-c3-generic', 'esp32-c6-generic'):
            with self.subTest(board=board):
                members = closure(f'release:{board}', tasks)
                for member in (f'build:{board}', 'image:headless-seed'):
                    self.assertIn(member, members)
                    requests.append(tools_of(tasks[member], templates)['rust'])
        for request in requests:
            self.assertEqual(request, requests[0])
        self.assertEqual(
            set(requests[0]['targets']),
            {'riscv32imc-unknown-none-elf', 'riscv32imac-unknown-none-elf'},
        )


if __name__ == '__main__':
    unittest.main()
