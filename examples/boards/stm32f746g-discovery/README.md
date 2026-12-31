# STM32F746G-DISCO

Xila on the STM32F746G-DISCO board (STM32F746NG, Cortex-M7 at 216 MHz): a
headless system behind the virtual serial port of the ST-LINK.

**No test on hardware exists yet.** CI runs the firmware in
[Renode](https://renode.io), which does not check the clocks, the SDRAM timing,
the flash timing or the caches. See
[Platforms #465](https://github.com/xila-project/platforms/issues/465) for the
checks on a board.

| Resource | Use |
|---|---|
| Internal flash, 1 MiB | Firmware |
| QSPI flash, 16 MiB | Root file system (LittleFS); the last 1 MiB is the code store with the `code_store` feature |
| Internal SRAM, 320 KiB | A 32 KiB stack at the bottom, then static data and heap |
| SDRAM, 8 MiB | Second heap region, for allocations of 4 KiB or more |
| USART1, ST-LINK virtual serial port | Console and log, 115,200 baud, 8N1 |
| RNG | `/devices/random/source` |

The firmware has no display or touch driver yet
([Platforms #464](https://github.com/xila-project/platforms/issues/464)). It has
no network, audio or expansion header driver yet
([Platforms #466](https://github.com/xila-project/platforms/issues/466)).

## Build

```sh
mise run release:stm32f746g-discovery-image
```

The task writes `target/release-artifacts/stm32f746g-discovery.elf` and
`stm32f746g-discovery.bin`. The CI job uploads the same two files.

## Flash

Connect the ST-LINK USB connector (CN14). Use one of these tools.

With [probe-rs](https://probe.rs):

```sh
mise run flash:stm32f746g-discovery
```

The task builds the firmware, writes it with `probe-rs` and resets the board.
`cargo run` cannot flash this board: the target has no Cargo runner.

With STM32CubeProgrammer:

```sh
STM32_Programmer_CLI -c port=SWD mode=UR reset=HWrst \
  -w target/release-artifacts/stm32f746g-discovery.bin 0x08000000 -v -rst
```

Then open the serial port, for example `picocom -b 115200 /dev/ttyACM0`, and
press the black reset button.

## First start

The first start formats the QSPI flash. The data that the factory demonstration
stores there is lost. The shell then creates the first account: choose a user
name, enter a password and confirm it. A later firmware write keeps the file
system.

## Storage at boot

The firmware formats the QSPI flash only when it is blank: the mount finds no
valid LittleFS metadata, and neither of the first two blocks holds the LittleFS
superblock magic. In every other case the firmware does not format the flash.
The mount can still compact a long directory log (Core decision 0477). The boot
then stops, and the console repeats this message every 10 seconds:

```text
Cannot mount the storage (...). The boot stops and does not change the storage. A different firmware version wrote it, or it is damaged. To keep its data, write only the firmware that wrote it, as an update. A full installation or an erase deletes all its data
```

After a read error, the message tells you to keep the storage: its data can be
intact.

To keep the files, flash the firmware version that wrote them again.

To start again without them, [erase the storage](#erase-the-storage). The rule is in
[0055](../../../documentation/decisions/0055-format-only-blank-storage.md).

## Erase the storage

**Caution: you lose all the data of the storage**, also the accounts and the
programs of the code store.

**No person has run these procedures on a board yet**
([Platforms #465](https://github.com/xila-project/platforms/issues/465)).

The procedures erase only the start of the QSPI flash. The next start then finds
no LittleFS magic, and formats the storage. With the `code_store` feature, it
also erases the journal of the code store. The firmware in the internal flash
does not change.

`probe-rs erase` and `probe-rs download` cannot do this: the
[probe-rs description of this chip](https://github.com/probe-rs/probe-rs/blob/v0.32.0/probe-rs/targets/STM32F7_Series.yaml)
(version 0.32.0) has no memory region for the QSPI flash. `probe-rs erase`
erases other memory, which includes the firmware.

### With OpenOCD

Use [OpenOCD](https://openocd.org) 0.12.0 or later. Its
[board file](https://github.com/openocd-org/openocd/blob/v0.12.0/tcl/board/stm32f746g-disco.cfg)
sets up the QSPI flash, and its
[`stmqspi` driver](https://openocd.org/doc/html/Flash-Commands.html)
identifies the flash chip.

1. Connect the ST-LINK USB connector (CN14).
2. Copy the storage to a file, if you want to keep its data:

   ```sh
   openocd -f board/stm32f746g-disco.cfg \
     -c "init; reset init; flash probe stm32f7x.qspi" \
     -c "flash read_bank stm32f7x.qspi storage.bin; reset run; shutdown"
   ```

3. Make sure that `storage.bin` has 16,777,216 bytes.
4. Erase the first sector (64 KiB):

   ```sh
   openocd -f board/stm32f746g-disco.cfg \
     -c "init; reset init; flash probe stm32f7x.qspi" \
     -c "flash erase_sector stm32f7x.qspi 0 0; reset run; shutdown"
   ```

`storage.bin` is a raw copy of the flash, not a set of files. To put it back,
erase all sectors and write it. Then write the firmware that used this storage.

```sh
openocd -f board/stm32f746g-disco.cfg \
  -c "init; reset init; flash probe stm32f7x.qspi" \
  -c "flash erase_sector stm32f7x.qspi 0 last" \
  -c "flash write_bank stm32f7x.qspi storage.bin; reset run; shutdown"
```

### With STM32CubeProgrammer

This tool needs an external loader for the flash chip. The loader for the
N25Q128A is `N25Q128A_STM32F746G-DISCO.stldr`, in the `bin/ExternalLoader`
directory of the tool. Some later boards have a different chip and need a
different loader, as
[a user reports](https://community.st.com/stm32-mcus-boards-and-hardware-tools-26/solved-i-cannot-flash-and-use-the-qspi-w25q128j-chip-on-the-new-stm32f746g-disco-version-c03-141871)
for board revision C03 (Winbond W25Q128JV). The options are in
[UM2237](https://www.st.com/resource/en/user_manual/um2237-stm32cubeprogrammer-software-description-stmicroelectronics.pdf).

Set `LOADER` to the path of the loader. To copy the storage first:

```sh
STM32_Programmer_CLI -c port=SWD mode=UR reset=HWrst -el "$LOADER" \
  -u 0x90000000 0x1000000 storage.bin
```

To erase the start of the storage, write 8 KiB of `0xFF` bytes. The tool erases
the sectors before it writes them. The first command makes the file on Linux
and macOS.

```sh
head -c 8192 /dev/zero | tr '\0' '\377' > blank.bin
STM32_Programmer_CLI -c port=SWD mode=UR reset=HWrst -el "$LOADER" \
  -w blank.bin 0x90000000 -v -rst
```

## Features

| Feature | Default | Effect |
|---|---|---|
| `sdram` | On | Adds the SDRAM to the heap |
| `watchdog` | Off | Starts the independent watchdog with a 30 s period |
| `code_store` | Off | Keeps the last 1 MiB of the QSPI flash for programs that run from the flash |
| `test-code-store` | Off | Test only: installs a program in the code store and runs it |
| `test-stack-overflow` | Off | Test only: overflows the main stack at the start |

The watchdog runs from the internal low speed oscillator, so the real period is
between 20 s and 56 s. Build with it:

```sh
mise run build:stm32f746g-discovery -- --features watchdog
```

### Code store

With `code_store`, the root file system has 15 MiB. The firmware does not change the
size of an existing file system:

- A board that started without this feature stops at the mount and keeps its files.
  Write the firmware without the feature again to read them.
- A board that started with this feature stops in the same way without it.

To change the feature on a board, first copy the files to a computer. Then
[erase the storage](#erase-the-storage), which deletes all files.

The store holds no program yet: the package manager does not install native programs.

A stored program that uses the software development kit holds the address of one
function of the firmware. `build.rs` keeps this function at `0x08000200`, after the
vector table, in a space of 32 bytes. Link the programs with
`XILA_CURRENT_STARTUP=0x08000201`. After a change of this address, link all the
programs again
([Core decision 0411](https://github.com/xila-project/core/blob/main/documentation/decisions/0411-give-the-startup-accessor-a-fixed-address.md)).

## Test in Renode

```sh
mise run test:stm32f746g-discovery-renode
```

The task builds the firmware, installs the pinned Renode and runs
[`tools/dev/renode_smoke.py`](../../../tools/dev/renode_smoke.py): first boot,
account creation, file write, reboot, login and file read. The logs are in
`target/renode/stm32f746g-discovery`. The platform description and the script
are in [`tools/dev/renode`](../../../tools/dev/renode).

### Code store in Renode

```sh
mise run test:stm32f746g-discovery-code-store
```

The task needs `clang`. It links the C test program of Core at the address of the
first image in the store and with the fixed address of the startup function. It builds
the firmware with the `test-code-store` feature. The firmware refuses the program if
the startup function is at another address.
The first start writes one half of the program and resets the board. The next start
installs the program and runs it from the flash. While the program is suspended, the
firmware copies it to a second place in the store and to a file. The test then does
the check of the previous section: the last start finds the program again. The logs
are in `target/renode/stm32f746g-discovery-code-store`.

## Stack guard

The 32 KiB main stack takes the bottom of the SRAM, from `0x20000000` to
`0x20008000`, and grows down. The static data and the heap are above it. The
memory protection unit forbids every access to the 32 KiB of reserved addresses
below the SRAM. A stack overflow therefore causes a fault at the first write
below the SRAM, for any stack frame smaller than 32 KiB. The fault is a memory
management fault, or a hard fault when interrupts are masked, for example in a
critical section. The fault handler moves the stack pointer back to the top of
the main stack, then prints this report and resets the board:

```text
Xila panic: memory management fault: main stack overflow (access at 0x1fffff98)
```

The guard does not cover the coroutine stacks, which are in the heap
([Platforms #496](https://github.com/xila-project/platforms/issues/496)).

```sh
mise run test:stm32f746g-discovery-stack-guard
```

The task builds the firmware with the `test-stack-overflow` feature and checks
in Renode that the overflow faults in the guard. The logs are in
`target/renode/stm32f746g-discovery-stack-guard`.

## Design decisions

- [0054. STM32F746G-DISCO: storage, memory and emulator](../../../documentation/decisions/0054-stm32f746g-discovery.md)
- [0096. Run programs from the QSPI flash of the STM32F746G-DISCO](../../../documentation/decisions/0096-run-programs-from-the-qspi-flash.md)
