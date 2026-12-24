import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const exampleAddress = process.env.XILA_BROWSER_EXAMPLE_ADDRESS;
const chromiumExecutable = process.env.XILA_CHROMIUM_EXECUTABLE;
// A WASI command that writes a line of 90 dots and "guest says no" to standard
// error 1000 times (105,000 bytes), then exits with status 3.
const failingGuestBytes = Buffer.from(
  "0061736d0100000001100360047f7f7f7f017f60017f0060000002460216776173695f736e617073686f745f70726576696577310866645f7772697465000016776173695f736e617073686f745f70726576696577310970726f635f657869740001030201020503010001071302066d656d6f72790200065f737461727400020a26012401017f41e80721000340410241104101410810001a200041016b22000d000b410310010b0b7c020041100b0820000000690000000041200b692e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2067756573742073617973206e6f0a",
  "hex",
);

// A WASI command that writes `text` (at most 63 characters) to its standard
// output and returns.
function guestThatPrints(text) {
  const section = (identifier, ...content) => {
    const bytes = content.flat();
    return [identifier, bytes.length, ...bytes];
  };
  const name = (value) => [value.length, ...Buffer.from(value)];
  return Buffer.from([
    ...[0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00],
    // Types: fd_write (i32, i32, i32, i32) -> i32, and () -> ().
    ...section(1, 2, [0x60, 4, 0x7f, 0x7f, 0x7f, 0x7f, 1, 0x7f, 0x60, 0, 0]),
    ...section(2, 1, name("wasi_snapshot_preview1"), name("fd_write"), 0, 0),
    ...section(3, 1, 1),
    ...section(5, 1, 0, 1),
    ...section(7, 2, name("memory"), 2, 0, name("_start"), 0, 1),
    // fd_write(1, 0, 1, 8), then drop the result.
    ...section(10, 1, [13, 0, 0x41, 1, 0x41, 0, 0x41, 1, 0x41, 8, 0x10, 0, 0x1a, 0x0b]),
    // One buffer at address 16.
    ...section(11, 1, [0, 0x41, 0, 0x0b], 16 + text.length, [
      ...[16, 0, 0, 0, text.length, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
      ...Buffer.from(text),
    ]),
  ]);
}

const signedPackage = process.env.XILA_BROWSER_PACKAGE_FILE;
// The publication job sets this, so that a missing input is a failure and not
// a skipped test.
const consoleGuestBytes = guestThatPrints("Hello, world!\n");
const required = process.env.XILA_BROWSER_REQUIRED === "1";

// A module with one memory and an empty _start function.
const guestBytes = Buffer.from(
  "0061736d01000000010401600000030201000503010001071302066d656d6f72790200065f737461727400000a040102000b",
  "hex",
);

test(
  "upload a guest through the picker and drop area",
  {
    skip: !required && !exampleAddress,
    timeout: 90_000,
  },
  async () => {
    if (required) {
      assert.ok(exampleAddress, "XILA_BROWSER_EXAMPLE_ADDRESS is not set");
      assert.ok(signedPackage, "XILA_BROWSER_PACKAGE_FILE is not set");
    }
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
      page.setDefaultTimeout(12_000);
      await page.goto(exampleAddress);
      await page
        .locator("#disk-status")
        .filter({ hasText: "Using Memory." })
        .waitFor({ state: "attached" });
      const helpPanel = page.getByRole("button", { name: "Toggle Help Panel" });
      await helpPanel.click();

      const choose = page.getByRole("button", {
        name: "Choose application file",
      });
      const status = page.locator("#application-status");
      const dialog = page.locator("#application-confirmation");
      const confirm = page.getByRole("button", {
        name: "Run in developer mode",
      });
      const guest = {
        name: "guest.wasm",
        mimeType: "application/wasm",
        buffer: guestBytes,
      };
      async function chooseFile(file) {
        const fileChooser = page.waitForEvent("filechooser");
        await choose.click();
        await (await fileChooser).setFiles(file);
      }

      await chooseFile(guest);
      await dialog.getByText(/Xila cannot verify/).waitFor();
      await dialog.getByRole("button", { name: "Cancel" }).click();
      await status
        .filter({ hasText: "Application upload cancelled." })
        .waitFor();

      await chooseFile(guest);
      await confirm.click();
      await status
        .filter({ hasText: "Log in to Xila before running an application." })
        .waitFor();

      await helpPanel.click();
      // At this viewport the English first-account form fits in a fixed,
      // centered card. Wait for its light action button on the canvas.
      await page.waitForFunction(() => {
        const canvas = document.querySelector("#canvas-screen");
        const [red, green, blue] = canvas
          .getContext("2d")
          .getImageData(400, 505, 1, 1).data;
        return red > 200 && green > 200 && blue > 200;
      });
      for (const [position, value] of [
        [370, "testuser"],
        [415, "test-password"],
        [460, "test-password"],
      ]) {
        await page.mouse.click(512, position, { delay: 75 });
        await page.keyboard.type(value, { delay: 40 });
      }
      await page.mouse.click(512, 505, { delay: 75 });
      // The first boot assistant follows the new account. The session starts
      // only after its light Skip button, at the top right, is chosen.
      const skipIsVisible = (visible) =>
        page.waitForFunction((expected) => {
          const canvas = document.querySelector("#canvas-screen");
          const [red] = canvas
            .getContext("2d")
            .getImageData(965, 40, 1, 1).data;
          return red > 200 === expected;
        }, visible);
      await skipIsVisible(true);
      await page.mouse.click(987, 49, { delay: 75 });
      await skipIsVisible(false);

      await helpPanel.click();
      await chooseFile({ ...guest, buffer: Buffer.from("invalid Wasm") });
      await status
        .filter({ hasText: "The file is not a Wasm module" })
        .waitFor();

      await chooseFile({ ...guest, buffer: failingGuestBytes });
      await confirm.click();
      await status.filter({ hasText: "(exit status 3):" }).waitFor();
      const failure = await status.textContent();
      // The status shows the last 256 bytes of standard error only.
      assert.match(failure, /guest says no$/);
      assert.ok(failure.length < 400);
      // The panel shows a limited part of the 105,000 bytes.
      const output = page.locator("#application-output");
      const errorOutput = await output.textContent();
      assert.match(errorOutput, /^….*guest says no\n$/s);
      assert.ok(errorOutput.length <= 16 * 1024 + 1);

      const drop = await page.evaluateHandle(
        ({ bytes, type }) => {
          const transfer = new DataTransfer();
          transfer.items.add(
            new File([new Uint8Array(bytes)], "guest.wasm", { type }),
          );
          return transfer;
        },
        { bytes: [...guestBytes], type: guest.mimeType },
      );
      await page
        .locator("#application-drop")
        .dispatchEvent("drop", { dataTransfer: drop });
      await confirm.click();
      await status.filter({ hasText: "Application finished (" }).waitFor();
      assert.equal(await status.getAttribute("data-error"), "false");
      // The output of the previous application is gone.
      assert.equal(await output.isVisible(), false);

      await chooseFile({ ...guest, buffer: consoleGuestBytes });
      await confirm.click();
      await output.filter({ hasText: /^Hello, world!\n$/ }).waitFor();
      await status
        .filter({ hasText: "Application finished (exit status 0)." })
        .waitFor();

      await chooseFile({
        name: "invalid.xpk",
        mimeType: "application/octet-stream",
        buffer: guestBytes,
      });
      await page.getByRole("button", { name: "Verify and install" }).click();
      await status
        .filter({ hasText: "The package archive has no manifest." })
        .waitFor();

      if (signedPackage) {
        const baseURL = new URL(exampleAddress);
        const registryRequest = page.waitForRequest(
          (request) =>
            new URL(request.url()).origin !== baseURL.origin &&
            request.url().endsWith("/root.json"),
        );
        const alteredArchive = await readFile(signedPackage);
        alteredArchive[alteredArchive.length - 1] ^= 1;
        await chooseFile({
          name: "altered.xpk",
          mimeType: "application/octet-stream",
          buffer: alteredArchive,
        });
        await page.getByRole("button", { name: "Verify and install" }).click();
        await registryRequest;
        await status
          .filter({ hasText: "Package installation failed" })
          .waitFor();

        const desktop = await page.evaluate(() => {
          const canvas = document.querySelector("#canvas-screen");
          return Array.from(
            canvas.getContext("2d").getImageData(450, 300, 128, 128).data,
          );
        });
        await chooseFile(signedPackage);
        await page.getByRole("button", { name: "Verify and install" }).click();
        await status
          .filter({ hasText: /Starting application|Application finished \(/ })
          .waitFor();
        await page.waitForFunction((previous) => {
          const canvas = document.querySelector("#canvas-screen");
          const pixels = canvas
            .getContext("2d")
            .getImageData(450, 300, 128, 128).data;
          return (
            pixels.some((channel, index) => channel !== previous[index]) ||
            document
              .querySelector("#application-status")
              .textContent.startsWith("Application finished (")
          );
        }, desktop);
        assert.equal(await status.getAttribute("data-error"), "false");
        // Close the guest window, so that the upload ends and removes its
        // files. First close the Help panel and let the guest start.
        await helpPanel.click();
        await page.waitForTimeout(5000);
        // A swipe up from the bottom edge goes to the desk. There, End opens
        // the overview and Delete closes the window in front.
        await page.mouse.move(512, 761);
        await page.mouse.down();
        for (let step = 1; step <= 10; step += 1) {
          await page.mouse.move(512, 761 - step * 40);
          await page.waitForTimeout(30);
        }
        await page.mouse.up();
        await page.waitForTimeout(1500);
        await page.keyboard.press("End", { delay: 75 });
        await page.waitForTimeout(1500);
        await page.keyboard.press("Delete", { delay: 75 });
        // The Help panel is closed, so its status is hidden.
        await status
          .filter({ hasText: "Application finished (" })
          .waitFor({ state: "attached" });
        assert.equal(await status.getAttribute("data-error"), "false");

        // A second upload of the same archive asks before the upgrade.
        const upgrade = page.getByRole("button", {
          name: "Verify and upgrade",
        });
        const upload = async (archive) => {
          await chooseFile(archive);
          await page
            .getByRole("button", { name: "Verify and install" })
            .click();
          await dialog.getByText(/ is installed\. Replace it /).waitFor();
        };
        await helpPanel.click();
        await upload(signedPackage);
        assert.match(
          await dialog.textContent(),
          /"dev\.xila\.home-assistant" (\S+) is installed\. Replace it with version \1\?/,
        );
        await dialog.getByRole("button", { name: "Cancel" }).click();
        await status
          .filter({ hasText: "Application upload cancelled." })
          .waitFor();

        // The installer refuses the same version. The page removes the
        // temporary copy here too.
        await upload(signedPackage);
        await upgrade.click();
        await status.filter({ hasText: "is not newer than" }).waitFor();
        assert.equal(await status.getAttribute("data-error"), "true");
        await chooseFile(guest);
        await confirm.click();
        await status.filter({ hasText: "Application finished (" }).waitFor();
      }
    } finally {
      await browser.close();
    }
  },
);
