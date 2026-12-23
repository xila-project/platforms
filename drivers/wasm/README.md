# Browser drivers

## Optional features

- `pointer_wheel` enables vertical scrolling on the canvas by default. Each
  browser wheel event produces at most one step. Movements smaller than 42 CSS
  pixels or one line or page accumulate until they reach one step. Wheel events
  with the Control modifier stay with the browser for zoom.

- `task_metrics` measures the time that tasks run and the time that the
  executor waits between polls. Read the counters with `task::Manager::sample_metrics`.

## Design decisions

- [0044. Normalize mouse wheel input in the pointer drivers](../../documentation/decisions/0044-pointer-wheel-steps.md)
- [0089. Keep the browser display path after a measurement](../../documentation/decisions/0089-keep-the-browser-display-path.md)
