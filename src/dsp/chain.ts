import { Biquad, highPass, highShelf, lowPass, lowShelf, peaking, StereoBiquad } from "./biquad.js";
import { Compressor } from "./compressor.js";
import { Crossfeed } from "./crossfeed.js";
import { EarlyReflections } from "./early-reflections.js";
import { Limiter } from "./limiter.js";
import { Reverb } from "./reverb.js";
import { Saturation } from "./saturation.js";
import { SubHarmonics } from "./sub-harmonics.js";
import type { DspParams } from "../shared/types.js";

const SMOOTHING = 0.18;
const HEADROOM_TRIM = 0.5;
const HEADROOM_MAKEUP = 2;
const DUCK_LOWPASS_HZ = 150;
const DUCK_ATTACK_SECONDS = 0.004;
const DUCK_RELEASE_SECONDS = 0.12;
const DUCK_DEPTH = 0.6;
// Reflections and reverb both return unit energy, so these are real
// reflected-to-direct ratios.
const EARLY_GAIN = 1.5;
const LATE_GAIN = 1.1;
/** Subs are summed to mono below this, as on any club system. */
const MONO_BASS_HZ = 110;
/** The room gets the bass too; without it the low end never leaves the speaker. */
const SEND_HIGH_PASS_HZ = 38;
const SEND_LOW_PASS_HZ = 7_500;
const SEND_BASS_HZ = 160;
const SEND_BASS_DB = -3;
const SEND_Q = 0.5;
// The PA stays bright and only the room is dark: the direct sound gets a shallow
// shelf, never a low-pass, so the top octave of a lossless source survives.
const AIR_OPEN_HZ = 20_000;
const AIR_DB_PER_OCTAVE = 3.5;

export class DspChain {
  private readonly sampleRate: number;
  private readonly highPassFilter = new StereoBiquad();
  private readonly bassShelf = new StereoBiquad();
  private readonly bassPeak = new StereoBiquad();
  private readonly lowMidPeak = new StereoBiquad();
  private readonly presencePeak = new StereoBiquad();
  private readonly airDamping = new StereoBiquad();
  private readonly sideHighPass = new Biquad();
  private readonly sendHighPass = new StereoBiquad();
  private readonly sendLowPass = new StereoBiquad();
  private readonly sendBassShelf = new StereoBiquad();
  private readonly subHarmonics: SubHarmonics;
  private readonly crossfeed: Crossfeed;
  private readonly saturation: Saturation;
  private readonly compressor: Compressor;
  private readonly earlyReflections: EarlyReflections;
  private readonly reverb: Reverb;
  private readonly limiter: Limiter;
  private readonly dryLeft: Float32Array;
  private readonly dryRight: Float32Array;
  private readonly dryDelayLeft: Float32Array;
  private readonly dryDelayRight: Float32Array;
  private dryDelayIndex = 0;
  private readonly latency: number;
  private readonly sendLeft: Float32Array;
  private readonly sendRight: Float32Array;
  private readonly earlyLeft: Float32Array;
  private readonly earlyRight: Float32Array;
  private readonly lateLeft: Float32Array;
  private readonly lateRight: Float32Array;
  private readonly duckLowpassCoefficient: number;
  private readonly duckAttackCoefficient: number;
  private readonly duckReleaseCoefficient: number;
  private params: DspParams;
  private duckState = 0;
  private duckEnvelope = 0;

  private smoothInputGain = 1;
  private smoothBassDb = 0;
  private smoothBassFrequency = 90;
  private smoothSubHarmonics = 0;
  private smoothLowMidCutDb = 0;
  private smoothLowMidFrequency = 350;
  private smoothPresenceDb = 0;
  private smoothPresenceFrequency = 1_800;
  private smoothAirDampingHz = 20_000;
  private smoothWidth = 1;
  private smoothDistance = 0;
  private smoothSaturation = 0;
  private smoothEarlyReflections = 0;
  private smoothReverbMix = 0;
  private smoothReverbSize = 0.6;
  private smoothReverbDamping = 0.45;
  private smoothReverbPredelayMs = 20;
  private smoothReverbDuck = 0;
  private smoothOutputGain = 1;
  private smoothWet = 1;

