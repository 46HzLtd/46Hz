// The bundle of the provision made last, held in this tab's memory only until the representative confirms the file is
// saved or drops it through a confirmation. It is the only copy of a sealed bundle: never in web storage, IndexedDB
// or the URL. Living outside React state, it survives whatever unmounts the requests screen
// inside the app (Back and Forward, a redirect, a session error, a 403 on a refetch, a sign-out without the sign-out
// button such as a 401), and the screen shows it again when it mounts. Only leaving the page loses it, so the browser
// warns before that while it is unconfirmed.
import { useSyncExternalStore } from "react";
import type { ProvisionResponse } from "@/lib/api/types.gen";
import { saveBundleFile } from "@/lib/requests";

export interface PendingBundle {
  response: ProvisionResponse;
  /** Save was clicked at least once (the "I saved the bundle file" box waits for it). */
  saveClicked: boolean;
  /** "I saved the bundle file" is ticked: nothing warns any more. */
  confirmed: boolean;
}

let current: PendingBundle | null = null;
/** The object URL of the last save: kept for a slow Save As dialog until the next save or until the bundle goes. */
let objectUrl: string | null = null;
let unloadGuarded = false;
const listeners = new Set<() => void>();

function warnBeforeUnload(event: BeforeUnloadEvent): void {
  event.preventDefault();
}

function revokeObjectUrl(): void {
  const url = objectUrl;
  objectUrl = null;
  if (url && typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
}

function update(next: PendingBundle | null): void {
  current = next;
  const guard = next !== null && !next.confirmed;
  if (guard !== unloadGuarded && typeof window !== "undefined") {
    if (guard) window.addEventListener("beforeunload", warnBeforeUnload);
    else window.removeEventListener("beforeunload", warnBeforeUnload);
    unloadGuarded = guard;
  }
  for (const listener of [...listeners]) listener();
}

export function getPendingBundle(): PendingBundle | null {
  return current;
}

export function subscribePendingBundle(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The pending bundle, re-rendering on every change (null on the server). */
export function usePendingBundle(): PendingBundle | null {
  return useSyncExternalStore(subscribePendingBundle, getPendingBundle, () => null);
}

/** True while a bundle waits for "I saved the bundle file". */
export function hasUnconfirmedBundle(): boolean {
  return current !== null && !current.confirmed;
}

/** A provision just made: its bundle becomes the pending one (the form never replaces an unconfirmed one silently). */
export function setPendingBundle(response: ProvisionResponse): void {
  revokeObjectUrl();
  update({ response, saveClicked: false, confirmed: false });
}

/** Hands the pending bundle to the browser as a download again; the previous object URL goes first. */
export function savePendingBundle(): void {
  if (!current) return;
  revokeObjectUrl();
  objectUrl = saveBundleFile(current.response.bundleBase64, current.response.bundleFileName);
  update({ ...current, saveClicked: true });
}

/** Ticks or unticks "I saved the bundle file" (only after a save: before it, nothing can have been saved). */
export function confirmPendingBundle(confirmed: boolean): void {
  if (!current || (confirmed && !current.saveClicked)) return;
  update({ ...current, confirmed });
}

/** Drops the bundle from memory (Close after the confirmation, a confirmed sign-out). */
export function dropPendingBundle(): void {
  revokeObjectUrl();
  if (current !== null || unloadGuarded) update(null);
}

/** The requests screen went away: a confirmed bundle has done its job and leaves memory, an unconfirmed one stays. */
export function releasePendingBundle(): void {
  if (current?.confirmed) dropPendingBundle();
}
