import { beforeEach, expect, test, vi } from 'vitest';

const fake = vi.hoisted(() => ({
  discovery: false,
  paths: [] as string[],
  crash: false, quota: false, closed: 0, removed: [] as string[], current: '',
  inspected: [] as string[],
  pending: undefined as undefined | { resolve: (value: unknown) => void; reject: (error: Error) => void },
  pause: false,
}));
vi.mock('./analytics', () => ({ analyticsEnabled: () => false, configureAnalytics: vi.fn(), track: vi.fn(), trackOperation: vi.fn(), bucket: String }));
vi.mock('./worker-client', () => ({ WorkerClient: class {
  async initialize() { return { version: '0.11.1', formats: [
    { token: 'matpower', family: 'transmission', canRead: true, canEmit: true, extension: 'm' },
    { token: 'powermodels-json', family: 'transmission', canRead: true, canEmit: true, extension: 'json' },
  ] }; }
  async request(type: string, data: any) {
    if (type === 'discover' && fake.discovery) return { ok: true, candidates: data.files.map((f: any) => ({ status: 'selectable', selection: { root: null, primary: f.path, format: 'matpower', operation: 'parse' } })) };
    if (type === 'inspect') { fake.current = data.name; fake.inspected.push(data.name); return { ok: true, format: 'matpower', family: 'transmission', valueType: 'powerio.BalancedNetwork', diagnostics: [] }; }
    if (type === 'emit') {
      if (fake.crash && fake.current === 'broken.m') throw new Error('WASM stopped');
      if (fake.pause) return new Promise((resolve, reject) => { fake.pending = { resolve, reject }; });
      return { ok: true, fidelity: 'canonical', diagnostics: [], artifacts: [{ path: data.name, bytes: new Uint8Array([1, 2, 3]) }] };
    }
    return {};
  }
  close() { fake.closed++; fake.pending?.reject(new Error('Cancelled')); fake.pending = undefined; }
} }));
vi.mock('./artifacts', () => ({ download: vi.fn(), ArtifactStore: class {
  async initialize() {}
  async put() { if (fake.quota) throw new Error('Quota exceeded'); }
  async remove(key: string) { fake.removed.push(key); }
  async clear() {}
  async zip(entries: { path: string }[]) { fake.paths = entries.map(entry => entry.path); return new Blob(); }
  dispose() {}
} }));
import { ConverterController } from './controller';
import { ArtifactStore } from './artifacts';
import { BlobReader, BlobWriter, ZipWriter } from '@zip.js/zip.js';

async function archive(name: string, path: string) {
  const zip = new ZipWriter(new BlobWriter(), { useWebWorkers: false });
  await zip.add(path, new BlobReader(new Blob(['content'])));
  return new File([await zip.close()], name);
}

test('ZIP roots stay distinct after display-name normalization and beside loose folders', async () => {
  fake.discovery = true;
  const controller = new ConverterController();
  await controller.addEntries([
    { path: 'study one.zip', file: await archive('study one.zip', 'master.dss') },
    { path: 'study_one.zip', file: await archive('study_one.zip', 'shared.inc') },
    { path: 'study_one/outside.inc', file: file('outside.inc') },
  ]);
  const master = controller.state.jobs.find(j => j.primary === 'master.dss')!;
  const sibling = controller.state.jobs.find(j => j.primary === 'shared.inc')!;
  expect(master.selection?.root).not.toBe(sibling.selection?.root);
  expect(master.files).toEqual(['master.dss']);
  expect(sibling.files).toEqual(['shared.inc']);
  controller.dispose();
});

beforeEach(() => {
  fake.discovery = false;
  fake.paths = []; fake.crash = false; fake.quota = false; fake.pause = false; fake.closed = 0; fake.removed = []; fake.pending = undefined;
  fake.inspected = [];
  vi.stubGlobal('document', { documentElement: { dataset: {} } });
  vi.stubGlobal('location', { hash: '' });
});
const file = (name: string) => new File(['mpc.version = 2;'], name);

test('a file selected while Clear all is removing artifacts stays in the new batch', async () => {
  const controller = new ConverterController();
  await controller.addFiles([file('old.m')]);
  const store = vi.spyOn(ArtifactStore.prototype, 'clear').mockImplementationOnce(
    () => new Promise<void>(resolve => setImmediate(resolve)),
  );
  try {
    await Promise.all([controller.clear(), controller.addFiles([file('next.m')])]);
    expect(controller.state.jobs.map(job => job.name)).toEqual(['next.m']);
  } finally {
    store.mockRestore();
    controller.dispose();
  }
});

