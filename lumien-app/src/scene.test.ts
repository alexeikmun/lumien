import { test } from 'node:test';
import assert from 'node:assert/strict';
import { sample, parseScene, logical, geometry, createWidget, emptyScene, diskBar, historyKey } from './scene.ts';
import { RealDeviceAdapter } from './adapter.ts';
import { historyReducer, initialHistory, withTelemetry, moveWidgets, takeStartupScene } from './editor.ts';
import { formatMetric, sensors } from './metrics.ts';

test('native coordinates invert zoom and pan', () => {
  for (const scale of [0.2, 0.5, 1, 2]) {
    const r = { left: 230, top: 170, width: 2240 * scale, height: 1080 * scale };
    assert.deepEqual(logical(230 + 1260 * scale, 170 + 80 * scale, r), { x: 1260, y: 80 });
  }
});

test('group movement preserves spacing, respects canvas edges and leaves locked widgets in place', () => {
  const scene = emptyScene();
  const first = { ...createWidget('Text', 100, 20), width: 200 };
  const second = { ...createWidget('Text'), x: 1900, y: 100, width: 300 };
  const locked = { ...createWidget('Text', 0, 0), locked: true };
  scene.widgets = [first, second, locked];
  const moved = moveWidgets(scene, new Set(scene.widgets.map(w => w.id)), 200, -50);
  assert.deepEqual(moved.widgets.map(w => [w.x, w.y]), [[140, 0], [1940, 80], [0, 0]]);
  assert.equal(moved.widgets[2], locked);
  const history = historyReducer(initialHistory(scene), { type: 'commit', scene: moved });
  assert.equal(history.past.length, 1);
  assert.equal(historyReducer(history, { type: 'undo' }).scene, scene);
});

test('layout roundtrip, bounds and trust boundary', () => {
  const s = sample();
  assert.deepEqual(parseScene(JSON.stringify(s)), s);
  assert.equal(geometry({ ...createWidget('Text'), x: 9999 }).x, 1640);
  assert.throws(() => parseScene(JSON.stringify({ ...s, widgets: [s.widgets[0], s.widgets[0]] })));
  assert.throws(() => parseScene(JSON.stringify({ ...s, widgets: [{ ...s.widgets[0], x: NaN }] })));
});

test('sample layout is 100% hardware supported', () => {
  const s = sample();
  for (const w of s.widgets) {
    assert.ok(w.kind === 'Metric value' || w.kind === 'Text');
    assert.ok(w.x + w.width <= 2240);
    assert.ok(w.y + w.height <= 1080);
  }
});

test('real device adapter validates scene in browser mode without errors', async () => {
  const adapter = new RealDeviceAdapter();
  const s = sample();
  const res = await adapter.applyScene(s);
  assert.ok(res.includes('Preview: validated'));
});

test('live readings do not dirty document or undo history', () => {
  const scene = sample();
  const saved = JSON.stringify(scene);
  const preview = withTelemetry(scene, { cpu_load: 99, gpu_temp: 51 });
  assert.equal(JSON.stringify(scene), saved);
  assert.equal(preview.widgets.find(w => w.binding === 'CPU load')!.value, 99);
  assert.equal(initialHistory(scene).past.length, 0);
  assert.deepEqual(parseScene('\uFEFF' + saved), scene);
});

test('rename/drag form one undo step; branch clears redo; open starts fresh history', () => {
  const original = sample();
  const renamed = { ...original, name: 'Renamed layout' };
  let history = initialHistory(original);
  history = historyReducer(history, { type: 'preview', scene: { ...original, name: 'Ren' } });
  history = historyReducer(history, { type: 'preview', scene: renamed });
  history = historyReducer(history, { type: 'commit', scene: renamed, before: original });
  assert.equal(history.past.length, 1);
  history = historyReducer(history, { type: 'undo' });
  assert.deepEqual(history.scene, original);
  history = historyReducer(history, { type: 'redo' });
  assert.deepEqual(history.scene, renamed);
  history = historyReducer(history, { type: 'undo' });
  history = historyReducer(history, { type: 'commit', scene: { ...original, name: 'Different' } });
  assert.equal(history.future.length, 0);
  history = historyReducer(history, { type: 'replace', scene: emptyScene() });
  assert.equal(history.past.length, 0);
  assert.equal(history.future.length, 0);
});

