# Browser drivers

## Optional features

- `pointer_wheel` enables vertical scrolling on the canvas by default. Each
  line or page is one step. Pixel movement produces one step per 42 CSS pixels.

- `task_metrics` measures the time that tasks run and the time that the
  executor waits between polls. Read the counters with `task::Manager::sample_metrics`.
