import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

test('the embedded HUD scripts share a scope and track real microphone levels', () => {
  let now = 0;
  const context = vm.createContext({
    performance: { now: () => now },
    document: { querySelector: () => ({}) },
  });
  const read = path => readFileSync(new URL(path, import.meta.url), 'utf8');
  vm.runInContext(read('../design-system/components.js'), context);
  vm.runInContext(read('../src/hud.html').split('<script>')[1].split('</script>')[0], context);

  for (const notch of [true, false]) {
    const heights = [];
    context.meter = Array.from({ length: notch ? 13 : 11 }, (_, i) => ({
      style: { setProperty: (_, value) => (heights[i] = parseFloat(value)) },
    }));
    vm.runInContext(`bars = meter; notchMode = ${notch}`, context);
    const feed = (rms, frames) => {
      for (let i = 0; i < frames; i++) {
        now += 24;
        context.level(rms);
      }
      return Math.max(...heights);
    };
    assert.equal(feed(0, 40), 2);
    const quiet = feed(0.001, 12);
    assert.ok(quiet > 4);
    const speech = feed(0.04, 12);
    assert.ok(speech > quiet + 6 && speech <= (notch ? 24 : 19));
    if (notch) {
      assert.ok(speech > 22);
      assert.equal(feed(0.1, 8), 24);
      feed(0, 3);
      assert.ok(heights[6] > heights[12] + 8);
    }
    assert.equal(feed(0, 40), 2);
  }
});