  constructor(sampleRate: number, initialParams: DspParams, maxBlockFrames: number) {
    this.sampleRate = sampleRate;
    this.params = initialParams;
    this.compressor = new Compressor(sampleRate);
    this.saturation = new Saturation(sampleRate);
    this.subHarmonics = new SubHarmonics(sampleRate);
    this.crossfeed = new Crossfeed(sampleRate);
    this.earlyReflections = new EarlyReflections(sampleRate);
    this.reverb = new Reverb(sampleRate);
    this.limiter = new Limiter(sampleRate);
    this.dryLeft = new Float32Array(maxBlockFrames);
    this.dryRight = new Float32Array(maxBlockFrames);
    this.latency = this.limiter.lookaheadFrames;
    this.dryDelayLeft = new Float32Array(this.latency);
    this.dryDelayRight = new Float32Array(this.latency);
    this.sendLeft = new Float32Array(maxBlockFrames);
    this.sendRight = new Float32Array(maxBlockFrames);
    this.earlyLeft = new Float32Array(maxBlockFrames);
    this.earlyRight = new Float32Array(maxBlockFrames);
    this.lateLeft = new Float32Array(maxBlockFrames);
    this.lateRight = new Float32Array(maxBlockFrames);
    this.duckLowpassCoefficient = 1 - Math.exp((-2 * Math.PI * DUCK_LOWPASS_HZ) / sampleRate);
    this.duckAttackCoefficient = 1 - Math.exp(-1 / (DUCK_ATTACK_SECONDS * sampleRate));
    this.duckReleaseCoefficient = 1 - Math.exp(-1 / (DUCK_RELEASE_SECONDS * sampleRate));

    this.highPassFilter.setCoefficients(highPass(sampleRate, 26));
    this.sideHighPass.setCoefficients(highPass(sampleRate, MONO_BASS_HZ));
    this.sendHighPass.setCoefficients(highPass(sampleRate, SEND_HIGH_PASS_HZ));
    this.sendBassShelf.setCoefficients(lowShelf(sampleRate, SEND_BASS_HZ, SEND_BASS_DB));

    this.updateSmoothedValues(1);
    this.applyBlockParameters();
  }

  setParams(params: DspParams): void {
    this.params = params;
  }

  get latencyFrames(): number {
    return this.latency;
  }

  reset(): void {
    this.highPassFilter.reset();
    this.bassShelf.reset();
    this.bassPeak.reset();
    this.lowMidPeak.reset();
    this.presencePeak.reset();
    this.airDamping.reset();
    this.sideHighPass.reset();
    this.sendHighPass.reset();
    this.sendLowPass.reset();
    this.sendBassShelf.reset();
    this.subHarmonics.reset();
    this.crossfeed.reset();
    this.saturation.reset();
    this.compressor.reset();
    this.earlyReflections.reset();
    this.reverb.reset();
    this.limiter.reset();
    this.dryDelayLeft.fill(0);
    this.dryDelayRight.fill(0);
    this.dryDelayIndex = 0;
    this.duckState = 0;
    this.duckEnvelope = 0;
  }

