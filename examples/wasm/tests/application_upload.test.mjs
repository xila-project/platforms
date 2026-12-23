import assert from "node:assert/strict";
import test from "node:test";

import {
  MAXIMUM_UPLOAD_BYTES,
  TextTail,
  checkApplicationFile,
} from "../application_upload.mjs";

const WASM_HEADER = new Uint8Array([
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
]);

function fileWithHeader(name, size, header = WASM_HEADER) {
  return {
    name,
    size,
    slice: () => ({ arrayBuffer: async () => header.buffer }),
  };
}

test("accepts one Wasm guest or package within the size limit", async () => {
  assert.equal(
    await checkApplicationFile([fileWithHeader("application.WASM", 8)]),
    "wasm",
  );
  assert.equal(
    await checkApplicationFile([
      { name: "application.xpk", size: MAXIMUM_UPLOAD_BYTES },
    ]),
    "xpk",
  );
});

test("rejects empty selections, multiple files, wrong types and invalid sizes", async () => {
  const guest = fileWithHeader("application.wasm", 8);
  await assert.rejects(() => checkApplicationFile([]), /Choose one/);
  await assert.rejects(
    () => checkApplicationFile([guest, guest]),
    /Choose one/,
  );
  await assert.rejects(
    () => checkApplicationFile([{ ...guest, name: "application.wasm.txt" }]),
    /Choose a .wasm or .xpk file/,
  );
  await assert.rejects(
    () => checkApplicationFile([{ ...guest, size: 0 }]),
    /file is empty/,
  );
  await assert.rejects(
    () =>
      checkApplicationFile([
        { ...guest, size: MAXIMUM_UPLOAD_BYTES + 1 },
      ]),
    /exceeds the 4 MiB limit/,
  );
});

test("rejects a .wasm file with a bad magic number or version", async () => {
  const badMagic = new Uint8Array([0x00, 0x61, 0x73, 0x6e, 0x01, 0x00, 0x00, 0x00]);
  await assert.rejects(
    () => checkApplicationFile([fileWithHeader("application.wasm", 8, badMagic)]),
    /not a Wasm module/,
  );
  const badVersion = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x02, 0x00, 0x00, 0x00]);
  await assert.rejects(
    () => checkApplicationFile([fileWithHeader("application.wasm", 8, badVersion)]),
    /not a Wasm module/,
  );
  const short = new Uint8Array([0x00, 0x61, 0x73]);
  await assert.rejects(
    () => checkApplicationFile([fileWithHeader("application.wasm", 3, short)]),
    /not a Wasm module/,
  );
});

test("keeps only the end of the output and joins split characters", () => {
  const tail = new TextTail(8);
  const bytes = new TextEncoder().encode("caf\u00e9");
  tail.append(bytes.subarray(0, 4));
  assert.equal(tail.text, "caf");
  tail.append(bytes.subarray(4));
  assert.equal(tail.text, "caf\u00e9");
  assert.equal(tail.truncated, false);

  tail.append(new TextEncoder().encode("x".repeat(1000) + "the end"));
  assert.equal(tail.text, "xthe end");
  assert.equal(tail.truncated, true);

  tail.clear();
  assert.equal(tail.text, "");
  assert.equal(tail.truncated, false);
});
