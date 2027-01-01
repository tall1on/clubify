const DELAY_SECONDS = 0.00027;
const SHADOW_HZ = 1_100;
const MAX_GAIN = 0.5;

/**
 * Lets each ear hear the opposite PA stack: slightly later and without the
 * treble the head blocks. On headphones this moves the mix out of the head and
 * in front of the listener; on speakers it only narrows the image a little.
 */
export class Crossfeed {
  private gain = 0;
  private readonly left: Float32Array;
  private readonly right: Float32Array;
  private index = 0;
  private leftState = 0;
  private rightState = 0;
  private readonly coefficient: number;

  constructor(sampleRate: number) {
    const frames = Math.max(1, Math.round(DELAY_SECONDS * sampleRate));
    this.left = new Float32Array(frames);
    this.right = new Float32Array(frames);
    this.coefficient = 1 - Math.exp((-2 * Math.PI * SHADOW_HZ) / sampleRate);
  }

  setAmount(amount: number): void {
    this.gain = Math.min(1, Math.max(0, amount)) * MAX_GAIN;
  }

  reset(): void {
    this.left.fill(0);
    this.right.fill(0);
    this.index = 0;
    this.leftState = 0;
    this.rightState = 0;
  }

  processBlock(left: Float32Array, right: Float32Array, offset: number, length: number): void {
    const gain = this.gain;
    for (let index = offset; index < offset + length; index += 1) {
      this.leftState += (this.left[this.index]! - this.leftState) * this.coefficient;
      this.rightState += (this.right[this.index]! - this.rightState) * this.coefficient;
      const leftSample = left[index]!;
      const rightSample = right[index]!;
      this.left[this.index] = leftSample;
      this.right[this.index] = rightSample;
      this.index += 1;
      if (this.index >= this.left.length) this.index = 0;
      // Subtracting the low-passed own channel keeps centred bass and vocals at
      // their original level; only the left/right difference shrinks.
      left[index] = leftSample + (this.rightState - this.leftState) * gain;
      right[index] = rightSample + (this.leftState - this.rightState) * gain;
    }
  }
}
