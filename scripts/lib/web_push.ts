// A browser that takes Web Push messages, for the verification scripts: a push service on this computer, and the keys
// that only the browser knows (RFC 8291 with the aes128gcm coding of RFC 8188).
import { createDecipheriv, createECDH, createHmac, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import type { IncomingHttpHeaders, Server } from "node:http";
import type { AddressInfo } from "node:net";

export interface BrowserKeys {
  /** P-256: the private scalar and the uncompressed public point. */
  privateKey: Buffer;
  publicKey: Buffer;
  /** The secret the browser shares with the server that writes to it. */
  auth: Buffer;
}

const hmac = (key: Buffer, ...parts: Array<Buffer | string>): Buffer => {
  const mac = createHmac("sha256", key);
  for (const part of parts) mac.update(part);
  return mac.digest();
};
const LAST = Buffer.from([1]);

/** The text of a message that has one record. Throws when it was not written for this browser. */
export function openMessage(body: Buffer, { privateKey, publicKey, auth }: BrowserKeys): Buffer {
  const salt = body.subarray(0, 16);
  const serverKey = body.subarray(21, 21 + body[20]);
  const sealed = body.subarray(21 + body[20]);
  const own = createECDH("prime256v1");
  own.setPrivateKey(privateKey);
  const input = hmac(hmac(auth, own.computeSecret(serverKey)), "WebPush: info\0", publicKey, serverKey, LAST);
  const secret = hmac(salt, input);
  const key = hmac(secret, "Content-Encoding: aes128gcm\0", LAST).subarray(0, 16);
  const nonce = hmac(secret, "Content-Encoding: nonce\0", LAST).subarray(0, 12);
  const cipher = createDecipheriv("aes-128-gcm", key, nonce);
  cipher.setAuthTag(sealed.subarray(-16));
  const padded = Buffer.concat([cipher.update(sealed.subarray(0, -16)), cipher.final()]);
  const end = padded.findLastIndex((byte) => byte !== 0);
  if (padded[end] !== 2) throw new Error("not the last record of a message");
  return padded.subarray(0, end);
}

export interface PushMessage {
  headers: IncomingHttpHeaders;
  bytes: number;
  /** What the server wrote, as JSON. */
  notice: { title: string; body: string; tag: string; url: string };
}

export class PushBrowser {
  readonly #keys: BrowserKeys;
  readonly #server: Server;
  readonly #messages: PushMessage[] = [];

  private constructor(server: Server, keys: BrowserKeys) {
    this.#server = server;
    this.#keys = keys;
  }

  static async open(): Promise<PushBrowser> {
    const pair = createECDH("prime256v1");
    pair.generateKeys();
    const keys = { privateKey: pair.getPrivateKey(), publicKey: pair.getPublicKey(), auth: randomBytes(16) };
    const server = createServer();
    const browser = new PushBrowser(server, keys);
    server.on("request", (request, response) => {
      const parts: Buffer[] = [];
      request.on("data", (part: Buffer) => parts.push(part));
      request.on("end", () => {
        const body = Buffer.concat(parts);
        browser.#messages.push({ headers: request.headers, bytes: body.length, notice: JSON.parse(openMessage(body, keys).toString("utf8")) });
        response.writeHead(201).end();
      });
    });
    await new Promise<void>((done, failed) => server.once("error", failed).listen(0, "127.0.0.1", done));
    return browser;
  }

  /** What the browser's `PushSubscription` says. */
  get subscription(): { endpoint: string; p256dh: string; auth: string } {
    const { port } = this.#server.address() as AddressInfo;
    return {
      endpoint: `http://127.0.0.1:${port}/browser`,
      p256dh: this.#keys.publicKey.toString("base64url"),
      auth: this.#keys.auth.toString("base64url")
    };
  }

  /** The next message, or null when none comes in time. */
  async next(timeoutMs: number): Promise<PushMessage | null> {
    for (const start = Date.now(); this.#messages.length === 0; ) {
      if (Date.now() - start > timeoutMs) return null;
      await new Promise((done) => setTimeout(done, 25));
    }
    return this.#messages.shift() ?? null;
  }

  async close(): Promise<void> {
    this.#server.closeAllConnections();
    await new Promise((done) => this.#server.close(done));
  }
}
