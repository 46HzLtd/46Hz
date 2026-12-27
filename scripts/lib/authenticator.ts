// The authenticator app of the verification scripts (RFC 6238: SHA-1, six digits, thirty seconds), standing in for the
// phone of every staff account a run signs in. Secrets stay in memory; nothing here prints one.
import { createHmac } from "node:crypto";

export const STEP_MS = 30_000;
const BASE32 = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/** The bytes of a base32 key, as an app reads it from the page. */
export function fromBase32(text: string): Buffer {
  const bytes: number[] = [];
  let buffer = 0;
  let bits = 0;
  for (const char of text.replace(/[\s=]/g, "").toUpperCase()) {
    const value = BASE32.indexOf(char);
    if (value < 0) throw new Error("not a base32 key");
    buffer = (buffer << 5) | value;
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      bytes.push((buffer >> bits) & 0xff);
      buffer &= (1 << bits) - 1;
    }
  }
  return Buffer.from(bytes);
}

/** The code `key` shows during `step` (whole thirty seconds since 1970). */
export function codeAt(key: Buffer, step: number): string {
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(step));
  const tag = createHmac("sha1", key).update(counter).digest();
  const at = tag[tag.length - 1] & 0x0f;
  return String((tag.readUInt32BE(at) & 0x7fffffff) % 1_000_000).padStart(6, "0");
}

const stepNow = (): number => Math.floor(Date.now() / STEP_MS);
const sleep = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

/** One registered app. */
export class Authenticator {
  readonly #key: Buffer;
  #used = 0;

  constructor(secret: string) {
    this.#key = fromBase32(secret);
  }

  /**
   * A code the server takes. It accepts the step before and after its own, each step once and only forwards, so three
   * codes in a row work at once; the next one waits until its turn comes.
   */
  async next(): Promise<string> {
    // Not the step before when it is about to fall out of the window on the way to the server.
    const fresh = STEP_MS - (Date.now() % STEP_MS) > 4_000 ? stepNow() - 1 : stepNow();
    const step = Math.max(this.#used + 1, fresh);
    while (step > stepNow() + 1) await sleep(Math.max((step - 1) * STEP_MS - Date.now(), 0) + 100);
    this.#used = step;
    return codeAt(this.#key, step);
  }

  /** Six digits that are no code of this app around now. */
  wrong(): string {
    const near = new Set([-2, -1, 0, 1, 2].map((by) => codeAt(this.#key, stepNow() + by)));
    for (let n = 0; ; n += 1) {
      const code = String(n).padStart(6, "0");
      if (!near.has(code)) return code;
    }
  }
}

/** Sign-in words however they were typed, as one key. */
const wordsKey = (words: string): string => (words.toLowerCase().match(/[a-z]+/g) ?? []).join(" ");

/** The apps of a run, found by the sign-in words of their account. */
export class AuthenticatorBook {
  readonly #apps = new Map<string, Authenticator>();

  /** The app for `words`: the one the server just offered (`secret`), or the one registered before. */
  forWords(words: string, offered?: string | null): Authenticator {
    const key = wordsKey(words);
    if (offered) this.#apps.set(key, new Authenticator(offered));
    const app = this.#apps.get(key);
    if (!app) throw new Error("the server asks for a code of an app this run never registered");
    return app;
  }

  /** The holder rotated their words: the app stays. */
  rotated(from: string, to: string): void {
    const app = this.#apps.get(wordsKey(from));
    if (app) this.#apps.set(wordsKey(to), app);
  }
}
