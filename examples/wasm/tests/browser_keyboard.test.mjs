import assert from "node:assert/strict";
import test from "node:test";

const exampleAddress = process.env.XILA_BROWSER_EXAMPLE_ADDRESS;
const chromiumExecutable = process.env.XILA_CHROMIUM_EXECUTABLE;
// The publication job sets this, so that a missing address is a failure and
// not a skipped test.
const required = process.env.XILA_BROWSER_REQUIRED === "1";
const options = { skip: !required && !exampleAddress, timeout: 60_000 };

async function withPage(run) {
  assert.ok(exampleAddress, "XILA_BROWSER_EXAMPLE_ADDRESS is not set");
  const { chromium } = await import(
    process.env.XILA_PLAYWRIGHT_MODULE ?? "playwright"
  );
  const browser = await chromium.launch({ executablePath: chromiumExecutable });
  try {
    const page = await browser.newPage({
      viewport: { width: 1024, height: 768 },
    });
    page.setDefaultTimeout(30_000);
    await page.goto(exampleAddress);
    await page
      .locator("#disk-status")
      .filter({ hasText: "Using Memory." })
      .waitFor({ state: "attached" });
    await run(page);
  } finally {
    await browser.close();
  }
}

// The identifier or the text of each element that takes the focus with Tab,
// from the button of the panel to the screen of Xila.
async function focusOrder(page) {
  await page.locator("#sidebar-toggle").focus();
  const order = [];
  while (order.at(-1) !== "canvas-screen" && order.length < 20) {
    await page.keyboard.press("Tab");
    order.push(
      await page.evaluate(
        () =>
          document.activeElement.id ||
          document.activeElement.textContent.trim(),
      ),
    );
  }
  return order;
}

test("the closed help panel takes no focus", options, () =>
  withPage(async (page) => {
    const toggle = page.getByRole("button", { name: "Toggle Help Panel" });
    const persistence = page.getByRole("switch");
    const panelIsHidden = () =>
      page.waitForFunction(
        () =>
          getComputedStyle(document.querySelector("#sidebar-content"))
            .visibility === "hidden",
      );

    assert.equal(await toggle.getAttribute("aria-expanded"), "false");
    assert.equal(await persistence.count(), 0);
    assert.deepEqual(await focusOrder(page), ["canvas-screen"]);

    await toggle.focus();
    await page.keyboard.press("Enter");
    assert.equal(await toggle.getAttribute("aria-expanded"), "true");
    assert.equal(await persistence.count(), 1);
    assert.deepEqual(await focusOrder(page), [
      "disk-persistence",
      "audio-enable",
      "application-choose",
      "xila.dev",
      "Third-party font notices",
      "canvas-screen",
    ]);

    await toggle.focus();
    await page.keyboard.press("Enter");
    assert.equal(await toggle.getAttribute("aria-expanded"), "false");
    await panelIsHidden();
    assert.deepEqual(await focusOrder(page), ["canvas-screen"]);
  }),
);

test("the page has a language and the screen has a name", options, () =>
  withPage(async (page) => {
    assert.match(await page.locator("html").getAttribute("lang"), /^[a-z]{2}/);
    assert.equal(await page.locator("#sidebar").getAttribute("lang"), "en");
    const screen = page.getByRole("application", { name: "Xila", exact: true });
    assert.equal(await screen.getAttribute("id"), "canvas-screen");
  }),
);

test("the keys of the help panel create the first account", options, () =>
  withPage(async (page) => {
    await page.locator("#canvas-screen").focus();
    // The light action button of the login form, at this viewport.
    await page.waitForFunction(() => {
      const canvas = document.querySelector("#canvas-screen");
      return canvas.getContext("2d").getImageData(400, 505, 1, 1).data[0] > 200;
    });
    await page.keyboard.type("testuser", { delay: 40 });
    await page.keyboard.press("PageDown", { delay: 75 });
    // A step back and forward returns to the password.
    await page.keyboard.press("PageUp", { delay: 75 });
    await page.keyboard.press("PageDown", { delay: 75 });
    await page.keyboard.type("test-password", { delay: 40 });
    await page.keyboard.press("PageDown", { delay: 75 });
    await page.keyboard.type("test-password", { delay: 40 });
    await page.keyboard.press("PageDown", { delay: 75 });
    await page.keyboard.press("Enter", { delay: 75 });
    // The Skip button of the first boot assistant follows the new account.
    await page.waitForFunction(() => {
      const canvas = document.querySelector("#canvas-screen");
      return canvas.getContext("2d").getImageData(965, 40, 1, 1).data[0] > 200;
    });

    // Tab leaves the screen of Xila.
    await page.keyboard.press("Tab");
    assert.equal(
      await page.evaluate(() => document.activeElement.id === "canvas-screen"),
      false,
    );
  }),
);
