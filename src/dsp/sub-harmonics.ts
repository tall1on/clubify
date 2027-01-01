import { Biquad, highPass, lowPass } from "./biquad.js";

const BAND_LOW_HZ = 66;
const BAND_HIGH_HZ = 115;
const OUTPUT_HZ = 62;
const OUTPUT_GAIN = 1.5;
const ENVELOPE_SECONDS = 0.05;
/** Share of the envelope a cycle must reach before it may toggle the octave. */
const HYSTERESIS = 0.25;
const SILENCE = 1e-5;

/**
 * Octave-down synthesizer in the style of the dbx 120 that hip-hop clubs rack
 * up in front of their subs. Kicks and bass notes between 66 and 115 Hz get a
 * matching tone one octave lower. The polarity only flips at a zero crossing,
 * so the divider itself cannot click.
 */
export class SubHarmonics {
  private amount = 0;
  private readonly bandLow = new Biquad();
  private readonly bandHigh = new Biquad();
  private readonly output = new Biquad();
  private readonly output2 = new Biquad();
  private readonly envelopeDecay: number;
  private envelope = 0;
  private polarity = 1;
  private armed = false;

  constructor(sampleRate: number) {
    this.bandLow.setCoefficients(highPass(sampleRate, BAND_LOW_HZ));
    this.bandHigh.setCoefficients(lowPass(sampleRate, BAND_HIGH_HZ));
    this.output.setCoefficients(lowPass(sampleRate, OUTPUT_HZ));
    this.output2.setCoefficients(lowPass(sampleRate, OUTPUT_HZ));
    this.envelopeDecay = Math.exp(-1 / (ENVELOPE_SECONDS * sampleRate));
  }

  setAmount(amount: number): void {
    this.amount = Math.min(1, Math.max(0, amount));
  }

  reset(): void {
    this.bandLow.reset();
    this.bandHigh.reset();
    this.output.reset();
    this.output2.reset();
    this.envelope = 0;
    this.polarity = 1;
    this.armed = false;
  }

  processBlock(left: Float32Array, right: Float32Array, offset: number, length: number): void {
    const gain = this.amount * OUTPUT_GAIN;
    for (let index = offset; index < offset + length; index += 1) {
      const mono = (left[index]! + right[index]!) * 0.5;
      const band = this.bandHigh.process(this.bandLow.process(mono));
      this.envelope = Math.max(Math.abs(band), this.envelope * this.envelopeDecay);
      if (band < -this.envelope * HYSTERESIS && this.envelope > SILENCE) {
        this.armed = true;
      } else if (this.armed && band >= 0) {
        this.armed = false;
        this.polarity = -this.polarity;
      }
      const sub = this.output2.process(this.output.process(band * this.polarity)) * gain;
      left[index] = left[index]! + sub;
      right[index] = right[index]! + sub;
    }
  }
}
