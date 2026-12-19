export const MAXIMUM_UPLOAD_BYTES = 4 * 1024 * 1024;

const WASM_MAGIC = [0x00, 0x61, 0x73, 0x6d]; // "\\0asm"
const WASM_VERSION = [0x01, 0x00, 0x00, 0x00]; // version 1

export async function checkApplicationFile(files) {
  if (files.length !== 1) {
    throw new Error("Choose one application file.");
  }
  const [file] = files;
  const extension = file.name.toLowerCase().match(/\.(wasm|xpk)$/)?.[1];
  if (!extension) {
    throw new Error("Choose a .wasm or .xpk file.");
  }
  if (file.size === 0) {
    throw new Error("The application file is empty.");
  }
  if (file.size > MAXIMUM_UPLOAD_BYTES) {
    const limit = MAXIMUM_UPLOAD_BYTES / (1024 * 1024);
    throw new Error(`The application file exceeds the ${limit} MiB limit.`);
  }
  if (extension === "wasm") {
    const header = new Uint8Array(await file.slice(0, 8).arrayBuffer());
    const valid =
      header.length >= 8 &&
      WASM_MAGIC.every((byte, index) => header[index] === byte) &&
      WASM_VERSION.every((byte, index) => header[4 + index] === byte);
    if (!valid) {
      throw new Error(
        "The file is not a Wasm module (bad magic number or version).",
      );
    }
  }
  return extension;
}

export function connectApplicationUpload(run) {
  const panel = document.getElementById("application-upload");
  const button = document.getElementById("application-choose");
  const input = document.getElementById("application-file");
  const dropArea = document.getElementById("application-drop");
  const status = document.getElementById("application-status");
  const confirmation = document.getElementById("application-confirmation");
  const warning = document.getElementById("application-warning");
  const confirmButton = document.getElementById("application-confirm");
  const events = new AbortController();
  const options = { signal: events.signal };

  function show(message, error = false) {
    status.textContent = message;
    status.dataset.error = String(error);
  }

  async function upload(files) {
    if (button.disabled) return;
    button.disabled = true;
    try {
      const extension = await checkApplicationFile(files);
      const [file] = files;
      warning.textContent =
        extension === "wasm"
          ? `Xila cannot verify "${file.name}". Run it only if you trust its source.`
          : `Install and run "${file.name}" on the selected Xila disk? Xila will verify it against a configured registry.`;
      confirmButton.textContent =
        extension === "wasm" ? "Run in developer mode" : "Verify and install";
      confirmation.returnValue = "";
      const decision = new Promise((resolve) => {
        confirmation.addEventListener(
          "close",
          () => resolve(confirmation.returnValue),
          { once: true },
        );
      });
      confirmation.showModal();
      if ((await decision) !== "run") {
        show("Application upload cancelled.");
        return;
      }

      show(
        extension === "wasm"
          ? "Starting application…"
          : "Verifying and installing package…",
      );
      const bytes = new Uint8Array(await file.arrayBuffer());
      await run(bytes, extension === "wasm", () =>
        show("Starting application…"),
      );
      show("Application finished.");
    } catch (error) {
      show(error instanceof Error ? error.message : String(error), true);
    } finally {
      button.disabled = false;
    }
  }

  button.addEventListener("click", () => input.click(), options);
  input.addEventListener(
    "change",
    () => {
      void upload(Array.from(input.files));
      input.value = "";
    },
    options,
  );

  // Prevent a drop elsewhere in Xila from navigating away from its disk.
  for (const eventName of ["dragover", "drop"]) {
    window.addEventListener(
      eventName,
      (event) => {
        if (event.dataTransfer?.types.includes("Files")) event.preventDefault();
      },
      options,
    );
  }
  dropArea.addEventListener(
    "dragover",
    (event) => {
      if (!event.dataTransfer?.types.includes("Files")) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = button.disabled ? "none" : "copy";
      if (!button.disabled) dropArea.dataset.dragging = "";
    },
    options,
  );
  dropArea.addEventListener(
    "dragleave",
    (event) => {
      if (!dropArea.contains(event.relatedTarget))
        delete dropArea.dataset.dragging;
    },
    options,
  );
  dropArea.addEventListener(
    "drop",
    (event) => {
      delete dropArea.dataset.dragging;
      if (!event.dataTransfer?.files.length) return;
      event.preventDefault();
      void upload(Array.from(event.dataTransfer.files));
    },
    options,
  );

  panel.hidden = false;
  return () => {
    events.abort();
    confirmation.close();
    panel.hidden = true;
  };
}
