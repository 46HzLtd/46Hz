export type TextLengthError =
  | { kind: "empty"; min: number }
  | { kind: "tooShort"; current: number; min: number; remaining: number }
  | { kind: "tooLong"; current: number; max: number; excess: number };

/**
 * Validates letter text against the live trimmed length bounds (`letterMin..letterMax`).
 * Matches the visible character counter (`[...trimmed].length`) for the minimum and the server's UTF-16 length check
 * (`trimmed.length`) for the maximum so a draft that passes client validation is never unexpectedly rejected for length.
 */
export function validateLetterLength(rawText: string, min: number, max: number): TextLengthError | null {
  const trimmed = rawText.trim();
  const displayLength = [...trimmed].length;
  if (displayLength === 0) return { kind: "empty", min };
  if (displayLength < min) return { kind: "tooShort", current: displayLength, min, remaining: min - displayLength };
  const serverLength = trimmed.length;
  if (serverLength > max) return { kind: "tooLong", current: serverLength, max, excess: serverLength - max };
  return null;
}

export function formatLetterLengthError(
  error: TextLengthError,
  t: (key: string, values?: Record<string, string>) => string
): string {
  switch (error.kind) {
    case "empty":
      return t("write.errorEmpty", { min: String(error.min) });
    case "tooShort":
      return t("write.errorTooShort", {
        current: String(error.current),
        min: String(error.min),
        remaining: String(error.remaining)
      });
    case "tooLong":
      return t("write.errorTooLong", {
        current: String(error.current),
        max: String(error.max),
        excess: String(error.excess)
      });
  }
}
