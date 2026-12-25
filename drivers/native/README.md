# Native drivers

## Optional features

- `pointer_wheel` enables vertical scrolling in the native window by default.
  Each line is one step. Pixel movement produces one step per 42 physical pixels.
- `volume_statistics` enables `FileSystemOperations::get_volume_statistics` on
  `HostFileSystem` using `fstatvfs` on Unix hosts (`file_system/volume_statistics`).
  It is off by default. On non-Unix hosts it returns `Unsupported`.

## Design decisions

- [0044. Normalize mouse wheel input in the pointer drivers](../../documentation/decisions/0044-pointer-wheel-steps.md)
