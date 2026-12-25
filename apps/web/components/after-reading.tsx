"use client";

import { type CSSProperties, type FormEvent, useEffect, useId, useRef, useState } from "react";
import { textLinkClassName } from "@/components/ui/button";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey, isApiError, isNotFoundError } from "@/lib/api/client";
import { submitFeedback, submitSatisfaction } from "@/lib/api/endpoints";
import type { FeedbackRequest, ReplyView } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

const FEEDBACK_FLAGS = [
  ["feltUnderstood", "feedback.feltUnderstood"],
  ["helpful", "feedback.helpful"],
  ["tooJudgmental", "feedback.judgmental"],
  ["tooMuchAdvice", "feedback.tooMuchAdvice"]
] as const;

/** Stands where a form was. Right after sending, the keyboard and the screen reader come here from the button that left. */
function Saved({ children, justSent = false }: { children: string; justSent?: boolean }) {
  const ref = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    if (justSent) ref.current?.focus();
  }, [justSent]);
  return (
    <p ref={ref} tabIndex={-1} className="mt-4 text-base text-muted-foreground outline-none">
      {children}
    </p>
  );
}

function SendError({ error }: { error: unknown }) {
  const { t } = useI18n();
  if (!error) return null;
  return (
    <p role="alert" className="text-sm font-semibold text-danger">
      {t(errorKey(error))}
    </p>
  );
}
/** Optional 1-question anonymous satisfaction rating (1..5 integer only, no free text). */
function SatisfactionForm({ reply, onSaved }: { reply: ReplyView; onSaved: () => void }) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const inputRef = useRef<HTMLInputElement>(null);
  const [score, setScore] = useState(0);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    const clear = () => inputRef.current?.style.removeProperty("--pointer-x");
    window.addEventListener("blur", clear);
    return () => window.removeEventListener("blur", clear);
  }, []);

  if (saved || reply.satisfactionGiven) return <Saved justSent={saved}>{t("satisfaction.saved")}</Saved>;

  const inputId = `satisfaction-${reply.id}`;
  const clearPreview = () => inputRef.current?.style.removeProperty("--pointer-x");
  const valueText =
    score > 0 ? t("satisfaction.valueText", { score: String(score) }) : t("satisfaction.notSelected");

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (score < 1 || score > 5 || pending) return;
    setPending(true);
    setError(null);
    try {
      await submitSatisfaction(reply.id, { score });
      setSaved(true);
      onSaved();
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (failure instanceof ApiError && failure.code === "FEEDBACK_EXISTS") {
        setSaved(true);
        onSaved();
        return;
      }
      if (isNotFoundError(failure)) {
        // Its writer deleted the reply meanwhile: read the letter again, without it.
        onSaved();
        return;
      }
      setError(failure);
    } finally {
      setPending(false);
    }
  }

  return (
    <form onSubmit={handleSubmit} className="space-y-3" data-testid={`satisfaction-form-${reply.id}`}>
      <div>
        <label htmlFor={inputId} className="block text-base font-bold text-foreground">
          {t("satisfaction.title")}
        </label>
        <p className="mt-0.5 text-sm leading-relaxed text-muted-foreground">{t("satisfaction.hint")}</p>
      </div>

      <div className="flex flex-wrap items-center gap-3">
        <input
          ref={inputRef}
          id={inputId}
          type="range"
          min={0}
          max={5}
          step={1}
          value={score}
          disabled={pending}
          aria-valuetext={valueText}
          className="hz-rating"
          style={
            {
              "--min": 0,
              "--max": 5,
              "--step": 1,
              "--control-value": score
            } as CSSProperties
          }
          onChange={(event) => {
            clearPreview();
            setScore(Number(event.target.value));
          }}
          onPointerMove={(event) => {
            if (event.pointerType === "touch" || pending) return;
            const el = inputRef.current;
            if (!el) return;
            const { left, right, width } = el.getBoundingClientRect();
            if (width <= 0) return;
            const x = getComputedStyle(el).direction === "rtl" ? right - event.clientX : event.clientX - left;
            el.style.setProperty("--pointer-x", String(Math.min(1, Math.max(0, x / width))));
          }}
          onPointerLeave={clearPreview}
          onPointerCancel={clearPreview}
          onBlur={clearPreview}
        />
        <output htmlFor={inputId} aria-hidden="true" className="text-sm tabular-nums text-muted-foreground">
          {score > 0 ? t("satisfaction.scoreLabel", { score: String(score) }) : t("satisfaction.notSelected")}
        </output>
      </div>

      <div className="flex max-w-[18rem] items-center justify-between gap-3 text-sm text-muted-foreground">
        <span>1 · {t("satisfaction.scaleMin")}</span>
        <span className="text-right">5 · {t("satisfaction.scaleMax")}</span>
      </div>

      <SendError error={error} />

      <SubmitButton variant="secondary" pending={pending} disabled={score < 1 || pending}>
        {t("satisfaction.submit")}
      </SubmitButton>
    </form>
  );
}

