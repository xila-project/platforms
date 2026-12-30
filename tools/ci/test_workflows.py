"""Policy checks for platform builds, release gates and seed ownership."""
from hashlib import sha256
from pathlib import Path
import re
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import textwrap
import tomllib
import unittest
import yaml

from inventory import bootloader_component
from locked_revision import locked_revision
from validate_espressif_images import validate_image
from workflow_jobs import board_jobs, ci_jobs

ROOT = Path(__file__).resolve().parents[2]


def read(name):
    return (ROOT / name).read_text()


def compiled_table_offset(image):
    """The partition table offset in an ESP-IDF bootloader image.

    The bootloader passes this offset and the table length, 0xC00, to
    `bootloader_mmap`. Xtensa keeps the two values side by side in a literal
    pool. RISC-V builds them with `lui a1, 1`, `addi a1, a1, -0x400` and
    `lui a0, OFFSET`. A new compiler can change this code: then no offset is
    found, and this function must learn the new form.
    """
    data = image.read_bytes()
    if data[12] in (0, 2, 9):  # The Xtensa chips: ESP32, ESP32-S2 and ESP32-S3.
        return {struct.unpack_from('<I', data, match.end())[0]
                for match in re.finditer(re.escape(struct.pack('<I', 0xC00)), data)}
    instructions = re.findall(
        rb'\x85\x65(?:..){0,2}\x93\x85\x05\xc0(?:..){0,2}([\x01-\x7d]\x65)', data, re.DOTALL)
    return {((int.from_bytes(instruction, 'little') >> 2) & 0x1F) << 12
            for instruction in instructions}


# The required checks of the branch rule "Protect main" (decision 0112). A pull
# request runs the first list. The merge queue runs both lists.
PULL_REQUEST_CHECKS = [
    'Quality / Rust / quality',
    'Build & Test / Native platform',
    'Build & Test / Browser platform',
    'Build / Arduino Nano 33 BLE',
    'Build / ESP32-C3 development board firmware',
    'Build / WT32-SC01 firmware',
    'Build / WT32-SC01 Plus firmware',
]
QUEUE_CHECKS = [
    'Test / Cross-repository integration',
    'Build / Browser demonstrations',
    'Test / Runtime image',
    'Test / STM32F746G-DISCO in Renode',
    'Build / ESP32-C6 development board firmware',
    'Build / ESP32-S3 development board firmware',
    'Build / ESP32 development board firmware',
    'Build / ESP32-2432S028R firmware',
    'Build / ESP32-P4-Function-EV-Board firmware',
    'Build / WT32-SC01 variants',
    'Build / WT32-SC01 literal loads',
    'Build / WT32-SC01 Plus literal loads',
    'Build / WT32-SC01 Plus release literal loads',
    'Build / WT32-SC01 Plus service variants',
    'Build / WT32-SC01 Plus peripheral variants',
    'Build / WT32-SC01 Plus provisioning and C program variants',
    'Test / ESP32-S3 emulator',
    'Test / ESP32-C3 emulator',
    'Test / ESP32-C6 emulator',
    'Build / Raspberry Pi Pico 2 W firmware',
]
# The only condition that a required job can have. GitHub counts a skipped job as
# passed. This condition is false only for a pull request, where the merge queue
# still has to run the job.
QUEUE_CONDITION = "github.event_name != 'pull_request'"
# The jobs that the queue does not need, in the workflows with a required job.
OTHER_JOBS = {
    'boards.yml': {'board-release'},
    'demo.yml': {'deploy'},
    'runtime.yml': {'primary', 'boards', 'locked-applications', 'deep', 'runtime'},
}


