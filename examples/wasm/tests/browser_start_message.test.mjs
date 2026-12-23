import assert from "node:assert/strict";
import test from "node:test";

const exampleAddress = process.env.XILA_BROWSER_EXAMPLE_ADDRESS;
const chromiumExecutable = process.env.XILA_CHROMIUM_EXECUTABLE;
// The publication job sets this, so that a missing address is a failure and
// not a skipped test.
const required = process.env.XILA_BROWSER_REQUIRED === "1";
const options = { skip: !required && !exampleAddress, timeout: 90_000 };

const DESKTOP = { width: 1440, height: 900 };
const PHONE = { width: 390, height: 844 };

async function withBrowser(run) {
  assert.ok(exampleAddress, "XILA_BROWSER_EXAMPLE_ADDRESS is not set");
  const { chromium } = await import(
    process.env.XILA_PLAYWRIGHT_MODULE ?? "playwright"
  );
  const browser = await chromium.launch({ executablePath: chromiumExecutable });
  try {
    await run(browser);
  } finally {
    await browser.close();
  }
}

// Whether the complete status is in the viewport, above every other element.
const statusIsShown = () => {
  const status = document.querySelector("#disk-status");
  const area = status.getBoundingClientRect();
  return (
    area.left >= 0 &&
    area.top >= 0 &&
    area.right <= innerWidth &&
    area.bottom <= innerHeight &&
    document.elementFromPoint(
      (area.left + area.right) / 2,
      (area.top + area.bottom) / 2,
    ) === status
  );
};

test(
  "the page shows the start until Xila draws, and no error after it",
  options,
  () =>
    withBrowser(async (browser) => {
      for (const viewport of [DESKTOP, PHONE]) {
        const page = await browser.newPage({ viewport });
        page.setDefaultTimeout(30_000);
        let release;
        const released = new Promise((resolve) => (release = resolve));
        await page.route("**/seed.img", async (route) => {
          await released;
          await route.continue();
        });
        await page.goto(exampleAddress);
        const status = page.locator("#disk-status");
        assert.match((await status.innerText()).trim(), /^Starting Xila…/);
        assert.equal(await page.evaluate(statusIsShown), true);
        assert.equal(await page.getByText("Starting Xila…").count(), 1);

        release();
        await page.locator("#canvas-screen").waitFor();
        assert.equal(await page.evaluate(statusIsShown), false);
        await status
          .filter({ hasText: "Using Memory." })
          .waitFor({ state: "attached" });

        // The message of a failed start must not cover a running Xila.
        await page.evaluate(async () => {
          Promise.reject(new Error("rejected after the start"));
          setTimeout(() => {
            throw new Error("thrown after the start");
          });
          await new Promise((resolve) => setTimeout(resolve, 200));
        });
        assert.equal(await status.textContent(), "Using Memory.");
        assert.equal(await page.evaluate(statusIsShown), false);
        await page.close();
      }
    }),
);

test("the page shows a failed start", options, () =>
  withBrowser(async (browser) => {
    const block = (address) => (page) =>
      page.route(address, (route) => route.abort());
    const failures = {
      "blocked runtime": block("**/*_bg.wasm"),
      "blocked runtime script": block("**/xila-wasm-example-*.js"),
      "blocked disk module": block("**/disk_manager.mjs"),
      "blocked disk image": block("**/seed.img"),
      "block page instead of the runtime": (page) =>
        page.route("**/*_bg.wasm", (route) =>
          route.fulfill({ contentType: "text/html", body: "Blocked" }),
        ),
      "no WebAssembly": (page) =>
        page.addInitScript(() => delete globalThis.WebAssembly),
    };
    for (const [name, prepare] of Object.entries(failures)) {
      for (const viewport of [DESKTOP, PHONE]) {
        const page = await browser.newPage({ viewport });
        page.setDefaultTimeout(30_000);
        await prepare(page);
        await page.goto(exampleAddress);
        const status = page.locator("#disk-status");
        await status.filter({ hasText: /^Xila could not start\./ }).waitFor();
        assert.equal(await page.evaluate(statusIsShown), true, name);
        await page.close();
      }
    }
  }),
);

test("a disk that another tab uses shows its error in the panel", options, () =>
  withBrowser(async (browser) => {
    const context = await browser.newContext({ viewport: PHONE });
    const first = await context.newPage();
    first.setDefaultTimeout(30_000);
    await first.goto(exampleAddress);
    const status = (page) => page.locator("#disk-status");
    await status(first)
      .filter({ hasText: "Using Memory." })
      .waitFor({ state: "attached" });
    await first.getByRole("button", { name: "Toggle Help Panel" }).click();
    first.once("dialog", (dialog) => dialog.accept());
    await first
      .getByRole("switch", { name: "Keep my files between visits" })
      .click();
    await status(first)
      .filter({ hasText: /^Using xila_/ })
      .waitFor({ state: "attached" });

    const second = await context.newPage();
    second.setDefaultTimeout(30_000);
    await second.goto(exampleAddress);
    await status(second)
      .filter({ hasText: /^Could not open xila_/ })
      .waitFor();
    await second.waitForFunction(statusIsShown);
    assert.equal(await second.locator("#sidebar.open").count(), 1);

    // The error stays on the page when the visitor closes the panel.
    await second.getByRole("button", { name: "Toggle Help Panel" }).click();
    await second.waitForFunction(
      () =>
        document.querySelector("#sidebar").getBoundingClientRect().right <= 0,
    );
    assert.equal(await second.evaluate(statusIsShown), true);
  }),
);
