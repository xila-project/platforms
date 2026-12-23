# 0091. Keep 16 KiB free in the browser heap

- Status: Accepted
- Date: 2026-12-23
- Source: Recorded (https://github.com/xila-project/applications/issues/646)
- Crates: xila-drivers-wasm
- Review trigger: Core changes the memory that it reserves for a graphics call (`RESERVED_BYTES` in `graphics::call`), or the memory interface gets a value for the memory that an allocator can still obtain

## Context

The browser gives memory to the page in 64 KiB pages, when the heap asks for
it. The heap asked only after an allocation failed. `get_free` counts the free
memory in the pages that the heap has. It does not count the memory that the
browser can still give.

Core refuses a graphics call that can allocate when less than 16 KiB is free.
Thus Core refused calls when the last page was almost full, although the
browser had memory. An application that started at that time stopped.

Measured on 23 December 2026 in headless Chromium at 1024x768, with the released
Calculator and 24 sets of open applications: 7 of 24 starts failed. At each
failure, 15,496 to 16,376 bytes were free and the page used 42 to 49 pages
(2.6 to 3.1 MiB). The browser then gave 16 more pages.

## Decision

After each allocation, the heap asks for one more page when less than 16 KiB is
free. If the browser refuses, the allocation stays valid, and `get_free` reports
the low value. Core then refuses the graphics calls for a correct reason.

## Impact on the design priorities

- RAM: at most one page (64 KiB) more in the browser. In the 24 sets, the page
  used the same number of pages or one more. No effect on the boards.
- CPU time: one comparison for each allocation.
- Stability: 24 of 24 starts opened with the same Calculator module.

## Alternatives that were rejected

- Add the memory that the browser can still give to `get_free`. The limit is
  4 GiB, and a browser can refuse long before it. Settings and Activity show the
  total memory, so they would show 4 GiB. Core would accept calls that LVGL
  cannot complete, and LVGL then stops the system.
- Remove the check in Core for the system heap. The check protects the native
  and the browser systems when the memory is really low.
- A larger first heap. It moves the failure to another set of open
  applications.

## Consequences

The native driver (`xila-drivers-std`) also grows its heap only after a failed
allocation. Its first region is 64 MiB, so the same failure needs a system that
uses almost 64 MiB. This record does not change it.

## References

- https://github.com/xila-project/applications/issues/646
- https://github.com/xila-project/core/issues/1136
