import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const exampleAddress = process.env.XILA_BROWSER_EXAMPLE_ADDRESS;
const chromiumExecutable = process.env.XILA_CHROMIUM_EXECUTABLE;
const signedPackage = process.env.XILA_BROWSER_PACKAGE_FILE;

// A module with one memory and an empty _start function.
const guestBytes = Buffer.from(
  "0061736d01000000010401600000030201000503010001071302066d656d6f72790200065f737461727400000a040102000b",
  "hex",
);

test(
  "upload a guest through the picker and drop area",
  {
    skip: !exampleAddress,
    timeout: 90_000,
  },
  async () => {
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
        .waitFor();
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
      await page.waitForFunction(() => {
        const canvas = document.querySelector("#canvas-screen");
        const [red] = canvas.getContext("2d").getImageData(400, 505, 1, 1).data;
        return red <= 200;
      });

      await helpPanel.click();
      await chooseFile({ ...guest, buffer: Buffer.from("invalid Wasm") });
      await confirm.click();
      await status
        .filter({ hasText: "The application failed to start or run" })
        .waitFor();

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
      await status.filter({ hasText: "Application finished." }).waitFor();
      assert.equal(await status.getAttribute("data-error"), "false");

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
          .filter({ hasText: "Package installation failed." })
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
          .filter({ hasText: /Starting application|Application finished/ })
          .waitFor();
        await page.waitForFunction((previous) => {
          const canvas = document.querySelector("#canvas-screen");
          const pixels = canvas
            .getContext("2d")
            .getImageData(450, 300, 128, 128).data;
          return (
            pixels.some((channel, index) => channel !== previous[index]) ||
            document.querySelector("#application-status").textContent ===
              "Application finished."
          );
        }, desktop);
        assert.equal(await status.getAttribute("data-error"), "false");
      }
    } finally {
      await browser.close();
    }
  },
);
