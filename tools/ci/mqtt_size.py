"""Report flash and static RAM for the WT32-SC01 Plus MQTT comparison."""

import os

from size_report import ROOT, elf_section_sizes


def sizes(variant):
    elf = ROOT / "target/espressif-emulator" / f"wt32-sc01-plus-mqtt-{variant}.elf"
    sections = elf_section_sizes(elf)
    flash = sections["text"] + sections["rodata"] + sections["data"]
    static_ram = sections["data"] + sections["bss"] + sections["ram_code"]
    return flash, static_ram


def main():
    before_flash, before_ram = sizes("baseline")
    after_flash, after_ram = sizes("enabled")
    report = "\n".join((
        "| Metric | MQTT disabled (bytes) | MQTT enabled (bytes) | Difference (bytes) |",
        "| --- | ---: | ---: | ---: |",
        f"| Flash | {before_flash} | {after_flash} | {after_flash - before_flash:+} |",
        f"| Static RAM | {before_ram} | {after_ram} | {after_ram - before_ram:+} |",
    ))
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as file:
            file.write(f"{report}\n")


if __name__ == "__main__":
    main()
