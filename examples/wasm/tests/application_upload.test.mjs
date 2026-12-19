import assert from "node:assert/strict";
import test from "node:test";

import {
  MAXIMUM_UPLOAD_BYTES,
  checkApplicationFile,
} from "../application_upload.mjs";

test("accepts one Wasm guest or package within the size limit", () => {
  assert.equal(
    checkApplicationFile([{ name: "application.WASM", size: 1 }]),
    "wasm",
  );
  assert.equal(
    checkApplicationFile([
      { name: "application.xpk", size: MAXIMUM_UPLOAD_BYTES },
    ]),
    "xpk",
  );
});

test("rejects empty selections, multiple files, wrong types and invalid sizes", () => {
  const guest = { name: "application.wasm", size: 1 };
  assert.throws(() => checkApplicationFile([]), /Choose one application file/);
  assert.throws(
    () => checkApplicationFile([guest, guest]),
    /Choose one application file/,
  );
  assert.throws(
    () => checkApplicationFile([{ ...guest, name: "application.wasm.txt" }]),
    /Choose a .wasm or .xpk file/,
  );
  assert.throws(
    () => checkApplicationFile([{ ...guest, size: 0 }]),
    /file is empty/,
  );
  assert.throws(
    () => checkApplicationFile([{ ...guest, size: MAXIMUM_UPLOAD_BYTES + 1 }]),
    /exceeds the 4 MiB limit/,
  );
});
