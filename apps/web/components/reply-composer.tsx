"use client";

import { useRef, useState } from "react";
import { useRouter } from "next/navigation";
import { Activity, AlertCircle, CheckCircle2, Heart, HeartHandshake, RotateCcw, Sparkles } from "lucide-react";
import { OriginNotice } from "@/components/origin-notice";
import { SubmitButton } from "@/components/ui/submit-button";
import { buttonVariants } from "@/components/ui/button";
import { ApiError, errorKey } from "@/lib/api/client";
import { coachReply, submitReply } from "@/lib/api/endpoints";
import { replySubmitDestination } from "@/lib/routing";
import type { ConfigValidation, ReplyReframing, ToneMetrics } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler, useConsentGiven } from "@/lib/guards";
import { createTranslator, formatToneFlag, type Locale } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/**
 * Coach and send failures of the draft map onto the v0.2.2 reply copy (§5.5); everything else is the generic
 * `error.<CODE>`. A rejected length names the bound the draft missed, counted as the server counts (UTF-16 units after
 * trimming); a draft within both bounds keeps the generic `error.VALIDATION_FAILED`.
 */
export function coachErrorKey(
  error: unknown,
  replyText: string,
  { replyMin, replyMax }: Pick<ConfigValidation, "replyMin" | "replyMax">
): string {
  if (!(error instanceof ApiError)) return errorKey(error);
  switch (error.code) {
    case "RATE_LIMITED":
    case "NOT_FOUND":
    case "INELIGIBLE_LETTER":
    case "CANNOT_REPLY_OWN_LETTER":
      return "reply.errorNotAvailable";
    case "VALIDATION_FAILED": {
      const length = replyText.trim().length;
      if (length < replyMin) return "reply.errorTooShort";
      if (length > replyMax) return "reply.errorTooLong";
      return errorKey(error);
    }
    case "ALREADY_REPLIED":
      return "reply.errorAlreadyReplied";
    case "RESONANCE_LIMIT_REACHED":
      return "reply.errorResonanceFull";
    case "LOCKED_BY_ANOTHER":
      return "reply.errorLockedByOther";
    default:
      return errorKey(error);
  }
}

export interface CoachedReply {
  letterId: string;
  rawText: string;
  coachedText: string;
  flags: string[];
  suggestions: string[];
  reframings?: ReplyReframing[];
  metrics?: ToneMetrics;
}

export interface ReplyComposerLabels {
  coach: string;
  coachSuggestions: string;
  finalReply: string;
  flags: string;
  placeholder: string;
  send: string;
  startOver: string;
  yourReply: string;
  draftEncouragement?: string;
  aiHint?: string;
  coachEditableNote?: string;
}

/**
 * Two-step reply: draft → AI coach (`POST /replies/coach`) → edit → send (`POST /replies`, which screens the reply;
 * one it holds back sends the writer to the support resources instead of the inbox). When the server offers no
 * coaching (`/config/public` says AI or its reply coach is off, as the native apps decide) or a coach answer comes back
 * without a model (`aiMode` other than ONLINE), the draft itself is sent for review, as typed. Drafts live in state, so
 * they survive a lease expiry (`disabled`) and a reclaim. `onLeaseRequired` fires when the server says the lease ended;
 * `onStartOver` refreshes the lease (v0.2.2 reloaded the page, which re-claimed).
 */
