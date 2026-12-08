"""Tests of the board stack report."""

import struct
import unittest

import stack_report


def entry(address, size_bytes):
    return struct.pack("<I", address) + bytes(size_bytes)


class Inputs(unittest.TestCase):
    def test_stack_sizes_decode_leb128_and_skip_discarded_functions(self):
        section = entry(0x1001, [8]) + entry(0x2000, [0xF0, 0x04]) + entry(0, [0x7F])
        self.assertEqual(stack_report.parse_stack_sizes(section), {0x1000: 8, 0x2000: 624})

    def test_stack_usage_keeps_the_smallest_frame_of_a_repeated_name(self):
        clang = "littlefs/lfs.c:6010:lfs_mount\t136\tstatic\n"
        gcc = "/source/lv.c:12:6:helper\t48\tstatic\n/source/other.c:3:6:helper\t32\tstatic\n"
        self.assertEqual(
            stack_report.parse_stack_usage([clang, gcc]), {"lfs_mount": 136, "helper": 32}
        )

    def test_c_clones_match_without_their_numbers(self):
        usage = stack_report.parse_stack_usage(["lfs.c:1:2:traverse.constprop\t224\tstatic\n"])
        self.assertEqual(usage[stack_report.c_name("traverse$constprop$0")], 224)
        self.assertEqual(stack_report.c_name("a.part.0.isra.1"), "a.part.isra")

    def test_symbols_keep_code_and_skip_labels(self):
        text = (
            "00001000 00000010 T main\n"
            "00001000 t $t\n"
            "00001010 00000008 t <a::B as c::D>::poll\n"
            "00002000 00000004 D value\n"
            "00001018 t .Ltmp1\n"
        )
        self.assertEqual(
            stack_report.parse_symbols(text),
            {0x1000: (16, "main"), 0x1010: (8, "<a::B as c::D>::poll")},
        )

    def test_arm_calls_tail_calls_and_indirect_calls(self):
        functions = {0x1000: (16, "a"), 0x1010: (8, "b"), 0x1018: (8, "c")}
        text = (
            "    1000:      \tbl\t0x1010 <b>          @ imm = #0x8\n"
            "    1004:      \tbne\t0x1000 <a>         @ imm = #-0x8\n"
            "    1006:      \tbx\tlr\n"
            "    1010:      \tblx\tr3\n"
            "    1012:      \tb.w\t0x1018 <c>         @ imm = #0x2\n"
            "    1018:      \tbx\tr12\n"
        )
        self.assertEqual(
            stack_report.parse_calls(text, functions, "arm"),
            {
                0x1000: ({0x1010}, set(), False),
                0x1010: (set(), {0x1018}, True),
                0x1018: (set(), set(), True),
            },
        )

    def test_xtensa_calls_through_a_literal_are_direct(self):
        functions = {0x1000: (32, "a"), 0x2000: (8, "b"), 0x3000: (8, "c")}
        text = (
            "    1000:\tentry\ta1, 32\n"
            "    1003:\tl32r\ta8, 800 <_literal+0x4> (2000 <b>)\n"
            "    1006:\tcallx8\ta8\n"
            "    1009:\tcall8\t3000 <c>\n"
            "    100c:\tl32r\ta9, 804 <_literal+0x8> (3ffb0000 <value>)\n"
            "    100f:\tcallx8\ta9\n"
            "    2000:\tj\t3000 <c>\n"
        )
        self.assertEqual(
            stack_report.parse_calls(text, functions, "xtensa"),
            {
                0x1000: ({0x2000, 0x3000}, set(), True),
                0x2000: (set(), {0x3000}, False),
                0x3000: (set(), set(), False),
            },
        )


    def test_xtensa_forgets_a_literal_that_something_overwrites(self):
        functions = {0x1000: (64, "a"), 0x2000: (8, "b")}
        load = "l32r\ta8, 800 <_literal+0x4> (2000 <b>)"
        for between in ("l32i.n\ta8, a2, 0", "call8\t3000 <elsewhere>", "mov.n\ta8, a3"):
            with self.subTest(between=between):
                text = f"    1000:\t{load}\n    1003:\t{between}\n    1006:\tcallx8\ta8\n"
                self.assertEqual(
                    stack_report.parse_calls(text, functions, "xtensa")[0x1000], (set(), set(), True)
                )
        # A store reads the register, and a call keeps the registers below its window.
        for register, between in (("a8", "s32i.n\ta8, a1, 0"), ("a2", "call8\t3000 <elsewhere>")):
            with self.subTest(between=between):
                text = (
                    f"    1000:\t{load.replace('a8', register)}\n    1003:\t{between}\n"
                    f"    1006:\tcallx8\t{register}\n"
                )
                self.assertEqual(
                    stack_report.parse_calls(text, functions, "xtensa")[0x1000],
                    ({0x2000}, set(), False),
                )


class Chains(unittest.TestCase):
    def test_a_tail_call_does_not_keep_the_frame_of_the_caller(self):
        calls = {1: ({2}, {3}, False), 2: (set(), set(), False), 3: (set(), set(), False)}
        chains = stack_report.deepest_chains({1: 100, 2: 10, 3: 120}, calls)
        self.assertEqual(chains[1], (120, 3, False))

    def test_a_recursion_counts_once(self):
        calls = {1: ({2}, set(), False), 2: ({1, 3}, set(), False), 3: (set(), set(), False)}
        chains = stack_report.deepest_chains({1: 8, 2: 16, 3: 32}, calls)
        self.assertEqual(chains[1], (56, 2, True))
        self.assertEqual(stack_report.chain_of(chains, 1), [1, 2, 3])

    def test_a_long_chain_does_not_recurse_in_the_script(self):
        calls = {index: ({index + 1}, set(), False) for index in range(5000)}
        calls[5000] = (set(), set(), False)
        chains = stack_report.deepest_chains(dict.fromkeys(calls, 4), calls)
        self.assertEqual(chains[0][0], 4 * 5001)

    def test_the_report_starts_chains_where_no_direct_call_arrives(self):
        functions = {1: (4, "root"), 2: (4, "leaf"), 3: (4, "lfs_read")}
        calls = {1: ({2}, set(), True), 2: ({3}, set(), False), 3: (set(), set(), False)}
        report = stack_report.analyze(functions, {1: 200, 2: 8}, {"lfs_read": 64}, calls)
        self.assertEqual(report["indirect_callers"], 1)
        self.assertEqual([chain["bytes"] for chain in report["deepest_chains"]], [272])
        self.assertEqual(report["largest_frames"][1]["language"], "C")
        text = stack_report.markdown({"board": "test", **report})
        self.assertIn("not a safe maximum", text)
        self.assertIn("`root` (200)", text)
        self.assertIn("2 smaller (72)", text)

    def test_a_build_without_c_stack_usage_files_fails(self):
        calls = {1: (set(), set(), False)}
        with self.assertRaises(stack_report.StackError):
            stack_report.analyze({1: (4, "root")}, {1: 8}, {}, calls)


class Names(unittest.TestCase):
    def test_nested_generic_arguments_are_cut(self):
        self.assertEqual(stack_report.shorten("a::b::<c<d<e>>>::f"), "a::b::<c<..>>::f")
        self.assertEqual(stack_report.shorten("x::<fn() -> u8>"), "x::<fn() -> u8>")
