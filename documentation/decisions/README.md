# Design decisions

This folder holds one decision record per design decision of
this repository, as `NNNN-short-title.md`, numbered in date order. Each record
has a status, a date, a source (Recorded with a link, or Inferred from the code
and the history), the crates the decision concerns (`Crates:`), the event or
measurement that should make someone revisit it (`Review trigger:`), and the
sections Context, Decision, Impact on the design
priorities, Alternatives that were rejected, Consequences, References. The
README of every listed crate that has one links back to its records in a
Design decisions section. Write
records in ASD-STE100 Simplified Technical English: one idea per sentence, short
active sentences, present tense for facts, the same term for the same concept,
no em or en dashes, no unexplained abbreviations. Never rewrite an accepted
record: a change of decision is a new record that supersedes the old one, and
the old one gets "Superseded by NNNN". Record only decisions with a reason, not
descriptions of how code works; link to READMEs instead of copying them. Read
this folder before you change a design that a record covers, and add or
supersede a record when you make a design choice.

| Number | Title | Status | Date |
|---|---|---|---|
| 0001 | Repository layout: one driver crate per backend family | Accepted | 2026-10-27 |
| 0002 | Seed images: raw MBR disk with one LittleFS partition | Accepted | 2026-10-27 |
| 0003 | Browser demonstration published from Platforms Pages | Accepted | 2026-10-27 |
| 0004 | Docker runtime image: separate builder, non-root user | Accepted | 2026-10-27 |
| 0005 | CI installs native packages through mise; host tests use nextest | Accepted | 2026-10-28 |
| 0006 | Native UI work goes through the headless Debug transport | Accepted | 2026-10-28 |
| 0007 | Official seed images contain released, signed application bundles | Accepted | 2026-11-02 |
| 0008 | CI and releases run only locked or tagged revisions | Accepted | 2026-11-09 |
| 0009 | Nanoglia backend with a runtime model loader | Accepted | 2026-11-09 |
| 0010 | Nano 33 BLE flash and RAM layout behind the Arduino bootloader | Accepted | 2026-11-11 |
| 0011 | Device nodes and boot executables in memory, not in flash | Accepted | 2026-11-17 |
| 0012 | PSRAM joins the global heap on Espressif boards | Accepted | 2026-11-18 |
| 0013 | Browser example boots from memory disks by default | Accepted | 2026-11-18 |
| 0014 | Espressif QEMU fork as the CI emulator | Accepted | 2026-11-19 |
| 0015 | portable-atomic on chips without compare-and-swap | Accepted | 2026-11-19 |
| 0016 | Pointer drivers queue events so short taps are not lost | Accepted | 2026-11-20 |
| 0017 | One shared Espressif firmware crate and one crate per board | Accepted | 2026-11-22 |
| 0018 | Browser draw buffer: one bounded row tile | Accepted | 2026-11-22 |
| 0019 | Executable memory for native executables per target | Accepted | 2026-11-22 |
| 0020 | Host file system entry operations act on pinned directory handles | Accepted | 2026-11-22 |
| 0021 | No compare-and-set on PSRAM on Xtensa; cache erratum flags on ESP32 | Accepted | 2026-11-24 |
| 0022 | Boot directly into one startup application | Accepted | 2026-11-24 |
| 0023 | Time sources per platform: build date, time zone, SNTP, RTC | Accepted | 2026-11-26 |
| 0024 | Wasm memory growth allowance is set per board | Accepted | 2026-11-28 |
| 0025 | mold linker for host Linux builds | Accepted | 2026-11-28 |
