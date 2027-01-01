import { Biquad, lowPass } from "./biquad.js";

/** Low enough to keep voices out of the shaper, where they would intermodulate. */
const CROSSOVER_HZ = 100;
const DRIVE_RANGE = 4;
const MAKEUP_RANGE = 0.5;
const SMALL_DELTA = 1e-5;

/**
 * Drives only the low band, like an amp working hard on the subs. The stage
 * adds the difference between the driven and the clean low band to the
 * untouched input. Recombining split bands and blending that with the dry
 * signal would cancel around the crossover, right where a kick has its punch.
 */
export class Saturation {
  private drive = 1;
  private makeup = 1;
  private wet = 0;
  private readonly lowLeft = new Biquad();
  private readonly lowRight = new Biquad();
  private readonly shaperLeft = new Shaper();
  private readonly shaperRight = new Shaper();

  constructor(sampleRate = 48_000) {
    const low = lowPass(sampleRate, CROSSOVER_HZ, Math.SQRT1_2);
    this.lowLeft.setCoefficients(low);
    this.lowRight.setCoefficients(low);
  }

  setAmount(amount: number): void {
    const clamped = Math.min(1, Math.max(0, amount));
    this.drive = 1 + clamped * DRIVE_RANGE;
    this.makeup = 1 + clamped * MAKEUP_RANGE;
    this.wet = clamped;
  }

  reset(): void {
    this.lowLeft.reset();
    this.lowRight.reset();
    this.shaperLeft.reset();
    this.shaperRight.reset();
  }

  processBlock(left: Float32Array, right: Float32Array, offset: number, length: number): void {
    const { drive, wet } = this;
    const gain = this.makeup / drive;
    for (let index = offset; index < offset + length; index += 1) {
      const lowLeft = this.lowLeft.process(left[index]!);
      const lowRight = this.lowRight.process(right[index]!);
      left[index] = left[index]! + (this.shaperLeft.process(lowLeft * drive) * gain - lowLeft) * wet;
      right[index] =
        right[index]! + (this.shaperRight.process(lowRight * drive) * gain - lowRight) * wet;
    }
  }
}

/** tanh with first-order antiderivative anti-aliasing. */
class Shaper {
  private previous = 0;
  private previousLogCosh = 0;

  process(value: number): number {
    const current = logCosh(value);
    const delta = value - this.previous;
    const output =
      Math.abs(delta) < SMALL_DELTA
        ? Math.tanh((value + this.previous) * 0.5)
        : (current - this.previousLogCosh) / delta;
    this.previous = value;
    this.previousLogCosh = current;
    return output;
  }

  reset(): void {
    this.previous = 0;
    this.previousLogCosh = 0;
  }
}

function logCosh(value: number): number {
  const magnitude = Math.abs(value);
  return magnitude + Math.log1p(Math.exp(-2 * magnitude)) - Math.LN2;
}
