import assert from 'node:assert/strict';
import test from 'node:test';

import { diskNameForDate, isManagedDiskName, nextDiskName } from '../disk_names.mjs';

test('new disk names use the local calendar date and suffix collisions', () => {
  const date = new Date(2026, 9, 16, 23, 30);
  assert.equal(diskNameForDate(date, 1), 'xila_2026-10-16.img');
  assert.equal(diskNameForDate(date, 2), 'xila_2026-10-16-2.img');
  assert.equal(
    nextDiskName(date, ['xila_2026-10-16.img', 'xila_2026-10-16-2.img']),
    'xila_2026-10-16-3.img',
  );
});

test('only Xila disk images are managed by the panel', () => {
  assert.equal(isManagedDiskName('xila_drive.img'), true);
  assert.equal(isManagedDiskName('xila_2026-10-16-2.img'), true);
  assert.equal(isManagedDiskName('unrelated.img'), false);
  assert.equal(isManagedDiskName('xila_2026-10-16.txt'), false);
});

test('existing saved selections start in memory while explicit choices survive reload', async () => {
  const { readDiskSelection, writeDiskSelection } = await import('../disk_preferences.mjs');
  const storage = new Map([['xila.selectedDisk', 'xila_drive.img']]);
  globalThis.localStorage = {
    getItem: (key) => storage.get(key),
    setItem: (key, value) => storage.set(key, value),
  };
  try {
    assert.equal(readDiskSelection(), 'memory');
    assert.equal(writeDiskSelection('xila_drive.img'), true);
    assert.equal(readDiskSelection(), 'xila_drive.img');
    assert.equal(writeDiskSelection('memory'), true);
    assert.equal(readDiskSelection(), 'memory');
  } finally {
    delete globalThis.localStorage;
  }
});

test('unavailable browser preferences fall back to memory', async () => {
  const { readDiskSelection, writeDiskSelection } = await import('../disk_preferences.mjs');
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    get() { throw new Error('Storage disabled'); },
  });
  try {
    assert.equal(readDiskSelection(), 'memory');
    assert.equal(writeDiskSelection('xila_drive.img'), false);
  } finally {
    delete globalThis.localStorage;
  }
});

test('a tab consumes its own confirmed rebuild once even if another tab selects a different disk', async () => {
  const { prepareDiskRestart, takeDiskStartup, writeDiskSelection } = await import('../disk_preferences.mjs');
  const makeStorage = () => {
    const values = new Map();
    return {
      getItem: (key) => values.get(key) ?? null,
      setItem: (key, value) => values.set(key, value),
      removeItem: (key) => values.delete(key),
    };
  };
  globalThis.localStorage = makeStorage();
  globalThis.sessionStorage = makeStorage();
  try {
    assert.equal(prepareDiskRestart('xila_drive.img', true), true);
    writeDiskSelection('xila_2026-10-16.img');
    assert.deepEqual(takeDiskStartup(), { name: 'xila_drive.img', rebuild: true });
    assert.deepEqual(takeDiskStartup(), { name: 'xila_2026-10-16.img', rebuild: false });
  } finally {
    delete globalThis.localStorage;
    delete globalThis.sessionStorage;
  }
});

test('turning saved files back on reopens the last saved disk that started', async () => {
  const { readLastSavedDisk, rememberSavedDisk } = await import('../disk_preferences.mjs');
  const storage = new Map();
  globalThis.localStorage = {
    getItem: (key) => storage.get(key) ?? null,
    setItem: (key, value) => storage.set(key, value),
  };
  try {
    assert.equal(readLastSavedDisk(), null);
    rememberSavedDisk('xila_2026-10-16.img');
    assert.equal(readLastSavedDisk(), 'xila_2026-10-16.img');
  } finally {
    delete globalThis.localStorage;
  }
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    get() { throw new Error('Storage disabled'); },
  });
  try {
    assert.equal(readLastSavedDisk(), null);
    assert.doesNotThrow(() => rememberSavedDisk('xila_drive.img'));
  } finally {
    delete globalThis.localStorage;
  }
});