/**
 * Sends what the writer of the letter says about a reply. The server takes it once, a report included: a second try
 * without a report counts as saved, and one with a report is an error, because nobody received the report.
 */
function useFeedback(reply: ReplyView, onSent: (reported: boolean) => void) {
  const handleAuthError = useAuthErrorHandler();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [sent, setSent] = useState(false);

  async function send(feedback: FeedbackRequest) {
    if (pending) return;
    const reported = Boolean(feedback.reportReason);
    setPending(true);
    setError(null);
    try {
      await submitFeedback(reply.id, feedback);
      setSent(true);
      onSent(reported);
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (isApiError(failure, "FEEDBACK_EXISTS") && !reported) {
        setSent(true);
        onSent(false);
        return;
      }
      if (isNotFoundError(failure)) {
        // Its writer deleted the reply meanwhile: read the letter again, without it.
        onSent(false);
        return;
      }
      setError(failure);
    } finally {
      setPending(false);
    }
  }

  return { pending, error, sent, send };
}

/** What is wrong with a reply, in the reader's own words. Staff read it. */
function ReportField({
  id,
  label,
  placeholder,
  required = false
}: {
  id: string;
  label: string;
  placeholder?: string;
  required?: boolean;
}) {
  const { reportReasonMax } = useConfig().config.validation;
  return (
    <div>
      <label className="mb-1.5 block text-base font-bold text-foreground" htmlFor={id}>
        {label}
      </label>
      <textarea
        id={id}
        name="reportReason"
        rows={3}
        required={required}
        maxLength={reportReasonMax}
        className="w-full rounded-lg border border-input bg-surface p-3 text-base leading-relaxed focus:border-accent"
        placeholder={placeholder}
      />
    </div>
  );
}

interface FeedbackFormProps {
  reply: ReplyView;
  /** What to say once it was sent. */
  sentMessage: string;
  onSent: (reported: boolean) => void;
}

/** How the reply felt, with room for a report. A failed try keeps what was ticked and written. */
function FeedbackForm({ reply, sentMessage, onSent }: FeedbackFormProps) {
  const { t } = useI18n();
  const { pending, error, sent, send } = useFeedback(reply, onSent);

  if (sent || reply.feedbackGiven) return <Saved justSent={sent}>{sentMessage}</Saved>;

  function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    void send({
      feltUnderstood: form.get("feltUnderstood") !== null,
      helpful: form.get("helpful") !== null,
      tooJudgmental: form.get("tooJudgmental") !== null,
      tooMuchAdvice: form.get("tooMuchAdvice") !== null,
      reportReason: String(form.get("reportReason") ?? "").trim() || null
    });
  }

  return (
    <form onSubmit={handleSubmit} className="space-y-4">
      <div className="divide-y divide-border/60 border-y border-border/60">
        {FEEDBACK_FLAGS.map(([name, key]) => (
          <label key={name} className="flex min-h-[48px] cursor-pointer items-center gap-3 text-base text-foreground">
            <input className="h-5 w-5 shrink-0 rounded accent-accent" name={name} type="checkbox" />
            <span>{t(key)}</span>
          </label>
        ))}
      </div>
      <ReportField
        id={`report-${reply.id}`}
        label={t("letter.reportLabel")}
        placeholder={t("letter.reportHint")}
      />
      <SendError error={error} />
      <SubmitButton variant="secondary" pending={pending}>
        {t("feedback.save")}
      </SubmitButton>
    </form>
  );
}