export function ReplyComposer({
  letterId,
  locale = "ko_KR",
  labels,
  disabled = false,
  onLeaseRequired,
  onStartOver
}: {
  letterId: string;
  locale?: Locale;
  labels: ReplyComposerLabels;
  disabled?: boolean;
  onLeaseRequired?: () => void;
  onStartOver?: () => void | Promise<void>;
}) {
  const t = createTranslator(locale);
  const router = useRouter();
  const handleAuthError = useAuthErrorHandler();
  const { config, publicConfig } = useConfig();
  // The server validates the length (replyMin..replyMax); the counter shows the minimum, and a rejected draft is told
  // which bound it missed.
  const validation = config.validation;
  const replyMin = validation.replyMin;
  // Coaching is offered until /config/public says AI or its reply coach is off (the native apps' rule).
  const ai = publicConfig?.ai;
  const coachOffered = !ai || (ai.enabled === true && ai.replyCoach === true);
  const [draft, setDraft] = useState("");
  const [coached, setCoached] = useState<CoachedReply | null>(null);
  const [coachError, setCoachError] = useState<string | null>(null);
  useConsentGiven(() => setCoachError((shown) => (shown === t("error.CONSENT_REQUIRED") ? null : shown)));
  const [coachNotice, setCoachNotice] = useState<string | null>(null);
  // A coach answer without a model: from then on the draft form sends the typed reply instead of asking again.
  const [coachDown, setCoachDown] = useState(false);
  const draftRef = useRef<HTMLTextAreaElement>(null);
  const charCount = [...draft.trim()].length;
  const sendsDraft = !coachOffered || coachDown;

  async function handleCoach(formData: FormData) {
    if (disabled) return;
    setCoachError(null);
    setCoachNotice(null);
    const replyText = String(formData.get("replyText") ?? "");
    const bounds = { min: String(validation.replyMin), max: String(validation.replyMax) };
    if (replyText.trim().length === 0) {
      setCoachError(t("reply.errorTooShort", bounds));
      draftRef.current?.focus();
      return;
    }
    try {
      const result = await coachReply({
        letterId,
        replyText,
        language: locale === "debug" ? null : locale
      });
      if (result.aiMode !== "ONLINE") {
        // No model coached the draft (none configured, it failed, or coaching is off): the server sends it back
        // unchanged with placeholder scores, which must not be shown as an AI tone diagnosis. The draft form now
        // sends the typed reply, as the notice says.
        setCoached(null);
        setCoachDown(true);
        setCoachNotice(t("reply.coachUnavailable"));
        return;
      }
      setCoached({
        letterId: result.letterId,
        rawText: result.rawText,
        coachedText: result.coachedText,
        flags: result.flags,
        suggestions: result.suggestions,
        reframings: result.reframings,
        metrics: result.metrics
      });
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (failure instanceof ApiError && failure.code === "LEASE_REQUIRED") onLeaseRequired?.();
      setCoachError(t(coachErrorKey(failure, replyText, validation), bounds));
      draftRef.current?.focus();
    }
  }

  /** Sends the draft as typed (`rawText` and `coachedText` are the same text); the server screens it like any reply. */
  async function handleSendDraft(formData: FormData) {
    if (disabled) return;
    setCoachError(null);
    const replyText = String(formData.get("replyText") ?? "");
    const bounds = { min: String(validation.replyMin), max: String(validation.replyMax) };
    // The server's length rule (trimmed UTF-16 units), checked first as the native apps do: a draft out of bounds
    // never reaches the server, so it cannot use up the sending limit.
    const length = replyText.trim().length;
    if (length < validation.replyMin || length > validation.replyMax) {
      setCoachError(t(length < validation.replyMin ? "reply.errorTooShort" : "reply.errorTooLong", bounds));
      draftRef.current?.focus();
      return;
    }
    try {
      const result = await submitReply({ letterId, rawText: replyText, coachedText: replyText });
      router.push(replySubmitDestination(result));
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (failure instanceof ApiError && failure.code === "LEASE_REQUIRED") onLeaseRequired?.();
      // A sending limit is not an unavailable letter: the generic copy, as the coached send and the native apps say.
      const key =
        failure instanceof ApiError && failure.code === "RATE_LIMITED"
          ? errorKey(failure)
          : coachErrorKey(failure, replyText, validation);
      setCoachError(t(key, bounds));
      draftRef.current?.focus();
    }
  }

  async function handleStartOver() {
    setCoached(null);
    setCoachError(null);
    setCoachNotice(null);
    setDraft("");
    await onStartOver?.();
    draftRef.current?.focus();
  }

  return (
    <div className="space-y-6">
      <form
        noValidate
        action={sendsDraft ? handleSendDraft : handleCoach}
        className="rounded-2xl border border-border/85 bg-surface p-6 shadow-soft transition-all"
      >
        <input type="hidden" name="letterId" value={letterId} />

        <div className="flex flex-wrap items-center justify-between gap-2">
          <label className="text-sm font-semibold tracking-tight text-foreground flex items-center gap-2" htmlFor="replyText">
            <HeartHandshake className="h-4 w-4 text-accent" aria-hidden="true" />
            <span>{labels.yourReply}</span>
            <span
              className="rounded-md bg-danger/12 px-1.5 py-0.5 text-2xs font-bold text-danger"
              aria-hidden="true"
            >
              {t("common.requiredTag")}
            </span>
          </label>

          {/* Passive: read with the textarea (aria-describedby), never announced on each keystroke. */}
          <span
            id="reply-counter"
            className={cn(
              "text-xs font-mono transition-colors",
              coachError
                ? "font-semibold text-danger"
                : charCount >= replyMin
                  ? "text-accent font-medium"
                  : "text-muted-foreground"
            )}
          >
            {t("reply.counter", { current: String(charCount), min: String(replyMin) })}
          </span>
        </div>

        <p className="mt-1 text-xs text-muted-foreground">{labels.draftEncouragement || t("reply.draftEncouragement")}</p>

        <textarea
          id="replyText"
          name="replyText"
          ref={draftRef}
          rows={7}
          required
          value={draft}
          onChange={(e) => {
            setDraft(e.target.value);
            if (coachError) setCoachError(null);
          }}
          aria-invalid={coachError ? true : undefined}
          aria-describedby={coachError ? "reply-counter reply-error" : "reply-counter"}
          className={cn(
            "mt-3.5 font-letter w-full resize-y rounded-xl border p-4 text-base leading-relaxed transition-all break-words",
            coachError
              ? "border-2 border-danger bg-danger/5 focus:border-danger"
              : "border-input bg-background/60 focus:border-accent focus:bg-background"
          )}
          placeholder={labels.placeholder}
        />

        {coachError ? (
          <p
            id="reply-error"
            role="alert"
            aria-live="assertive"
            className="mt-3 flex items-start gap-2 rounded-xl border border-danger/40 bg-danger/10 px-3.5 py-2.5 text-sm font-semibold text-danger"
          >
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
            <span>{coachError}</span>
          </p>
        ) : null}

        {coachNotice ? (
          <p id="reply-coach-notice" role="status" aria-live="polite" className="mt-3 text-sm text-muted-foreground">
            {coachNotice}
          </p>
        ) : null}

        {sendsDraft ? <OriginNotice id="reply-draft-origin-notice" className="mt-5" t={t} /> : null}

        {/* One button in both modes, so focus stays on it when a coach answer without a model turns it into send. */}
        <div className={sendsDraft ? "mt-3 flex flex-wrap items-center gap-3" : "mt-4 flex items-center justify-between"}>
          {sendsDraft ? null : (
            <span className="text-xs text-muted-foreground hidden sm:inline">{labels.aiHint || t("reply.aiHint")}</span>
          )}
          <SubmitButton disabled={disabled} aria-describedby={sendsDraft ? "reply-draft-origin-notice" : undefined}>
            {sendsDraft ? null : <Sparkles className="h-4 w-4" aria-hidden="true" />}
            {sendsDraft ? labels.send : labels.coach}
          </SubmitButton>
        </div>
      </form>

      {coached ? (
        <CoachedReplyWorkbench
          key={`${coached.rawText}|${coached.coachedText}`}
          state={coached}
          locale={locale}
          labels={labels}
          disabled={disabled}
          onLeaseRequired={onLeaseRequired}
          onStartOver={handleStartOver}
        />
      ) : null}
    </div>
  );
}

