# 0092. Show Dashboard with simulated data in the browser demonstration

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded in [platforms#708](https://github.com/xila-project/platforms/issues/708)
- Crates: `xila-wasm-example`, `xila-fs-image`
- Review trigger: Dashboard uses a request that the page does not answer, the demonstration shows a second application with simulated data, or accounts get default files from the image

## Context

Dashboard is the application that a device maker wants to see first. It reads its
values from a Grafana server, and a visitor of the demonstration has no such
server. A static file cannot answer the `POST` requests of Dashboard.

## Decision

The browser profile seeds Dashboard. The page answers the requests to the
reserved address `https://demonstration.invalid` with the data types of Grafana.
The module `demonstration_server.mjs` replaces the `fetch` function of the page. It
gives each other request to the browser without a change. Thus the HTTP client
driver, Dashboard and its configuration format do not change. The values are a
function of the time, so a test can check them. The title of the dashboard says
that the data is simulated.

Dashboard keeps its configuration in the home of each user. The visitor chooses
the name of the account, so the image cannot contain this home. The runtime
waits for the first account of a new disk, then writes the configuration and a
token into its home. A disk that already has an account, or that does not contain
Dashboard, does not change.

With `?start=dashboard`, the page starts Dashboard without a login. The runtime
creates the account `demonstration` and writes the startup file of
[decision 0030](0030-startup-application.md). This start always uses the memory
disk, so it does not change a saved disk. A choice of a saved disk in the Help
panel removes the parameter from the address.

The Cargo feature `demonstration-dashboard` of the browser example contains the
module and the runtime part. It is on by default.

## Impact on the design priorities

RAM and flash memory: no board builds this code or seeds this package. The
browser seed image and the browser runtime grow, see the measurements in the pull request of
[platforms#708](https://github.com/xila-project/platforms/issues/708). Security: no
request to the reserved address leaves the browser, because the domain `.invalid`
never resolves and the module does not call the browser for it. Maintainability:
the module repeats the part of the Grafana interface that Dashboard uses.

## Alternatives that were rejected

- A sample mode in Dashboard. Each board then pays its flash memory.
- A public Grafana server for the demonstration. It needs operation, and it
  receives the requests of visitors.
- An answer in the HTTP client driver. The driver then contains data of one
  demonstration, and each page that uses the driver contains it too.
- A service worker. It needs a registration before the first request and stays
  installed after the visit.
- An account in the image. The first login then asks for the credentials of that
  account, and the visitor does not create an account.

## Consequences

The text of the simulated dashboard is in English in each locale. Decision
[0084](0084-test-the-demonstration-before-publication.md) needs a package that
the image does not contain, so its test now installs Home Assistant.

## References

- `examples/wasm/demonstration_server.mjs` and `examples/wasm/src/demonstration.rs`.
- `examples/wasm/README.md`, section "Dashboard with simulated data".
