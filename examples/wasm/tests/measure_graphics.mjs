// Measures the graphics, input and storage work of the built browser example.
//
// The page is not changed: the script wraps the browser functions that the
// drivers call, and records a CPU profile. Run it with an address:
//
//   node examples/wasm/tests/measure_graphics.mjs http://localhost:8080
//
// Options: --viewport WIDTHxHEIGHT, --repeat N, --saved-disk,
// --desynchronized (asks for a low latency canvas) and --slowdown N (makes the
// processor N times slower after the login).
// XILA_PLAYWRIGHT_MODULE gives the path of another Playwright module.

const { values, positionals } = (await import("node:util")).parseArgs({
  allowPositionals: true,
  options: {
    viewport: { type: "string", default: "1280x720" },
    repeat: { type: "string", default: "3" },
    "saved-disk": { type: "boolean", default: false },
    desynchronized: { type: "boolean", default: false },
    slowdown: { type: "string", default: "1" },
  },
});
const address = positionals[0] ?? process.env.XILA_BROWSER_EXAMPLE_ADDRESS;
if (!address) throw new Error("give the address of the built page");
const [width, height] = values.viewport.split("x").map(Number);
const center = width / 2;
const middle = height / 2;

const { chromium } = await import(
  process.env.XILA_PLAYWRIGHT_MODULE ?? "playwright"
);
const browser = await chromium.launch({
  executablePath: process.env.XILA_CHROMIUM_EXECUTABLE,
});

// Runs in the page before Xila starts.
function instrument({ desynchronized }) {
  const empty = () => ({
    pixels: [],
    imageData: [],
    put: [],
    frames: 0,
    longTasks: [],
    presses: [],
    snapshot: [],
    save: [],
  });
  window.measurement = empty();
  window.takeMeasurement = () => {
    const result = window.measurement;
    window.measurement = empty();
    return result;
  };
  let drawn = false;
  let pressed = null;

  const NativeImageData = window.ImageData;
  window.ImageData = new Proxy(NativeImageData, {
    construct(target, argumentsList) {
      const start = performance.now();
      const data = new target(...argumentsList);
      window.measurement.imageData.push(performance.now() - start);
      return data;
    },
  });
  const context = CanvasRenderingContext2D.prototype;
  const put = context.putImageData;
  context.putImageData = function (data, ...rest) {
    const start = performance.now();
    put.call(this, data, ...rest);
    const end = performance.now();
    window.measurement.put.push(end - start);
    window.measurement.pixels.push(data.width * data.height);
    if (!drawn) {
      drawn = true;
      requestAnimationFrame(() => {
        window.measurement.frames++;
        drawn = false;
      });
    }
    if (pressed !== null) {
      window.measurement.presses.push(end - pressed);
      pressed = null;
    }
  };
  window.addEventListener(
    "mousedown",
    () => {
      pressed = performance.now();
    },
    true,
  );
  if (desynchronized) {
    const getContext = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (kind, options) {
      const context = getContext.call(this, kind, {
        ...options,
        desynchronized: true,
      });
      window.contextAttributes = context?.getContextAttributes?.();
      return context;
    };
  }
  new PerformanceObserver((list) => {
    for (const entry of list.getEntries())
      window.measurement.longTasks.push(entry.duration);
  }).observe({ entryTypes: ["longtask"] });

  for (const name of ["instantiate", "instantiateStreaming"]) {
    const instantiate = WebAssembly[name];
    WebAssembly[name] = async (...options) => {
      const result = await instantiate.apply(WebAssembly, options);
      window.linearMemory = (result.instance ?? result).exports.memory;
      return result;
    };
  }

  // A save copies the changed blocks of 64 KiB, or the complete disk, then
  // writes and closes a stream.
  const slice = Uint8Array.prototype.slice;
  Uint8Array.prototype.slice = function (...range) {
    const start = performance.now();
    const copy = slice.apply(this, range);
    if (copy.length >= 1 << 16)
      window.measurement.snapshot.push(performance.now() - start);
    return copy;
  };
  const createWritable = FileSystemFileHandle.prototype.createWritable;
  FileSystemFileHandle.prototype.createWritable = async function (...options) {
    const start = performance.now();
    const stream = await createWritable.apply(this, options);
    const close = stream.close.bind(stream);
    stream.close = async () => {
      await close();
      window.measurement.save.push(performance.now() - start);
    };
    return stream;
  };
}

