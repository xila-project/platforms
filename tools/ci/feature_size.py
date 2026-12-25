"""Report flash and static RAM for the firmware feature comparisons."""

import argparse
import os

from size_report import ROOT, elf_section_sizes


def sizes(elf):
    sections = elf_section_sizes(elf, extra_sections=(".rtc_fast.persistent",))
    # Code that runs from RAM also has an initial copy in flash.
    flash = sections["text"] + sections["rodata"] + sections["data"] + sections["ram_code"]
    static_ram = sections["data"] + sections["bss"] + sections["ram_code"]
    return flash, static_ram, sections[".rtc_fast.persistent"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("feature", choices=["mqtt", "services", "sensor-node"])
    feature = parser.parse_args().feature
    # The baseline of the development board is the image of its release.
    board, baseline = (
        ("esp32-s3-generic", "esp32-s3-generic.elf")
        if feature == "sensor-node"
        else ("wt32-sc01-plus", f"wt32-sc01-plus-{feature}-baseline.elf")
    )
    directory = ROOT / "target/espressif-emulator"
    before_flash, before_ram, before_retained = sizes(directory / baseline)
    after_flash, after_ram, after_retained = sizes(directory / f"{board}-{feature}-enabled.elf")
    report = "\n".join((
        f"| Metric | `{feature}` disabled (bytes) | `{feature}` enabled (bytes) | Difference (bytes) |",
        "| --- | ---: | ---: | ---: |",
        f"| Flash payload | {before_flash} | {after_flash} | {after_flash - before_flash:+} |",
        f"| Static RAM | {before_ram} | {after_ram} | {after_ram - before_ram:+} |",
        f"| Retained RAM | {before_retained} | {after_retained} | {after_retained - before_retained:+} |",
    ))
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as file:
            file.write(f"{report}\n")


if __name__ == "__main__":
    main()
