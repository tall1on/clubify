import { Allpass } from "./allpass.js";

const LINE_TIMES_MS = [
  29.3, 31.9, 34.7, 37.1, 40.3, 43.3, 46.1, 49.9, 53.3, 56.9, 60.1, 64.3, 68.9, 73.1, 78.7, 83.9,
];
const DIFFUSION_TIMES_MS = [
  [4.77, 7.13, 10.7, 13.9],
  [5.21, 6.79, 11.3, 13.1],
];
const DIFFUSION_GAIN = 0.62;
const MAX_PREDELAY_MS = 60;
const MIN_SIZE_SCALE = 0.7;
const SIZE_SCALE_RANGE = 0.6;
const MAX_SIZE_SCALE = MIN_SIZE_SCALE + SIZE_SCALE_RANGE;
const MODULATION_DEPTH_MS = 0.3;
const DELAY_SMOOTHING = 0.001;
const PREDELAY_SMOOTHING = 0.0006;
const MOD_TABLE_SIZE = 2_048;
/** Concrete barely absorbs bass, so the low end of a club rings longer. */
const BASS_RATIO = 1.35;
const BASS_HZ = 220;
const MAX_DAMPING_HZ = 13_000;
const DAMPING_RANGE = 0.82;

const MOD_TABLE = buildModulationTable();

export interface ReverbSettings {
  size: number;
  damping: number;
  sampleRate: number;
  predelayMs?: number;
}

class DelayLine {
  private readonly buffer: Float32Array;
  private index = 0;
  private bassState = 0;
  private dampState = 0;
  private midGain = 0.8;
  private bassExtra = 0;
  private dampCoefficient = 0.6;
  private targetDelay: number;
  private smoothedDelay: number;
  private readonly depth: number;
  private readonly bassCoefficient: number;
  private phase: number;
  private readonly phaseIncrement: number;

  constructor(maxDelay: number, sampleRate: number, lfoHz: number, phase: number) {
    this.depth = Math.max(1, Math.round((MODULATION_DEPTH_MS / 1_000) * sampleRate));
    this.buffer = new Float32Array(maxDelay + this.depth + 2);
    this.targetDelay = maxDelay;
    this.smoothedDelay = maxDelay;
    this.phase = phase * MOD_TABLE_SIZE;
    this.phaseIncrement = (lfoHz * MOD_TABLE_SIZE) / sampleRate;
    this.bassCoefficient = 1 - Math.exp((-2 * Math.PI * BASS_HZ) / sampleRate);
  }

  configure(midGain: number, bassGain: number, dampCoefficient: number, delay: number): void {
    this.midGain = midGain;
    this.bassExtra = bassGain - midGain;
    this.dampCoefficient = dampCoefficient;
    const maxDelay = this.buffer.length - this.depth - 2;
    this.targetDelay = Math.min(maxDelay, Math.max(1, delay));
  }

  read(): number {
    this.smoothedDelay += (this.targetDelay - this.smoothedDelay) * DELAY_SMOOTHING;
    this.phase += this.phaseIncrement;
    if (this.phase >= MOD_TABLE_SIZE) this.phase -= MOD_TABLE_SIZE;
    const modulation = (MOD_TABLE[Math.floor(this.phase)]! * 0.5 + 0.5) * this.depth;
    const size = this.buffer.length;
    let position = this.index - this.smoothedDelay - modulation;
    if (position < 0) position += size;
    if (position >= size) position -= size;
    const first = Math.floor(position);
    const second = first + 1 >= size ? 0 : first + 1;
    const fraction = position - first;
    const a = this.buffer[first]!;
    return a + (this.buffer[second]! - a) * fraction;
  }

  /** Loop loss per pass: longest in the bass, shortest in the treble. */
  decay(sample: number): number {
    this.bassState += (sample - this.bassState) * this.bassCoefficient;
    const shaped = sample * this.midGain + this.bassState * this.bassExtra;
    this.dampState += (shaped - this.dampState) * this.dampCoefficient;
    return this.dampState;
  }

  write(value: number): void {
    this.buffer[this.index] = value;
    this.index += 1;
    if (this.index >= this.buffer.length) this.index = 0;
  }

  reset(): void {
    this.buffer.fill(0);
    this.bassState = 0;
    this.dampState = 0;
    this.index = 0;
    this.smoothedDelay = this.targetDelay;
  }
}

/** Sixteen-line feedback delay network with a true stereo input. */
export class Reverb {
  private lines: DelayLine[] = [];
  private diffusion: Allpass[][] = [];
  private predelay: [Float32Array, Float32Array] = [new Float32Array(1), new Float32Array(1)];
  private predelayIndex = 0;
  private predelayTarget = 0;
  private predelayCurrent = 0;
  private sampleRate = 0;
  private inputGain = 0;
  private readonly vector = new Float64Array(LINE_TIMES_MS.length);

  constructor(sampleRate: number) {
    this.configure({ size: 0.6, damping: 0.45, sampleRate });
  }

  private build(sampleRate: number): void {
    const count = LINE_TIMES_MS.length;
    const frames = (ms: number) => Math.max(1, Math.round((ms / 1_000) * sampleRate));
    this.lines = LINE_TIMES_MS.map(
      (ms, line) =>
        new DelayLine(frames(ms * MAX_SIZE_SCALE) + 1, sampleRate, 0.13 + line * 0.017, line / count),
    );
    this.diffusion = DIFFUSION_TIMES_MS.map((times) =>
      times.map((ms) => new Allpass(frames(ms), DIFFUSION_GAIN)),
    );
    const predelayFrames = frames(MAX_PREDELAY_MS) + 2;
    this.predelay = [new Float32Array(predelayFrames), new Float32Array(predelayFrames)];
    this.predelayIndex = 0;
    this.sampleRate = sampleRate;
  }