class PlatformWorkflowPolicy(unittest.TestCase):
    def test_scripts_that_need_python_3_11_run_through_one_launcher(self):
        # `tomllib` and `hashlib.file_digest` need Python 3.11, and a computer
        # can have an older `python3` (platforms#688).
        scripts = [
            path.relative_to(ROOT).as_posix()
            for directory in ('tools/ci', 'tools/dev')
            for path in (ROOT / directory).glob('*.py')
            if not path.name.startswith('test_')
            and re.search(r'^import tomllib$|hashlib\.file_digest\(', path.read_text(), re.MULTILINE)
        ]
        self.assertIn('tools/ci/locked_revision.py', scripts)
        option = r'(?: --with [\w-]+==\{\{ [\w.]+ \}\})?'
        launched = re.compile(
            r'tools/dev/uv_run\.sh"?' + option + r' python (?:-I )?"?(?:\$platforms/)?$')
        installer = read('tools/dev/install_xila_package.sh')
        sources = {'tools/dev/install_xila_package.sh': installer} | {
            path: read(path) for path in (
                'tools/dev/build_seed_image.sh',
                'tools/dev/check_wt32_sc01_plus_layout.sh',
                'tools/dev/stm32_renode_test.sh',
            )
        }
        for name in ('mise.toml', 'mise.ci.toml'):
            for task, configuration in tomllib.loads(read(name))['tasks'].items():
                run = configuration.get('run', '')
                sources[task] = run if isinstance(run, str) else '\n'.join(run)
                if re.search(r'uv_run\.sh|install_xila_package|bundle_applications', sources[task]) \
                        or task == 'setup:xila-package':
                    self.assertIn('uv', configuration.get('tools', {}), task)
        for source, text in sources.items():
            for script in scripts:
                for match in re.finditer(re.escape(script), text):
                    before = text[:match.start()].rsplit('\n', 1)[-1]
                    if not before.lstrip().startswith('#'):
                        self.assertRegex(before, launched, f'{source}: {script}')

    def test_nanoflash_tasks_pass_an_unquoted_port_and_preserve_storage(self):
        tasks = tomllib.loads(read('mise.toml'))['tasks']
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            executable = directory / 'nanoflash'
            arguments = directory / 'arguments'
            executable.write_text('#!/bin/sh\nprintf \'%s\\n\' "$@" > "$NANOFLASH_ARGUMENTS"\n')
            executable.chmod(0o755)
            # A task that passes build arguments starts its build itself.
            build = directory / 'mise'
            built = directory / 'built'
            build.write_text('#!/bin/sh\nprintf \'%s\\n\' "$@" > "$BUILD_ARGUMENTS"\n')
            build.chmod(0o755)
            # The layout check reads the board with espflash: record its
            # arguments instead, and run every other script.
            check = directory / 'check'
            python = directory / 'python3'
            python.write_text(
                '#!/bin/sh\n'
                'if [ "$1" = tools/dev/espressif_layout_check.py ]; then\n'
                '  printf \'%s\\n\' "$@" > "$LAYOUT_CHECK_ARGUMENTS"; exit 0\n'
                'fi\n'
                f'exec {sys.executable} "$@"\n'
            )
            python.chmod(0o755)
            environment = os.environ | {
                'PATH': f'{directory}:{os.environ["PATH"]}',
                'FLASH_PORT': '/dev/test-port',
                'NANOFLASH_ARGUMENTS': str(arguments),
                'LAYOUT_CHECK_ARGUMENTS': str(check),
                'BUILD_ARGUMENTS': str(built),
                'usage_build_arguments': '--features panel-st7789',
            }
            # Only the nanoflash tasks: the STM32F746G-DISCO task uses probe-rs.
            for name in sorted(name for name, task in tasks.items()
                               if name.startswith('flash:') and 'nanoflash ' in task['run']):
                arguments.unlink(missing_ok=True)
                check.unlink(missing_ok=True)
                built.unlink(missing_ok=True)
                subprocess.run(['sh', '-eu', '-c', tasks[name]['run']], check=True,
                               cwd=ROOT, env=environment)
                values = arguments.read_text().splitlines()
                # PICOBOOT is a USB protocol: it has no serial port.
                if name.startswith('flash:raspberry-pi-'):
                    self.assertNotIn('--port', values, name)
                    continue
                self.assertEqual(values[-2:], ['--port', '/dev/test-port'], name)
                if 'arg "[build_arguments]"' in tasks[name].get('usage', ''):
                    board = name.removeprefix('flash:').removesuffix('-erase-storage')
                    self.assertEqual(
                        built.read_text().splitlines(),
                        ['run', f'build:{board}', '--', '--features', 'panel-st7789'], name)
                # A WT32-SC01 Plus task that keeps the storage checks the
                # partition table on the board first (decision 0073).
                if name.startswith('flash:wt32-sc01-plus') and 'erase-storage' not in name:
                    values = check.read_text().splitlines()
                    self.assertIn('/dev/test-port', values, name)
                    self.assertIn('examples/boards/wt32-sc01-plus/layout.toml', values, name)

        for board in ('wt32-sc01', 'wt32-sc01-plus', 'raspberry-pi-pico-2-w', 'esp32-2432s028r'):
            normal = tomllib.loads(read(f'examples/boards/{board}/manifest.toml'))
            erased = tomllib.loads(read(f'examples/boards/{board}/manifest-erase-storage.toml'))
            self.assertNotIn('storage', [image['partition'] for image in normal['board'][0]['image']])
            replaced = erased['board'][0]['image'] + erased['board'][0].get('erase', [])
            self.assertIn('storage', [region['partition'] for region in replaced])

    def test_committed_espressif_images_have_valid_checksums_and_digests(self):
        images = sorted((ROOT / 'examples/boards').glob('**/*.bin'))
        self.assertTrue(images)
        for image in images:
            validate_image(image)

    def test_espressif_manifests_pin_bootloaders_and_use_local_firmware(self):
        for manifest in sorted((ROOT / 'examples/boards').glob('*/manifest*.toml')):
            for board in tomllib.loads(manifest.read_text())['board']:
                if board['protocol'] != 'espressif':
                    continue
                with self.subTest(manifest=manifest):
                    images = {image['partition']: image for image in board['image']}
                    bootloader = images['bootloader']
                    data = (manifest.parent / bootloader['path']).read_bytes()
                    self.assertEqual(bootloader['sha256'], sha256(data).hexdigest())
                    # The application image is the one that is not the bootloader or the
                    # storage seed: `firmware` on most boards, `firmware-a` with two slots.
                    firmware = next(name for name in images if name not in ('bootloader', 'storage'))
                    self.assertNotIn('sha256', images[firmware])

    def test_bootloaders_match_their_layout_and_the_pinned_release(self):
        configurations = sorted((ROOT / 'examples/boards').glob('*/bootloader/sdkconfig.defaults'))
        self.assertEqual([path.parent.parent.name for path in configurations],
                         ['esp32-c3-generic', 'esp32-c6-generic', 'esp32-generic',
                          'esp32-s3-generic', 'wt32-sc01-plus'])
        version = tomllib.loads(read('mise.toml'))['vars']['esp_idf_version']
        for configuration in configurations:
            board = configuration.parent.parent
            layout = tomllib.loads((board / 'layout.toml').read_text())
            partitions = {entry['role']: entry for entry in layout['partition']
                          if entry['role'] in ('bootloader', 'partition-table')}
            table = partitions['partition-table']['offset']
            with self.subTest(board=board.name):
                # The room of a Secure Boot v2 bootloader (decisions 0073, 0110
                # and 0116). The ROM of the ESP32 loads it from 0x1000 and accepts
                # at most 48 KiB and the signature sector.
                expected = ((0x1000, '52 KiB', 0xE000) if board.name == 'esp32-generic'
                            else (0, '64 KiB', 0x10000))
                self.assertEqual((partitions['bootloader']['offset'],
                                  partitions['bootloader']['size'], table), expected)
                self.assertIn(f'CONFIG_PARTITION_TABLE_OFFSET={table:#x}\n',
                              configuration.read_text())
                # The committed file, because the job that builds it again is
                # advisory.
                image = board / 'bootloader.bin'
                self.assertEqual(bootloader_component(image)['version'], version)
                self.assertEqual(compiled_table_offset(image), {table})

    def test_littlefs_configuration_is_owned_by_core(self):
        self.assertFalse((ROOT / 'config/littlefs/little_fs_config.h').exists())
        self.assertNotIn('LITTLEFS_CONFIG', read('.cargo/config.toml'))
        binding = tomllib.loads(read('Cargo.toml'))['patch']['crates-io']['littlefs2-sys']
        self.assertEqual(binding['git'], 'https://github.com/xila-project/core')
        # Xila sources track main by branch; Cargo.lock holds the exact commit.
        self.assertEqual(binding.get('branch'), 'main')
        self.assertNotIn('rev', binding)

    def test_the_firmware_uses_the_pinned_smoltcp(self):
        # Without the entry in Cargo.toml, the build passes with the release of
        # smoltcp that has the delay of platforms#748.
        entry = tomllib.loads(read('Cargo.toml'))['patch']['crates-io']['smoltcp']
        sources = [package['source'] for package in tomllib.loads(read('Cargo.lock'))['package']
                   if package['name'] == 'smoltcp']
        self.assertEqual(sources, [f"git+{entry['git']}?rev={entry['rev']}#{entry['rev']}"])

    def test_each_package_declares_the_licence_of_the_repository(self):
        # The component inventory of a board image reads this field.
        workspace = tomllib.loads(read('Cargo.toml'))['workspace']
        self.assertEqual(workspace['package']['license'], 'Apache-2.0')
        tracked = subprocess.check_output(
            ['git', 'ls-files', '*/Cargo.toml'], cwd=ROOT, text=True).split()
        self.assertTrue(tracked)
        for path in tracked:
            manifest = tomllib.loads(read(path))
            package = manifest.get('package')
            if package:
                # A separate workspace cannot inherit the field.
                expected = 'Apache-2.0' if 'workspace' in manifest else {'workspace': True}
                self.assertEqual(package.get('license'), expected, path)

    def test_xila_git_sources_track_main(self):
        # Cargo.lock holds the exact commit; every Xila repository must use the same
        # `branch = "main"` reference so Cargo unifies Core, Applications and
        # package_manager instead of resolving duplicate copies.
        manifests = [tomllib.loads(read('Cargo.toml')), tomllib.loads(read('tools/artifacts/Cargo.toml'))]
        sections = []
        for cargo in manifests:
            sections.append(cargo.get('workspace', {}).get('dependencies', {}))
            sections.append(cargo.get('dependencies', {}))
            sections.extend(cargo.get('patch', {}).values())
        for dependencies in sections:
            for key, item in dependencies.items():
                if isinstance(item, dict) and item.get('git', '').startswith('https://github.com/xila-project/'):
                    self.assertEqual(item.get('branch'), 'main', key)
                    self.assertFalse({'rev', 'tag'} & item.keys(), key)
        locked = {}
        for package in tomllib.loads(read('Cargo.lock'))['package']:
            match = re.match(r'git\+https://github\.com/xila-project/([a-z_]+)\?(.*)#([0-9a-f]{40})$',
                             package.get('source', ''))
            if match:
                self.assertEqual(match.group(2), 'branch=main', package['name'])
                locked.setdefault(match.group(1), set()).add(match.group(3))
        for repository, revisions in locked.items():
            self.assertEqual(len(revisions), 1, repository)
        for repository in ('core', 'applications', 'package_manager'):
            self.assertEqual(locked_revision(repository), next(iter(locked[repository])))

    def test_runtime_pr_has_no_publish_permissions_and_runs_smoke(self):
        workflow = read('.github/workflows/runtime.yml')
        pr = workflow.split('  image:', 1)[1].split('  runtime:', 1)[0]
        self.assertNotIn('packages: write', pr)
        self.assertNotIn('docker/login-action', pr)
        for check in ('Check image user and entrypoint', 'Build runtime smoke-test guest',
                      'Test read-only root, host mounts, state persistence, and exit status',
                      'Exercise Xila CLI shell over stdin'):
            self.assertIn(check, pr)
        # The shell smoke checks the home of the account created at the first login.
        for home_check in (
            r"echo home=$HOME\ncd $HOME\npwd\n",
            "grep -Eq '(^|[[:space:]])home=/users/administrator[[:space:]]*$'",
            "grep -Eq '(^|[[:space:]])/users/administrator[[:space:]]*$'; then",
        ):
            self.assertIn(home_check, pr)
        self.assertIn('cache-from: type=gha', pr)
        # No other run can read the cache of a queue branch.
        self.assertIn("cache-to: ${{ github.event_name != 'merge_group' && ", pr)
        self.assertIn('load: true', pr)  # Needed to execute the smoke suite.

    def test_runtime_release_is_gated_and_preserves_image_name(self):
        workflow = read('.github/workflows/runtime.yml')
        release = workflow.split('  runtime:', 1)[1]
        self.assertIn('packages: write', release)
        # The publication does not build: it pushes the image that the tests used.
        self.assertIn("needs.image.result == 'success'", release)
        self.assertNotIn('docker/build-push-action', release)
        self.assertIn("github.event_name == 'workflow_run'", release)
        self.assertIn('needs.primary.result == \'success\'', release)
        self.assertIn('needs.deep.result == \'success\'', release)
        self.assertIn('needs.deep.outputs.validated-sha', release)
        self.assertIn('ghcr.io/${{ github.repository_owner }}/xila-runtime', release)
        self.assertNotIn("github.event_name == 'pull_request' ||", release)

    def test_runtime_grants_board_report_permissions_to_primary_validation(self):
        workflow = yaml.safe_load(read('.github/workflows/runtime.yml'))
        call = workflow['jobs']['boards']
        boards = yaml.safe_load(read(call['uses']))
        for name, job in boards['jobs'].items():
            with self.subTest(job=name):
                self.assertLessEqual(job.get('permissions', boards['permissions']).items(),
                                     call['permissions'].items())
        self.assertNotIn('actions', workflow['permissions'])

    def test_runtime_core_deep_validation_matches_the_locked_core(self):
        # The release gate runs Core's deep validation at the Core revision the
        # firmware is locked to; the `uses:` SHA, `core_ref` and the
        # `validated-sha` comparison must all follow a Core relock.
        locked = {
            package['source'].rsplit('#', 1)[1]
            for package in tomllib.loads(read('Cargo.lock'))['package']
            if package.get('source', '').startswith('git+https://github.com/xila-project/core?')
        }
        self.assertEqual(len(locked), 1, locked)
        core = locked.pop()
        jobs = yaml.safe_load(read('.github/workflows/runtime.yml'))['jobs']
        workflow, _, uses_revision = jobs['deep']['uses'].partition('@')
        self.assertEqual(workflow, 'xila-project/core/.github/workflows/extended.yml')
        self.assertEqual(uses_revision, core, 'deep `uses:` revision')
        self.assertEqual(jobs['deep']['with']['core_ref'], core, 'deep `core_ref`')
        # The Applications commit comes from the lock file in a job.
        self.assertEqual(jobs['deep']['with']['applications_ref'],
                         '${{ needs.locked-applications.outputs.revision }}')
        self.assertEqual(jobs['deep']['needs'], 'locked-applications')
        locked_job = jobs['locked-applications']
        self.assertEqual(locked_job['if'], jobs['deep']['if'])
        self.assertEqual(locked_job['outputs'],
                         {'revision': '${{ steps.locked.outputs.applications }}'})
        comparisons = re.findall(r"needs\.deep\.outputs\.validated-sha\s*==\s*'([0-9a-f]*)'",
                                 jobs['runtime']['if'])
        self.assertEqual(comparisons, [core], 'runtime `validated-sha` comparison')
        # No other copy of a Core revision may hide elsewhere in the workflow.
        workflow_text = read('.github/workflows/runtime.yml')
        self.assertEqual(
            set(re.findall(r'xila-project/core/[^@\s]*@([0-9a-f]{40})', workflow_text)), {core})

    def test_docker_consumes_separately_built_guests(self):
        dockerfile = read('Dockerfile.runtime')
        self.assertIn('COPY --from=applications / /bundles/', dockerfile)
        self.assertIn('--bundles-dir /bundles', dockerfile)
        runtime = read('.github/workflows/runtime.yml')
        self.assertEqual(runtime.count('XILA_BUNDLES_DIR=.application-artifacts mise run ci:bundle-applications'), 1)
        self.assertNotIn('--package xila-calculator', dockerfile)
        self.assertIn('USER 10001:10001', dockerfile)
        self.assertIn('ENTRYPOINT ["/usr/bin/xila-runtime"]', dockerfile)

    def test_docker_rust_version_matches_mise(self):
        # The runtime image pins its own toolchain; keep it equal to the mise
        # var so the one-version rule can't drift there unnoticed.
        pinned = tomllib.loads(read('mise.toml'))['vars']['rust_version']
        dockerfile = read('Dockerfile.runtime')
        self.assertIn(f'ARG RUST_VERSION={pinned}\n', dockerfile)

    def test_browser_demo_profiles_and_images_are_reproducible(self):
        tasks = tomllib.loads(read('mise.ci.toml'))['tasks']
        script = tasks['pages:build']['run']
        for locale in ('en', 'fr', 'es', 'de', 'pt-BR', 'it', 'pl', 'ja', 'zh-CN'):
            self.assertRegex(script, rf'\b{re.escape(locale)}\b')
        self.assertIn('cmp "$CARGO_TARGET_DIR/seed/wasm/seed.img"', script)
        self.assertIn('cmp "$CARGO_TARGET_DIR/seed/wasm/native.img"', script)
        self.assertIn('mise run pages:demo', script)

        demo = yaml.safe_load(read('.github/workflows/demo.yml'))
        build = demo['jobs']['build']
        locales_match = re.fullmatch(
            r"\$\{\{\s*github\.event_name == 'merge_group' && '([^']+)' \|\| '([^']+)'\s*\}\}",
            build['env']['XILA_DEMO_LOCALES'],
        )
        self.assertIsNotNone(locales_match, build['env']['XILA_DEMO_LOCALES'])
        self.assertEqual(locales_match.group(1), 'en')
        self.assertEqual(
            locales_match.group(2).split(),
            ['en', 'fr', 'es', 'de', 'pt-BR', 'it', 'pl', 'ja', 'zh-CN'],
        )

        steps = build['steps']
        locked_idx, locked_step = next(
            (idx, step)
            for idx, step in enumerate(steps)
            if step.get('run') == 'mise run ci:locked-revisions'
        )
        self.assertEqual(locked_step.get('id'), 'locked')

        apps_checkout = next(
            step for step in steps
            if step.get('with', {}).get('repository') == 'xila-project/applications'
        )
        self.assertEqual(
            build['env']['XILA_FONT_CATALOG_ROOTS'],
            f"${{{{ github.workspace }}}}/{apps_checkout['with']['path']}",
        )

        core_idx, core_checkout = next(
            (idx, step)
            for idx, step in enumerate(steps)
            if step.get('with', {}).get('repository') == 'xila-project/core'
        )
        pages_idx = next(
            idx for idx, step in enumerate(steps) if step.get('run') == 'mise run pages:build'
        )
        self.assertLess(locked_idx, core_idx)
        self.assertLess(core_idx, pages_idx)
        self.assertEqual(core_checkout.get('if'), "github.event_name != 'merge_group'")
        self.assertEqual(core_checkout['with'].get('ref'), '${{ steps.locked.outputs.core }}')
        self.assertIs(core_checkout['with'].get('persist-credentials'), False)

        core_path = core_checkout['with']['path']
        self.assertIn(f"{core_path}/tools/localization/fetch-japanese-font.sh", tasks['ci:font-japanese']['run'])
        self.assertIn('tools/ci/locked_revision.py core', tasks['ci:font-japanese']['run'])
        self.assertIn(f"{core_path}/subsystems/graphics/fonts/SourceHanSansJP-Regular.otf", script)

        pages_upload = next(
            step for step in steps
            if step.get('uses', '').startswith('actions/upload-pages-artifact@')
        )
        self.assertEqual(pages_upload['with']['path'], 'pages/')
        artifacts = {
            step['with']['name']: step['with']['path']
            for step in steps
            if step.get('uses', '').startswith('actions/upload-artifact@')
        }
        self.assertEqual(artifacts['platform-demonstrations'], 'pages/demonstrations/')
        self.assertEqual(artifacts['reference-filesystem-images'], 'target/reference-filesystem-images/')

        # The publication waits for the upload test on the built page, which
        # gets one retry and may not skip an input (decision 0084).
        smoke = [(idx, step) for idx, step in enumerate(steps)
                 if step.get('run') == 'mise run test:browser-smoke']
        self.assertEqual(len(smoke), 2)
        self.assertLess(pages_idx, smoke[0][0])
        self.assertLess(smoke[1][0], steps.index(pages_upload))
        self.assertTrue(smoke[0][1]['continue-on-error'])
        self.assertNotIn('continue-on-error', smoke[1][1])
        self.assertEqual(smoke[1][1]['if'], "steps.smoke.outcome == 'failure'")
        self.assertIn('XILA_BROWSER_REQUIRED=1', tasks['test:browser-smoke']['run'])

        deploy = demo['jobs']['deploy']
        self.assertEqual(deploy['needs'], 'build')
        self.assertEqual(deploy['permissions']['pages'], 'write')
        self.assertEqual(deploy['environment']['name'], 'github-pages')
        deploy_if = deploy['if']
        self.assertNotIn("github.event_name == 'pull_request'", deploy_if)
        for token in (
            "github.event_name == 'workflow_run'",
            "github.event.workflow_run.conclusion == 'success'",
            "github.event.workflow_run.event == 'push'",
            "github.event.workflow_run.head_branch == 'main'",
            "github.ref == 'refs/heads/main'",
            "inputs.platform_ref == '' || inputs.platform_ref == github.sha",
        ):
            self.assertIn(token, deploy_if)
        self.assertIn('github.event.workflow_run.head_sha', build['steps'][0]['with']['ref'])

        landing = read('examples/wasm/pages-index.html')
        self.assertIn('url=demonstrations/wasm/en/', landing)
        self.assertIn('href="demonstrations/wasm/en/"', landing)

        index_html = read('examples/wasm/index.html')
        self.assertIn('href="licenses/"', index_html)
        # pages:build replaces this language with the one of each page.
        self.assertIn('<html lang="en">', index_html)
        self.assertIn('href="licenses/THIRD_PARTY_NOTICES.txt"', index_html)
        notices = read('examples/wasm/licenses/THIRD_PARTY_NOTICES.txt')
        for token in (
            'Montserrat',
            'Source Han Sans',
            'Copyright 2014-2025 Adobe',
            'Font Awesome',
            'Fonticons, Inc.',
            'unscii-16.woff',
            'Fixedsys Excelsior',
            'SIL OPEN FONT LICENSE',
        ):
            self.assertIn(token, notices)
        self.assertNotIn('GNU GENERAL PUBLIC LICENSE', notices)

    def test_demo_images_follow_each_locale_target(self):
        script = tomllib.loads(read('mise.ci.toml'))['tasks']['pages:build']['run']
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            bin_dir = root / 'bin'
            bin_dir.mkdir()
            (root / 'examples/wasm/licenses').mkdir(parents=True)
            (root / 'examples/wasm/pages-index.html').write_text('landing')
            jp_font = root / '.ci-core-fonts/subsystems/graphics/fonts/SourceHanSansJP-Regular.otf'
            jp_font.parent.mkdir(parents=True)
            jp_font.write_text('stale')
            (root / 'examples/wasm/licenses/THIRD_PARTY_NOTICES.txt').write_text('notices')
            cargo = bin_dir / 'cargo'
            cargo.write_text(textwrap.dedent("""\
                #!/usr/bin/env python3
                import os, pathlib, sys
                args = sys.argv[1:]
                output = pathlib.Path(args[args.index('--') + 1])
                bundles = pathlib.Path(args[args.index('--bundles-dir') + 1])
                locale = os.environ['EMBEDDED_I18N_LOCALE']
                assert (bundles / 'dev.xila.calculator/executables/calculator.wasm').read_text() == locale
                bundle = args[args.index('--bundle') + 1]
                with output.open('x') as image:
                    image.write(locale + ':' + bundle)
                """))
            cargo.chmod(0o755)
            mise = bin_dir / 'mise'
            mise.write_text(textwrap.dedent("""\
                #!/bin/sh
                set -eu
                case "$2" in
                  ci:font-japanese)
                    test -z "${FAIL_FONT_SETUP:-}" || exit 42
                    mkdir -p .ci-core-fonts/subsystems/graphics/fonts
                    printf 'jp-font' > .ci-core-fonts/subsystems/graphics/fonts/SourceHanSansJP-Regular.otf
                    printf 'fetched\n' >> jp_fetch.log
                    ;;
                  ci:build-applications)
                    mkdir -p "$CARGO_TARGET_DIR/wasm32-wasip1/release-wasm"
                    printf '%s' "$EMBEDDED_I18N_LOCALE" > "$CARGO_TARGET_DIR/wasm32-wasip1/release-wasm/calculator.wasm"
                    ;;
                  ci:bundle-applications)
                    mkdir "$XILA_BUNDLES_DIR"
                    mkdir -p "$XILA_BUNDLES_DIR/dev.xila.calculator/executables"
                    cp "$CARGO_TARGET_DIR/wasm32-wasip1/release-wasm/calculator.wasm" "$XILA_BUNDLES_DIR/dev.xila.calculator/executables/"
                    ;;
                  pages:demo)
                    test "$(cat target/seed/wasm/seed.img)" = "$EMBEDDED_I18N_LOCALE:wasm"
                    if [ "$EMBEDDED_I18N_LOCALE" = ja ]; then
                      test "$(cat "$XILA_JAPANESE_FONT_PATH")" = jp-font
                    fi
                    mkdir -p examples/wasm/dist
                    cp target/seed/wasm/seed.img examples/wasm/dist/seed.img
                    printf '<html lang="en">' > examples/wasm/dist/index.html
                    ;;
                  *) exit 1 ;;
                esac
                """))
            mise.chmod(0o755)
            base_env = {k: v for k, v in os.environ.items() if k != 'XILA_JAPANESE_FONT_PATH'}
            env = base_env | {'PATH': f"{bin_dir}:{os.environ['PATH']}", 'CARGO_TARGET_ROOT': str(root / 'locale targets')}
            result = subprocess.run(['sh', '-c', script], cwd=root, env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual((root / 'jp_fetch.log').read_text().splitlines(), ['fetched'])
            self.assertEqual((root / 'pages/index.html').read_text(), 'landing')
            for locale in ('en', 'fr', 'es', 'de', 'pt-BR', 'it', 'pl', 'ja', 'zh-CN'):
                for bundle in ('wasm', 'native'):
                    self.assertEqual((root / 'target/reference-filesystem-images' / locale / f'{bundle}.img').read_text(), f'{locale}:{bundle}')
                self.assertEqual((root / 'pages/demonstrations/wasm' / locale / 'seed.img').read_text(), f'{locale}:wasm')
                self.assertEqual((root / 'pages/demonstrations/wasm' / locale / 'index.html').read_text(), f'<html lang="{locale}">')
                self.assertEqual((root / 'pages/demonstrations/wasm' / locale / 'licenses/THIRD_PARTY_NOTICES.txt').read_text(), 'notices')

            # PR builds (en only) must not invoke ci:font-japanese, and bad explicit paths must fail early.
            (root / 'jp_fetch.log').unlink()
            pr_result = subprocess.run(
                ['sh', '-c', script],
                cwd=root,
                env=env | {'XILA_DEMO_LOCALES': 'en', 'CARGO_TARGET_ROOT': str(root / 'pr targets')},
                capture_output=True,
                text=True,
            )
            self.assertEqual(pr_result.returncode, 0, pr_result.stdout + pr_result.stderr)
            self.assertFalse((root / 'jp_fetch.log').exists())

            bad_result = subprocess.run(
                ['sh', '-c', script],
                cwd=root,
                env=env | {'XILA_DEMO_LOCALES': 'ja', 'XILA_JAPANESE_FONT_PATH': str(root / 'missing.otf')},
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(bad_result.returncode, 0)
            self.assertIn('ci:font-japanese', bad_result.stderr)

            failed_setup = subprocess.run(
                ['sh', '-c', script],
                cwd=root,
                env=env | {'XILA_DEMO_LOCALES': 'ja', 'FAIL_FONT_SETUP': '1'},
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(failed_setup.returncode, 0)
            self.assertIn('mise -E ci run ci:font-japanese', failed_setup.stderr)

            # An explicit font needs no font setup, so the build works offline.
            explicit_font = subprocess.run(
                ['sh', '-c', script],
                cwd=root,
                env=env | {
                    'XILA_DEMO_LOCALES': 'ja',
                    'XILA_JAPANESE_FONT_PATH': str(jp_font),
                    'CARGO_TARGET_ROOT': str(root / 'explicit font targets'),
                    'FAIL_FONT_SETUP': '1',
                },
                capture_output=True,
                text=True,
            )
            self.assertEqual(explicit_font.returncode, 0, explicit_font.stdout + explicit_font.stderr)

    def test_japanese_font_setup_recovers_from_interrupted_checkout(self):
        script = tomllib.loads(read('mise.ci.toml'))['tasks']['ci:font-japanese']['run']
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            upstream = root / 'upstream'
            checkout = root / '.ci-core-fonts'

            def git(*args, cwd=root):
                return subprocess.check_output(['git', *args], cwd=cwd, text=True).strip()

            git('init', '-q', str(upstream))
            fetcher = upstream / 'tools/localization/fetch-japanese-font.sh'
            fetcher.parent.mkdir(parents=True)
            fetcher.write_text("echo verified\n")
            git('add', '.', cwd=upstream)
            git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Fixture', cwd=upstream)
            revision = git('rev-parse', 'HEAD', cwd=upstream)
            git('init', '-q', str(checkout))
            self.assertEqual(git('remote', cwd=checkout), '')

            tools = root / 'tools/ci'
            tools.mkdir(parents=True)
            (tools / 'locked_revision.py').write_text(read('tools/ci/locked_revision.py'))
            (root / 'tools/dev').mkdir()
            shutil.copy(ROOT / 'tools/dev/uv_run.sh', root / 'tools/dev')
            (root / 'Cargo.lock').write_text(
                f'[[package]]\nsource = "git+https://github.com/xila-project/core?branch=main#{revision}"\n'
            )
            env = os.environ | {
                'GIT_CONFIG_COUNT': '1',
                'GIT_CONFIG_KEY_0': f'url.file://{upstream}.insteadOf',
                'GIT_CONFIG_VALUE_0': 'https://github.com/xila-project/core.git',
            }

            def assert_setup(env):
                result = subprocess.run(
                    ['sh', '-c', script], cwd=root, env=env, capture_output=True, text=True,
                )
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(git('rev-parse', 'HEAD', cwd=checkout), revision)
                self.assertEqual(result.stdout.strip(), 'verified')

            assert_setup(env)
            assert_setup(env | {'GIT_ALLOW_PROTOCOL': ''})

            # A checkout of another revision with the lock of a stopped Git
            # process, and a repository without its metadata.
            git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Other', '--allow-empty', cwd=checkout)
            (checkout / '.git/index.lock').touch()
            assert_setup(env)
            (checkout / '.git/HEAD').unlink()
            assert_setup(env)

    def test_packaged_services_start_after_the_runtime_task_snapshot(self):
        firmware = read('firmware/espressif/src/lib.rs')
        self.assertLess(firmware.index('service_guard::allow_start('),
                        firmware.index('xila::services::start(context, task)'))

        def body(signature):
            text = firmware[firmware.index(signature):]
            return text[:text.index('\n}\n')]

        call = 'start_packaged_services(executable_context, task)'
        start_system = body('async fn start_system(')
        snapshot = start_system.index('task_manager.get_children(task)')
        start = start_system.index(call)
        standard_devices = read('drivers/shared/src/standard_devices.rs')
        self.assertIn('"/devices/standard_io/null"', standard_devices)
        self.assertLess(start_system.index('mount_standard_devices('), snapshot)
        self.assertLess(snapshot, start)
        self.assertLess(start, start_system.index('session::spawn('))
        # The late start is in the task that first waits for `start_system`.
        start_task = body('async fn start(')
        self.assertLess(start_task.index('start_system(task_manager, task)).await'),
                        start_task.index(call))
        # No other place takes the snapshot or starts the services.
        self.assertEqual(firmware.count('get_children('), 1)
        self.assertEqual(firmware.count(call), 2)

    def test_a_stable_run_clears_the_service_start_count(self):
        firmware = read('firmware/espressif/src/lib.rs')
        loop = firmware[firmware.index('while xila::lifecycle::SYSTEM.is_running()'):]
        stable = loop.index('>= SERVICE_STABLE_TIME')
        clear = loop.index('service_guard::clear()')
        self.assertLess(stable, clear)
        # Skipped services start after the count is clear.
        self.assertLess(clear, loop.index('start_packaged_services('))

    def test_an_orderly_restart_clears_the_service_start_count(self):
        power = read('drivers/espressif/src/power.rs')
        self.assertLess(power.index('service_guard::clear()'), power.index('software_reset()'))

    def test_service_size_comparison_changes_only_the_services_feature(self):
        task = tomllib.loads(read('mise.toml'))['tasks']['check:wt32-sc01-plus-services']
        builds = [line.split(' bash ')[1] for line in task['run'].splitlines()
                  if line.startswith('XILA_FIRMWARE_NAME=')]
        self.assertEqual(len(builds), 2)
        self.assertTrue(builds[0].endswith('--features mqtt,tcp_client_device'))
        self.assertEqual(builds[1], builds[0] + ',services')

    def test_wt32_sc01_plus_release_check_builds_the_release_without_a_key(self):
        # CI and the releases build the WT32-SC01 Plus without the HTTPS client
        # because nothing sets the trust store publisher key (decision 0079).
        # The literal load check of that image must build the same features.
        files = {name: tomllib.loads(read(name)) for name in ('mise.toml', 'mise.ci.toml', 'mise.development.toml')}
        tasks = {name: task for document in files.values() for name, task in document.get('tasks', {}).items()}

        def features(arguments):
            return re.findall(r'(?:--no-default-features|--all-features|(?:--features|-F)[ =]?\S+)', arguments)

        release = [
            dependency for dependency in tasks['release:wt32-sc01-plus']['depends']
            if 'build:wt32-sc01-plus-application' in dependency
        ]
        self.assertEqual(len(release), 1)
        check = tasks['check:wt32-sc01-plus-release-literal-loads']
        self.assertEqual(features(check['run']), features(release[0]))
        self.assertEqual(check['env']['XILA_TLS_ANCHOR_PUBLIC_KEY'], '')
        # The development release builds the client with the same features as
        # the release plus a key (decision 0081). Its literal load check must
        # build the same features, because the features change the code.
        key_check = tasks['check:wt32-sc01-plus-literal-loads']
        self.assertEqual(features(key_check['run']), features(release[0]))

        # Without this feature, a build with a key has no HTTPS client.
        board = tomllib.loads(read('examples/boards/wt32-sc01-plus/Cargo.toml'))
        self.assertIn('transport_layer_security', board['features']['default'])

        variable = 'XILA_TLS_ANCHOR_PUBLIC_KEY'
        publisher = 'trust/anchor-publisher.public'
        for path in sorted((ROOT / '.github').rglob('*.y*ml')):
            self.assertNotIn(variable, path.read_text(), path)
            self.assertNotIn(publisher, path.read_text(), path)
        for name, document in files.items():
            self.assertNotIn(variable, document.get('env', {}), name)
        check_key = tasks['check:wt32-sc01-plus-literal-loads']['env'][variable]
        for name, task in tasks.items():
            text = repr(task)
            if name.startswith(('release:', 'build:')):
                self.assertNotIn(variable, text, name)
            if not name.startswith('check:'):
                self.assertNotIn(check_key, text, name)
        # Only the development release and the check that measures its image
        # build with the development publisher key. Only the development
        # release workflow runs the release (decision 0081).
        self.assertEqual(
            {name for name, task in tasks.items() if variable in repr(task)},
            {'check:wt32-sc01-plus-literal-loads', 'check:wt32-sc01-plus-release-literal-loads',
             'check:wt32-sc01-plus-mqtt', 'check:wt32-sc01-plus-services',
             'check:wt32-sc01-plus-published-image', 'development-release:wt32-sc01-plus'},
        )
        self.assertEqual(
            {name for name, task in tasks.items() if publisher in repr(task)},
            {'check:trust-anchors', 'check:wt32-sc01-plus-published-image',
             'development-release:wt32-sc01-plus'},
        )
        development = tasks['development-release:wt32-sc01-plus']
        self.assertEqual(development['depends'], ['check:trust-anchors'])
        self.assertRegex(development['run'], r'(?m)^XILA_TLS_ANCHOR_PUBLIC_KEY=\$\(cat trust/anchor-publisher\.public\)$')
        self.assertRegex(development['run'], r'(?m)^XILA_TRUST_ANCHORS_DIRECTORY="\$PWD/trust/anchors"$')
        self.assertIn(
            '\nexport XILA_TLS_ANCHOR_PUBLIC_KEY XILA_TRUST_ANCHORS_DIRECTORY\nmise run release:wt32-sc01-plus\n',
            development['run'],
        )
        for path in sorted((ROOT / '.github').rglob('*.y*ml')):
            uses_development = 'development-release:' in path.read_text()
            self.assertEqual(uses_development, path.name == 'development-release.yml', path)
        rows = yaml.safe_load(read('.github/workflows/development-release.yml'))['jobs']['build']
        rows = {row['board']: row['task'] for row in rows['strategy']['matrix']['include']}
        self.assertEqual(rows['wt32-sc01-plus'], 'development-release:wt32-sc01-plus')

    def test_the_plus_reports_measure_the_published_image(self):
        # The development release publishes the image with the HTTPS client.
        # Its reports must not read the image without it.
        tasks = tomllib.loads(read('mise.ci.toml'))['tasks']
        release = tasks['release:wt32-sc01-plus']['depends'][0]
        elf = tomllib.loads(read('tools/ci/size_budgets.toml'))['board']['wt32-sc01-plus']['elf']
        # Compare the complete text: an addition such as `|| true` hides a failure.
        self.assertEqual(tasks['check:wt32-sc01-plus-published-image']['run'], '\n'.join((
            'set -eu',
            'XILA_TLS_ANCHOR_PUBLIC_KEY=$(cat trust/anchor-publisher.public)',
            'export XILA_TLS_ANCHOR_PUBLIC_KEY',
            release.replace('build:', 'mise run build:'),
            f'if ! LC_ALL=C grep -qFf trust/anchor-publisher.public {elf}; then',
            f'  echo "error: {elf} does not contain the publisher key, so it has no HTTPS client" >&2',
            '  exit 1',
            'fi',
            '',
        )))
        job = yaml.safe_load(read('.github/workflows/boards.yml'))['jobs']['wt32-sc01-plus']
        self.assertEqual(job['env']['SIZE_REPORT'], 'true')
        self.assertEqual(job['env']['STACK_FRAMES'], elf)
        steps = job['steps']
        for part in (job, *steps):
            self.assertNotIn('continue-on-error', part, part.get('name'))
        runs = [step.get('run', '') for step in steps]

        def position(text):
            return next(index for index, run in enumerate(runs) if text in run)

        build = position('check:wt32-sc01-plus-published-image')
        self.assertEqual(steps[build]['if'], "env.SIZE_REPORT && env.BOARD == 'wt32-sc01-plus'")
        self.assertEqual(runs[build], 'mise run check:wt32-sc01-plus-published-image')
        # The build replaces the files that these steps read.
        self.assertLess(position('release:elf'), build)
        self.assertLess(position('release:inventory'), build)
        for report in ('ci:size-report', 'ci:copied-asynchronous-bodies', 'ci:stack-frames'):
            self.assertLess(build, position(report), report)
            self.assertNotIn('||', runs[position(report)], report)

    def test_xila_package_comes_from_the_locked_package_manager(self):
        revision = 'a' * 40
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for path in ('tools/ci/locked_revision.py', 'tools/dev/install_xila_package.sh',
                         'tools/dev/uv_run.sh'):
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(ROOT / path, root / path)
            (root / 'Cargo.lock').write_text(
                '[[package]]\nsource = "git+https://github.com/xila-project/'
                f'package_manager?branch=main#{revision}"\n'
            )
            cargo = root / 'cargo'
            cargo.write_text('#!/bin/sh\necho "$*" > "$CARGO_ARGUMENTS"\necho progress\n')
            cargo.chmod(0o755)
            program = subprocess.run(
                ['bash', str(root / 'tools/dev/install_xila_package.sh')],
                check=True, capture_output=True, text=True,
                env=os.environ | {
                    'PATH': f'{root}{os.pathsep}{os.environ["PATH"]}',
                    'CARGO_ARGUMENTS': str(root / 'arguments'),
                },
            ).stdout
            self.assertEqual(
                program,
                f'{root.resolve()}/target/tools/xila-package-{revision}/bin/xila-package\n')
            self.assertIn(f' --rev {revision} ', (root / 'arguments').read_text())
        mise = tomllib.loads(read('mise.toml'))
        self.assertNotIn('xila_package_revision', mise['vars'])
        for name in ('setup:xila-package', 'check:trust-anchors'):
            self.assertIn('tools/dev/install_xila_package.sh', mise['tasks'][name]['run'])

    def test_ci_builds_the_console_transfer_of_the_releases(self):
        # CI must measure the features that the releases build (decisions 0061
        # and 0088).
        ci = tomllib.loads(read('mise.ci.toml'))['tasks']
        tasks = [task for job in board_jobs().values() for task in job['TASKS']]
        for board in ('esp32-generic', 'esp32-s3-generic', 'esp32-c6-generic'):
            with self.subTest(board=board):
                build = f'build:{board}'
                features = '--features console_management'
                self.assertIn(f'{build} {features}', ' '.join(ci[f'release:{board}']['depends']))
                self.assertEqual(
                    [task for task in tasks if task.startswith(build)],
                    [f'{build} -- {features}'],
                )
        # CI runs the WT32-SC01 release task itself. The literal load check
        # builds the same code.
        self.assertIn(
            'build:wt32-sc01-application --features console_management',
            ' '.join(ci['release:wt32-sc01']['depends']),
        )
        check = tomllib.loads(read('mise.toml'))['tasks']['check:wt32-sc01-literal-loads']
        self.assertIn(' --features console_management ', check['run'])
        # The ESP32-C3 development board has no package installer.
        self.assertEqual(
            ci['release:esp32-c3-generic']['depends'][0], 'build:esp32-c3-generic')
        for board in ('esp32-generic', 'esp32-s3-generic', 'esp32-c6-generic', 'wt32-sc01'):
            manifest = tomllib.loads(read(f'examples/boards/{board}/Cargo.toml'))
            self.assertNotIn('console_management', manifest['features']['default'])

    def test_only_the_xtensa_releases_leave_out_the_panic_locations(self):
        # Decision 0115: the option needs the compiler of the Xtensa boards,
        # and a development or test build keeps the locations.
        tasks = {name: task for file in ('mise.toml', 'mise.ci.toml')
                 for name, task in tomllib.loads(read(file))['tasks'].items()}
        variable = 'XILA_RELEASE_IMAGE'
        self.assertEqual({name for name, task in tasks.items() if variable in repr(task)}, {
            'release:esp32-generic', 'release:esp32-s3-generic', 'release:wt32-sc01',
            'release:wt32-sc01-plus', 'check:wt32-sc01-literal-loads',
            'check:wt32-sc01-plus-literal-loads', 'check:wt32-sc01-plus-release-literal-loads',
            'check:wt32-sc01-plus-published-image',
        })
        # These jobs measure the image of the release with a `build:*` task.
        jobs = yaml.safe_load(read('.github/workflows/boards.yml'))['jobs']
        self.assertEqual(
            {name for name, job in jobs.items() if job.get('env', {}).get(variable) == '1'},
            {'esp32-generic', 'esp32-s3-generic'})
        script = read('tools/dev/build_espressif_image.sh')
        self.assertEqual(script.count('-Zlocation-detail=none'), 1)
        self.assertNotIn('RUSTC_BOOTSTRAP', script)

    def test_development_trust_store_has_a_public_key_and_anchor_files_only(self):
        # The image builder copies every file of trust/anchors to
        # /system/trust/anchors and refuses other names (decision 0081).
        key = read('trust/anchor-publisher.public')
        self.assertRegex(key, r'^[0-9a-f]{64}\n$')
        check_key = tomllib.loads(read('mise.toml'))['tasks'][
            'check:wt32-sc01-plus-literal-loads']['env']['XILA_TLS_ANCHOR_PUBLIC_KEY']
        self.assertNotEqual(key.strip(), check_key)
        # A wrong anchor file must fail a pull request, not the development
        # release after the merge, and the tool must use the pinned Rust.
        native = yaml.safe_load(read('.github/workflows/ci.yml'))['jobs']['native']
        self.assertIn('mise run check:trust-anchors', [step.get('run') for step in native['steps']])
        setup = tomllib.loads(read('mise.toml'))['tasks']['setup:xila-package']
        self.assertEqual(setup['tools']['rust']['version'], '{{ vars.rust_version }}')
        anchors = ROOT / 'trust/anchors'
        # The last column of the root table of trust/README.md names each file.
        listed = set(re.findall(r'(?m)`([0-9a-f]{64})` \|$', read('trust/README.md')))
        self.assertEqual({path.name for path in anchors.iterdir()}, listed)
        for path in sorted(anchors.iterdir()):
            self.assertRegex(path.name, r'^[0-9a-f]{64}$')
            self.assertTrue(path.is_file(), path)
            self.assertTrue(85 <= path.stat().st_size <= 4096, path)

    def test_driver_and_seed_checks_are_required(self):
        ci = read('.github/workflows/ci.yml') + read('.github/workflows/boards.yml')
        for task in ('clippy:drivers', 'test:drivers', 'test:seed', 'firmware:test',
                     'ci:profiling', 'ci:profiling-runtime-tests', 'ci:profiling-native-tests',
                     'clippy:browser', 'check:browser', 'test:browser-http', 'test:browser-drivers',
                     'release:nano-33-ble'):
            self.assertIn(f'mise run {task}', ci)
        browser_tests = tomllib.loads(read('mise.ci.toml'))['tasks']['ci:browser-node-tests']['run']
        self.assertIn('drivers/wasm/tests/seed.test.mjs', browser_tests)
        self.assertIn('examples/wasm/tests/disk_manager.test.mjs', browser_tests)
        mise_vars = tomllib.loads(read('mise.toml'))['vars']
        wasm_bindgen_versions = {
            package['version']
            for package in tomllib.loads(read('Cargo.lock'))['package']
            if package['name'] == 'wasm-bindgen'
        }
        self.assertEqual(wasm_bindgen_versions, {mise_vars['wasm_bindgen_version']})

    def test_required_jobs_keep_their_names_and_cannot_skip_in_the_queue(self):
        checks = {'always': [], 'queue': []}
        for file in ('ci.yml', 'boards.yml', 'integration.yml', 'demo.yml', 'runtime.yml'):
            workflow = yaml.safe_load(read(f'.github/workflows/{file}'))
            # YAML 1.1 reads the key `on` as `true`. A filter would leave a
            # required check without a result.
            self.assertIn('pull_request', workflow[True], file)
            self.assertIsNone(workflow[True]['pull_request'], file)
            self.assertEqual(workflow[True]['merge_group'], {'types': ['checks_requested']}, file)
            others = OTHER_JOBS.get(file, set())
            self.assertLessEqual(others, set(workflow['jobs']), file)
            for name, job in workflow['jobs'].items():
                if name in others:
                    continue
                with self.subTest(file=file, job=name):
                    for key in ('needs', 'continue-on-error', 'strategy'):
                        self.assertNotIn(key, job)
                    self.assertEqual(job.get('if', QUEUE_CONDITION), QUEUE_CONDITION)
                    check = job['name'] + (' / quality' if 'uses' in job else '')
                    checks['queue' if 'if' in job else 'always'].append(check)
        self.assertCountEqual(checks['always'], PULL_REQUEST_CHECKS)
        self.assertCountEqual(checks['queue'], QUEUE_CHECKS)
        names = PULL_REQUEST_CHECKS + QUEUE_CHECKS
        self.assertEqual(len(set(names)), len(names))

    def test_a_pull_request_fails_without_a_merge_queue(self):
        native = yaml.safe_load(read('.github/workflows/ci.yml'))['jobs']['native']
        gate = native['steps'][0]
        self.assertEqual(gate['name'], 'Gate | The merge queue is active')
        self.assertEqual(gate['if'], "github.event_name == 'pull_request'")
        script = gate['run'].replace('sleep 10', ':')
        with tempfile.TemporaryDirectory() as directory:
            for name, body in (('timeout', 'shift; exec "$@"'), ('gh', '[ -n "$ANSWER" ] && echo "$ANSWER"')):
                command = Path(directory) / name
                command.write_text(f'#!/bin/sh\n{body}\n')
                command.chmod(0o755)
            for answer, status in (('true', 0), ('false', 1), ('', 1)):
                result = subprocess.run(['bash', '-c', script], capture_output=True, env=os.environ | {
                    'PATH': f"{directory}:{os.environ['PATH']}", 'ANSWER': answer,
                    'GITHUB_REPOSITORY': 'xila-project/platforms'})
                self.assertEqual(result.returncode, status, answer)

    def test_main_publishes_only_a_commit_that_the_queue_tested(self):
        validation = yaml.safe_load(read('.github/workflows/main-validation.yml'))
        self.assertEqual(validation[True], {'push': {'branches': ['main']}})
        for file, job in (('demo.yml', 'deploy'), ('runtime.yml', 'runtime')):
            workflow = yaml.safe_load(read(f'.github/workflows/{file}'))
            self.assertEqual(workflow[True]['workflow_run']['workflows'], [validation['name']])
            self.assertIn("github.event.workflow_run.conclusion == 'success'", workflow['jobs'][job]['if'])

    def test_host_test_suites_use_pinned_nextest_and_run_doctests(self):
        self.assertRegex(tomllib.loads(read('mise.toml'))['vars']['nextest_version'], r'^\d+\.\d+\.\d+$')
        expected = 'cargo-nextest-{{ vars.nextest_version }}'
        tasks = {}
        for name in ('mise.toml', 'mise.ci.toml'):
            for task, configuration in tomllib.loads(read(name)).get('tasks', {}).items():
                merged = tasks.setdefault(task, {})
                # mise merges the tools of a task across configuration files.
                merged['tools'] = merged.get('tools', {}) | configuration.get('tools', {})
                merged.update({key: value for key, value in configuration.items() if key != 'tools'})
        for task, requires_doctests in (
            ('test:seed', True),
            ('test:drivers', True),
            ('firmware:test', True),
            ('ci:profiling', True),
            ('ci:profiling-runtime-tests', False),
            ('ci:profiling-native-tests', False),
        ):
            with self.subTest(task=task):
                configuration = tasks[task]
                self.assertEqual(configuration['tools']['github:nextest-rs/nextest'], expected)
                self.assertIn('cargo nextest run --locked', configuration['run'])
                if requires_doctests:
                    self.assertRegex(configuration['run'], r'cargo test [^\n]*--doc')

    def test_workspace_actions_share_one_pinned_revision(self):
        revisions = set()
        for workflow in sorted((ROOT / '.github').glob('*/**/*.yml')):
            revisions.update(re.findall(
                r'xila-project/workspace/\.github/(?:actions/setup-rust|workflows/quality\.yml)@([0-9a-f]{40})',
                workflow.read_text()))
        self.assertEqual(len(revisions), 1, revisions)

    def test_nano_build_installs_the_linker_package_set(self):
        job = ci_jobs()['nano-33-ble']
        tasks = [step['run'] for step in job['steps'] if 'run' in step]
        self.assertEqual(tasks, [
            'mise run ci:packages-linker',
            'mise run release:nano-33-ble',
            'mise run release:elf nano-33-ble --output target/elf',
            'mise run release:inventory nano-33-ble --output target/inventory',
            'mise run release:record target/release-record/release.json',
            'mise run ci:size-base nano-33-ble target/size-base',
            'mise run ci:size-report nano-33-ble --base target/size-base',
            'mise run ci:copied-asynchronous-bodies nano-33-ble',
            'mise run build:nano-33-ble -- --features watchdog,gpio',
        ])

    def test_nano_release_tasks_share_one_rust_toolchain_request(self):
        mise = tomllib.loads(read('mise.toml'))
        ci = tomllib.loads(read('mise.ci.toml'))
        for name in ('build:nano-33-ble', 'release:nano-33-ble-image', 'image:nano-33-ble-seed'):
            task = (mise['tasks'] | ci['tasks'])[name]
            self.assertEqual(task['extends'], 'cortex-m-rust')
        rust = mise['task_templates']['cortex-m-rust']['tools']['rust']
        self.assertIn('llvm-tools', rust['components'])
        self.assertIn('thumbv7em-none-eabihf', rust['targets'])

    def test_board_release_files_reach_the_workspace_collector(self):
        jobs = ci_jobs()
        nano = jobs['nano-33-ble']
        released = {name: job['TASKS'] for name, job in board_jobs().items() if job.get('RELEASE')}
        self.assertEqual(released, {'wt32-sc01': ['release:wt32-sc01'],
                                    'wt32-sc01-plus': ['release:wt32-sc01-plus']})
        for job in (nano, *(jobs[name] for name in released)):
            upload = next(step for step in job['steps']
                          if step.get('uses', '').startswith('actions/upload-artifact@'))
            self.assertTrue(upload['with']['name'].startswith('xila-board-'))
            self.assertEqual(upload['with']['if-no-files-found'], 'error')
        bundle = jobs['board-release']
        self.assertCountEqual(bundle['needs'], ['nano-33-ble', *released])
        merge = bundle['steps'][0]['with']
        self.assertEqual(merge['name'], 'xila-nano-33-ble')
        self.assertEqual(merge['pattern'], 'xila-board-*')
        self.assertFalse(merge['separate-directories'])

    def test_component_inventory_and_elf_stay_outside_the_board_release_files(self):
        # The workspace release accepts no unknown file in the CI bundles, so
        # only the development release puts these files beside the images.
        jobs = ci_jobs()
        for name in ('nano-33-ble', 'wt32-sc01', 'wt32-sc01-plus'):
            for kind in ('inventory', 'elf'):
                commands = [step['run'] for step in jobs[name]['steps']
                            if f'release:{kind}' in step.get('run', '')]
                self.assertEqual(len(commands), 1, name)
                self.assertTrue(commands[0].endswith(f' --output target/{kind}'), name)
        steps = yaml.safe_load(
            read('.github/workflows/development-release.yml'))['jobs']['build']['steps']
        commands = [step.get('run', '') for step in steps]
        for kind in ('inventory', 'elf'):
            self.assertLess(
                commands.index('mise run ${{ matrix.task }}'),
                commands.index(f'mise run release:{kind} ${{{{ matrix.board }}}}'),
            )

    def test_development_release_has_one_release_record(self):
        # The publisher refuses a bundle without the file, but only after all
        # builds and the emulator boot.
        build = yaml.safe_load(
            read('.github/workflows/development-release.yml'))['jobs']['build']
        steps = build['steps']
        index, = [index for index, step in enumerate(steps)
                  if 'release:record' in step.get('run', '')]
        # One bundle holds the file: the publisher merges the bundles of all boards.
        self.assertEqual(steps[index]['if'], "matrix.board == 'nano-33-ble'")
        self.assertEqual(steps[index]['run'],
                         'mise run release:record target/board-release/nano-33-ble/release.json')
        self.assertNotIn('continue-on-error', steps[index])
        self.assertIn('nano-33-ble', [entry['board'] for entry in build['strategy']['matrix']['include']])
        # The upload takes the directory of the bundle, so the file must be there.
        task, = [number for number, step in enumerate(steps)
                 if step.get('run') == 'mise run ${{ matrix.task }}']
        upload, = [number for number, step in enumerate(steps)
                   if step.get('with', {}).get('path') == 'target/board-release/${{ matrix.board }}/']
        self.assertLess(task, index)
        self.assertLess(index, upload)

    def test_development_release_workflow_policies(self):
        workflow = yaml.safe_load(read('.github/workflows/development-release.yml'))
        for name, job in workflow['jobs'].items():
            with self.subTest(job=name):
                self.assertEqual(job.get('if'), "github.ref == 'refs/heads/main'")
                self.assertIn('timeout-minutes', job)
                permissions = job.get('permissions', workflow.get('permissions', {}))
                if name == 'publish':
                    self.assertEqual(permissions.get('contents'), 'write')
                else:
                    self.assertNotEqual(permissions.get('contents'), 'write', name)
                for step in job['steps']:
                    self.assertNotIn('${{ inputs.', step.get('run', ''), step.get('name'))
        # Publication waits for the emulator boot of the selected commit, which
        # gets one retry (decision 0083).
        jobs = workflow['jobs']
        self.assertIn('boot', jobs['publish']['needs'])
        attempts = [step for step in jobs['boot']['steps']
                    if step.get('run') == 'mise run test:esp32-s3-qemu']
        self.assertEqual(len(attempts), 2)
        self.assertTrue(attempts[0]['continue-on-error'])
        self.assertNotIn('continue-on-error', attempts[1])
        self.assertEqual(attempts[1]['if'], "steps.first-attempt.outcome == 'failure'")
        self.assertNotIn('continue-on-error', jobs['boot'])
        # The job runs the selected commit, so it uses no cache and no action
        # of that checkout.
        uses = {step['uses']: step.get('with', {}) for step in jobs['boot']['steps']
                if 'uses' in step}
        self.assertFalse([action for action in uses if action.startswith('./')
                          or 'setup-rust' in action or action.startswith('actions/cache')])
        self.assertIs(uses['jdx/mise-action@v5.2.2']['cache'], False)

    def test_quality_reuses_shared_job_without_weakening_gate(self):
        ci = read('.github/workflows/ci.yml')
        self.assertIn('  quality:', ci)
        self.assertIn('xila-project/workspace/.github/workflows/quality.yml@', ci)
        quality = yaml.safe_load(ci)['jobs']['quality']
        self.assertRegex(quality['uses'], r'/quality\.yml@[0-9a-f]{40}$')
        self.assertEqual(quality['with']['extra-task'], 'ci:quality-extra')
        for line in ci.splitlines():
            self.assertNotRegex(line, r'^      - (uses|run|env):')

    def test_ci_cache_and_toolchain_wrapping_are_scoped(self):
        tasks = tomllib.loads(read('mise.ci.toml'))
        wrapper = tasks['wrappers']['cargo']
        self.assertEqual(wrapper['env']['MBX_CARGO_SHIM_MODE'], '1')
        self.assertNotIn('mr-boxington', str(tasks.get('task_templates', {})))
        ci = read('.github/workflows/ci.yml')
        self.assertIn('mise run ci:packages-host', ci)
        self.assertIn('mise run ci:packages-linker', ci)
        self.assertNotIn('apt-get', ci)
        self.assertIn('v1-platforms-host', ci)
        self.assertIn('v1-platforms-browser', ci)
        self.assertIn('cache-mode: target', ci)
        self.assertIn('cache-mode: objects', read('.github/workflows/demo.yml'))

    def test_board_jobs_have_their_own_name_and_no_matrix(self):
        # GitHub reports a skipped matrix job without the values of its matrix
        # (decision 0111).
        jobs = yaml.safe_load(read('.github/workflows/boards.yml'))['jobs']
        self.assertEqual(len({job['name'] for job in jobs.values()}), len(jobs))
        for name, job in jobs.items():
            self.assertNotIn('strategy', job, name)
            self.assertNotIn('${{', job['name'], name)

    def test_each_task_of_a_board_job_runs_after_a_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            mise = Path(directory) / 'mise'
            mise.write_text('#!/bin/sh\necho "$*" >> "$CALLS"\n[ "$2" != broken ]\n')
            mise.chmod(0o755)
            calls = Path(directory) / 'calls'
            for tasks, status in (('one -- --features two\nthree\n', 0), ('broken with-key\nthree', 1)):
                calls.write_text('')
                result = subprocess.run(
                    ['bash', 'tools/ci/run_tasks.sh'], cwd=ROOT, capture_output=True,
                    env=os.environ | {'PATH': f"{directory}:{os.environ['PATH']}",
                                      'CALLS': str(calls), 'TASKS': tasks})
                self.assertEqual(result.returncode, status, result.stderr)
                self.assertEqual(calls.read_text().splitlines(),
                                 [f'run {task}' for task in tasks.splitlines()])

    def test_espressif_emulator_jobs_use_pinned_tasks(self):
        emulators = {job['EMULATOR']: job['TASKS'] for job in board_jobs().values() if 'EMULATOR' in job}
        self.assertEqual(emulators, {
            'esp32s3': ['test:esp32-s3-qemu', 'test:esp32-s3-qemu-crash'],
            'esp32c3': ['test:esp32-c3-qemu', 'test:esp32-c3-qemu-panic'],
            'esp32c6': ['test:esp32-c6-qemu'],
        })
        job = ci_jobs()['esp32-s3-qemu']
        self.assertIn('timeout-minutes', job)
        for step in job['steps']:
            self.assertRegex(step['name'], r'^(Setup|Build|Validate|Report) \| ')
            self.assertNotIn('apt-get', step.get('run', ''))
            if 'run' in step:
                self.assertRegex(step['run'], r'^(mise run |bash tools/ci/run_tasks\.sh$)')
        mise = tomllib.loads(read('mise.toml'))
        for task in ('setup:espressif-rust', 'setup:espressif-emulator',
                     'build:esp32-s3-qemu', 'setup:espressif-riscv-emulator',
                     'build:esp32-c3-qemu', 'build:esp32-c6-qemu',
                     *(task.split()[0] for job in board_jobs().values() for task in job['TASKS'])):
            self.assertIn(task, mise['tasks'] | tomllib.loads(read('mise.ci.toml'))['tasks'])
        checkout = next(step for step in job['steps']
                        if step.get('uses', '').startswith('actions/checkout@'))
        self.assertIs(checkout['with'].get('persist-credentials'), False)
        for pin in ('esp_qemu_version', 'espflash_version', 'espup_version', 'esp_gcc_version'):
            self.assertNotIn('latest', mise['vars'][pin])

    def test_feature_removal_check_follows_the_wt32_sc01_manifest(self):
        task = 'check:wt32-sc01-feature-removal'
        run = tomllib.loads(read('mise.toml'))['tasks'][task]['run']
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            executable = directory / 'bash'
            arguments = directory / 'arguments'
            executable.write_text('#!/bin/sh\nprintf \'%s\\n\' "$*" >> "$BASH_ARGUMENTS"\n')
            executable.chmod(0o755)
            subprocess.run(['sh', '-c', run], check=True, cwd=ROOT, env=os.environ | {
                'PATH': f'{directory}:{os.environ["PATH"]}',
                'BASH_ARGUMENTS': str(arguments),
            })
            calls = arguments.read_text().splitlines()

        manifest = tomllib.loads(read('examples/boards/wt32-sc01/Cargo.toml'))
        board = manifest['target']['cfg(all(target_os = "none", target_arch = "xtensa"))']['dependencies']
        package = tomllib.loads(read('firmware/espressif/Cargo.toml'))
        shared = package['target'][
            'cfg(all(target_os = "none", any(target_arch = "xtensa", target_arch = "riscv32")))'
        ]['dependencies']
        defaults = set(manifest['features']['default'])
        # The chip features that the shared firmware does not select by itself.
        chip = {f'{name}/{feature}'
                for name in board.keys() & shared.keys()
                for feature in set(board[name].get('features', []))
                - set(shared[name].get('features', []))}
        # A change of the features that the board selects needs a new list.
        self.assertEqual(board['firmware']['features'], ['gpio', 'graphics'])
        combinations = []
        for call in calls:
            self.assertIn(' wt32-sc01 check --no-default-features --features ', call)
            features = set(call.rsplit(' ', 1)[1].split(','))
            self.assertLessEqual(chip | defaults, features)
            combinations.append({name for name in features - defaults if '/' not in name})
        self.assertCountEqual(combinations, [
            {'shell', *package['features']['graphics']}
            - {'terminal', 'application-failures', 'file-actions'},
            {'display'},
            {'graphics'},
        ])
        self.assertIn(task, board_jobs()['wt32-sc01-variants']['TASKS'])

    def test_every_board_binary_warns_on_unused_public_items(self):
        for manifest in sorted((ROOT / 'examples/boards').glob('*/Cargo.toml')):
            source = manifest.parent / 'src/main.rs'
            self.assertIn('#![warn(dead_code_pub_in_binary)]',
                          source.read_text(encoding='utf-8').splitlines(), source.parent.parent.name)

    def test_every_board_has_a_build_task_and_a_ci_job(self):
        boards = {path.parent.name for path in (ROOT / 'examples/boards').glob('*/Cargo.toml')}
        mise = tomllib.loads(read('mise.toml'))
        for board in boards:
            self.assertIn(f'build:{board}', mise['tasks'])
        jobs = ci_jobs()
        # The job of a board has its name.
        self.assertLessEqual(boards, set(jobs))
        for name, job in board_jobs().items():
            self.assertIn(job['BOARD'], boards, name)
            for task in job['TASKS']:
                self.assertTrue(task.split(':')[1].startswith((job['BOARD'], 'espressif-firmware')), task)

    def test_raspberry_pi_tasks_share_one_rust_toolchain_request(self):
        mise = tomllib.loads(read('mise.toml'))
        for name in ('build:raspberry-pi-pico-2-w', 'release:raspberry-pi-pico-2-w-image',
                     'check:raspberry-pi-pico-2-w-optional-features'):
            self.assertEqual(mise['tasks'][name]['extends'], 'cortex-m-rust')
        rust = mise['task_templates']['cortex-m-rust']['tools']['rust']
        self.assertIn('llvm-tools', rust['components'])
        self.assertIn('thumbv8m.main-none-eabihf', rust['targets'])
        commands = [step.get('run') for step in ci_jobs()['raspberry-pi-pico-2-w']['steps']]
        self.assertIn('mise run release:raspberry-pi-pico-2-w-image', commands)

    def test_xila_checkouts_use_locked_revisions(self):
        # Checkouts of Core, Applications and package_manager follow Cargo.lock
        # (`ci:locked-revisions`) instead of hard-coding commits that drift.
        checkout = re.compile(
            r'repository: xila-project/(core|applications|package_manager)\n(?:\s+[a-z-]+: .*\n)*?\s+ref: (.*)')
        for path in sorted((ROOT / '.github/workflows').glob('*.yml')):
            workflow = path.read_text()
            triggers = workflow.split('\njobs:', 1)[0]
            if not any(event in triggers for event in ('pull_request', 'push:', 'workflow_dispatch', 'workflow_run', 'schedule')):
                continue  # Reusable workflow: the trusted caller supplies its refs.
            for repository, ref in checkout.findall(workflow):
                self.assertEqual(ref.strip(), '${{ steps.locked.outputs.%s }}' % repository, f'{path.name}: {repository}')
            if 'steps.locked.outputs.' in workflow:
                self.assertIn('run: mise run ci:locked-revisions', workflow, path.name)

    def test_cross_repository_workflow_uses_explicit_refs_and_checks_identity(self):
        workflow = read('.github/workflows/integration.yml')
        for token in ('local_overrides.py',
                      'cargo metadata', 'cargo tree', 'package_seed_check.py'):
            self.assertIn(token, workflow)
        self.assertIn('assert not bad', workflow)
        # Default checkouts follow the commits Platforms locks, not hard-coded SHAs.
        self.assertIn('run: mise run ci:locked-revisions', workflow)
        task = tomllib.loads(read('mise.ci.toml'))['tasks']['ci:locked-revisions']['run']
        self.assertIn('locked_revision.py "$repository" "$repository"', task)
        # No caller-supplied refs: checked-out code always comes from the locked commits.
        self.assertNotIn('inputs.', workflow)
        for repository, ref in (('core', 'steps.locked.outputs.core'),
                                ('applications', 'steps.locked.outputs.applications'),
                                ('package_manager', 'steps.locked.outputs.package_manager')):
            self.assertIn('ref: ${{ ' + ref + ' }}', workflow, repository)
        self.assertLess(workflow.index('Resolve locked Xila revisions'), workflow.index('repository: xila-project/core'))
        self.assertIn('mise run ci:integration-build-applications', workflow)
        tasks = tomllib.loads(read('mise.ci.toml'))
        build = tasks['tasks']['ci:integration-build-applications']
        self.assertIn('wasm32-wasip1', build['tools']['rust']['targets'])
        self.assertIn('--profile release-wasm', build['run'])
        self.assertIn('wasm32-wasip1/release-wasm', workflow)

    def test_guest_builds_are_size_optimized_like_released_bundles(self):
        tasks = tomllib.loads(read('mise.ci.toml'))
        for name in ('ci:build-applications', 'ci:integration-build-applications'):
            task = tasks['tasks'][name]
            self.assertEqual(task['tools']['aqua:WebAssembly/binaryen'], '{{ vars.binaryen_version }}', name)
            self.assertIn('bash tools/optimize_wasm.sh', task['run'], name)
            self.assertLess(task['run'].index('cargo build'), task['run'].index('optimize_wasm.sh'), name)
        script = read('tools/optimize_wasm.sh')
        proposals = sorted(flag for flag in script.split() if flag.startswith('--enable-'))
        # Exactly the proposals Applications' host engine enables.
        self.assertEqual(proposals, sorted([
            '--enable-bulk-memory', '--enable-custom-page-sizes', '--enable-extended-const',
            '--enable-multivalue', '--enable-mutable-globals', '--enable-nontrapping-float-to-int',
            '--enable-reference-types', '--enable-sign-ext', '--enable-tail-call']))
        self.assertIn('-Oz', script.split())

    def test_profiles_are_explicit_and_both_seed_weather(self):
        profiles = ROOT / 'tools/fs_image/profiles'
        native = (profiles / 'native.txt').read_text().splitlines()
        browser = (profiles / 'browser.txt').read_text().splitlines()
        self.assertEqual(native, ['calculator', 'clock', 'digits', 'hardware_lab', 'pixel_painter', 'serpent', 'story_writer', 'synth', 'text_editor', 'tile_merge', 'weather'])
        # The page of the browser demonstration answers the requests of Dashboard.
        self.assertEqual(browser, sorted([*native, 'dashboard']))

    def test_espressif_boot_workflow_is_advisory_and_filtered(self):
        workflow = yaml.safe_load(read('.github/workflows/espressif-boot.yml'))
        # YAML 1.1 reads the key `on` as `true`.
        triggers = workflow[True]
        paths = triggers['pull_request']['paths']
        for expected in (
            'examples/boards/wt32-sc01-plus/bootloader/**',
            'examples/boards/wt32-sc01-plus/bootloader.bin',
            'examples/boards/wt32-sc01-plus/layout.toml',
            'examples/boards/wt32-sc01-plus/manifest*.toml',
            'tools/dev/build_espressif_bootloader.sh',
            'examples/boards/*-generic/bootloader/**',
            'examples/boards/*-generic/bootloader.bin',
            'examples/boards/*-generic/layout.toml',
            'tools/dev/espressif_bootloader/**',
            'tools/dev/espressif_boot.py',
            'tools/dev/espressif_rollback.py',
            'mise.toml',
            '.github/workflows/espressif-boot.yml',
        ):
            self.assertIn(expected, paths)
        self.assertIn('schedule', triggers)
        self.assertIn('workflow_dispatch', triggers)
        self.assertEqual(workflow['permissions'], {'contents': 'read'})
        jobs = workflow['jobs']
        self.assertEqual(set(jobs), {'bootloader', 'rollback', 'generic'})
        self.assertFalse({job['name'] for job in jobs.values()} & {*PULL_REQUEST_CHECKS, *QUEUE_CHECKS})
        for name, job in jobs.items():
            self.assertIn('timeout-minutes', job, name)
            checkout = next(step for step in job['steps']
                            if step.get('uses', '').startswith('actions/checkout@'))
            self.assertIs(checkout['with'].get('persist-credentials'), False, name)
            for step in job['steps']:
                self.assertRegex(step['name'], r'^(Setup|Validate|Test|Report) \| ')
                self.assertNotIn('apt-get', step.get('run', ''), step['name'])
        self.assertIn('mise run check:espressif-bootloaders',
                      [step.get('run') for step in jobs['bootloader']['steps']])
        self.assertIn('mise run test:wt32-sc01-plus-rollback',
                      [step.get('run') for step in jobs['rollback']['steps']])
        self.assertIn('mise run test:generic-boards-qemu',
                      [step.get('run') for step in jobs['generic']['steps']])
        mise = tomllib.loads(read('mise.toml'))
        for task in ('check:espressif-bootloaders', 'test:wt32-sc01-plus-rollback',
                     'test:generic-boards-qemu'):
            self.assertIn(task, mise['tasks'])
        for pin in ('esp_idf_version', 'esp_idf_commit', 'esp_qemu_version', 'espflash_version'):
            self.assertNotIn('latest', mise['vars'][pin])


if __name__ == '__main__':
    unittest.main()