test('startup apply waits for USB and consumes restored scene exactly once', () => {
  const scene = sample();
  const pending = { current: scene as typeof scene | null };
  assert.equal(takeStartupScene(pending, scene, false), null);
  assert.equal(pending.current, scene);
  assert.equal(takeStartupScene(pending, scene, true), scene);
  assert.equal(takeStartupScene(pending, scene, true), null);
  assert.equal(takeStartupScene(pending, scene, false), null);
  // A later reconnect cannot replay a consumed/failed write.
  assert.equal(takeStartupScene(pending, scene, true), null);
});

test('editing while waiting cancels stale startup apply; missing restored file never applies sample', () => {
  const scene = sample();
  const pending = { current: scene as typeof scene | null };
  assert.equal(takeStartupScene(pending, { ...scene, name: 'Edited' }, false), null);
  assert.equal(pending.current, null);
  assert.equal(takeStartupScene(pending, scene, true), null);
  assert.equal(takeStartupScene({ current: null }, scene, true), null);
});

test('network byte rates format and persist above percentage limits', () => {
  const scene = emptyScene();
  scene.widgets = [{ ...createWidget('Metric value'), binding: 'Network download', value: 1_250_000.5 }];
  assert.deepEqual(parseScene(JSON.stringify(scene)), scene);
  const preview = withTelemetry(scene, { network_download: 2_500_000 });
  assert.equal(scene.widgets[0].value, 1_250_000.5);
  assert.deepEqual(formatMetric('Network download', preview.widgets[0].value), { text: '2.5', unit: 'mb/s' });
  for (const binding of ['Network download', 'Network upload']) {
    for (const [rate, text] of [[0, '0.0'], [49_999, '0.0'], [50_000, '0.1'], [225_000, '0.2'], [2_250_000, '2.3'], [2e9, '2000.0'], [null, '--']] as const) {
      assert.deepEqual(formatMetric(binding, rate), { text, unit: 'mb/s' });
    }
  }
  assert.equal(sensors.length, 7);
  assert.throws(() => parseScene(JSON.stringify({ ...scene, widgets: [{ ...scene.widgets[0], value: -1 }] })));
  assert.throws(() => parseScene(JSON.stringify({ ...scene, widgets: [{ ...scene.widgets[0], binding: 'CPU load' }] })));
});

test('disk card settings round-trip and legacy widgets keep their existing shape', () => {
  const oldLayout = sample();
  const disk = { ...createWidget('Disk usage'), drive: 'D', barColor: '#aabbcc', trackColor: '#203040' };
  const scene = { ...oldLayout, widgets: [...oldLayout.widgets, disk] };
  assert.deepEqual(parseScene(JSON.stringify(scene)), scene);
  assert.deepEqual(parseScene(JSON.stringify(oldLayout)), oldLayout);
  for (const [fraction, filled] of [[0, 0], [0.5, 11], [1, 21], [NaN, 0]]) {
    const result = diskBar(disk, fraction);
    assert.equal(result.steps, 21);
    assert.equal(result.filled, filled);
  }
  assert.throws(() => parseScene(JSON.stringify({ ...scene, widgets: [{ ...disk, drive: 'D:\\' }] })), /drive letter/);
});

test('CPU and GPU history widgets save their geometry and bold style and use separate sensors', () => {
  const cpu = createWidget('CPU history', 120, 240);
  const gpu = createWidget('GPU history', 120, 360);
  cpu.bold = true;
  gpu.bold = true;
  const scene = { ...emptyScene(), widgets: [cpu, gpu] };
  assert.deepEqual(parseScene(JSON.stringify(scene)), scene);
  assert.equal(historyKey(cpu.kind), 'cpu_load');
  assert.equal(historyKey(gpu.kind), 'gpu_load');
});

