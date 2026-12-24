import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import {
  DEMONSTRATION_ADDRESS,
  answerDemonstrationRequests,
  answerRequest,
} from '../demonstration_server.mjs';

const NOW = new Date(2026, 11, 24, 10, 0, 0).getTime();
const DASHBOARD = `${DEMONSTRATION_ADDRESS}/api/dashboards/uid/packaging-line`;
const QUERY = `${DEMONSTRATION_ADDRESS}/api/ds/query`;

const post = (body) => ({
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  // The driver gives the body as bytes.
  body: new TextEncoder().encode(typeof body === 'string' ? body : JSON.stringify(body)),
});

const query = async (queries, now = NOW) => {
  const request = new Request(QUERY, post({ from: 'now-1800s', to: 'now', queries }));
  const response = await answerRequest(request, now);
  assert.equal(response.status, 200);
  return (await response.json()).results;
};

// The fields that Dashboard sends for a value tile and for a chart.
const instant = (refId, expr) => ({ refId, expr, instant: true, range: false });
const chart = (refId, expr) => ({
  refId, expr, instant: false, range: true, intervalMs: 30_000, maxDataPoints: 60,
});
const last = (frame) => frame.data.values[1].at(-1);

const dashboardPanels = async () => {
  const response = await answerRequest(new Request(DASHBOARD), NOW);
  assert.equal(response.status, 200);
  assert.match(response.headers.get('content-type'), /^application\/json/);
  return (await response.json()).dashboard;
};

test('the dashboard says that its data is simulated, and each panel has values', async () => {
  const { title, panels } = await dashboardPanels();
  assert.match(title, /simulated/);
  const results = await query(panels.map((panel, index) => (panel.type === 'timeseries'
    ? chart : instant)(`P${index}`, panel.targets[0].expr)));
  assert.equal(Object.keys(results).length, panels.length);
  for (const [index, panel] of panels.entries()) {
    const { frames } = results[`P${index}`];
    assert.ok(frames.length >= 1 && frames.length <= 3, panel.title);
    for (const { schema, data } of frames) {
      assert.deepEqual(schema.fields.map(({ type }) => type), ['time', 'number']);
      assert.equal(data.values[0].length, data.values[1].length);
      assert.equal(data.values[0].at(-1), NOW);
      assert.ok(data.values[1].every(Number.isFinite), panel.title);
    }
  }
});

test('a chart has its complete history in the first answer', async () => {
  const { P0 } = await query([chart('P0', 'packaging_motor_temperature_celsius')]);
  const [times, values] = P0.frames[0].data.values;
  assert.equal(times.length, 60);
  assert.equal(times[0], NOW - 59 * 30_000);
  assert.ok(Math.max(...values) - Math.min(...values) > 1);
});

test('values are the same for one time and move slowly between two refreshes', async () => {
  const { panels } = await dashboardPanels();
  const queries = panels.map((panel, index) => instant(`P${index}`, panel.targets[0].expr));
  const first = await query(queries);
  assert.deepEqual(await query(queries), first);
  // Ten seconds is the shortest refresh period of Dashboard.
  const next = await query(queries, NOW + 10_000);
  for (const [index, panel] of panels.entries()) {
    const before = first[`P${index}`].frames.map(last);
    const after = next[`P${index}`].frames.map(last);
    assert.notDeepEqual(after, before, panel.title);
    before.forEach((value, series) =>
      assert.ok(Math.abs(after[series] - value) <= Math.max(0.05 * value, 0.05), panel.title));
  }
});

test('the box counters start at midnight and never decrease', async () => {
  let previous = [0, 0];
  const midnight = new Date(2026, 11, 24).getTime();
  for (let minutes = 0; minutes < 24 * 60; minutes += 7) {
    const { P0 } = await query([instant('P0', 'packaging_boxes')], midnight + minutes * 60_000);
    const counters = P0.frames.slice(0, 2).map(last);
    counters.forEach((value, index) => assert.ok(value >= previous[index]));
    if (minutes === 0) assert.deepEqual(counters, [0, 0]);
    previous = counters;
  }
  assert.ok(previous[0] > 20_000);
});

test('an unknown path, dashboard, metric or body gets the answer of Grafana', async () => {
  const status = async (path, options) =>
    (await answerRequest(new Request(`${DEMONSTRATION_ADDRESS}${path}`, options), NOW)).status;
  assert.equal(await status('/api/health'), 404);
  assert.equal(await status('/api/ds/query'), 404);
  assert.equal(await status('/api/dashboards/uid/toString'), 404);
  assert.equal(await status('/api/ds/query', post('not JSON')), 400);
  assert.equal(await status('/api/ds/query', post({ from: 'now-1h', to: 'now', queries: [] })), 400);
  assert.deepEqual((await query([instant('P0', 'unknown')])).P0.frames, []);
});

test('a small interval does not make an answer without limit', async () => {
  const body = { from: 'now-99999999999s', to: 'now', queries: [
    { ...chart('P0', 'vector(1)'), intervalMs: 1, maxDataPoints: 1e12 },
  ] };
  const response = await answerRequest(new Request(QUERY, post(body)), NOW);
  const { results } = await response.json();
  assert.ok(results.P0.frames[0].data.values[0].length <= 11_000);
});

const browserFetch = globalThis.fetch;
const sent = [];
before(() => {
  globalThis.fetch = async (...request) => {
    sent.push(request);
    return new Response('from the network');
  };
  answerDemonstrationRequests();
});
after(() => {
  globalThis.fetch = browserFetch;
});

test('requests to the reserved address do not reach the network', async () => {
  const response = await fetch(DASHBOARD, { mode: 'cors', cache: 'no-store' });
  assert.equal((await response.json()).dashboard.uid, 'packaging-line');
  assert.equal((await fetch(`${DEMONSTRATION_ADDRESS}/unknown`)).status, 404);
  const values = await fetch(QUERY, post({ from: 'now-60s', to: 'now', queries: [] }));
  assert.deepEqual(await values.json(), { results: {} });
  assert.deepEqual(sent, []);
});

test('an error is a rejected promise, as in the browser', async () => {
  const aborted = fetch(DASHBOARD, { signal: AbortSignal.abort() });
  await assert.rejects(aborted, { name: 'AbortError' });
  const invalid = fetch(DASHBOARD, { method: 'GET', body: 'text' });
  await assert.rejects(invalid, TypeError);
});

test('all other requests go to the browser without a change', async () => {
  const options = { method: 'POST', body: 'text' };
  for (const [resource, ...rest] of [
    ['https://api.open-meteo.com/v1/forecast', options],
    [`${DEMONSTRATION_ADDRESS}.example/api/ds/query`, options],
    ['http://demonstration.invalid/api/ds/query'],
    [new URL('https://registry.xila.dev/root.json')],
  ]) {
    sent.length = 0;
    const response = await fetch(resource, ...rest);
    assert.equal(await response.text(), 'from the network');
    assert.equal(sent.length, 1);
    assert.equal(sent[0][0], resource);
    assert.equal(sent[0][1], rest[0]);
  }
});