const reportOnlyId = (reply: ReplyView) => `report-only-${reply.id}`;

/** A report and nothing else: one field, and a button that says what it does. */
function ReportForm({ reply, sentMessage, onSent }: FeedbackFormProps) {
  const { t } = useI18n();
  const { pending, error, sent, send } = useFeedback(reply, onSent);

  if (sent || reply.feedbackGiven) return <Saved justSent={sent}>{sentMessage}</Saved>;

  function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const field = event.currentTarget.elements.namedItem("reportReason") as HTMLTextAreaElement;
    const reportReason = field.value.trim();
    if (!reportReason) {
      // Spaces alone say nothing: the browser asks for the words, as it does for an empty field.
      field.value = "";
      field.reportValidity();
      return;
    }
    void send({ feltUnderstood: false, helpful: false, tooJudgmental: false, tooMuchAdvice: false, reportReason });
  }

  return (
    <form onSubmit={handleSubmit} className="space-y-4">
      <ReportField id={reportOnlyId(reply)} label={t("letter.reportHint")} required />
      <SendError error={error} />
      <SubmitButton variant="secondary" pending={pending}>
        {t("letter.reportSend")}
      </SubmitButton>
    </form>
  );
}

/**
 * What the writer of the letter can do once a reply is read: say how it was, or report it. Both parts stay on the page
 * while they are closed, so a stray press loses nothing that was ticked or written.
 */
export function AfterReading({ reply, onSaved }: { reply: ReplyView; onSaved: () => void }) {
  const { t } = useI18n();
  const [open, setOpen] = useState<"opinion" | "report" | null>(null);
  const [reported, setReported] = useState(false);
  const opinionId = useId();
  const reportId = useId();
  const fieldId = reportOnlyId(reply);

  useEffect(() => {
    if (open === "report") document.getElementById(fieldId)?.focus();
  }, [open, fieldId]);

  if (open === null && reply.satisfactionGiven && reply.feedbackGiven) return <Saved>{t("satisfaction.saved")}</Saved>;

  const toggle = (part: "opinion" | "report") => setOpen(open === part ? null : part);
  const feedback: FeedbackFormProps = {
    reply,
    sentMessage: t(reported ? "letter.reportSent" : "feedback.saved"),
    onSent: (withReport) => {
      if (withReport) setReported(true);
      onSaved();
    }
  };

  return (
    <div className="mt-3">
      <div className="flex flex-wrap items-center justify-between gap-x-4">
        <button
          type="button"
          aria-expanded={open === "opinion"}
          aria-controls={opinionId}
          onClick={() => toggle("opinion")}
          className={cn(textLinkClassName, "font-bold text-foreground")}
        >
          {t("letter.replyFeedbackTitle")}
        </button>
        {reply.feedbackGiven ? null : (
          <button
            type="button"
            aria-expanded={open === "report"}
            aria-controls={reportId}
            onClick={() => toggle("report")}
            className={cn(textLinkClassName, "justify-end text-muted-foreground")}
          >
            {t("common.report")}
          </button>
        )}
      </div>
      <div id={opinionId} hidden={open !== "opinion"} className="space-y-7 pb-2 pt-3">
        <SatisfactionForm reply={reply} onSaved={onSaved} />
        <FeedbackForm {...feedback} />
      </div>
      <div id={reportId} hidden={open !== "report"} className="pb-2 pt-3">
        <ReportForm {...feedback} />
      </div>
    </div>
  );
}
