// build-export.mjs puts the next/font marker tag at one fixed place, so prerendered pages are reproducible.
import { describe, expect, it } from "vitest";
// @ts-expect-error -- plain ESM build script without type declarations
import { canonicalizeHeadOrder } from "../../scripts/build-export.mjs";

const META = '<meta name="next-size-adjust" content=""/>';
const VIEWPORT = '<meta name="theme-color" content="#faf7f2"/><meta name="color-scheme" content="light dark"/>';

describe("canonicalizeHeadOrder", () => {
  it("gives the same bytes whichever order React streamed the head in", () => {
    const early = `<html><head><script src="a.js"></script>${META}${VIEWPORT}<title>46Hz</title></head><body></body></html>`;
    const late = `<html><head><script src="a.js"></script>${VIEWPORT}${META}<title>46Hz</title></head><body></body></html>`;
    expect(canonicalizeHeadOrder(early)).toBe(canonicalizeHeadOrder(late));
    expect(canonicalizeHeadOrder(early)).toBe(
      `<html><head><script src="a.js"></script>${VIEWPORT}${META}<title>46Hz</title></head><body></body></html>`
    );
    expect(canonicalizeHeadOrder(early).length).toBe(early.length);
  });

  it("falls back to </head> without a title and leaves other pages alone", () => {
    expect(canonicalizeHeadOrder(`<head>${META}<link/></head>`)).toBe(`<head><link/>${META}</head>`);
    const plain = "<html><head><title>x</title></head></html>";
    expect(canonicalizeHeadOrder(plain)).toBe(plain);
  });
});