const round = (value) => Math.round(value * 1000) / 1000;
const sum = (list) => list.reduce((total, value) => total + value, 0);
const quantile = (list, part) => {
  const sorted = [...list].sort((a, b) => a - b);
  return sorted.length
    ? round(sorted[Math.min(sorted.length - 1, Math.floor(part * sorted.length))])
    : null;
};
const describe = (list) => ({
  count: list.length,
  total: round(sum(list)),
  median: quantile(list, 0.5),
  p95: quantile(list, 0.95),
});

// Splits the busy time of the main thread. The WebAssembly function that calls
// the ImageData constructor is the canvas driver, and its own time is the
// color conversion.
function splitProfile({ nodes, samples, timeDeltas }) {
  const byIdentifier = new Map(nodes.map((node) => [node.id, node]));
  for (const node of nodes)
    for (const child of node.children ?? [])
      byIdentifier.get(child).parent = node;
  const isWebAssembly = (node) => node.callFrame.url.endsWith(".wasm");
  const key = ({ callFrame: frame }) => `${frame.url}:${frame.functionName}`;
  const converters = new Set();
  for (const node of nodes) {
    if (!/new_with_u8_clamped_array/.test(node.callFrame.functionName)) continue;
    let parent = node.parent;
    while (parent && !isWebAssembly(parent)) parent = parent.parent;
    if (parent) converters.add(key(parent));
  }
  const times = {
    conversion: 0,
    webAssembly: 0,
    script: 0,
    garbage: 0,
    // Work of the browser outside the code of the page.
    browser: 0,
  };
  samples.forEach((identifier, index) => {
    const node = byIdentifier.get(identifier);
    const name = node.callFrame.functionName;
    const time = timeDeltas[index] / 1000;
    if (name === "(idle)" || name === "(root)") return;
    if (name === "(program)") times.browser += time;
    else if (name === "(garbage collector)") times.garbage += time;
    else if (!isWebAssembly(node)) times.script += time;
    else if (converters.has(key(node))) times.conversion += time;
    else times.webAssembly += time;
  });
  return Object.fromEntries(
    Object.entries(times).map(([name, time]) => [name, round(time)]),
  );
}

