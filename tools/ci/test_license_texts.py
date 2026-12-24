"""Tests for the license texts of the board releases."""

import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import unittest

import license_texts


def write(root, files):
    for name, text in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    return root


def component(name, version="1.0.0", expression=None):
    value = {"name": name, "version": version, "bom-ref": f"cargo:{name}@{version}"}
    if expression:
        value["licenses"] = [{"expression": expression}]
    return value


def render(components, sources, exceptions=None):
    return license_texts.render("demo", "a" * 40, components, sources, exceptions or {})


class Directory(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)


class Sources(Directory):
    def test_takes_license_and_notice_files_but_no_source_file(self):
        write(self.root, {
            "LICENSE-MIT": "mit", "LICENCES.md": "all", "NOTICE": "notice",
            "license.rs": "code", "README.md": "readme", "tests/LICENSE": "test",
        })
        texts, complete = license_texts.source_texts(self.root, self.root)
        self.assertEqual([name for name, _ in texts], ["LICENCES.md", "LICENSE-MIT", "NOTICE"])
        self.assertTrue(complete)

    def test_goes_up_to_the_repository_for_a_package_without_files(self):
        write(self.root, {"LICENSE": "outside", "repository/LICENSE": "inside",
                          "repository/crates/demo/Cargo.toml": ""})
        package = self.root / "repository/crates/demo"
        texts, complete = license_texts.source_texts(package, self.root / "repository")
        self.assertEqual(texts, [("LICENSE of the repository", "inside")])
        self.assertTrue(complete)
        self.assertEqual(license_texts.source_texts(package, package), ([], False))

    def test_a_text_of_a_subdirectory_does_not_cover_the_component(self):
        write(self.root, {"theme/LICENSE": "theme", "library/LICENSE": "library"})
        texts, complete = license_texts.source_texts(
            self.root, self.root, excluded=[self.root / "library"],
        )
        self.assertEqual(texts, [("theme/LICENSE", "theme")])
        self.assertFalse(complete)

    def test_takes_the_declared_license_file(self):
        write(self.root, {"terms.txt": "terms"})
        self.assertEqual(
            license_texts.source_texts(self.root, self.root, "terms.txt"),
            ([("terms.txt", "terms")], True),
        )

    def test_finds_the_root_of_a_repository(self):
        checkout = self.root / "git/checkouts/demo-1234/abcdef0"
        self.assertEqual(
            license_texts.repository_root(checkout / "crates/demo", "git+https://x", self.root),
            checkout,
        )
        self.assertEqual(license_texts.repository_root(checkout, None, self.root), self.root)
        self.assertEqual(
            license_texts.repository_root(checkout, "registry+https://x", self.root), checkout,
        )


class Bundles(unittest.TestCase):
    def bundle(self, files):
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode="w") as archive:
            for name, text in files.items():
                member = tarfile.TarInfo(name)
                member.size = len(text.encode())
                archive.addfile(member, io.BytesIO(text.encode()))
        data = stream.getvalue()
        application = {
            "hashes": [{"alg": "SHA-256", "content": hashlib.sha256(data).hexdigest()}],
            "externalReferences": [{"url": "https://example.invalid/demo.xpk"}],
        }
        return application, data

    def test_reads_the_files_and_the_expression_of_a_bundle(self):
        application, data = self.bundle({
            ".xila/manifest.json": '{"metadata": {"license": "Apache-2.0"}}',
            "data/LICENSE-model.txt": "model",
        })
        self.assertEqual(
            license_texts.bundle_texts(application, lambda _: data),
            ([("data/LICENSE-model.txt", "model")], False, "Apache-2.0"),
        )

    def test_rejects_a_bundle_with_another_digest(self):
        application, data = self.bundle({"LICENSE": "text"})
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            license_texts.bundle_texts(application, lambda _: data + b"\0")


