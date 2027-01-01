import { Allpass } from "./allpass.js";

type Point = readonly [x: number, y: number, z: number];

// A mid-size club floor in metres: two PA stacks flank the booth and the
// listener stands slightly off-centre, so neither ear hears a mirrored room.
const ROOM: Point = [16, 22, 4.5];
const STACKS: readonly [Point, Point] = [
  [4.5, 1.5, 2.2],
  [11.5, 1.5, 2.2],
];
const LISTENER: Point = [8.9, 9, 1.7];
// Side walls, front/back wall, and floor/ceiling (a crowd soaks up the floor).
const REFLECTIVITY: Point = [0.8, 0.82, 0.5];
const SPEED_OF_SOUND = 343;
const MAX_ORDER = 3;
const TAPS_PER_STACK = 12;
// Anything earlier combs with the direct sound and reads as a small tiled room.
const MIN_DELAY_MS = 6;
const MAX_DELAY_MS = 95;
const EAR_DISTANCE_M = 0.18;
const EAR_SHADOW = 0.55;
/** Each bounce loses more treble; taps are grouped by number of bounces. */
const DAMPING_HZ = [7_500, 5_000, 3_200];
const DIFFUSION_MS = [
  [1.31, 2.87],
  [1.49, 2.63],
];
const DIFFUSION_GAIN = 0.5;

interface Tap {
  stack: number;
  group: number;
  delayMs: [left: number, right: number];
  gain: [left: number, right: number];
}

/** Stereo reflection pattern of the club floor, built with the image-source method. */
export class EarlyReflections {
  private readonly buffers: [Float32Array, Float32Array];
  private readonly mask: number;
  private writeIndex = 0;
  /** Tap delays in frames and gains, ordered by ear, then by damping group. */
  private readonly delays: Int32Array;
  private readonly gains: Float32Array;
  private readonly stacks: Uint8Array;
  private readonly groupEnds: Int32Array;
  private readonly damping: Float32Array;
  private readonly states = new Float32Array(2 * DAMPING_HZ.length);
  private readonly diffusion: Allpass[][];

  constructor(sampleRate: number) {
    const taps = buildTaps();
    const frames = (ms: number) => Math.max(1, Math.round((ms / 1_000) * sampleRate));
    const longest = Math.max(...taps.flatMap((tap) => tap.delayMs.map(frames)));
    const size = 2 ** Math.ceil(Math.log2(longest + 1));
    this.mask = size - 1;
    this.buffers = [new Float32Array(size), new Float32Array(size)];

    this.delays = new Int32Array(taps.length * 2);
    this.gains = new Float32Array(taps.length * 2);
    this.stacks = new Uint8Array(taps.length * 2);
    this.groupEnds = new Int32Array(2 * DAMPING_HZ.length);
    let slot = 0;
    for (let ear = 0; ear < 2; ear += 1) {
      for (let group = 0; group < DAMPING_HZ.length; group += 1) {
        for (const tap of taps) {
          if (tap.group !== group) continue;
          this.delays[slot] = frames(tap.delayMs[ear]!);
          this.gains[slot] = tap.gain[ear]!;
          this.stacks[slot] = tap.stack;
          slot += 1;
        }
        this.groupEnds[ear * DAMPING_HZ.length + group] = slot;
      }
    }
    this.damping = Float32Array.from(
      DAMPING_HZ,
      (hz) => 1 - Math.exp((-2 * Math.PI * hz) / sampleRate),
    );
    this.diffusion = DIFFUSION_MS.map((times) =>
      times.map((ms) => new Allpass(frames(ms), DIFFUSION_GAIN)),
    );
  }

  reset(): void {
    for (const buffer of this.buffers) buffer.fill(0);
    for (const ear of this.diffusion) for (const allpass of ear) allpass.reset();
    this.states.fill(0);
    this.writeIndex = 0;
  }

