"use client";

// Staff sign-in: the six digits of the authenticator app alone, whose account says who it is, or the three generated
// words (no login id) and then the code. `GET /admin/session` says which of the two this connection starts with:
// whoever signs in for the first time, or sent too many wrong codes, needs the words. `POST /admin/login` answers a
// ticket and, the first time, an app to register; `POST /admin/login/code` sets the HttpOnly `46hz_admin` cookie. No
// token is handled in JS, and words, codes and the key live only in component state.
import { useEffect, useRef, useState } from "react";
import { useRouter, useSearchParams } from "next/navigation";
import { KeyRound } from "lucide-react";
import { CodeInput, EnrollmentSteps, codeFailure } from "@/components/staff-code";
import { PasswordInput, fieldErrorCode } from "@/components/staff-form-fields";
import { smallTextLinkClassName } from "@/components/ui/button";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey } from "@/lib/api/client";
import { adminLogin, adminLoginCode, getAdminSession, isCodeStep } from "@/lib/api/endpoints";
import type { StaffCodeAlone, StaffCodeStepResponse } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { useSession } from "@/lib/session/provider";
import { useHeadingFocus } from "@/lib/use-page-title";

/** What the sign-in page shows for a refused attempt, and whether it is about the sign-in words. */
export interface LoginFailure {
  /** Locale key of the message. */
  key: string;
  /** The field that gets focus and `aria-invalid` (the sign-in words). */
  field: "passphrase" | null;
  /** The sign-in words are cleared: they were not right, expired before first sign-in, or the page is out of date. */
  clearSecrets: boolean;
}

/**
 * Maps refused sign-in words to their message (`null`: say nothing, the page aborted its own request).
 * The server gives one answer for unknown words, a disabled account or a production-refused development account
 * (`INVALID_CREDENTIALS`), and `ENROLLMENT_EXPIRED` when newly issued or reset words were never used in time.
 * `INVALID_PASSCODE` and `CLIENT_UPDATE_REQUIRED` answer the bodies of outdated pages.
 */
export function loginFailure(error: unknown): LoginFailure | null {
  if (error instanceof ApiError) {
    switch (error.code) {
      case "INVALID_CREDENTIALS":
      case "ENROLLMENT_EXPIRED":
        return { key: `error.${error.code}`, field: "passphrase", clearSecrets: true };
      case "RATE_LIMITED":
        return { key: "admin.rateLimited", field: null, clearSecrets: false };
      case "INVALID_PASSCODE":
      case "CLIENT_UPDATE_REQUIRED":
        return { key: `error.${error.code}`, field: null, clearSecrets: true };
      case "VALIDATION_FAILED":
        return { key: "error.VALIDATION_FAILED", field: fieldErrorCode(error, "passphrase") ? "passphrase" : null, clearSecrets: false };
      default:
        return { key: errorKey(error), field: null, clearSecrets: false };
    }
  }
  if (error instanceof DOMException && error.name === "AbortError") return null;
  return { key: errorKey(error), field: null, clearSecrets: false };
}

const FORM = "mt-6 space-y-4 rounded-2xl border border-border/80 bg-surface p-6 shadow-soft";
const TITLE = "text-3xl font-bold tracking-tight text-foreground";

/** What staff know before they sign in: everything they do here is recorded. */
function AccessNotice() {
  const { t } = useI18n();
  return (
    <p
      role="note"
      className="mt-5 rounded-xl border border-border/60 bg-muted/35 px-3.5 py-2.5 text-xs leading-relaxed text-muted-foreground"
    >
      {t("admin.staffAccessNotice")}
    </p>
  );
}

/** What this connection signs in with, or that the server could not be asked. */
type Offer = StaffCodeAlone | "UNKNOWN";
/** How long the page waits for that answer. */
const OFFER_TIMEOUT_MS = 8000;

