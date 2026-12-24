"use client";

import { useEffect, useId, useRef, useState } from "react";
import Link from "next/link";
import { ArrowLeft, ArrowRight, Archive, Loader2, Trash2 } from "lucide-react";
import { SessionRecoveryForm } from "@/components/session-recovery-form";
import { buttonVariants } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { ErrorPanel } from "@/components/ui/error-panel";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { errorKey } from "@/lib/api/client";
import { deleteMailbox, getMailbox } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { MailboxResponse } from "@/lib/api/types.gen";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { useSession } from "@/lib/session/provider";
import { usePageTitle } from "@/lib/use-page-title";
import { cn, formatDateWithYear } from "@/lib/utils";

const CARD = "mt-6 rounded-2xl border border-border/85 bg-surface p-6 shadow-soft";

/**
 * `/settings/delete` — deletes the whole letterbox (`DELETE /session/mailbox`) after saying what goes and what stays
 * (`GET /session/mailbox`). Open to a suspended user, and to someone without a session: they open their letterbox with
 * the migration code right here, so the address also works as the one place an app store or a mail can point to.
 */
export function DeleteMailboxView() {
  const { t } = useI18n();
  const headingRef = usePageTitle(t("mailbox.delete"));
  const { status, user, error, refresh } = useSession();
  const [deleted, setDeleted] = useState(false);
  // The migration code opened the letterbox on this page: its form is gone, so the focus goes to the heading above
  // what replaced it.
  const sectionRef = useRef<HTMLElement>(null);
  const openedHere = useRef(false);
  const signedIn = user !== null;
  useEffect(() => {
    if (signedIn && openedHere.current) {
      openedHere.current = false;
      sectionRef.current?.querySelector("h1")?.focus();
    }
  }, [signedIn]);

  if (deleted) return <DeletedPanel />;
  if (status === "loading") return <PageSkeleton />;
  if (status === "error") return <ErrorPanel error={error} onRetry={() => void refresh()} />;

  const suspended = Boolean(user?.suspended);
  const backHref = !user ? "/" : suspended ? "/support-resources?suspended=1" : "/settings";
  const backLabel = !user ? t("common.returnHome") : suspended ? t("resources.title") : t("settings.title");

  return (
    <section ref={sectionRef} className="mx-auto max-w-xl py-2">
      <Link
        href={backHref}
        className="inline-flex min-h-[44px] items-center gap-1.5 text-sm font-semibold text-muted-foreground transition-colors hover:text-foreground"
      >
        <ArrowLeft className="h-4 w-4" aria-hidden="true" />
        <span>{backLabel}</span>
      </Link>
      <h1 ref={headingRef} tabIndex={-1} className="mt-1 text-3xl font-bold tracking-tight text-foreground">
        {t("mailbox.delete")}
      </h1>
      <p className="mt-1 text-sm leading-relaxed text-muted-foreground">{t("mailbox.subtitle")}</p>
      {user ? (
        <DeleteMailbox onDeleted={() => setDeleted(true)} />
      ) : (
        <OpenFirst
          onOpened={() => {
            openedHere.current = true;
          }}
        />
      )}
      <SupportHint />
    </section>
  );
}

/** Helplines need no letterbox: said before and after the deletion. */
function SupportHint() {
  const { t } = useI18n();
  return (
    <div className="mt-6 text-sm leading-relaxed text-muted-foreground">
      <p>{t("mailbox.supportHint")}</p>
      <Link
        href="/support-resources"
        className="inline-flex min-h-[44px] items-center gap-1 font-semibold text-accent underline-offset-4 hover:underline"
      >
        <span>{t("resources.title")}</span>
        <ArrowRight className="h-4 w-4" aria-hidden="true" />
      </Link>
    </div>
  );
}

function DeletedPanel() {
  const { t } = useI18n();
  const headingRef = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    headingRef.current?.focus();
  }, []);
  return (
    <section className="mx-auto max-w-xl py-2">
      <div className={CARD}>
        <h1 ref={headingRef} tabIndex={-1} className="text-xl font-bold tracking-tight text-foreground outline-none">
          {t("mailbox.deletedTitle")}
        </h1>
        <p className="mt-2 text-sm leading-relaxed text-muted-foreground">{t("mailbox.deletedDesc")}</p>
        <Link href="/" className={cn(buttonVariants("secondary"), "mt-5")}>
          {t("common.returnHome")}
        </Link>
      </div>
      <SupportHint />
    </section>
  );
}

/** No session: the migration code opens the letterbox on this page, and the summary replaces this card. */
function OpenFirst({ onOpened }: { onOpened: () => void }) {
  const { t } = useI18n();
  const id = useId();
  return (
    <div className={CARD}>
      <h2 id={`${id}-title`} className="text-base font-semibold tracking-tight text-foreground">
        {t("mailbox.openWithCode")}
      </h2>
      <p id={`${id}-desc`} className="mt-2 mb-4 text-sm leading-relaxed text-muted-foreground">
        {t("mailbox.signedOut")}
      </p>
      <SessionRecoveryForm labelledBy={`${id}-title`} describedBy={`${id}-desc`} onRestored={onOpened} destination={null} />
      <Link
        href="/privacy"
        className="mt-3 inline-flex min-h-[44px] items-center gap-1 text-sm font-semibold text-accent underline-offset-4 hover:underline"
      >
        <span>{t("privacy.link")}</span>
        <ArrowRight className="h-4 w-4" aria-hidden="true" />
      </Link>
    </div>
  );
}