test('unavailable acquisitions cannot bypass rejection through retry or interpretation controls', async () => {
  const controller = new ConverterController();
  await controller.addEntries([
    { path: 'broken/Master.dss', file: file('Master.dss') },
    { path: 'broken/loads.inc', directory: false, error: { code: 'WEB.INPUT.ACQUISITION', message: 'Choose the folder again.' } },
    { path: 'working.m', file: file('working.m') },
  ]);
  const broken = controller.state.jobs.find(job => job.acquisitionFailed)!;
  await controller.retry(broken.id);
  await controller.setFormat(broken.id, 'matpower');
  await controller.setPrimary(broken.id, 'Master.dss');
  await controller.addMissingFiles(broken.id, [file('loads.inc')]);
  await controller.convert();
  expect(broken.status).toBe('error');
  expect(fake.inspected.every(name => name === 'working.m')).toBe(true);
  expect(controller.state.jobs.find(job => job.name === 'working.m')?.outputs).toHaveLength(1);
  controller.dispose();
});

test('cancelled acquisition cannot append cases after its pending callback finishes', async () => {
  const controller = new ConverterController();
  let finish!: (file: File) => void;
  const adding = controller.addDroppedEntries([{ isFile: true, name: 'pending.m', file: success => { finish = success; }, createReader: () => { throw new Error(); } }]);
  await vi.waitFor(() => expect(finish).toBeTypeOf('function'));
  controller.cancel(); finish(file('pending.m')); await adding;
  expect(controller.state.jobs).toEqual([]);
  expect(fake.inspected).toEqual([]);
  controller.dispose();
});

test('an unreadable discovery input has a retryable error while its independent neighbor converts', async () => {
  const broken = file('broken.dss');
  const read = vi.spyOn(broken, 'text').mockRejectedValueOnce(new DOMException('Cannot read this file.', 'NotReadableError'));
  const controller = new ConverterController();
  await controller.addFiles([broken, file('working.m')]);
  expect(controller.state.error).toBe('');
  expect(controller.state.jobs).toHaveLength(2);
  const bad = controller.state.jobs.find(job => job.files.includes('broken.dss'))!;
  expect(bad.status).toBe('error');
  expect(bad.diagnostics[0].code).toBe('WEB.INPUT.DISCOVERY');
  expect(controller.state.jobs.find(job => job.name === 'working.m')?.status).toBe('ready');
  expect(fake.inspected).toEqual(['working.m']);
  await controller.convert();
  expect(controller.state.jobs.find(job => job.name === 'working.m')?.outputs[0].status).toBe('converted');
  await controller.retry(bad.id);
  expect(read).toHaveBeenCalledTimes(2);
  expect(controller.state.jobs).toHaveLength(2);
  expect(controller.state.jobs.every(job => job.status !== 'error')).toBe(true);
  controller.dispose();
});

test('loose oversized DSS files are refused before discovery and cannot bypass the guard by retrying', async () => {
  const large = file('oversized.dss');
  Object.defineProperty(large, 'size', { value: 64 * 1024 * 1024 + 1 });
  const read = vi.spyOn(large, 'text');
  const controller = new ConverterController();
  await controller.addFiles([large, file('working.m')]);
  expect(read).not.toHaveBeenCalled();
  expect(controller.state.error).toBe('');
  const bad = controller.state.jobs.find(job => job.files.includes('oversized.dss'))!;
  expect(bad.status).toBe('error');
  expect(bad.diagnostics[0].code).toBe('WEB.INPUT.LIMIT');
  expect(controller.state.jobs.find(job => job.name === 'working.m')?.status).toBe('ready');
  await controller.retry(bad.id);
  expect(read).not.toHaveBeenCalled();
  expect(controller.state.jobs).toHaveLength(2);
  expect(controller.state.jobs.filter(job => job.status === 'error')).toHaveLength(1);
  controller.dispose();
});

