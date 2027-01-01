import { createRequire } from "node:module";
import type { DspParams } from "../shared/types.js";

/** The native effect chain in `vendor/loopback-capture/src/dsp`. */
export interface ClubEffects {
  /** Glides to the new parameters over the next blocks. */
  setParams(params: DspParams): void;
  /** Processes up to `DSP_BLOCK_FRAMES` frames in place. */
  process(left: Float32Array, right: Float32Array): void;
}

interface NativeModule {
  ClubEffects?: new (sampleRate: number, params: DspParams) => ClubEffects;
}

const require = createRequire(import.meta.url);
const native = require("loopback-capture") as NativeModule;

export function createClubEffects(sampleRate: number, params: DspParams): ClubEffects {
  if (!native.ClubEffects) {
    throw new Error("The native addon has no club effects. Run `npm run build:capture`.");
  }
  return new native.ClubEffects(sampleRate, params);
}