function DeleteMailbox({ onDeleted }: { onDeleted: () => void }) {
  const { t } = useI18n();
  const { clear } = useSession();
  const handleAuthError = useAuthErrorHandler();
  const contents = useApiQuery("mailbox", (signal) => getMailbox({ signal }), { auth: "user" });
  const [accepted, setAccepted] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<unknown>(null);

  async function handleDelete() {
    setError(null);
    setDeleting(true);
    try {
      await deleteMailbox();
      // First the closing words, then the session: without them the page would ask for a migration code.
      onDeleted();
      clear("user");
    } catch (failure) {
      setDeleting(false);
      if (!handleAuthError(failure, "user")) setError(failure);
    }
  }

  if (contents.error && !contents.data) {
    return (
      <div role="alert" className={CARD}>
        <p className="text-sm leading-relaxed text-foreground">{t("mailbox.loadError")}</p>
        <button type="button" onClick={() => void contents.refetch()} className={cn(buttonVariants("secondary"), "mt-4")}>
          {t("common.retry")}
        </button>
      </div>
    );
  }
  if (!contents.data) return <PageSkeleton label={t("mailbox.loading")} />;
  const busy = deleting || undefined;

  return (
    <>
      <Contents contents={contents.data} />

      <div className={CARD}>
        <label className="flex min-h-[44px] cursor-pointer items-start gap-3 rounded-xl border border-border/70 bg-surface px-3.5 py-3 transition-all hover:border-accent/40 has-[:checked]:border-accent has-[:checked]:bg-accent/5 has-[:focus-visible]:focus-ring">
          <input
            type="checkbox"
            name="acceptDeletion"
            checked={accepted}
            onChange={(event) => setAccepted(event.target.checked)}
            className="mt-0.5 h-5 w-5 shrink-0 accent-accent outline-none"
          />
          <span className="text-sm font-medium leading-relaxed text-foreground">{t("mailbox.accept")}</span>
        </label>
        <button
          type="button"
          disabled={!accepted}
          onClick={() => {
            if (!deleting) setConfirming(true);
          }}
          aria-haspopup="dialog"
          aria-disabled={busy}
          aria-busy={busy}
          className={cn(buttonVariants("danger"), "mt-4 aria-disabled:cursor-progress aria-disabled:opacity-70")}
        >
          {deleting ? (
            <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
          ) : (
            <Trash2 className="h-4 w-4" aria-hidden="true" />
          )}
          <span>{deleting ? t("mailbox.deleting") : t("mailbox.delete")}</span>
        </button>
        {error ? (
          <p role="alert" className="mt-2 text-sm font-semibold text-danger">
            {t(errorKey(error))}
          </p>
        ) : null}
        <ConfirmDialog
          open={confirming}
          onClose={(confirmed) => {
            setConfirming(false);
            if (confirmed) void handleDelete();
          }}
          title={t("mailbox.confirmTitle")}
          description={<p>{t("mailbox.confirmDesc")}</p>}
          confirmLabel={t("mailbox.delete")}
        />
      </div>
    </>
  );
}

function Contents({ contents }: { contents: MailboxResponse }) {
  const { t, locale } = useI18n();
  const id = useId();
  const contact = contents.contact?.trim() || "";
  const retained = contents.retainedLetters > 0 && contents.retainedUntil;
  const counted = (key: "mailbox.goesLetters" | "mailbox.goesReplies" | "mailbox.goesComments", count: number) =>
    count > 0 ? t(key, { count: String(count) }) : null;
  const goes = [
    counted("mailbox.goesLetters", contents.letters),
    counted("mailbox.goesReplies", contents.replies),
    counted("mailbox.goesComments", contents.comments),
    t("mailbox.goesProfile")
  ].filter((item): item is string => item !== null);
  // The sentence about the law is the same for everyone: it never tells whether a request covers this letterbox.
  const stays = [
    retained
      ? t("mailbox.staysRetained", {
          count: String(contents.retainedLetters),
          date: formatDateWithYear(retained, locale)
        })
      : null,
    t("mailbox.staysOrigins"),
    t("mailbox.staysLog"),
    t("mailbox.staysBackup"),
    t("mailbox.staysLaw")
  ].filter((item): item is string => item !== null);

  return (
    <>
      <div className={CARD}>
        <h2 id={`${id}-goes`} className="flex items-center gap-2 text-base font-semibold tracking-tight text-foreground">
          <Trash2 className="h-4.5 w-4.5 text-danger" aria-hidden="true" />
          {t("mailbox.goesTitle")}
        </h2>
        <ul aria-labelledby={`${id}-goes`} className="mt-3 list-disc space-y-1.5 pl-5 text-sm leading-relaxed text-foreground">
          {goes.map((item) => (
            <li key={item}>{item}</li>
          ))}
        </ul>
        <p className="mt-3 text-xs leading-relaxed text-muted-foreground">{t("mailbox.webVaultNote")}</p>
      </div>

      <div className={CARD}>
        <h2 id={`${id}-stays`} className="flex items-center gap-2 text-base font-semibold tracking-tight text-foreground">
          <Archive className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
          {t("mailbox.staysTitle")}
        </h2>
        <ul aria-labelledby={`${id}-stays`} className="mt-3 list-disc space-y-1.5 pl-5 text-sm leading-relaxed text-muted-foreground">
          {stays.map((item) => (
            <li key={item}>{item}</li>
          ))}
        </ul>
        {retained ? (
          <p className="mt-3 text-xs leading-relaxed text-muted-foreground">
            {contact ? t("letter.deleteRetainedAppeal", { contact }) : t("letter.deleteRetainedAppealFallback")}
          </p>
        ) : null}
        <Link
          href="/privacy"
          className="mt-1 inline-flex min-h-[44px] items-center gap-1 text-sm font-semibold text-accent underline-offset-4 hover:underline"
        >
          <span>{t("privacy.link")}</span>
          <ArrowRight className="h-4 w-4" aria-hidden="true" />
        </Link>
      </div>
    </>
  );
}