test('cancel during discovery stops later reads and cannot append stale jobs', async () => {
  const slow = file('Master.dss'), later = file('other.dss');
  let finish!: (text: string) => void;
  const reading = vi.spyOn(slow, 'text').mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  const unread = vi.spyOn(later, 'text');
  const controller = new ConverterController();
  const adding = controller.addFiles([slow, later]);
  await vi.waitFor(() => expect(reading).toHaveBeenCalled());
  controller.cancel(); finish(''); await adding;
  expect(unread).not.toHaveBeenCalled();
  expect(controller.state.jobs).toEqual([]);
  controller.dispose();
});

test('a trapped writer leaves an error result and the next case still completes', async () => {
  const controller = new ConverterController();
  await controller.addFiles([file('broken.m'), file('working.m')]);
  fake.crash = true;
  await controller.convert();
  expect(controller.state.jobs[0].outputs[0].diagnostics[0].code).toBe('WEB.CONVERT.WORKER');
  expect(controller.state.jobs[1].outputs[0].status).toBe('converted');
  expect(fake.closed).toBeGreaterThan(0);
  controller.dispose();
});

test('changing interpretation invalidates stored artifacts before converting again', async () => {
  const controller = new ConverterController();
  await controller.addFiles([file('case.m')]);
  await controller.convert();
  const job = controller.state.jobs[0];
  const oldOutput = job.outputs[0].id;
  await controller.setFormat(job.id, 'matpower');
  expect(controller.state.jobs[0].outputs).toEqual([]);
  expect(fake.removed).toContain(`${oldOutput}-0`);
  await controller.convert();
  expect(controller.state.jobs[0].outputs[0].id).not.toBe(oldOutput);
  controller.dispose();
});

test('cancel interrupts an active worker and preserves previously completed outputs', async () => {
  const controller = new ConverterController();
  await controller.addFiles([file('case.m')]);
  await controller.convert();
  const original = controller.state.jobs[0].outputs[0].id;
  controller.setTargets('transmission', ['matpower', 'powermodels-json']);
  fake.pause = true;
  const active = controller.convert();
  await vi.waitFor(() => expect(fake.pending).toBeTruthy());
  controller.cancel();
  await active;
  expect(controller.state.phase).toBe('idle');
  expect(controller.state.jobs[0].outputs.map(output => output.id)).toEqual([original]);
  fake.pause = false;
  await controller.retry();
  await controller.convert();
  expect(controller.state.jobs[0].outputs).toHaveLength(2);
  controller.dispose();
});

test('storage exhaustion retains completed results and replaces a retried error', async () => {
  const controller = new ConverterController();
  await controller.addFiles([file('case.m')]);
  await controller.convert();
  const original = controller.state.jobs[0].outputs[0].id;
  controller.setTargets('transmission', ['matpower', 'powermodels-json']);
  fake.quota = true;
  await controller.convert();
  expect(controller.state.jobs[0].outputs[0].id).toBe(original);
  expect(controller.state.jobs[0].outputs[1].diagnostics[0].code).toBe('WEB.STORAGE.FULL');
  await controller.convert();
  expect(controller.state.jobs[0].outputs).toHaveLength(2);
  fake.quota = false;
  await controller.convert();
  expect(controller.state.jobs[0].outputs.every(output => output.status !== 'error')).toBe(true);
  controller.dispose();
});


test('batch archive paths remain unique for duplicate and suffixed case names', async () => {
  const controller = new ConverterController();
  await controller.addFiles([file('case.m'), file('case.m'), file('case-2.m'), file('CASE.m')]);
  await controller.convert();
  await controller.downloadAll();
  expect(fake.paths).toHaveLength(4);
  const directories = fake.paths.map(path => path.split('/')[1].toLowerCase());
  expect(new Set(directories).size).toBe(4);
  controller.dispose();
});


test('shared candidates are parsed only when selected for inspection or conversion', async () => {
  fake.discovery = true;
  const controller = new ConverterController();
  await controller.addFiles([file('first.m'), file('second.m')]);
  expect(controller.state.jobs.map(j => j.status)).toEqual(['queued', 'queued']);
  expect(fake.inspected).toEqual([]);
  await controller.retry(controller.state.jobs[0].id);
  expect(fake.inspected).toEqual(['first.m']);
  await controller.convert();
  expect(controller.state.jobs.every(j => j.outputs.length === 1)).toBe(true);
  controller.dispose();
});
