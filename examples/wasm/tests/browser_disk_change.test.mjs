import assert from "node:assert/strict";
import test from "node:test";

const exampleAddress = process.env.XILA_BROWSER_EXAMPLE_ADDRESS;
const chromiumExecutable = process.env.XILA_CHROMIUM_EXECUTABLE;
// The publication job sets this, so that a missing address is a failure and
// not a skipped test.
const required = process.env.XILA_BROWSER_REQUIRED === "1";

// The centers of the icons on the desk of the English image, at the viewport
// of this test. The first four applications are native, Clock is a guest.
const applications = {
  activity: [80, 66],
  "file manager": [464, 66],
  settings: [752, 66],
  terminal: [80, 146],
  clock: [272, 66],
};

// The disk change stops each application. One application that ignores the
// request blocks the change (platforms#667).
test(
  "a disk change works while applications are open",
  { skip: !required && !exampleAddress, timeout: 90_000 },
  async () => {
    assert.ok(exampleAddress, "XILA_BROWSER_EXAMPLE_ADDRESS is not set");
    const { chromium } = await import(
      process.env.XILA_PLAYWRIGHT_MODULE ?? "playwright"
    );
    const browser = await chromium.launch({
      executablePath: chromiumExecutable,
    });
    try {
      const page = await browser.newPage({
        viewport: { width: 1024, height: 768 },
      });
      page.setDefaultTimeout(20_000);
      const status = page.locator("#disk-status");
      const isLight = (x, y, expected = true) =>
        page.waitForFunction(
          ([x, y, expected]) => {
            const canvas = document.querySelector("#canvas-screen");
            const [red] = canvas
              .getContext("2d")
              .getImageData(x, y, 1, 1).data;
            return red > 200 === expected;
          },
          [x, y, expected],
        );
      const screen = () =>
        page.evaluate(() =>
          document.querySelector("#canvas-screen").toDataURL(),
        );

      await page.goto(exampleAddress);
      await status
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

      const views = new Set([await screen()]);
      for (const position of Object.values(applications)) {
        await page.mouse.click(...position, { delay: 75 });
        await page.waitForTimeout(2000);
        views.add(await screen());
        // A swipe up from the bottom edge goes to the desk.
        await page.mouse.move(512, 761);
        await page.mouse.down();
        for (let step = 1; step <= 10; step += 1) {
          await page.mouse.move(512, 761 - step * 40);
          await page.waitForTimeout(30);
        }
        await page.mouse.up();
        await page.waitForTimeout(1000);
      }
      // Each application had its own view, so each one opened.
      assert.equal(views.size, 1 + Object.keys(applications).length);

      await page.getByRole("button", { name: "Toggle Help Panel" }).click();
      page.once("dialog", (dialog) => dialog.accept());
      await page.getByRole("switch").click();
      await status
        .filter({ hasText: /^(Using xila_.*\.img\.|.*could not.*)$/i })
        .waitFor({ state: "attached" });
      assert.match(await status.textContent(), /^Using xila_.*\.img\.$/);
    } finally {
      await browser.close();
    }
  },
);
