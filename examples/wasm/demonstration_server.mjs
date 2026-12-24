// Dashboard reads its values from a Grafana server, and a visitor of the
// demonstration has none. This module answers the requests to one reserved
// address in the page, with the data types of Grafana. The domain `.invalid`
// never resolves (RFC 6761), and no request to this address leaves the browser.

export const DEMONSTRATION_ADDRESS = 'https://demonstration.invalid';

const MINUTE = 60_000;
// The limit of Prometheus for the points of one series.
const MAXIMUM_POINTS = 11_000;

/** A slow movement between -1 and 1, the same for each call with one time. */
const wave = (time, minutes, shift = 0) =>
  Math.sin(2 * Math.PI * (time / MINUTE / minutes + shift));

/** Boxes since midnight, in the time zone of the visitor. */
const boxes = (time) =>
  Math.floor(((time - new Date(time).setHours(0, 0, 0, 0)) / MINUTE) * 18);

// The simulated machine: for each query expression, the value at a time in
// milliseconds of each series.
const QUERIES = {
  packaging_boxes: {
    Packed: boxes,
    Rejected: (time) => Math.floor(boxes(time) * 0.008),
    'Per minute': (time) => 18 + 0.4 * wave(time, 7),
  },
  packaging_motor_temperature_celsius: {
    Sealer: (time) => 58 + 4 * wave(time, 17) + 0.5 * wave(time, 4),
    Conveyor: (time) => 51 + 3 * wave(time, 23, 0.3) + 0.4 * wave(time, 5),
    Labeller: (time) => 45 + 2.5 * wave(time, 13, 0.6),
  },
  packaging_conveyor_speed: { '': (time) => 24 + 0.6 * wave(time, 7) },
  packaging_air_pressure_bar: { '': (time) => 6.2 + 0.12 * wave(time, 3) },
  packaging_reject_percent: { '': (time) => 0.8 + 0.15 * wave(time, 9) },
  // The connection test of Dashboard when it has no panel.
  'vector(1)': { '': () => 1 },
};

function panel(id, type, title, expression, unit, decimals, thresholds = []) {
  const steps = [null, ...thresholds].map((value, index) => ({
    color: ['green', 'orange', 'red'][index],
    value,
  }));
  return {
    id,
    type,
    title,
    fieldConfig: {
      defaults: { unit, decimals, thresholds: { mode: 'absolute', steps } },
      overrides: [],
    },
    targets: [{ refId: 'A', expr: expression }],
  };
}

const DASHBOARDS = {
  'packaging-line': {
    uid: 'packaging-line',
    title: 'Packaging line (simulated)',
    time: { from: 'now-30m', to: 'now' },
    templating: { list: [] },
    panels: [
      panel(1, 'stat', 'Boxes today', 'packaging_boxes', 'none'),
      panel(2, 'timeseries', 'Motor temperature',
        'packaging_motor_temperature_celsius', 'celsius', 1, [75, 90]),
      panel(3, 'stat', 'Conveyor (m/min)', 'packaging_conveyor_speed', 'none', 1),
      // The first threshold is the higher one, so a low pressure is the fault.
      panel(4, 'stat', 'Air pressure (bar)', 'packaging_air_pressure_bar', 'none', 2, [5.5, 5]),
      panel(5, 'stat', 'Reject rate', 'packaging_reject_percent', 'percent', 1, [2, 4]),
    ],
  },
};

function answer(status, body) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

/** One data frame for each series, as Grafana gives for Prometheus. */
function result(query, range, now) {
  const step = Math.max(1_000, query.intervalMs || 0);
  const limit = Math.min(query.maxDataPoints || MAXIMUM_POINTS, MAXIMUM_POINTS);
  const count = query.range ? Math.min(Math.floor(range / step) + 1, limit) : 1;
  const times = Array.from({ length: count }, (_, index) =>
    Math.round(now - (count - 1 - index) * step));
  // Prometheus gives no series for a metric that it does not know.
  const series = Object.entries(QUERIES[query.expr] ?? {});
  return {
    status: 200,
    frames: series.map(([name, value]) => ({
      schema: {
        refId: query.refId,
        fields: [
          { name: 'Time', type: 'time', typeInfo: { frame: 'time.Time' } },
          {
            name: 'Value',
            type: 'number',
            typeInfo: { frame: 'float64', nullable: true },
            labels: name ? { name } : {},
          },
        ],
      },
      data: { values: [times, times.map(value)] },
    })),
  };
}

/** The answer to one request at the time `now`, in milliseconds. */
export async function answerRequest(request, now) {
  const { pathname } = new URL(request.url);
  if (request.method === 'GET' && pathname.startsWith('/api/dashboards/uid/')) {
    const uid = pathname.slice('/api/dashboards/uid/'.length);
    if (Object.hasOwn(DASHBOARDS, uid)) {
      return answer(200, { meta: { slug: uid }, dashboard: DASHBOARDS[uid] });
    }
    return answer(404, { message: 'Dashboard not found' });
  }
  if (request.method === 'POST' && pathname === '/api/ds/query') {
    const body = await request.json().catch(() => null);
    const range = /^now-(\d+)s$/.exec(body?.from);
    if (!range || body.to !== 'now' || !Array.isArray(body.queries)) {
      return answer(400, { message: 'bad request data' });
    }
    return answer(200, {
      results: Object.fromEntries(body.queries.map((query) =>
        [query.refId, result(query, Number(range[1]) * 1_000, now)])),
    });
  }
  return answer(404, { message: 'Not found' });
}

/**
 * Answer the requests of this page to the reserved address. All other requests
 * go to the browser without a change.
 */
export function answerDemonstrationRequests() {
  const browserFetch = globalThis.fetch;
  // As in the browser, each error is a rejected promise.
  globalThis.fetch = async (resource, options) => {
    const address = String(resource?.url ?? resource);
    if (!address.startsWith(`${DEMONSTRATION_ADDRESS}/`)) {
      return browserFetch.call(globalThis, resource, options);
    }
    const request = new Request(resource, options);
    request.signal.throwIfAborted();
    return answerRequest(request, Date.now());
  };
}
