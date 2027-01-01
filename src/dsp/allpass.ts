/** Schroeder allpass: smears transients in time without colouring the tone. */
export class Allpass {
  private readonly buffer: Float32Array;
  private index = 0;

  constructor(
    length: number,
    private readonly gain: number,
  ) {
    this.buffer = new Float32Array(Math.max(1, Math.round(length)));
  }

  process(input: number): number {
    const delayed = this.buffer[this.index]!;
    const stored = input + delayed * this.gain;
    this.buffer[this.index] = stored;
    this.index += 1;
    if (this.index >= this.buffer.length) this.index = 0;
    return delayed - stored * this.gain;
  }

  reset(): void {
    this.buffer.fill(0);
    this.index = 0;
  }
}
