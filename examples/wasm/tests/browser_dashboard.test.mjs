import assert from "node:assert/strict";
import test from "node:test";

const exampleAddress = process.env.XILA_BROWSER_EXAMPLE_ADDRESS;
const chromiumExecutable = process.env.XILA_CHROMIUM_EXECUTABLE;
// The publication job sets this, so that a missing address is a failure and
// not a skipped test.
const required = process.env.XILA_BROWSER_REQUIRED === "1";
const options = { skip: !required && !exampleAddress, timeout: 90_000 };

// Run a test in a page that sends no request to another origin.
async function withPage(viewport, run) {
  assert.ok(exampleAddress, "XILA_BROWSER_EXAMPLE_ADDRESS is not set");
  const { chromium } = await import(
    process.env.XILA_PLAYWRIGHT_MODULE ?? "playwright"
  );
  const browser = await chromium.launch({ executablePath: chromiumExecutable });
  try {
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(30_000);
    const { origin } = new URL(exampleAddress);
    const outside = [];
    page.on("request", (request) => {
      const { protocol, href } = new URL(request.url());
      if (protocol.startsWith("http") && !href.startsWith(`${origin}/`)) {
        outside.push(href);
      }
    });
    await run(page);
    assert.deepEqual(outside, []);
  } finally {
    await browser.close();
  }
}

// The second line of a chart has this color (`SERIES` in `colors.rs` of
// Dashboard). No icon of the desk has it. The third color is also the color
// of the Story Writer icon.
const waitForChart = (page) =>
  page.waitForFunction(() => {
    const canvas = document.querySelector("#canvas-screen");
    if (!canvas) return false;
    const { data } = canvas
      .getContext("2d")
      .getImageData(0, 0, canvas.width, canvas.height);
    let count = 0;
    for (let index = 0; index < data.length; index += 4) {
      if (
        data[index] === 0x8d &&
        data[index + 1] === 0x6e &&
        data[index + 2] === 0x63
      ) {
        count += 1;
      }
    }
    return count > 100;
  });

const screen = (page) =>
  page.evaluate(() => document.querySelector("#canvas-screen").toDataURL());

test("?start=dashboard shows values without a login", options, () =>
  withPage({ width: 480, height: 320 }, async (page) => {
    await page.goto(new URL("?start=dashboard", exampleAddress).href);
    await waitForChart(page);
    // The tab of the Help panel does not cover the title at the top.
    const tab = await page.locator("#sidebar-toggle").boundingBox();
    assert.equal(tab.y + tab.height, 320);
    // The values move at the next refresh, after ten seconds.
    const first = await screen(page);
    await page.waitForTimeout(12_000);
    await waitForChart(page);
    assert.notEqual(await screen(page), first);
  }),
);

test("the first account finds Dashboard with values on the desk", options, () =>
  withPage({ width: 1024, height: 768 }, async (page) => {
    const isLight = (x, y, expected = true) =>
      page.waitForFunction(
        ([x, y, expected]) => {
          const canvas = document.querySelector("#canvas-screen");
          const [red] = canvas.getContext("2d").getImageData(x, y, 1, 1).data;
          return red > 200 === expected;
        },
        [x, y, expected],
      );
    await page.goto(exampleAddress);
    await page
      .locator("#disk-status")
      .filter({ hasText: "Using Memory." })
      .waitFor({ state: "attached" });
    // Create the first account, then close the first boot assistant.
    await isLight(400, 505);
    for (const [position, value] of [
      [370, "testuser"],
      [415, "test-password"],
      [460, "test-password"],
    ]) {
      await page.mouse.click(512, position, { delay: 75 });
      await page.keyboard.type(value, { delay: 40 });
    }
    await page.mouse.click(512, 505, { delay: 75 });
    await isLight(965, 40);
    await page.mouse.click(987, 49, { delay: 75 });
    await isLight(965, 40, false);
    await page.waitForTimeout(1000);
    // The fourth icon of the desk.
    await page.mouse.click(368, 66, { delay: 75 });
    await waitForChart(page);
  }),
);