class StandardLibrary(Directory):
    def test_reads_the_notices_of_the_toolchain(self):
        write(self.root / "share/doc/rust", {
            "COPYRIGHT-library.html": (
                "<h2>In-tree files</h2><p><b>License:</b> Apache-2.0 OR MIT</p>"
                '<h2 id="out-of-tree-dependencies">Out-of-tree dependencies</h2>'
                "<h3>📦 demo-1.0.0</h3><details><summary><code>LICENSE</code></summary>"
                "<pre>demo &#38; terms</pre></details>"
            ),
            "licenses/Apache-2.0.txt": "apache", "licenses/MIT.txt": "mit",
        })
        texts, complete = license_texts.standard_library_texts(self.root)
        self.assertTrue(complete)
        self.assertEqual(texts[1:], [
            ("licenses/Apache-2.0.txt", "apache"), ("licenses/MIT.txt", "mit"),
            ("demo-1.0.0/LICENSE", "demo & terms"),
        ])
        self.assertIn("Apache-2.0 OR MIT", texts[0][1])

    def test_has_no_text_without_the_notices(self):
        self.assertEqual(license_texts.standard_library_texts(self.root), ([], False))


class Document(unittest.TestCase):
    COMPONENTS = [component("zeta", expression="MIT"), component("alpha")]
    SOURCES = {
        "cargo:alpha@1.0.0": ([("LICENSE", "same text\n")], True),
        "cargo:zeta@1.0.0": ([("COPYING", "same text  \r\n\r\n")], True),
    }

    def test_writes_equal_texts_one_time_with_their_components(self):
        document = render(self.COMPONENTS, self.SOURCES)
        self.assertEqual(document.count("same text"), 1)
        self.assertIn("alpha 1.0.0: not declared\nzeta 1.0.0: MIT\n", document)
        self.assertIn("    alpha 1.0.0 (LICENSE)\n    zeta 1.0.0 (COPYING)\n", document)
        self.assertEqual(document, render(self.COMPONENTS[::-1], self.SOURCES))

    def test_fails_for_a_component_without_a_text(self):
        with self.assertRaisesRegex(ValueError, "no license text for: beta 1.0.0, gamma 1.0.0"):
            render([component("gamma"), component("beta")], {})

    def test_lists_an_excepted_component_with_the_reason(self):
        document = render([component("beta")], {}, {"The package has no file.": ["beta"]})
        self.assertIn("beta 1.0.0: not declared\n    The package has no file.\n", document)

    def test_every_exception_is_named_once(self):
        names = [name for group in license_texts.EXCEPTIONS.values() for name in group]
        self.assertEqual(len(names), len(set(names)))


class Copies(unittest.TestCase):
    def test_a_copy_covers_a_component_whose_source_holds_no_text(self):
        output = render([component("embassy-sync")], {}, {})
        self.assertIn("copy of https://github.com/embassy-rs/embassy/blob/", output)
        self.assertIn("Components without a license text of their own (0)", output)

    def test_another_version_of_a_crate_with_libraries_stops_the_release(self):
        name, version = "esp-rom-sys", license_texts.CHECKED_VERSIONS["esp-rom-sys"]
        render([component(name, version)], {}, {})
        with self.assertRaisesRegex(ValueError, "checked for " + version):
            render([component(name, "9.0.0")], {}, {})

    def test_each_copy_is_a_file_and_no_component_is_also_an_exception(self):
        excepted = {name for names in license_texts.EXCEPTIONS.values() for name in names}
        files = set()
        for file, (address, names) in license_texts.COPIES.items():
            self.assertTrue((license_texts.COPIES_DIRECTORY / file).is_file(), file)
            self.assertTrue(address.startswith("https://github.com/"), address)
            self.assertFalse(excepted & set(names.split()), file)
            files.add(file)
        self.assertEqual(files, {path.name for path in license_texts.COPIES_DIRECTORY.iterdir()})


if __name__ == "__main__":
    unittest.main()
