# 0077. Stage browser application uploads on the selected disk

- Status: Accepted
- Date: 2026-12-19
- Source: Recorded (https://github.com/xila-project/platforms/issues/550)
- Crates: `xila-wasm-example`
- Review trigger: applications larger than 4 MiB need support

## Context

The browser demonstration can launch graphical guests from its seed image.
Developers also need to run an application from their computer.

## Decision

The Help panel copies one file at a time to temporary storage on the selected
Xila disk. A raw Wasm file needs a developer mode confirmation for each launch.
The Wasm runner starts the guest as the signed-in desktop user.

Only the boot task can list or change the upload directory (mode 0o711). The
standard error of the installer and of the guest goes to a capture file in it.
The guest user owns the file of a guest and has write access only (mode 0o200).
The boot task reads at most the last 256 bytes for the status line. The file
size has no limit (https://github.com/xila-project/platforms/issues/584).

For an archive, the browser delegates installation to the package executable
after confirmation from the desktop administrator. The installer uses the
configured registries and its normal signature checks. Launch uses the
installed bundle and the Wasm runner's installed-file verification.

## Impact on the design priorities

- RAM: the 4 MiB upload limit bounds the browser file read. The upload releases
  the archive or module buffer before installation or guest execution.
- Flash memory: the example's own feature contains the runtime entry point.
  No board includes it.
- Security and stability: the browser stages uploads in a directory that only
  the boot task can write. It supplies developer mode only for raw Wasm files.
- Maintainability: the browser reuses the package installer, shortcut parser
  and Wasm runner.

## Alternatives that were rejected

- A native desktop download would require a separate installation before the
  developer could see the application.
- A separate package installer in the browser would duplicate the trust
  policy and installation logic.

## Consequences

The default memory disk discards installed packages on reload. Saved disks
retain the installed bundle. The temporary upload is deleted after use and
the disk clears temporary storage at boot.

## References

- [Run your own application in the browser demonstration](https://github.com/xila-project/platforms/issues/550).
- [0018. Browser example boots from memory disks by default](0018-browser-memory-disks.md).