function WordsStep({
  offered,
  takeFocus,
  failure,
  onFailure,
  onSignedIn,
  onNext,
  onCodeAlone
}: {
  offered: Offer;
  /** The form replaces another one, whose field had the focus. */
  takeFocus: boolean;
  failure: LoginFailure | null;
  onFailure: (failure: LoginFailure | null) => void;
  onSignedIn: () => Promise<void>;
  onNext: (step: StaffCodeStepResponse) => void;
  onCodeAlone: () => void;
}) {
  const { t } = useI18n();
  const [words, setWords] = useState("");
  const [pending, setPending] = useState(false);
  const wordsRef = useRef<HTMLInputElement>(null);
  const request = useRef<AbortController | null>(null);
  const headingRef = useHeadingFocus();

  useEffect(() => () => request.current?.abort(), []);
  useEffect(() => {
    if (takeFocus) wordsRef.current?.focus();
  }, [takeFocus]);

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    request.current?.abort();
    const controller = new AbortController();
    request.current = controller;
    onFailure(null);
    setPending(true);
    try {
      const answer = await adminLogin({ passphrase: words }, { signal: controller.signal });
      setWords("");
      setPending(false);
      if (isCodeStep(answer)) onNext(answer);
      else await onSignedIn();
    } catch (error) {
      if (controller.signal.aborted) return;
      const next = loginFailure(error);
      setPending(false);
      if (next?.clearSecrets) setWords("");
      onFailure(next);
      if (next?.field === "passphrase") requestAnimationFrame(() => wordsRef.current?.focus());
    }
  }

  const errorId = "staff-login-error";
  const reasonId = "staff-login-reason";
  const wordsFirst = offered === "WORDS_FIRST";
  const described = ["staff-login-passphrase-hint", wordsFirst ? reasonId : null, failure ? errorId : null];
  return (
    <section className="mx-auto max-w-md py-6">
      <h1 ref={headingRef} tabIndex={-1} className={TITLE}>
        {t("admin.staffAccessTitle")}
      </h1>
      <p id={reasonId} className="mt-2 text-sm text-muted-foreground leading-relaxed">
        {t(wordsFirst ? "admin.codeAloneWordsFirst" : "admin.loginSubtitle")}
      </p>
      <form onSubmit={handleSubmit} aria-describedby={failure ? errorId : undefined} className={FORM}>
        <div>
          <PasswordInput
            inputRef={wordsRef}
            id="staff-login-passphrase"
            name="passphrase"
            label={t("admin.loginPassphraseLabel")}
            autoComplete="current-password"
            enterKeyHint="next"
            value={words}
            onChange={(value) => {
              setWords(value);
              if (failure?.field === "passphrase") onFailure(null);
            }}
            invalid={failure?.field === "passphrase"}
            describedBy={described.filter(Boolean).join(" ")}
          />
          <p id="staff-login-passphrase-hint" className="mt-1.5 text-xs text-muted-foreground leading-relaxed">
            {t("admin.loginPassphraseHint")}
          </p>
        </div>
        {failure ? (
          <p id={errorId} className="text-xs font-medium text-danger" role="alert">
            {t(failure.key)}
          </p>
        ) : null}
        <SubmitButton pending={pending} className="w-full">
          <KeyRound className="h-4 w-4" aria-hidden="true" />
          {t("admin.loginNext")}
        </SubmitButton>
      </form>
      {offered === "OPEN" || offered === "UNKNOWN" ? (
        <button type="button" onClick={onCodeAlone} className={`${smallTextLinkClassName} mt-4`}>
          {t("admin.codeAloneBack")}
        </button>
      ) : null}
      <AccessNotice />
    </section>
  );
}

