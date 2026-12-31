# Startup application

Most Xila devices are "just" one application: a clock, a thermostat, a
dashboard. A device boots directly into that application, without the
graphical shell and its login, when its file system holds
`/configuration/system/startup.json`. Without the file, the device starts
exactly as before. This is a runtime setting, not a separate firmware build:
any installed application can be the startup application.

The Espressif firmware (`firmware/espressif`), the native runtime
(`examples/native`, graphical interface) and the browser runtime
(`examples/wasm`) read it at boot.

## The file

```json
{
  "shortcut": "dev.xila.clock/main",
  "user": "administrator"
}
```

- `shortcut`: use `<package-id>/<name>` for a bundle shortcut. The runtime
  reads `/applications/bundles/<package-id>/shortcuts/<name>.json` and resolves
  `@bundle/` paths from the bundle root. Use a single name like `settings`
  for a shortcut under `/configuration/shared/applications/shortcuts/`.
  The application runs with the descriptor's command and arguments.
- `command` and `arguments`, in place of `shortcut`: an absolute executable
  path and its arguments, for a program that has no shortcut.
  `{"command": "/applications/executables/wasm", "arguments": ["/data/shared/kiosk.wasm"], "user": "kiosk"}`.
- `user`: the account the application runs as. It must exist. There is no
  fallback to root: write `"user": "root"` explicitly to run as root, which is
  rarely a good idea. A fresh image has no account: create one at the first
  login on the serial console (the console prints `No account exists. Create
  an account.`, then asks `User name: `, `New password: ` and `Confirm the new
  password: `), or seed one into the image like the Clock profile's `clock`
  account. That account has the password hash `!`, Core's login-disabled hash,
  so it cannot log in.

Other keys, such as `$schema`, are ignored.

### Existing Clock installations

The format 3 Clock bundle supplies `shortcuts/main.json`. Migrate the Clock
data before the replacement bundle starts.

1. Read the `user` in `/configuration/system/startup.json` and locate that
   account's home directory. Stop Clock. Back up both `settings.0` and
   `settings.1` from `<home>/applications/xila.clock/configuration/` if
   they exist. They store alarms and preferences.
2. Follow the [package migration instructions](https://github.com/xila-project/applications/blob/main/executables/package/README.md#move-installed-packages-from-format-2-to-format-3)
   to replace the bundle. Keep automatic Clock startup disabled during the
   migration.
3. Copy the saved files to `<home>/applications/dev.xila.clock/configuration/`.
   Keep the owner, group and permissions for the directory and files.
4. As root, set `shortcut` in the startup configuration to
   `dev.xila.clock/main`. Keep the original `user`, file owner and permissions.
   Restart the device and check the restored alarms and preferences.

An unqualified value selects a shared shortcut. An old Clock value therefore
falls back to the graphical session when the shared shortcut is absent.
New Clock seed images already set the qualified value for their bundle.

## Behaviour

- The application replaces the graphical session. It runs without a login, on
  the screen when the board has one, with no terminal
  (`/devices/standard_io/null`). Its session task takes the user's identity
  before the application starts, as the shells do after a login: the user's
  home (created if needed) in `HOME`, the user name in `User`, the user and
  its primary group.
- On the Espressif firmware, a board without a graphical session still
  launches the configured application when `startup.json` exists and is valid,
  on the null terminal (`/devices/standard_io/null`), with no shell fallback
  if it cannot start.
- When the application ends, it starts again: at once after a run of 10
  seconds or more, otherwise after 1, 2, 4 ... seconds, up to a minute, so an
  application that fails at start does not keep the processor busy.
- The other sessions keep running: on the Espressif boards, the serial console
  stays available for maintenance.
- Problems are logged at boot and the graphical session starts instead, so the
  device stays usable: invalid JSON, an unknown shortcut or user, a missing
  program or bundle file, or a user that may not run the program. The
  graphical session also starts if the application cannot be executed at all.
  On a board without a graphical session, no shell takes the application's
  place: only the board's usual sessions start.
- Only root may write the file: it must belong to root, others may not write
  it, and its group may only if that group is root's. Otherwise it is ignored
  (with an error in the log), since it chooses the account the device runs as
  without a password. `/configuration/system` is root's.

A window fills its parent, so without the desk an application window fills
the whole screen: there is no status bar or window title. On a touch
display, Core's on-screen keyboard opens when one of its text fields is tapped.

## Setting it up

- **Image**: the `wt32-sc01-plus-clock` seed profile builds a WT32-SC01 Plus
  storage image that boots into the Clock
  (`XILA_IMAGE_PROFILE=wt32-sc01-plus-clock mise run image:wt32-sc01-plus`).
  See [`tools/fs_image`](../../tools/fs_image/README.md).
- **On a device**: write the file with root's rights from the serial console,
  then restart. Remove it the same way and restart to return to the graphical
  shell; the console keeps running in both modes.

## Limitations

- **Memory.** The application saves the graphical shell's running state: its
  login screen, desk, status bar and task. The graphical shell itself
  stays mounted: the mount is one small in-memory file entry and the code is
  in flash either way, and it must be there for the fallback.
- The firmware still contains the graphical shell: removing it from a build
  would be a separate, compile-time option.

## Design decisions

Design decisions that concern this crate:

- [0005.  Board portfolio: a small, deeply qualified reference set](../../documentation/decisions/0005-board-portfolio.md)
- [0006.  Repository layout: one driver crate per backend family](../../documentation/decisions/0006-repository-layout.md)
- [0010.  CI installs native packages through mise; host tests use nextest](../../documentation/decisions/0010-ci-packages-and-nextest.md)
- [0013.  CI and releases run only locked or tagged revisions](../../documentation/decisions/0013-locked-revisions-in-ci.md)
- [0030.  Boot directly into one startup application](../../documentation/decisions/0030-startup-application.md)
- [0035.  mold linker for host Linux builds](../../documentation/decisions/0035-mold-linker.md)
- [0127. Start a product from its declaration](../../documentation/decisions/0127-start-a-product-from-its-declaration.md)
