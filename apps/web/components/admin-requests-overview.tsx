"use client";

// The overview tab of the requests screen: the principle (the server opens nothing), what needs attention with a link
// to the tab that deals with it, the seal keys (fingerprints only) and whether the register's chain holds.
import { AlertTriangle, ArrowRight, CheckCircle2, Info, KeyRound, ListChecks, ShieldAlert, ShieldCheck } from "lucide-react";
import { Digest, Slotted } from "@/components/admin-requests-fields";
import { RegisterStatus } from "@/components/admin-requests-register";
import type { RequestsOverviewResponse, RequestsSealKeys } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { requestsTabLabelKey, type AttentionItem, type RequestsTab } from "@/lib/requests";
import { cn } from "@/lib/utils";

/** The keys a bundle is signed with and sealed to (fingerprints only), or why no provision can be made. */
export function SealKeysCard({ seal }: { seal: RequestsSealKeys | null }) {
  const { t } = useI18n();
  return (
    <section aria-labelledby="requests-seal-title" className="rounded-2xl border border-border/80 bg-surface p-5 shadow-soft">
      <h2 id="requests-seal-title" className="flex items-center gap-2 text-sm font-bold text-foreground">
        <KeyRound className="h-4 w-4 text-accent" aria-hidden="true" />
        <span>{t("admin.requestsSealKeysTitle")}</span>
      </h2>
      {seal ? (
        <ul className="mt-3 space-y-1.5 text-xs text-muted-foreground">
          <li>
            <Slotted text={t("admin.requestsSealSigner")} slot="{fingerprint}">
              <Digest>{seal.signerFingerprint}</Digest>
            </Slotted>
          </li>
          {seal.recipientFingerprints.map((fingerprint) => (
            <li key={fingerprint}>
              <Slotted text={t("admin.requestsSealRecipient")} slot="{fingerprint}">
                <Digest>{fingerprint}</Digest>
              </Slotted>
            </li>
          ))}
        </ul>
      ) : (
        <p className="mt-3 text-xs leading-relaxed text-amber-800 dark:text-amber-300">{t("admin.requestsSealMissing")}</p>
      )}
    </section>
  );
}

const ITEM_TONES: Record<AttentionItem["tone"], string> = {
  neutral: "border-border/70 bg-background/60",
  warning: "border-amber-500/30 bg-amber-500/10",
  danger: "border-danger/40 bg-danger/10"
};

function ItemIcon({ tone }: { tone: AttentionItem["tone"] }) {
  if (tone === "danger") return <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-danger" aria-hidden="true" />;
  if (tone === "warning") {
    return <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden="true" />;
  }
  return <Info className="mt-0.5 h-4 w-4 shrink-0 text-accent" aria-hidden="true" />;
}

/**
 * A link to a tab: a real `?tab=` address (a new browser tab opens there), while a plain click switches in place and
 * hands the focus to the tab, since the link itself is about to be hidden with this panel.
 */
function TabLink({ tab, onOpen }: { tab: RequestsTab; onOpen: (tab: RequestsTab) => void }) {
  const { t } = useI18n();
  return (
    <a
      href={`?tab=${tab}`}
      onClick={(event) => {
        if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        event.preventDefault();
        onOpen(tab);
      }}
      className="inline-flex min-h-[44px] shrink-0 items-center gap-1 rounded-lg px-2.5 text-xs font-semibold text-accent transition-colors hover:bg-accent/10"
    >
      <span>{t("admin.requestsAttentionOpen", { tab: t(requestsTabLabelKey(tab)) })}</span>
      <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
    </a>
  );
}

/** What needs the representative now (most urgent first), each with the way to its tab; or that nothing does. */
export function AttentionCard({ items, onOpen }: { items: readonly AttentionItem[]; onOpen: (tab: RequestsTab) => void }) {
  const { t } = useI18n();
  return (
    <section aria-labelledby="requests-attention-title" className="rounded-2xl border border-border/80 bg-surface p-5 shadow-soft">
      <h2 id="requests-attention-title" className="flex items-center gap-2 text-sm font-bold text-foreground">
        <ListChecks className="h-4 w-4 text-accent" aria-hidden="true" />
        <span>{t("admin.requestsAttentionTitle")}</span>
      </h2>
      {items.length === 0 ? (
        <p className="mt-3 flex items-center gap-2 text-xs text-muted-foreground">
          <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" aria-hidden="true" />
          <span>{t("admin.requestsAttentionNone")}</span>
        </p>
      ) : (
        <ul className="mt-3 space-y-2">
          {items.map((item) => (
            <li
              key={item.id}
              data-attention={item.id}
              className={cn(
                "flex flex-wrap items-center justify-between gap-x-3 gap-y-1 rounded-xl border px-3.5 py-1.5 text-xs text-foreground",
                ITEM_TONES[item.tone]
              )}
            >
              <span className="flex min-h-[44px] min-w-0 items-center gap-2">
                <ItemIcon tone={item.tone} />
                <span className="font-medium">{t(item.key, item.values)}</span>
              </span>
              {item.tab ? <TabLink tab={item.tab} onOpen={onOpen} /> : null}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** The overview tab's content. */
export function RequestsOverviewPanel({
  data,
  items,
  onOpen
}: {
  data: RequestsOverviewResponse;
  items: readonly AttentionItem[];
  onOpen: (tab: RequestsTab) => void;
}) {
  const { t } = useI18n();
  return (
    <div className="space-y-6">
      <section aria-labelledby="requests-principle-title" className="stationery-card border-accent/25 bg-accent/5 p-5">
        <div className="flex items-start gap-3">
          <span className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/15 text-accent">
            <ShieldCheck className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <h2 id="requests-principle-title" className="text-sm font-bold text-foreground">
              {t("admin.requestsPrincipleTitle")}
            </h2>
            <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.requestsPrincipleDesc")}</p>
          </div>
        </div>
      </section>

      <AttentionCard items={items} onOpen={onOpen} />

      <div className="grid gap-4 lg:grid-cols-2">
        <SealKeysCard seal={data.seal} />
        <section aria-label={t("admin.requestsRegisterTitle")} className="rounded-2xl border border-border/80 bg-surface p-5 shadow-soft">
          <RegisterStatus verification={data.register} />
        </section>
      </div>
    </div>
  );
}
