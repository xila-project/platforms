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

Only the boot task can list or change the upload directory (mode 0o711).

Two character devices give the standard output and the standard error of the
guest to the page. The page shows the last 16,384 characters below the status
line. The status line of a failure ends with the last 256 characters of the
standard error of the installer or of the guest. The output uses no space on
the disk, so a guest that writes without end cannot fill the disk with it
(https://github.com/xila-project/platforms/issues/584).

For an archive, the browser delegates installation to the package executable
after confirmation from the desktop administrator. The installer uses the
configured registries and its normal signature checks. When the disk already
has a bundle with the name in the archive, the page shows both versions and
asks before it runs `package upgrade`. The installer refuses a version that is
not newer (https://github.com/xila-project/platforms/issues/583). Launch uses the
installed bundle and the Wasm runner's installed-file verification.

## Impact on the design priorities

- RAM: the 4 MiB upload limit bounds the browser file read. The upload releases
  the archive or module buffer before installation or guest execution.
- Flash memory: the example's own feature contains the runtime entry point.
  No board includes it.
- CPU time: the page draws new output at most one time per frame.
- Security and stability: the browser stages uploads in a directory that only
  the boot task can write. It supplies developer mode only for raw Wasm files.
- Maintainability: the browser reuses the package installer, shortcut parser
  and Wasm runner.

## Alternatives that were rejected

- A native desktop download would require a separate installation before the
  developer could see the application.
- A separate package installer in the browser would duplicate the trust
  policy and installation logic.

- A capture file on the disk needs a size limit in the file system or in the
  Wasm runner. It also shows the output only after the guest ends.

## Consequences

The default memory disk discards installed packages on reload. Saved disks
retain the installed bundle. The temporary upload is deleted after use and
the disk clears temporary storage at boot.

## References

- [Run your own application in the browser demonstration](https://github.com/xila-project/platforms/issues/550).
- [0018. Browser example boots from memory disks by default](0018-browser-memory-disks.md).