  processBlock(left: Float32Array, right: Float32Array, length: number): void {
    if (length <= 0) return;
    const frames = Math.min(length, this.dryLeft.length);
    for (let index = 0; index < frames; index += 1) {
      const slot = this.dryDelayIndex;
      this.dryLeft[index] = this.dryDelayLeft[slot]!;
      this.dryRight[index] = this.dryDelayRight[slot]!;
      this.dryDelayLeft[slot] = left[index]!;
      this.dryDelayRight[slot] = right[index]!;
      this.dryDelayIndex += 1;
      if (this.dryDelayIndex >= this.latency) this.dryDelayIndex = 0;
    }

    this.updateSmoothedValues(SMOOTHING);
    this.applyBlockParameters();

    const inputGain = this.smoothInputGain * HEADROOM_TRIM;
    for (let index = 0; index < frames; index += 1) {
      left[index] = left[index]! * inputGain;
      right[index] = right[index]! * inputGain;
    }

    this.highPassFilter.processBlock(left, right, 0, frames);
    this.subHarmonics.processBlock(left, right, 0, frames);
    this.bassShelf.processBlock(left, right, 0, frames);
    this.bassPeak.processBlock(left, right, 0, frames);
    this.lowMidPeak.processBlock(left, right, 0, frames);
    this.presencePeak.processBlock(left, right, 0, frames);
    this.airDamping.processBlock(left, right, 0, frames);
    this.saturation.processBlock(left, right, 0, frames);
    this.compressor.processBlock(left, right, 0, frames);

    for (let index = 0; index < frames; index += 1) {
      this.sendLeft[index] = left[index]!;
      this.sendRight[index] = right[index]!;
    }
    this.sendHighPass.processBlock(this.sendLeft, this.sendRight, 0, frames);
    this.sendLowPass.processBlock(this.sendLeft, this.sendRight, 0, frames);
    this.sendBassShelf.processBlock(this.sendLeft, this.sendRight, 0, frames);

    const width = this.smoothWidth;
    for (let index = 0; index < frames; index += 1) {
      const leftSample = left[index]!;
      const rightSample = right[index]!;
      const mid = (leftSample + rightSample) * 0.5;
      const side = this.sideHighPass.process((leftSample - rightSample) * 0.5) * width;
      left[index] = mid + side;
      right[index] = mid - side;
      this.earlyLeft[index] = 0;
      this.earlyRight[index] = 0;
      this.lateLeft[index] = 0;
      this.lateRight[index] = 0;
    }

    const distance = this.smoothDistance;
    const directGain = 1 - 0.3 * distance;
    const earlyLevel = this.smoothEarlyReflections * EARLY_GAIN * (0.7 + 0.6 * distance);
    const lateLevel = LATE_GAIN * (0.7 + 0.6 * distance);
    const wetMix = this.smoothReverbMix;
    this.crossfeed.processBlock(left, right, 0, frames);

    if (wetMix > 0.0005) {
      this.earlyReflections.process(
        this.sendLeft,
        this.sendRight,
        this.earlyLeft,
        this.earlyRight,
        0,
        frames,
      );
      this.reverb.process(
        this.sendLeft,
        this.sendRight,
        this.lateLeft,
        this.lateRight,
        0,
        frames,
      );
    }

    const duckEnabled = this.smoothReverbDuck > 0.0005;
    const duckDepth = this.smoothReverbDuck * DUCK_DEPTH;
    for (let index = 0; index < frames; index += 1) {
      let duck = 1;
      if (duckEnabled) {
        const mono = (left[index]! + right[index]!) * 0.5;
        this.duckState += (mono - this.duckState) * this.duckLowpassCoefficient;
        const magnitude = Math.abs(this.duckState);
        const coefficient =
          magnitude > this.duckEnvelope
            ? this.duckAttackCoefficient
            : this.duckReleaseCoefficient;
        this.duckEnvelope += (magnitude - this.duckEnvelope) * coefficient;
        duck = 1 - duckDepth * Math.min(1, this.duckEnvelope * 3);
      }
      const wet =
        (this.earlyLeft[index]! * earlyLevel + this.lateLeft[index]! * lateLevel) *
        wetMix *
        duck;
      const wetRightValue =
        (this.earlyRight[index]! * earlyLevel + this.lateRight[index]! * lateLevel) *
        wetMix *
        duck;
      left[index] = left[index]! * directGain + wet;
      right[index] = right[index]! * directGain + wetRightValue;
    }

    const outputGain = this.smoothOutputGain * HEADROOM_MAKEUP;
    for (let index = 0; index < frames; index += 1) {
      left[index] = left[index]! * outputGain;
      right[index] = right[index]! * outputGain;
    }
    this.limiter.processBlock(left, right, 0, frames);

    const wet = this.smoothWet;
    const dry = 1 - wet;
    for (let index = 0; index < frames; index += 1) {
      left[index] = this.dryLeft[index]! * dry + left[index]! * wet;
      right[index] = this.dryRight[index]! * dry + right[index]! * wet;
    }
  }

