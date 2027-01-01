const LOOKAHEAD_SECONDS = 0.005;
/** Covers half a cycle of 33 Hz, so the gain cannot ripple along with a bassline. */
const HOLD_SECONDS = 0.015;
const RELEASE_SECONDS = 0.15;
/** -1 dBFS leaves room for peaks between samples in the DAC. */
const CEILING = 0.89;

/**
 * Look-ahead peak limiter. The required gain is held over a sliding window,
 * released slowly, and then averaged over the look-ahead. The average is never
 * above what the delayed sample needs, so the ceiling holds without any
 * clipping, and the gain curve has no corners that would add distortion.
 */
export class Limiter {
  private readonly lookahead: number;
  private readonly delayLeft: Float32Array;
  private readonly delayRight: Float32Array;
  private delayIndex = 0;
  private released = 1;
  private readonly releaseCoefficient: number;

  /** Monotonic queue holding the peak of the last `hold` samples. */
  private readonly hold: number;
  private readonly peaks: Float32Array;
  private readonly positions: Float64Array;
  private head = 0;
  private count = 0;
  private position = 0;

  private readonly history: Float64Array;
  private historyIndex = 0;
  private historySum: number;

  constructor(sampleRate: number) {
    this.lookahead = Math.max(1, Math.round(LOOKAHEAD_SECONDS * sampleRate));
    this.hold = this.lookahead + 1 + Math.round(HOLD_SECONDS * sampleRate);
    this.delayLeft = new Float32Array(this.lookahead);
    this.delayRight = new Float32Array(this.lookahead);
    this.peaks = new Float32Array(this.hold);
    this.positions = new Float64Array(this.hold);
    this.history = new Float64Array(this.lookahead + 1).fill(1);
    this.historySum = this.history.length;
    this.releaseCoefficient = 1 - Math.exp(-1 / (RELEASE_SECONDS * sampleRate));
  }

  get lookaheadFrames(): number {
    return this.lookahead;
  }

  /** Gain applied to the newest output sample; 1 while the limiter is idle. */
  get gain(): number {
    return Math.min(1, this.historySum / this.history.length);
  }

  reset(): void {
    this.delayLeft.fill(0);
    this.delayRight.fill(0);
    this.delayIndex = 0;
    this.released = 1;
    this.head = 0;
    this.count = 0;
    this.position = 0;
    this.history.fill(1);
    this.historyIndex = 0;
    this.historySum = this.history.length;
  }

  processBlock(left: Float32Array, right: Float32Array, offset: number, length: number): void {
    for (let index = offset; index < offset + length; index += 1) {
      const peak = this.slidingPeak(Math.max(Math.abs(left[index]!), Math.abs(right[index]!)));
      const required = peak > CEILING ? CEILING / peak : 1;
      this.released = Math.min(
        required,
        this.released + (1 - this.released) * this.releaseCoefficient,
      );
      // Snap to unity so an idle limiter is bit-transparent.
      if (this.released > 1 - 1e-7) this.released = 1;

      this.historySum += this.released - this.history[this.historyIndex]!;
      this.history[this.historyIndex] = this.released;
      this.historyIndex += 1;
      if (this.historyIndex >= this.history.length) {
        this.historyIndex = 0;
        // Recompute once per cycle so rounding can never accumulate.
        let sum = 0;
        for (const value of this.history) sum += value;
        this.historySum = sum;
      }
      const gain = this.gain;

      const delayedLeft = this.delayLeft[this.delayIndex]!;
      const delayedRight = this.delayRight[this.delayIndex]!;
      this.delayLeft[this.delayIndex] = left[index]!;
      this.delayRight[this.delayIndex] = right[index]!;
      this.delayIndex += 1;
      if (this.delayIndex >= this.lookahead) this.delayIndex = 0;
      left[index] = delayedLeft * gain;
      right[index] = delayedRight * gain;
    }
  }

  private slidingPeak(magnitude: number): number {
    const size = this.hold;
    if (this.count > 0 && this.positions[this.head]! <= this.position - size) {
      this.head = (this.head + 1) % size;
      this.count -= 1;
    }
    while (
      this.count > 0 &&
      this.peaks[(this.head + this.count - 1) % size]! <= magnitude
    ) {
      this.count -= 1;
    }
    const tail = (this.head + this.count) % size;
    this.peaks[tail] = magnitude;
    this.positions[tail] = this.position;
    this.count += 1;
    this.position += 1;
    return this.peaks[this.head]!;
  }
}
