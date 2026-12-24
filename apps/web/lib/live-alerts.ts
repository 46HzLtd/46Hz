"use client";

// The crisis alerts (`moderation.alert`) this tab has received and nobody has dealt with in it yet, so that every page
// of the staff console can show them, not only the page that was open when one came. An alert stays until its letter or
// reply is opened here or a person dismisses it. Module memory only: a target, a risk level and a time, never any text,
// nothing in web storage, and all of it gone with the staff session. Alerts of other tabs or of a time without a stream
// are not here: the dashboard and the lists ask the server for those.
import { useSyncExternalStore } from "react";
import type { ModerationAlert } from "@/lib/api/types.gen";

export type LiveAlert = Pick<ModerationAlert, "targetType" | "targetId" | "riskLevel" | "at" | "maskingPending">;

interface LiveAlerts {
  /** Newest first, one per target. */
  alerts: readonly LiveAlert[];
  /** How many arrived in all: it grows with every alert, also one that says the same as the last. */
  received: number;
}

/** More than anyone reads here; the lists have them all. */
const MAX_KEPT = 50;

const NONE: LiveAlerts = { alerts: [], received: 0 };
let current: LiveAlerts = NONE;
const listeners = new Set<() => void>();

function publish(next: LiveAlerts): void {
  current = next;
  for (const listener of [...listeners]) listener();
}

const isTarget = (alert: LiveAlert, targetType: string, targetId: string) =>
  alert.targetType === targetType && alert.targetId === targetId;

/**
 * Keeps an alert that just came. One for a target already listed replaces it: its risk may have changed, or its personal
 * data is masked by now and it can be opened.
 */
export function recordLiveAlert({ targetType, targetId, riskLevel, at, maskingPending }: LiveAlert): void {
  const others = current.alerts.filter((alert) => !isTarget(alert, targetType, targetId));
  publish({
    alerts: [{ targetType, targetId, riskLevel, at, maskingPending }, ...others].slice(0, MAX_KEPT),
    received: current.received + 1
  });
}

/** Drops the alert of one target: it was opened, or a person dismissed it. */
export function dismissLiveAlert(targetType: string, targetId: string): void {
  const alerts = current.alerts.filter((alert) => !isTarget(alert, targetType, targetId));
  if (alerts.length !== current.alerts.length) publish({ ...current, alerts });
}

/** Forgets every alert (the staff session ended). */
export function clearLiveAlerts(): void {
  if (current.alerts.length > 0) publish({ ...current, alerts: [] });
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useLiveAlerts(): LiveAlerts {
  return useSyncExternalStore(
    subscribe,
    () => current,
    () => NONE
  );
}