function CoachedReplyWorkbench({
  state,
  locale,
  labels,
  disabled,
  onLeaseRequired,
  onStartOver
}: {
  state: CoachedReply;
  locale: Locale;
  labels: ReplyComposerLabels;
  disabled: boolean;
  onLeaseRequired?: () => void;
  onStartOver: () => void | Promise<void>;
}) {
  const router = useRouter();
  const handleAuthError = useAuthErrorHandler();
  const { validation } = useConfig().config;
  const [currentText, setCurrentText] = useState(state.coachedText);
  const [appliedTone, setAppliedTone] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  useConsentGiven(() => setSubmitError((shown) => (shown === t("error.CONSENT_REQUIRED") ? null : shown)));
  const coachedRef = useRef<HTMLTextAreaElement>(null);
  const t = createTranslator(locale);

  async function handleSubmit(formData: FormData) {
    if (disabled) return;
    setSubmitError(null);
    const coachedText = String(formData.get("coachedText") ?? "");
    const bounds = { min: String(validation.replyMin), max: String(validation.replyMax) };
    const length = coachedText.trim().length;
    if (length < validation.replyMin || length > validation.replyMax) {
      setSubmitError(t(length < validation.replyMin ? "reply.errorTooShort" : "reply.errorTooLong", bounds));
      coachedRef.current?.focus();
      return;
    }
    try {
      const result = await submitReply({ letterId: state.letterId, rawText: state.rawText, coachedText });
      // The screen held the reply back (HIGH waits for a moderator, BLOCKED is rejected): support resources instead
      // of "submitted". The screened text is never shown back.
      router.push(replySubmitDestination(result));
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (failure instanceof ApiError && failure.code === "LEASE_REQUIRED") onLeaseRequired?.();
      setSubmitError(t(errorKey(failure)));
      coachedRef.current?.focus();
    }
  }

  return (
    <form
      noValidate
      action={handleSubmit}
      role="region"
      aria-label={labels.coachSuggestions}
      className="animate-entry rounded-2xl border border-accent/30 bg-surface p-6 shadow-soft"
    >
      <input type="hidden" name="letterId" value={state.letterId} />
      <input type="hidden" name="rawText" value={state.rawText} />

      <div className="flex items-center gap-2 text-sm font-semibold text-accent" role="status" aria-live="polite">
        <Sparkles className="h-4 w-4" aria-hidden="true" />
        <span>{labels.coachSuggestions}</span>
      </div>

      {state.metrics && (
        <div className="mt-4 rounded-xl border border-border/80 bg-background/70 p-4">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
            <Activity className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
            <span>{t("reply.toneRadar")}</span>
          </div>
          <div className="mt-3 grid grid-cols-1 sm:grid-cols-3 gap-3">
            {(
              [
                ["reply.empathyScore", state.metrics.empathy, "bg-emerald-500"],
                ["reply.gentlenessScore", state.metrics.gentleness, "bg-teal-500"],
                ["reply.nonJudgmentalScore", state.metrics.nonJudgmental, "bg-indigo-500"]
              ] as const
            ).map(([key, value, color]) => (
              <div key={key} className="space-y-1">
                <div className="flex justify-between text-xs text-muted-foreground">
                  <span>{t(key)}</span>
                  <span className="font-mono font-medium text-foreground">{value}%</span>
                </div>
                <div className="h-2 w-full rounded-full bg-muted overflow-hidden" aria-hidden="true">
                  <div
                    className={`h-full rounded-full ${color} transition-all duration-500`}
                    style={{ width: `${Math.max(0, Math.min(100, value))}%` }}
                  />
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {state.reframings && state.reframings.length > 0 && (
        <div className="mt-4 rounded-xl border border-accent/20 bg-accent/5 p-4">
          <div className="flex items-center justify-between">
            <div className="space-y-0.5">
              <span className="text-xs font-semibold text-accent flex items-center gap-1.5">
                <Sparkles className="h-3.5 w-3.5" aria-hidden="true" />
                {t("reply.reframingTitle")}
              </span>
              <p className="text-2xs text-muted-foreground">{t("reply.reframingDesc")}</p>
            </div>
            {appliedTone && (
              <span className="inline-flex items-center gap-1 rounded-full bg-accent/15 px-2 py-0.5 text-3xs font-medium text-accent">
                <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
                {t("reply.appliedNotice")}
              </span>
            )}
          </div>

          <div className="mt-3 flex flex-wrap gap-2">
            {state.reframings.map((reframe) => {
              const isApplied = appliedTone === reframe.tone;
              return (
                <button
                  key={reframe.tone}
                  type="button"
                  aria-pressed={isApplied}
                  onClick={() => {
                    setCurrentText(reframe.text);
                    setAppliedTone(reframe.tone);
                    if (submitError) setSubmitError(null);
                  }}
                  className={`inline-flex min-h-[44px] items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs transition-all ${
                    isApplied
                      ? "border border-accent bg-accent text-accent-foreground shadow-xs font-medium"
                      : "border border-border/80 bg-background/90 text-foreground hover:border-accent/40 hover:bg-surface active:scale-95"
                  }`}
                >
                  <Heart className={`h-3.5 w-3.5 ${isApplied ? "text-accent-foreground" : "text-accent"}`} aria-hidden="true" />
                  <span>{reframe.label}</span>
                </button>
              );
            })}
          </div>
        </div>
      )}

      <div className="mt-4 rounded-xl bg-muted/40 border border-border/60 p-4">
        <ul className="space-y-2 text-xs leading-relaxed text-foreground/90" aria-live="polite">
          {state.suggestions.map((suggestion) => (
            <li key={suggestion} className="flex items-start gap-2">
              <CheckCircle2 className="h-3.5 w-3.5 text-accent shrink-0 mt-0.5" aria-hidden="true" />
              <span>{suggestion}</span>
            </li>
          ))}
        </ul>

        {state.flags.length > 0 ? (
          <p className="mt-3 border-t border-border/60 pt-2 text-2xs text-muted-foreground">
            {labels.flags.replace("{flags}", state.flags.map((flag) => formatToneFlag(flag, t)).join(", "))}
          </p>
        ) : null}
      </div>

      <label className="mt-5 flex items-center gap-2 text-sm font-semibold tracking-tight text-foreground" htmlFor="coachedText">
        <span>{labels.finalReply}</span>
        <span
          className="rounded-md bg-danger/12 px-1.5 py-0.5 text-2xs font-bold text-danger"
          aria-hidden="true"
        >
          {t("common.requiredTag")}
        </span>
      </label>
      <p className="mt-0.5 text-xs text-muted-foreground">{labels.coachEditableNote || t("reply.coachEditableNote")}</p>

      <textarea
        ref={coachedRef}
        id="coachedText"
        name="coachedText"
        rows={7}
        required
        value={currentText}
        onChange={(e) => {
          setCurrentText(e.target.value);
          if (submitError) setSubmitError(null);
        }}
        aria-invalid={submitError ? true : undefined}
        aria-describedby={submitError ? "reply-submit-error" : undefined}
        className={cn(
          "mt-3 font-letter w-full resize-y rounded-xl border p-4 text-base leading-relaxed transition-all break-words",
          submitError
            ? "border-2 border-danger bg-danger/5 focus:border-danger"
            : "border-input bg-background focus:border-accent"
        )}
      />

      {submitError ? (
        <p
          id="reply-submit-error"
          role="alert"
          aria-live="assertive"
          className="mt-3 flex items-start gap-2 rounded-xl border border-danger/40 bg-danger/10 px-3.5 py-2.5 text-sm font-semibold text-danger"
        >
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
          <span>{submitError}</span>
        </p>
      ) : null}

      <OriginNotice id="reply-origin-notice" className="mt-5" t={t} />

      <div className="mt-3 flex flex-wrap items-center gap-3">
        <SubmitButton disabled={disabled} aria-describedby="reply-origin-notice">
          {labels.send}
        </SubmitButton>
        <button type="button" className={buttonVariants("ghost")} disabled={disabled} onClick={() => void onStartOver()}>
          <RotateCcw className="h-3.5 w-3.5 mr-1 text-muted-foreground" aria-hidden="true" />
          {labels.startOver}
        </button>
      </div>
    </form>
  );
}