/** Installs the globals of a page that the disk manager uses. */
function installPage(preferences, location) {
  const makeStorage = (values) => ({
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => values.set(key, value),
    removeItem: (key) => values.delete(key),
  });
  const elements = new Map();
  const element = (id) => {
    if (!elements.has(id)) {
      elements.set(id, Object.assign(new EventTarget(), {
        dataset: {},
        classList: { contains: () => false, add() {} },
        replaceChildren() {},
        append() {},
      }));
    }
    return elements.get(id);
  };
  const page = {
    document: { getElementById: element, createElement: () => ({}) },
    localStorage: makeStorage(preferences),
    sessionStorage: makeStorage(new Map()),
    location,
    window: Object.assign(new EventTarget(), {
      confirm: () => true,
      location,
      history: {
        replaceState(state, title, address) {
          const { pathname, search } = new URL(address, 'https://page.invalid');
          Object.assign(location, { pathname, search });
        },
      },
    }),
  };
  Object.assign(globalThis, page);
  const remove = () => { for (const name of Object.keys(page)) delete globalThis[name]; };
  return { element, page, remove };
}

test('the start with Dashboard keeps the stored disk until a visitor chooses a disk', async () => {
  const location = { pathname: '/demonstration/', search: '?start=dashboard' };
  const preferences = new Map([['xila.diskSelection', 'xila_drive.img']]);
  const { element, page, remove } = installPage(preferences, location);
  try {
    const { diskManagerReady, takeDiskStartup } = await import('../disk_manager.mjs');
    const { name } = takeDiskStartup();
    assert.equal(name, 'memory');
    diskManagerReady(name);
    assert.equal(preferences.get('xila.diskSelection'), 'xila_drive.img');
    assert.equal(location.search, '?start=dashboard');

    let restarts = 0;
    page.window.addEventListener('xila-disk-switch', () => { restarts += 1; });
    element('disk-list').value = 'xila_2026-10-16.img';
    element('disk-select').dispatchEvent(new Event('click'));
    assert.equal(restarts, 1);
    assert.deepEqual(location, { pathname: '/demonstration/', search: '' });
    assert.deepEqual(takeDiskStartup(), { name: 'xila_2026-10-16.img', rebuild: false });
  } finally {
    remove();
  }
});

test('a saved disk that does not mount can be rebuilt after a warning about its data', async (context) => {
  const name = 'xila_2026-10-16.img';
  let reloads = 0;
  const location = { pathname: '/', search: '', reload() { reloads += 1; } };
  const { element, page, remove } = installPage(new Map(), location);
  page.window.toggleSidebar = () => {};
  context.mock.getter(globalThis, 'navigator', () => ({
    locks: {},
    storage: {
      getDirectory: async () => ({
        async* entries() { yield [name, { kind: 'file' }]; },
      }),
    },
  }));
  try {
    // The query gives this test its own copy of the module state.
    const manager = await import('../disk_manager.mjs?mount-error');
    const message = `Could not mount ${name}: Corrupt data`;
    manager.diskManagerStartupFailed(name, message, true);
    assert.equal(element('disk-status').textContent, message);

    manager.setSeedVersion('current');
    manager.diskManagerStartupFailed(name, message, true);
    assert.ok(element('disk-status').textContent.startsWith(message));
    assert.match(element('disk-status').textContent, /all files and settings of this disk are lost/);
    await new Promise(setImmediate);
    assert.equal(element('disk-list').value, name);
    assert.equal(element('disk-rebuild').hidden, false);
    assert.equal(element('disk-rebuild').disabled, false);

    element('disk-rebuild').dispatchEvent(new Event('click'));
    assert.equal(reloads, 1);
    assert.deepEqual(manager.takeDiskStartup(), { name, rebuild: true });
  } finally {
    remove();
  }
});

test('the start with Dashboard uses memory and keeps the selected disk', async () => {
  const { requestedStart, takeDiskStartup } = await import('../disk_preferences.mjs');
  globalThis.localStorage = { getItem: () => 'xila_drive.img' };
  try {
    for (const [search, start, name] of [
      ['?start=dashboard', 'dashboard', 'memory'],
      ['?start=other', '', 'xila_drive.img'],
      ['', '', 'xila_drive.img'],
    ]) {
      globalThis.location = { pathname: '/', search };
      assert.equal(requestedStart(), start);
      assert.deepEqual(takeDiskStartup(), { name, rebuild: false });
    }
  } finally {
    delete globalThis.localStorage;
    delete globalThis.location;
  }
});