/** The six digits: after the words (`step`, with an app to register the first time), or alone (null). */
function CodeStep({
  step,
  onSignedIn,
  onStartOver
}: {
  step: StaffCodeStepResponse | null;
  onSignedIn: () => Promise<void>;
  /** Back to the words, with the message that says why (null: the person asked for it). */
  onStartOver: (messageKey: string | null) => void;
}) {
  const { t } = useI18n();
  const enrollment = step?.enrollment ?? null;
  const [code, setCode] = useState("");
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<{ key: string; invalid: boolean } | null>(null);
  const codeRef = useRef<HTMLInputElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const request = useRef<AbortController | null>(null);

  useEffect(() => () => request.current?.abort(), []);
  // The words are gone from the page: whoever has an app types its code at once, whoever has none reads first.
  useEffect(() => {
    (enrollment ? headingRef : codeRef).current?.focus();
  }, [enrollment]);

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    request.current?.abort();
    const controller = new AbortController();
    request.current = controller;
    setFailure(null);
    setPending(true);
    try {
      await adminLoginCode(step ? { ticket: step.ticket, code } : { code }, { signal: controller.signal });
      setCode("");
      await onSignedIn();
    } catch (error) {
      if (controller.signal.aborted) return;
      const next = codeFailure(error);
      setPending(false);
      if (next?.startOver) {
        onStartOver(next.key);
        return;
      }
      if (next?.invalid) setCode("");
      setFailure(next);
      requestAnimationFrame(() => codeRef.current?.focus());
    }
  }

  return (
    <section className="mx-auto max-w-md py-6">
      <h1 ref={headingRef} tabIndex={-1} className={TITLE}>
        {t(enrollment ? "admin.loginEnrollTitle" : step ? "admin.loginCodeTitle" : "admin.staffAccessTitle")}
      </h1>
      <p className="mt-2 text-sm text-muted-foreground leading-relaxed">
        {t(enrollment ? "admin.loginEnrollBody" : step ? "admin.loginCodeBody" : "admin.codeAloneBody")}
      </p>
      <form onSubmit={handleSubmit} className={FORM}>
        {enrollment ? <EnrollmentSteps enrollment={enrollment} /> : null}
        <CodeInput
          inputRef={codeRef}
          value={code}
          onChange={(value) => {
            setCode(value);
            if (failure?.invalid) setFailure(null);
          }}
          error={failure?.invalid ? t(failure.key) : null}
        />
        {failure && !failure.invalid ? (
          <p className="text-xs font-medium text-danger" role="alert">
            {t(failure.key)}
          </p>
        ) : null}
        <SubmitButton pending={pending} className="w-full">
          {t(enrollment ? "admin.loginEnrollSubmit" : "admin.loginSubmit")}
        </SubmitButton>
      </form>
      {step ? (
        <button type="button" onClick={() => onStartOver(null)} className={`${smallTextLinkClassName} mt-4`}>
          {t("admin.loginBackToWords")}
        </button>
      ) : (
        <>
          <p className="mt-5 text-xs leading-relaxed text-muted-foreground">{t("admin.codeAloneToWordsHint")}</p>
          <button type="button" onClick={() => onStartOver(null)} className={smallTextLinkClassName}>
            {t("admin.codeAloneToWords")}
          </button>
          <AccessNotice />
        </>
      )}
    </section>
  );
}

export function StaffSignIn() {
  const { refresh } = useSession();
  const router = useRouter();
  const errorParam = useSearchParams().get("error");
  const [step, setStep] = useState<StaffCodeStepResponse | null>(null);
  /** Null until the server has said. */
  const [offered, setOffered] = useState<Offer | null>(null);
  /** The page shows the words: the person asked for them, the server did, or an old link has something to say there. */
  const [words, setWords] = useState(Boolean(errorParam));
  const [replaced, setReplaced] = useState(false);
  const [failure, setFailure] = useState<LoginFailure | null>(() =>
    // v0.2.2 links: `?error=rate_limited` | `?error=1`.
    errorParam === "rate_limited"
      ? { key: "admin.rateLimited", field: null, clearSecrets: false }
      : errorParam
        ? { key: "error.INVALID_CREDENTIALS", field: null, clearSecrets: false }
        : null
  );

  useEffect(() => {
    if (offered !== null) return;
    const controller = new AbortController();
    const settle = (offer: Offer) => {
      if (!controller.signal.aborted) setOffered(offer);
    };
    // The words always work: also when this cannot be read, and with a server that knows nothing else.
    const late = setTimeout(() => settle("UNKNOWN"), OFFER_TIMEOUT_MS);
    void getAdminSession({ signal: controller.signal }).then(
      (session) => settle(session.codeAlone ?? "OFF"),
      () => settle("UNKNOWN")
    );
    return () => {
      clearTimeout(late);
      controller.abort();
    };
  }, [offered]);

  /** Back to the words, with what to say about it (null: the person asked for them). */
  function toWords(key: string | null) {
    setStep(null);
    setWords(true);
    setReplaced(true);
    setFailure(key ? { key, field: null, clearSecrets: true } : null);
  }

  async function signedIn() {
    if (errorParam) router.replace("/admin");
    await refresh();
  }

  if (step) {
    return (
      <CodeStep
        key={step.ticket}
        step={step}
        onSignedIn={signedIn}
        onStartOver={toWords}
      />
    );
  }
  if (offered === null) return <PageSkeleton />;
  if (offered === "OPEN" && !words) {
    return (
      <CodeStep
        key="alone"
        step={null}
        onSignedIn={signedIn}
        onStartOver={(key) => {
          toWords(key);
          // The server wants the words now: too many wrong codes, or the operator does.
          if (key) setOffered(null);
        }}
      />
    );
  }
  // Above the form it says why already.
  const said = offered === "WORDS_FIRST" && failure?.key === "error.STAFF_WORDS_REQUIRED";
  return (
    <WordsStep
      offered={offered}
      takeFocus={replaced}
      failure={said ? null : failure}
      onFailure={setFailure}
      onSignedIn={signedIn}
      onNext={setStep}
      onCodeAlone={() => {
        setFailure(null);
        setWords(false);
        setOffered("OPEN");
      }}
    />
  );
}
