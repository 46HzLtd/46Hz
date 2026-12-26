"use client";

import { AfterReading } from "@/components/after-reading";
import { DeleteReplyButton } from "@/components/delete-reply-button";
import { ClosedEnvelope, OpenedEnvelope } from "@/components/ui/envelope";
import { LetterSheet } from "@/components/ui/letter-sheet";
import { TranslatedContentBox } from "@/components/translated-content-box";
import type { ReplyView } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { formatDate } from "@/lib/utils";

interface ReplyProps {
  reply: ReplyView;
  /** The viewer wrote the letter: a reply that is not theirs can be rated and reported. */
  isAuthor: boolean;
  uiLocale: string;
  translationEnabled: boolean;
  onChanged: () => void;
  onDeleted: () => void;
}

const sentAt = (reply: ReplyView) => reply.deliveredAt ?? reply.createdAt;

/** One reply on its sheet, with what can be done once it is read. `opened`: the sheet lies on its opened envelope. */
export function ReplyLetter({
  reply,
  opened = false,
  isAuthor,
  uiLocale,
  translationEnabled,
  onChanged,
  onDeleted
}: ReplyProps & { opened?: boolean }) {
  const { t, locale } = useI18n();
  const fromSomeoneElse = isAuthor && !reply.isMine;
  const who = reply.fromCounselor
    ? "letter.replyFromStaff"
    : reply.isMine
      ? "letter.replyFromMe"
      : "letter.replyFromOther";

  const sheet = (
    <LetterSheet
      when={
        <time dateTime={new Date(sentAt(reply)).toISOString()}>
          {t(who, { time: formatDate(sentAt(reply), locale) })}
        </time>
      }
    >
      {reply.maskState === "PENDING" ? (
        <p className="letter-lines">{t("letter.maskingPendingNotice")}</p>
      ) : (
        <TranslatedContentBox
          textClassName="letter-lines"
          originalText={reply.coachedText}
          initialTranslation={fromSomeoneElse ? reply.autoTranslation : null}
          targetType="REPLY"
          targetId={reply.id}
          targetLocale={uiLocale}
          scope="user"
          translationEnabled={translationEnabled}
          autoBadge={Boolean(fromSomeoneElse && reply.autoTranslation)}
          testId={`reply-translation-${reply.id}`}
        />
      )}
    </LetterSheet>
  );

  return (
    <div>
      {opened ? <OpenedEnvelope>{sheet}</OpenedEnvelope> : sheet}

      {reply.isMine && !reply.fromCounselor ? (
        // Without the reply this letter is closed to its writer: back to the inbox.
        <div className="mt-2 flex justify-end">
          <DeleteReplyButton replyId={reply.id} onDeleted={onDeleted} />
        </div>
      ) : null}
      {fromSomeoneElse && reply.status === "APPROVED" ? <AfterReading reply={reply} onSaved={onChanged} /> : null}
    </div>
  );
}

/** The replies that are not open yet: each a closed envelope that opens where it lies. */
export function MoreReplies({ replies, ...rest }: Omit<ReplyProps, "reply"> & { replies: ReplyView[] }) {
  const { t, locale } = useI18n();
  if (replies.length === 0) return null;
  return (
    <div className="mt-8 space-y-2">
      {replies.map((reply) => (
        <details key={reply.id} className="group">
          <summary className="flex min-h-[72px] cursor-pointer list-none items-center gap-4 rounded [&::-webkit-details-marker]:hidden">
            <ClosedEnvelope className="w-20 shrink-0" />
            <span className="min-w-0">
              <span className="block text-base font-bold text-foreground underline decoration-1 underline-offset-[0.28em] group-open:no-underline">
                {t(replies.length === 1 ? "letter.oneMoreReply" : "letter.anotherReply")}
              </span>
              <span className="block text-base text-muted-foreground">{formatDate(sentAt(reply), locale)}</span>
            </span>
          </summary>
          <div className="pb-6 pt-4">
            <ReplyLetter reply={reply} {...rest} />
          </div>
        </details>
      ))}
    </div>
  );
}
