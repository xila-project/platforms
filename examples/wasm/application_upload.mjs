export const MAXIMUM_UPLOAD_BYTES = 4 * 1024 * 1024;

const WASM_MAGIC = [0x00, 0x61, 0x73, 0x6d]; // "\0asm"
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

// The panel shows this many characters from the end of the output. An
// application can write without end, so the page never keeps more.
export const MAXIMUM_OUTPUT_CHARACTERS = 16 * 1024;
export const MAXIMUM_ERROR_CHARACTERS = 256;

/** Text decoded from bytes. It keeps only its last `limit` characters. */
export class TextTail {
  constructor(limit) {
    this.limit = limit;
    this.clear();
  }

  clear() {
    this.text = "";
    this.truncated = false;
    this.decoder = new TextDecoder();
  }

  append(bytes) {
    const end = bytes.subarray(Math.max(0, bytes.length - 4 * this.limit));
    const text = this.text + this.decoder.decode(end, { stream: true });
    this.truncated ||= end.length < bytes.length || text.length > this.limit;
    this.text = text.slice(-this.limit);
  }
}

const output = new TextTail(MAXIMUM_OUTPUT_CHARACTERS);
const errorOutput = new TextTail(MAXIMUM_ERROR_CHARACTERS);
let outputVisible = false;
let outputUpdate = false;

function renderOutput() {
  outputUpdate = false;
  const element = document.getElementById("application-output");
  element.hidden = !output.text;
  element.textContent = (output.truncated ? "…" : "") + output.text;
  element.scrollTop = element.scrollHeight;
}

function resetOutput(visible) {
  outputVisible = visible;
  output.clear();
  errorOutput.clear();
  renderOutput();
}

export function appendApplicationOutput(bytes, error) {
  if (error) errorOutput.append(bytes);
  // The status reports a failure of the installer.
  if (!outputVisible) return;
  output.append(bytes);
  if (!outputUpdate) {
    outputUpdate = true;
    requestAnimationFrame(renderOutput);
  }
}

export function takeErrorTail() {
  const { text } = errorOutput;
  errorOutput.clear();
  return text;
}

/** Ask a question in the dialog. The result is true when the user agrees. */
async function confirmInDialog(message, action) {
  const dialog = document.getElementById("application-confirmation");
  document.getElementById("application-warning").textContent = message;
  document.getElementById("application-confirm").textContent = action;
  dialog.returnValue = "";
  const decision = new Promise((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue), {
      once: true,
    });
  });
  dialog.showModal();
  return (await decision) === "run";
}

export function confirmPackageUpgrade(name, installed, offered) {
  const version = installed ? ` ${installed}` : "";
  return confirmInDialog(
    `"${name}"${version} is installed. Replace it with version ${offered}? The data of the application stays. Close the application first.`,
    "Verify and upgrade",
  );
}

export function connectApplicationUpload(run) {
  const panel = document.getElementById("application-upload");
  const button = document.getElementById("application-choose");
  const input = document.getElementById("application-file");
  const dropArea = document.getElementById("application-drop");
  const status = document.getElementById("application-status");
  const confirmation = document.getElementById("application-confirmation");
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
      const confirmed =
        extension === "wasm"
          ? await confirmInDialog(
              `Xila cannot verify "${file.name}". Run it only if you trust its source.`,
              "Run in developer mode",
            )
          : await confirmInDialog(
              `Install and run "${file.name}" on the selected Xila disk? Xila will verify it against a configured registry.`,
              "Verify and install",
            );
      if (!confirmed) {
        show("Application upload cancelled.");
        return;
      }

      show(
        extension === "wasm"
          ? "Starting application…"
          : "Verifying and installing package…",
      );
      resetOutput(false);
      const bytes = new Uint8Array(await file.arrayBuffer());
      const finished = await run(bytes, extension === "wasm", () => {
        resetOutput(true);
        show("Starting application…");
      });
      renderOutput();
      show(
        finished
          ? "Application finished (exit status 0)."
          : "Application upload cancelled.",
      );
    } catch (error) {
      renderOutput();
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
