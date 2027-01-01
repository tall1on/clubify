import { describe, expect, it } from "vitest";
import { PRESETS } from "../shared/presets.js";
import { DSP_BLOCK_FRAMES, type DspParams } from "../shared/types.js";
import { createClubEffects } from "./club-effects.js";

const RATE = 48_000;
const params = PRESETS.find((preset) => preset.id === "hip-hop")!.params;

function tone(amplitude: number, offset: number): Float32Array {
  return Float32Array.from(
    { length: DSP_BLOCK_FRAMES },
    (_, index) => Math.sin((2 * Math.PI * 60 * (index + offset)) / RATE) * amplitude,
  );
}

describe("native club effects", () => {
  it("runs every preset in place without exceeding the ceiling", () => {
    for (const preset of PRESETS) {
      const effects = createClubEffects(RATE, preset.params);
      let peak = 0;
      for (let block = 0; block < 200; block += 1) {
        const left = tone(0.9, block * DSP_BLOCK_FRAMES);
        const right = left.slice();
        effects.process(left, right);
        for (const sample of left) {
          expect(Number.isFinite(sample)).toBe(true);
          peak = Math.max(peak, Math.abs(sample));
        }
      }
      expect(peak).toBeGreaterThan(0.1);
      expect(peak).toBeLessThanOrEqual(preset.params.effectsEnabled ? 0.8901 : 0.9);
    }
  });

  it("rejects input it cannot process safely", () => {
    const effects = createClubEffects(RATE, params);
    const block = new Float32Array(DSP_BLOCK_FRAMES);
    expect(() => effects.process(block, block)).toThrow(/share memory/);
    expect(() => effects.process(block, new Float32Array(4))).toThrow(/same length/);
    const long = DSP_BLOCK_FRAMES + 1;
    expect(() => effects.process(new Float32Array(long), new Float32Array(long))).toThrow(/at most/);
    expect(() => effects.setParams({ ...params, width: Number.NaN })).toThrow(/width/);
    expect(() => effects.setParams({} as DspParams)).toThrow();
    expect(() => createClubEffects(Number.NaN, params)).toThrow(/sampleRate/);
  });
});
