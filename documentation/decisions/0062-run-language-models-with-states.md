# 0062. Run language models with states

- Status: Accepted
- Date: 2026-12-14
- Source: Recorded (https://github.com/xila-project/applications/issues/512)
- Crates: `xila-drivers-shared`, `xila-firmware-espressif`, the WT32 board crates
- Review trigger: nanoglia pairs states by name itself, nanoglia gates its larger loader and hybrid fully connected kernel behind Cargo features (platforms#510), the classic WT32-SC01 gets a larger storage partition, a board without PSRAM must run a language model, or the loader stops copying the model (#417)

## Context

The Story Writer application (applications#512) runs stories260K, a language
model of 260 thousand parameters, through the loader node. Each step reads and
updates ten key and value caches of 16 KiB. Core decision 0373 adds the load flag
`STATES_BY_NAME`. nanoglia holds states only when the caller gives pairs of input
and output indices.

## Decision

The nanoglia loader pairs the inputs and outputs by name with a first load that
it drops, then loads the graph with the pairs as states. The Cargo feature
`neural-network-states` gates this code. `neural-network-language-model` adds the
states and the operators of nanoglia's `tools/llm-export` recipe. The ESP32
firmware feature of the same name also raises the loader limit from 256 KiB to
1 MiB. The WT32-SC01 Plus enables it by default: it has PSRAM, and its
application partition keeps more than 1 MiB free with it. The classic
WT32-SC01 leaves it off by default. It also has PSRAM, but the feature adds
about 73 KB of flash, and its 832 KiB storage partition cannot hold the Story
Writer package (about 565 KB) beside the other packages. Platforms uses
nanoglia 0.4, the first release with states.

## Impact on the design priorities

- RAM: about 850 KB while the model is open and 1 MB during the load. Only boards
  with PSRAM can run the model. Nothing is allocated before an application loads
  a model.
- Flash memory: measured on 2026-12-14 with the pinned Espressif Rust 1.100.0.0
  toolchain, nanoglia 0.4.0 and Core patched to the head of core#1247, as the
  sum of `.text`, `.rodata` and `.data` of the firmware ELF
  (`tools/dev/build_espressif_image.sh ... elf`, `tools/ci/size_report.py`).
  The feature adds 68,300 bytes on the WT32-SC01 Plus (2,753,621 to 2,821,921)
  and 72,968 bytes on the WT32-SC01 (2,047,305 to 2,120,273). Static RAM grows
  by 72 bytes on the WT32-SC01 Plus and does not change on the WT32-SC01.
  Boards that do not enable the feature link none of the states code and none
  of the language model operators. But the move from nanoglia 0.3 to 0.4 adds
  flash on every board that links the nanoglia backend, also with the feature
  off: the graph loader is larger, and the new hybrid fully connected kernel is
  not gated by a Cargo feature. On the WT32-SC01 with its default features, the
  firmware grows from 2,021,805 bytes (`main` at `33c1ba79`, nanoglia 0.3) to
  2,047,305 bytes (+25,500); on the WT32-SC01 Plus with the feature off, from
  2,730,921 to 2,753,621 bytes (+22,700). An earlier measurement on an older
  `main` gave +28,372 bytes on the WT32-SC01. This cost is accepted for now;
  platforms#510 tracks the option to gate these parts behind Cargo features in
  nanoglia.
- CPU time: the load prepares the graph twice. The caches are not copied between
  steps.
- Security and stability: the loader limit stays a hard bound on the staged model.
- Maintainability: one more feature and about 60 lines in the backend.

## Alternatives that were rejected

- Parse the tensor names with `nanoglia-tflite`: one more dependency and more
  flash for a one-time step.
- Let the application give the pairs as indices: more interface in Core
  (decision 0373 lists it).
- Raise the loader limit without a feature: the limit bounds the staging buffer
  on boards that never run such a model.