  process(
    sendLeft: Float32Array,
    sendRight: Float32Array,
    wetLeft: Float32Array,
    wetRight: Float32Array,
    offset: number,
    length: number,
  ): void {
    for (let index = offset; index < offset + length; index += 1) {
      this.buffers[0][this.writeIndex] = sendLeft[index]!;
      this.buffers[1][this.writeIndex] = sendRight[index]!;
      wetLeft[index] = wetLeft[index]! + this.ear(0);
      wetRight[index] = wetRight[index]! + this.ear(1);
      this.writeIndex = (this.writeIndex + 1) & this.mask;
    }
  }

  private ear(ear: number): number {
    const groups = DAMPING_HZ.length;
    let slot = ear === 0 ? 0 : this.groupEnds[groups - 1]!;
    let output = 0;
    for (let group = 0; group < groups; group += 1) {
      const end = this.groupEnds[ear * groups + group]!;
      let sum = 0;
      for (; slot < end; slot += 1) {
        const buffer = this.buffers[this.stacks[slot]!]!;
        sum += buffer[(this.writeIndex - this.delays[slot]!) & this.mask]! * this.gains[slot]!;
      }
      const state = ear * groups + group;
      this.states[state] =
        this.states[state]! + (sum - this.states[state]!) * this.damping[group]!;
      output += this.states[state]!;
    }
    for (const allpass of this.diffusion[ear]!) output = allpass.process(output);
    return output;
  }
}

function buildTaps(): Tap[] {
  const taps = STACKS.flatMap((stack, index) => {
    const direct = distance(stack);
    const images: (Tap & { strength: number })[] = [];
    for (let x = -MAX_ORDER; x <= MAX_ORDER; x += 1) {
      for (let y = -MAX_ORDER; y <= MAX_ORDER; y += 1) {
        for (let z = -MAX_ORDER; z <= MAX_ORDER; z += 1) {
          const order = Math.abs(x) + Math.abs(y) + Math.abs(z);
          if (order === 0 || order > MAX_ORDER) continue;
          const image: Point = [mirror(stack, 0, x), mirror(stack, 1, y), mirror(stack, 2, z)];
          const path = distance(image);
          const delay = ((path - direct) / SPEED_OF_SOUND) * 1_000;
          if (delay < MIN_DELAY_MS || delay > MAX_DELAY_MS) continue;
          const strength =
            (direct / path) *
            REFLECTIVITY[0] ** Math.abs(x) *
            REFLECTIVITY[1] ** Math.abs(y) *
            REFLECTIVITY[2] ** Math.abs(z);
          // -1 arrives from the far left, +1 from the far right.
          const side = (image[0] - LISTENER[0]) / path;
          const lag = ((side * EAR_DISTANCE_M) / SPEED_OF_SOUND) * 1_000;
          images.push({
            stack: index,
            group: Math.min(order, DAMPING_HZ.length) - 1,
            strength,
            delayMs: [delay + Math.max(0, lag), delay + Math.max(0, -lag)],
            gain: [
              strength * (1 - EAR_SHADOW * Math.max(0, side)),
              strength * (1 - EAR_SHADOW * Math.max(0, -side)),
            ],
          });
        }
      }
    }
    return images.sort((a, b) => b.strength - a.strength).slice(0, TAPS_PER_STACK);
  });
  // Unit energy per ear, so the mix control is a real reflected/direct ratio.
  const energy = taps.reduce((sum, tap) => sum + tap.gain[0] ** 2 + tap.gain[1] ** 2, 0) / 2;
  const scale = 1 / Math.sqrt(energy);
  for (const tap of taps) tap.gain = [tap.gain[0] * scale, tap.gain[1] * scale];
  return taps;
}

function mirror(point: Point, axis: 0 | 1 | 2, order: number): number {
  const size = ROOM[axis];
  return order % 2 === 0 ? order * size + point[axis] : (order + 1) * size - point[axis];
}

function distance(point: Point): number {
  return Math.hypot(
    point[0] - LISTENER[0],
    point[1] - LISTENER[1],
    point[2] - LISTENER[2],
  );
}