test('memory bar stays bound to RAM and round-trips as a vertical widget', () => {
  const widget = createWidget('Memory bar', 240, 120);
  const scene = { ...emptyScene(), widgets: [widget] };
  assert.equal(widget.binding, 'Memory usage');
  assert.ok(widget.height > widget.width);
  assert.deepEqual(parseScene(JSON.stringify(scene)), scene);
});

test('font family and styles default gracefully and persist', () => {
  const scene = emptyScene();
  const w = createWidget('Text');
  w.fontFamily = 'orbitron';
  w.bold = true;
  w.italic = true;
  scene.widgets = [w];
  const roundtrip = parseScene(JSON.stringify(scene));
  assert.equal(roundtrip.widgets[0].fontFamily, 'orbitron');
  assert.equal(roundtrip.widgets[0].bold, true);
  assert.equal(roundtrip.widgets[0].italic, true);

  // Backward compatibility: JSON missing font fields defaults to roboto, false, false
  const legacyWidget = { ...w };
  delete (legacyWidget as any).fontFamily;
  delete (legacyWidget as any).bold;
  delete (legacyWidget as any).italic;
  const parsedLegacy = parseScene(JSON.stringify({ ...scene, widgets: [legacyWidget] }));
  assert.equal(parsedLegacy.widgets[0].fontFamily, 'roboto');
  assert.equal(parsedLegacy.widgets[0].bold, false);
  assert.equal(parsedLegacy.widgets[0].italic, false);
});

test('snap, grid, split, and bend toolbar options persist and default gracefully', () => {
  const scene = emptyScene();
  scene.snap = true;
  scene.grid = false;
  scene.split = false;
  scene.bend = false;
  const roundtrip = parseScene(JSON.stringify(scene));
  assert.equal(roundtrip.snap, true);
  assert.equal(roundtrip.grid, false);
  assert.equal(roundtrip.split, false);
  assert.equal(roundtrip.bend, false);

  // Backward compatibility: legacy scene without toolbar options defaults gracefully
  const legacyScene = { ...scene };
  delete (legacyScene as any).snap;
  delete (legacyScene as any).grid;
  delete (legacyScene as any).split;
  delete (legacyScene as any).bend;
  const parsedLegacy = parseScene(JSON.stringify(legacyScene));
  assert.equal(parsedLegacy.snap, false);
  assert.equal(parsedLegacy.grid, true);
  assert.equal(parsedLegacy.split, true);
  assert.equal(parsedLegacy.bend, true);
});

test('solid background color and mode persist and validate correctly', () => {
  const scene = emptyScene();
  scene.bgType = 'solid';
  scene.bgColor = '#000000'; // Pure black AMOLED
  const roundtrip = parseScene(JSON.stringify(scene));
  assert.equal(roundtrip.bgType, 'solid');
  assert.equal(roundtrip.bgColor, '#000000');

  // Custom hex color (uppercase normalized to lowercase)
  scene.bgColor = '#1A2127';
  const customRoundtrip = parseScene(JSON.stringify(scene));
  assert.equal(customRoundtrip.bgType, 'solid');
  assert.equal(customRoundtrip.bgColor, '#1a2127');

  // Invalid color falls back to #000000
  (scene as any).bgColor = 'invalid-color';
  const fallback = parseScene(JSON.stringify(scene));
  assert.equal(fallback.bgColor, '#000000');

  // Legacy scene without bgType/bgColor defaults to preset and #000000
  const legacy = emptyScene();
  delete (legacy as any).bgType;
  delete (legacy as any).bgColor;
  const parsedLegacy = parseScene(JSON.stringify(legacy));
  assert.equal(parsedLegacy.bgType, 'preset');
  assert.equal(parsedLegacy.bgColor, '#000000');
});