try {
  const context = await browser.newContext({ viewport: { width, height } });
  const page = await context.newPage();
  page.setDefaultTimeout(30_000);
  await page.addInitScript(instrument, {
    desynchronized: values.desynchronized,
  });
  const status = page.locator("#disk-status");
  const using = (text) =>
    status.filter({ hasText: text }).waitFor({ state: "attached" });
  const isLight = (x, y, expected) =>
    page.waitForFunction(
      ([x, y, expected]) =>
        document
          .querySelector("#canvas-screen")
          .getContext("2d")
          .getImageData(x, y, 1, 1).data[0] >
          200 ===
        expected,
      [x, y, expected],
    );

  await page.goto(address);
  await using("Using Memory.");
  if (values["saved-disk"]) {
    await page.getByRole("button", { name: "Toggle Help Panel" }).click();
    page.once("dialog", (dialog) => dialog.accept());
    await page.getByRole("switch").click();
    await using(/^Using xila_/);
  }
  // Create the first account, then close the first boot assistant.
  // The rows of the form, from the middle of the screen. A narrow screen has a
  // compact form.
  const [name, password, confirmation, create] =
    width < 480 ? [-49, -8, 33, 74] : [-14, 31, 76, 121];
  await isLight(center - 112, middle + create, true);
  for (const [offset, value] of [
    [name, "testuser"],
    [password, "test-password"],
    [confirmation, "test-password"],
  ]) {
    await page.mouse.click(center, middle + offset, { delay: 75 });
    await page.keyboard.type(value, { delay: 40 });
  }
  await page.mouse.click(center, middle + create, { delay: 75 });
  await isLight(width - 59, 40, true);
  await page.mouse.click(width - 37, 49, { delay: 75 });
  await isLight(width - 59, 40, false);
  await page.waitForTimeout(2_000);

  const drag = async (from, to, steps = 20) => {
    await page.mouse.move(...from);
    await page.mouse.down();
    for (let step = 1; step <= steps; step++) {
      const part = step / steps;
      await page.mouse.move(
        from[0] + (to[0] - from[0]) * part,
        from[1] + (to[1] - from[1]) * part,
      );
      await page.waitForTimeout(16);
    }
    await page.mouse.up();
  };
  // The first icon of the desk is Activity.
  const icon = await page.evaluate(() => {
    const canvas = document.querySelector("#canvas-screen");
    const line = canvas
      .getContext("2d")
      .getImageData(0, 48, canvas.width, 1).data;
    for (let x = 0; x < canvas.width; x++) {
      const [red, green, blue] = line.subarray(x * 4, x * 4 + 3);
      if (Math.max(red, green, blue) - Math.min(red, green, blue) > 60)
        return [x + 20, 66];
    }
    throw new Error("the desk has no icon");
  });
  const readIcon = () =>
    page.evaluate(
      ([x, y]) =>
        document
          .querySelector("#canvas-screen")
          .getContext("2d")
          .getImageData(x - 16, y - 16, 32, 32)
          .data.join(),
      icon,
    );
  const desk = await readIcon();
  // An application that stays open would change the next scenario.
  const goHome = async () => {
    for (let attempt = 0; attempt < 3; attempt++) {
      await drag([center, height - 7], [center, height * 0.4]);
      await page.waitForTimeout(600);
      if ((await readIcon()) === desk) return;
      homeRetries++;
    }
    throw new Error("the application does not close");
  };
  let homeRetries = 0;

  const scenarios = {
    idle: () => page.waitForTimeout(3_000),
    pointer: () => drag([center, middle + 40], [center + 100, height - 80], 100),
    applications: async () => {
      for (let turn = 0; turn < 3; turn++) {
        await page.mouse.click(...icon, { delay: 75 });
        await page.waitForTimeout(600);
        await goHome();
      }
    },
    scrolling: async () => {
      await page.mouse.click(...icon, { delay: 75 });
      await page.waitForTimeout(800);
      for (let turn = 0; turn < 3; turn++) {
        await drag([center, height * 0.8], [center, height * 0.3]);
        await drag([center, height * 0.3], [center, height * 0.8]);
      }
      await goHome();
    },
  };

  const session = await context.newCDPSession(page);
  await session.send("Emulation.setCPUThrottlingRate", {
    rate: Number(values.slowdown),
  });
  await session.send("Profiler.enable");
  await session.send("Profiler.setSamplingInterval", { interval: 200 });
  const report = (run, scenario, milliseconds, measured, profile) => ({
    run,
    scenario,
    seconds: round(milliseconds / 1000),
    flushes: measured.put.length,
    frames: measured.frames,
    pixels: describe(measured.pixels),
    milliseconds: {
      ...(profile && splitProfile(profile)),
      imageData: describe(measured.imageData),
      putImageData: describe(measured.put),
      longTasks: describe(measured.longTasks),
      pressToFlush: describe(measured.presses),
      diskSnapshot: describe(measured.snapshot),
      diskSave: describe(measured.save),
    },
  });
  // The start and the creation of the account write to the disk.
  const results = [
    report(
      1,
      "start",
      await page.evaluate(() => performance.now()),
      await page.evaluate(() => window.takeMeasurement()),
    ),
  ];
  for (let run = 1; run <= Number(values.repeat); run++) {
    for (const [scenario, action] of Object.entries(scenarios)) {
      await page.evaluate(() => void window.takeMeasurement());
      await session.send("Profiler.start");
      const start = performance.now();
      await action();
      const milliseconds = performance.now() - start;
      const { profile } = await session.send("Profiler.stop");
      const measured = await page.evaluate(() => window.takeMeasurement());
      results.push(report(run, scenario, milliseconds, measured, profile));
    }
  }
  const attributes = await page.evaluate(() => window.contextAttributes);
  console.log(
    JSON.stringify(
      {
        browser: `Chromium ${browser.version()}`,
        options: values,
        contextAttributes: attributes,
        homeRetries,
        linearMemoryBytes: await page.evaluate(
          () => window.linearMemory?.buffer.byteLength,
        ),
        results,
      },
      null,
      1,
    ),
  );
} finally {
  await browser.close();
}
