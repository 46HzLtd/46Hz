/**
 * The letter being written, kept in this tab's memory and nowhere else: Back from the check page, or a look at the EXIT
 * page, finds it again. It never goes to storage (the computer may be a shared one) and is gone with a reload. It is
 * dropped when the letter is sent or thrown away and when the letterbox closes.
 */
export interface UnsentLetter {
  text: string;
  /** The draft the server made of an earlier version, once it was checked. */
  draftId: string | null;
}

let unsent: UnsentLetter | null = null;

export function unsentLetter(): UnsentLetter | null {
  return unsent;
}

export function keepUnsentLetter(text: string): void {
  unsent = text || unsent?.draftId ? { text, draftId: unsent?.draftId ?? null } : null;
}

/** The text went to the check page as this draft. */
export function checkedUnsentLetter(text: string, draftId: string): void {
  unsent = { text, draftId };
}

export function forgetUnsentLetter(): void {
  unsent = null;
}