  private updateSmoothedValues(coefficient: number): void {
    const params = this.params;
    this.smoothInputGain = smooth(this.smoothInputGain, dbToGain(params.inputGainDb), coefficient);
    this.smoothBassDb = smooth(this.smoothBassDb, params.bassDb, coefficient);
    this.smoothBassFrequency = smooth(
      this.smoothBassFrequency,
      params.bassFrequency,
      coefficient,
    );
    this.smoothSubHarmonics = smooth(this.smoothSubHarmonics, params.subHarmonics, coefficient);
    this.smoothLowMidCutDb = smooth(this.smoothLowMidCutDb, params.lowMidCutDb, coefficient);
    this.smoothLowMidFrequency = smooth(
      this.smoothLowMidFrequency,
      params.lowMidFrequency,
      coefficient,
    );
    this.smoothPresenceDb = smooth(this.smoothPresenceDb, params.presenceDb, coefficient);
    this.smoothPresenceFrequency = smooth(
      this.smoothPresenceFrequency,
      params.presenceFrequency,
      coefficient,
    );
    this.smoothAirDampingHz = smooth(this.smoothAirDampingHz, params.airDampingHz, coefficient);
    this.smoothWidth = smooth(this.smoothWidth, params.width, coefficient);
    this.smoothDistance = smooth(this.smoothDistance, params.distance, coefficient);
    this.smoothSaturation = smooth(this.smoothSaturation, params.saturation, coefficient);
    this.smoothEarlyReflections = smooth(
      this.smoothEarlyReflections,
      params.earlyReflections,
      coefficient,
    );
    this.smoothReverbMix = smooth(this.smoothReverbMix, params.reverbMix, coefficient);
    this.smoothReverbSize = smooth(this.smoothReverbSize, params.reverbSize, coefficient);
    this.smoothReverbDamping = smooth(
      this.smoothReverbDamping,
      params.reverbDamping,
      coefficient,
    );
    this.smoothReverbPredelayMs = smooth(
      this.smoothReverbPredelayMs,
      params.reverbPredelayMs,
      coefficient,
    );
    this.smoothReverbDuck = smooth(this.smoothReverbDuck, params.reverbDuck, coefficient);
    this.smoothOutputGain = smooth(this.smoothOutputGain, dbToGain(params.outputGainDb), coefficient);
    this.smoothWet = smooth(this.smoothWet, params.effectsEnabled ? 1 : 0, coefficient);
  }

  private applyBlockParameters(): void {
    const airCutoff = Math.min(
      this.sampleRate * 0.45,
      Math.max(3_000, this.smoothAirDampingHz * (1 - 0.3 * this.smoothDistance)),
    );
    this.bassShelf.setCoefficients(
      lowShelf(
        this.sampleRate,
        Math.min(400, this.smoothBassFrequency * 1.9),
        this.smoothBassDb * 0.45,
      ),
    );
    this.bassPeak.setCoefficients(
      peaking(this.sampleRate, this.smoothBassFrequency, this.smoothBassDb * 0.55, 1.1),
    );
    this.lowMidPeak.setCoefficients(
      peaking(this.sampleRate, this.smoothLowMidFrequency, this.smoothLowMidCutDb, 1),
    );
    this.presencePeak.setCoefficients(
      peaking(this.sampleRate, this.smoothPresenceFrequency, this.smoothPresenceDb, 0.9),
    );
    this.airDamping.setCoefficients(
      highShelf(
        this.sampleRate,
        airCutoff,
        -AIR_DB_PER_OCTAVE * Math.max(0, Math.log2(AIR_OPEN_HZ / airCutoff)),
      ),
    );
    this.sendLowPass.setCoefficients(
      lowPass(this.sampleRate, Math.min(SEND_LOW_PASS_HZ, airCutoff * 0.75), SEND_Q),
    );
    this.subHarmonics.setAmount(this.smoothSubHarmonics);
    this.crossfeed.setAmount(this.smoothDistance);
    this.saturation.setAmount(this.smoothSaturation);
    this.compressor.configure({
      amount: this.params.compression,
      thresholdDb: this.params.thresholdDb,
      ratio: this.params.ratio,
      sampleRate: this.sampleRate,
    });
    this.reverb.configure({
      size: this.smoothReverbSize,
      damping: this.smoothReverbDamping,
      predelayMs: this.smoothReverbPredelayMs,
      sampleRate: this.sampleRate,
    });
  }
}

function smooth(current: number, target: number, coefficient: number): number {
  return current + (target - current) * coefficient;
}

export function dbToGain(db: number): number {
  return Math.pow(10, db / 20);
}