  configure(settings: ReverbSettings): void {
    const rebuilt = settings.sampleRate !== this.sampleRate;
    if (rebuilt) this.build(settings.sampleRate);
    const size = Math.min(0.95, Math.max(0.2, settings.size));
    const damping = Math.min(1, Math.max(0, settings.damping));
    this.predelayTarget = Math.min(
      this.predelay[0].length - 2,
      Math.max(0, Math.round(((settings.predelayMs ?? 20) / 1_000) * this.sampleRate)),
    );
    if (rebuilt) this.predelayCurrent = this.predelayTarget;

    const scale = MIN_SIZE_SCALE + size * SIZE_SCALE_RANGE;
    const rt60 = 0.35 + size * 1.7;
    const dampingHz = MAX_DAMPING_HZ * (1 - DAMPING_RANGE * damping);
    const dampCoefficient = 1 - Math.exp((-2 * Math.PI * dampingHz) / this.sampleRate);
    let loss = 0;
    for (let line = 0; line < this.lines.length; line += 1) {
      const seconds = (LINE_TIMES_MS[line]! * scale) / 1_000;
      const midGain = Math.pow(10, (-3 * seconds) / rt60);
      const bassGain = Math.pow(10, (-3 * seconds) / (rt60 * BASS_RATIO));
      loss += 1 - midGain * midGain;
      this.lines[line]!.configure(
        midGain,
        bassGain,
        dampCoefficient,
        Math.round(seconds * this.sampleRate),
      );
    }
    // Unit energy for any decay time: size changes the room, not its level.
    this.inputGain = Math.sqrt((2 * loss) / this.lines.length / this.lines.length);
  }

  reset(): void {
    for (const line of this.lines) line.reset();
    for (const channel of this.diffusion) for (const allpass of channel) allpass.reset();
    for (const buffer of this.predelay) buffer.fill(0);
    this.predelayIndex = 0;
    this.predelayCurrent = this.predelayTarget;
  }

  process(
    sendLeft: Float32Array,
    sendRight: Float32Array,
    wetLeft: Float32Array,
    wetRight: Float32Array,
    offset: number,
    length: number,
  ): void {
    const { lines, vector } = this;
    const count = lines.length;
    const [predelayLeft, predelayRight] = this.predelay;
    const predelaySize = predelayLeft.length;
    const normalization = 1 / Math.sqrt(count);

    for (let index = offset; index < offset + length; index += 1) {
      predelayLeft[this.predelayIndex] = sendLeft[index]!;
      predelayRight[this.predelayIndex] = sendRight[index]!;
      this.predelayCurrent += (this.predelayTarget - this.predelayCurrent) * PREDELAY_SMOOTHING;
      const whole = Math.floor(this.predelayCurrent);
      const fraction = this.predelayCurrent - whole;
      const newer = (this.predelayIndex - whole + predelaySize) % predelaySize;
      const older = newer === 0 ? predelaySize - 1 : newer - 1;
      let inputLeft = predelayLeft[newer]! * (1 - fraction) + predelayLeft[older]! * fraction;
      let inputRight = predelayRight[newer]! * (1 - fraction) + predelayRight[older]! * fraction;
      this.predelayIndex += 1;
      if (this.predelayIndex >= predelaySize) this.predelayIndex = 0;

      for (const allpass of this.diffusion[0]!) inputLeft = allpass.process(inputLeft);
      for (const allpass of this.diffusion[1]!) inputRight = allpass.process(inputRight);
      inputLeft *= this.inputGain;
      inputRight *= this.inputGain;

      let left = 0;
      let right = 0;
      for (let line = 0; line < count; line += 1) {
        const output = lines[line]!.read();
        vector[line] = lines[line]!.decay(output);
        // Alternating signs keep the lines from summing into a comb.
        const signed = (line & 2) === 0 ? output : -output;
        if ((line & 1) === 0) left += signed;
        else right += signed;
      }

      hadamard(vector);

      for (let line = 0; line < count; line += 1) {
        const input = (line & 1) === 0 ? inputLeft : inputRight;
        const signed = (line & 4) === 0 ? input : -input;
        lines[line]!.write(signed + vector[line]! * normalization);
      }

      wetLeft[index] = wetLeft[index]! + left;
      wetRight[index] = wetRight[index]! + right;
    }
  }
}

function buildModulationTable(): Float32Array {
  const table = new Float32Array(MOD_TABLE_SIZE);
  for (let index = 0; index < MOD_TABLE_SIZE; index += 1) {
    table[index] = Math.sin((2 * Math.PI * index) / MOD_TABLE_SIZE);
  }
  return table;
}

function hadamard(vector: Float64Array): void {
  const length = vector.length;
  for (let stride = 1; stride < length; stride *= 2) {
    for (let start = 0; start < length; start += stride * 2) {
      for (let index = start; index < start + stride; index += 1) {
        const a = vector[index]!;
        const b = vector[index + stride]!;
        vector[index] = a + b;
        vector[index + stride] = a - b;
      }
    }
  }
}
