# System

`xila-system` starts a Xila product from its declaration. The product says what it
has. This crate knows how, and in which order, it starts. It has no driver, no chip
and no application, so it works for a computer and for a board.

```rust
System::new("Weather station", base)
    .devices([Device::new("/devices/sensors/temperature", sensor)])
    .accounts(Accounts::stored())
    .graphics(hardware::graphics)
    .programs([Program::new(DASHBOARD, Dashboard)])
    .execute(DASHBOARD, &["--full-screen"], "station")
    .run(task_manager)
    .await;
```

The documentation of the crate (`src/lib.rs`) gives the order of the start. The order
of the calls has no effect.

## What a product declares

| Call | Content | Without the call |
|---|---|---|
| `System::new` | The name and `Base`: storage, clock, console, random numbers | The compiler refuses the product |
| `devices` | Device files, with their group and permissions. `Device::power` ends a shutdown | Only the standard devices |
| `accounts` | The accounts of the storage. On a new storage, the first login makes the first account | Only `root` exists |
| `graphics` | The function that gives the screen | No graphics: a graphical session does not start |
| `network`, `network_clients` | The function that gives the network, and `/devices/network` | A service that needs a network does not start |
| `programs`, `search_path` | The programs in the image, and `PATH` | No program |
| `services` | Tasks that run beside the sessions | No service |
| `steps` | Code that only this product has: a `Step` runs at the end of a `Stage` | |
| `execute`, `startup_file` | One program in place of the graphical sessions | The graphical sessions start |
| `sessions` | The programs that use the console or the screen | |
| `on_failure` | What to do when a part cannot start | A message in the log |

Each call stores the function that does its work. Thus the linker removes what a
product does not declare, with no Cargo feature for it. A Cargo feature of this crate
is only necessary for a part that Core compiles behind a feature: `graphics`,
`network`, `time-zone` and `services`. If the compiler finds no method `graphics` or
`network`, enable the feature with this name.

A product must not test a Cargo feature that another feature enables in a dependency
only. The crate that has the feature gives the list of its parts, as
`firmware::programs` does for the Espressif boards.

## Tasks

A step that starts a task calls `Start::spawn`, or `spawn` before the start. All these
tasks have one type. `task::Manager::spawn` makes one copy of its code for each type of
task, which is about 1 KB of flash memory on a Cortex-M4.

## Failures

The start stops with a panic if the storage, the standard devices or the environment
fails. For another part, the start calls the function of `on_failure` with the part and
the error. The default function writes a message in the log, and the start continues. A
product that needs all its parts ends the process in this function, as `xila-runtime`
does.

## The plan

`System::plan` describes the product and starts nothing. A host test prints it and
refuses its errors:

- a path or a subsystem that is declared two times;
- a service or a network client without a network;
- a session or an `execute` call without its program;
- a graphical session without graphics;
- a product with nothing that runs, or with no power device for the end of a shutdown.

`Plan::declared_paths` gives the paths of the devices and the programs. Compare them with
a list in a test, so that a lost entry fails.

The plan does not exist in a build for a board (`target_os = "none"`). The declaration of
an Espressif board owns real peripherals, so it has no host test. `tools/ci/image_files.py`
checks its image.

## What the crate does not do

It does not start the chip: the clocks, the heap, the console task and the watchdog
come before `System::start`. For the Espressif boards, `firmware::start` does this.

## Design decisions

- [0127. Start a product from its declaration](../../documentation/decisions/0127-start-a-product-from-its-declaration.md)
