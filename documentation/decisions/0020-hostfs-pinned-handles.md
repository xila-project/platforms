# 0020. Host file system entry operations act on pinned directory handles

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded (https://github.com/xila-project/platforms/pull/159)
- Crates: `xila-drivers-native`
- Review trigger: a confined lookup escapes the host mount on Linux or another host needs pinned handles

## Context
The native runtime mounts host directories into the Xila namespace. Confined
lookups must not escape the host mount. A confined lookup is the one behind a
resolved root. The escape would use a swapped parent directory or a symbolic
link.

## Decision
On Linux, `HostFileSystem` pins each opened directory. The pin is a `cap_std`
`Dir`. Every entry operation acts on one validated entry name inside that
handle. The operations are lookup, create, remove, rename, link, symbolic link
and attributes. They use `openat`, `unlinkat`, `renameat` and `linkat`. No
parent path is resolved again. Directories open with `O_DIRECTORY |
O_NOFOLLOW`; files are pinned with `openat2(O_PATH | O_NOFOLLOW)` and reopened
through procfs, so device nodes are never opened. Metadata uses
`AT_SYMLINK_NOFOLLOW`, and link targets are returned as stored so the virtual
file system checks them. macOS and Windows keep the path-based operations and
report no confined namespace (platforms#159).

## Impact on the design priorities
Security: a confined lookup cannot escape the host mount; escapes fail with
`PathEscapesRoot` (WASI `ENOTCAPABLE`). Stability: tested against concurrent
rename races. RAM, flash memory, CPU time: one pinned handle per open directory;
not measured.

## Alternatives that were rejected
Resolving the parent path again on every operation. Rejected because a rename
between the resolution and the operation escapes the confinement.

## Consequences
Other hosts keep path-based operations, and confined lookups into a host mount
fail there; this restriction is documented in the module.

## References
- https://github.com/xila-project/platforms/pull/159.
- `drivers/native/src/devices/host_file_system.rs`.
