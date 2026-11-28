"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import Link from "next/link";
import {
  Activity,
  ArrowRight,
  Globe,
  Lock,
  Radio,
  RotateCcw,
  Server,
  ShieldCheck,
  UserRound,
  Wifi
} from "lucide-react";
import {
  recordClientKey,
  recordOsFamilyKey,
  recordTargetTypeKey,
  recordTierKey
} from "@/components/views/MyRecordsView";
import { buttonVariants } from "@/components/ui/button";
import { CopyButton } from "@/components/ui/copy-button";
import { StatusBadge } from "@/components/ui/status-badge";
import { ageLabelKey } from "@/lib/age";
import { isAbortError, isApiError, isNotFoundError } from "@/lib/api/client";
import { getDiagnosis, getMyRecords } from "@/lib/api/endpoints";
import { diagnosisStreamUrl, testEventStream, type StreamTestResult } from "@/lib/api/sse";
import type { DiagnosisResponse, MyRecordsResponse } from "@/lib/api/types.gen";
import { runningCommit, useConfig } from "@/lib/config/provider";
import { isoDate } from "@/lib/dates";
import {
  DIAGNOSIS_PING_SAMPLES,
  DIAGNOSIS_STREAM_TIMEOUT_MS,
  buildDiagnosisReport,
  clockOffset,
  diagnosisNetworkText,
  diagnosisPingUrl,
  isPostQuantumGroup,
  protocolLabel,
  summarizeRtt,
  timedPing,
  type TimedPingResult
} from "@/lib/diagnosis";
import { useEventStreamState } from "@/lib/events/provider";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { useSession } from "@/lib/session/provider";
import { themeOptions } from "@/lib/theme";
import { cn, formatDate, formatDateWithYear } from "@/lib/utils";

const CARD = "rounded-2xl border border-border/85 bg-surface p-6 shadow-soft";

function CardHeading({ icon, children }: { icon: React.ReactNode; children: React.ReactNode }) {
  return (
    <div className="mb-4 flex items-center gap-2 border-b border-border/60 pb-3">
      {icon}
      <h2 className="text-base font-semibold tracking-tight text-foreground">{children}</h2>
    </div>
  );
}

function DetailRow({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-1 border-b border-border/40 py-2.5 last:border-b-0 sm:flex-row sm:items-baseline sm:justify-between sm:gap-4">
      <dt className="shrink-0 text-xs font-medium text-muted-foreground">{label}</dt>
      <dd className="break-all text-sm font-medium text-foreground sm:text-right">{value}</dd>
    </div>
  );
}

function ipFamilyText(family: string | null | undefined, t: (key: string) => string, notReported: string): string {
  if (family === "IPV4") return t("diagnosis.addressFamilyV4");
  if (family === "IPV6") return t("diagnosis.addressFamilyV6");
  return notReported;
}

function readNavigationProtocol(): string | null {
  if (typeof performance === "undefined" || typeof performance.getEntriesByType !== "function") return null;
  const entries = performance.getEntriesByType("navigation");
  const first = entries?.[0] as { nextHopProtocol?: unknown } | undefined;
  return protocolLabel(typeof first?.nextHopProtocol === "string" ? first.nextHopProtocol : null);
}

/**
 * `/diagnosis` — public, uncached self-echo of what `hz-server` receives on the current request (the same values a
 * submission would seal) alongside browser-side protocol, latency, clock-offset and SSE stream checks. When a user
 * session is active (`useSession().user != null`), it also summarizes their sessions, counts and recent records.
 *
 * Public route: never uses `useRequireUser` or `auth:` queries; never writes to storage, logs or the URL.
 */
export function DiagnosisView() {
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("diagnosis.title"));
  const tRef = useRef(t);
  tRef.current = t;
  const { publicConfig } = useConfig();
  const { user, localeOptions } = useSession();
  const sharedStreamState = useEventStreamState();

  const [diagStatus, setDiagStatus] = useState<"loading" | "ready" | "not_available" | "error">("loading");
  const [diagData, setDiagData] = useState<DiagnosisResponse | null>(null);
  const [diagError, setDiagError] = useState<unknown>(null);

  const [pings, setPings] = useState<TimedPingResult[]>([]);
  const [pingsDone, setPingsDone] = useState(false);
  const [browserProtocol, setBrowserProtocol] = useState<string | null>(null);
  const [streamResult, setStreamResult] = useState<StreamTestResult | null>(null);
  const [running, setRunning] = useState(true);
  const [runCount, setRunCount] = useState(0);
  const [liveStatus, setLiveStatus] = useState("");

  const [recordsState, setRecordsState] = useState<{
    status: "idle" | "loading" | "ready" | "error";
    data: MyRecordsResponse | null;
    error: unknown;
  }>({ status: "idle", data: null, error: null });

  const checksControllerRef = useRef<AbortController | null>(null);
  const runIdRef = useRef(0);
  const lastLiveStatusRef = useRef("");

  const announce = useCallback((message: string) => {
    const next = message === lastLiveStatusRef.current ? `${message}\u00A0` : message;
    lastLiveStatusRef.current = next;
    setLiveStatus(next);
  }, []);

  const executeChecks = useCallback(async (isRerun: boolean) => {
    checksControllerRef.current?.abort();
    const controller = new AbortController();
    checksControllerRef.current = controller;
    const runId = ++runIdRef.current;
    const { signal } = controller;

    setRunning(true);
    setDiagStatus("loading");
    setDiagError(null);
    setPings([]);
    setPingsDone(false);
    setStreamResult(null);
    setBrowserProtocol(readNavigationProtocol());
    if (isRerun) announce(tRef.current("diagnosis.rerunning"));

    try {
      const response = await getDiagnosis({ signal });
      if (signal.aborted || runId !== runIdRef.current) return;
      setDiagData(response);
      setDiagStatus("ready");
    } catch (failure) {
      if (signal.aborted || isAbortError(failure) || runId !== runIdRef.current) return;
      setDiagData(null);
      if (isNotFoundError(failure)) {
        setDiagStatus("not_available");
      } else {
        setDiagStatus("error");
        setDiagError(failure);
      }
    }

    const pingUrl = diagnosisPingUrl();
    const collected: TimedPingResult[] = [];
    for (let i = 0; i < DIAGNOSIS_PING_SAMPLES; i += 1) {
      if (signal.aborted || runId !== runIdRef.current) return;
      try {
        const sample = await timedPing(pingUrl, { signal });
        if (signal.aborted || runId !== runIdRef.current) return;
        collected.push(sample);
        setPings([...collected]);
        const normalized = protocolLabel(sample.nextHopProtocol);
        if (normalized) setBrowserProtocol(normalized);
      } catch (failure) {
        if (signal.aborted || isAbortError(failure) || runId !== runIdRef.current) return;
        break;
      }
    }
    if (!signal.aborted && runId === runIdRef.current) setPingsDone(true);

    const streamRes = await testEventStream(diagnosisStreamUrl(), {
      eventName: "diagnosis",
      timeoutMs: DIAGNOSIS_STREAM_TIMEOUT_MS,
      signal
    });
    if (signal.aborted || runId !== runIdRef.current) return;
    setStreamResult(streamRes);
    setRunning(false);
  }, [announce]);

  useEffect(() => {
    void executeChecks(runCount > 0);
    return () => {
      checksControllerRef.current?.abort();
    };
  }, [executeChecks, runCount]);

  const userId = user?.id ?? null;
  useEffect(() => {
    if (!userId) {
      setRecordsState({ status: "idle", data: null, error: null });
      return;
    }
    const controller = new AbortController();
    setRecordsState((previous) => ({ status: "loading", data: previous.data, error: null }));
    void getMyRecords({ signal: controller.signal })
      .then((data) => {
        if (!controller.signal.aborted) setRecordsState({ status: "ready", data, error: null });
      })
      .catch((error) => {
        if (!controller.signal.aborted && !isAbortError(error)) {
          setRecordsState({ status: "error", data: null, error });
        }
      });
    return () => controller.abort();
  }, [userId, runCount]);

  const notReported = t("diagnosis.notReported");
  const origin = diagData?.origin ?? null;
  const connection = diagData?.connection ?? null;
  const seal = diagData?.seal ?? null;

  const rttSummary = useMemo(() => summarizeRtt(pings.map((sample) => sample.rttMs)), [pings]);
  const bestPing = useMemo(() => {
    if (pings.length === 0) return null;
    return pings.reduce((best, item) => (item.rttMs < best.rttMs ? item : best), pings[0]);
  }, [pings]);
  const offsetEstimate = useMemo(
    () => (bestPing ? clockOffset(bestPing.serverMs, bestPing.t0, bestPing.t1) : null),
    [bestPing]
  );

  const serverTimeIso = useMemo(() => {
    const raw = bestPing?.serverTime ?? diagData?.serverTime ?? null;
    if (!raw) return null;
    const ms = Date.parse(raw);
    return Number.isFinite(ms) ? isoDate(raw) : null;
  }, [bestPing, diagData]);

  const latencyText = rttSummary
    ? t("diagnosis.latencyValue", {
        min: String(Math.round(rttSummary.min)),
        median: String(Math.round(rttSummary.median)),
        count: String(rttSummary.count)
      })
    : pingsDone
      ? notReported
      : t("diagnosis.loading");

  const clockOffsetText = offsetEstimate
    ? `${
        offsetEstimate.offsetMs < 0
          ? t("diagnosis.clockOffsetAhead", { ms: String(Math.abs(offsetEstimate.offsetMs)) })
          : offsetEstimate.offsetMs > 0
            ? t("diagnosis.clockOffsetBehind", { ms: String(offsetEstimate.offsetMs) })
            : t("diagnosis.clockOffsetExact")
      } · ${t("diagnosis.clockOffsetUncertainty", { ms: String(offsetEstimate.uncertaintyMs) })}`
    : pingsDone
      ? notReported
      : t("diagnosis.loading");

  const streamText = streamResult
    ? streamResult.ok
      ? t("diagnosis.streamOk", { ms: String(streamResult.firstEventMs) })
      : t("diagnosis.streamFailed")
    : t("diagnosis.streamRunning");

  const sharedStreamLabel =
    sharedStreamState === "open"
      ? t("server.statusOnline")
      : sharedStreamState === "connecting"
        ? t("server.connecting")
        : t("server.statusOffline");

  const versionText = useMemo(() => {
    const version = publicConfig?.brand?.version?.trim() || null;
    const commit = runningCommit(publicConfig);
    if (version && commit) return t("diagnosis.versionCommit", { version, commit });
    if (version) return t("diagnosis.versionOnly", { version });
    if (commit) return commit;
    return notReported;
  }, [notReported, publicConfig, t]);

  const ipFamilyDisplay = ipFamilyText(origin?.ipFamily, t, notReported);
  const serverHttpText = protocolLabel(connection?.httpVersion) ?? notReported;
  const browserHttpText = browserProtocol ?? notReported;
  const secureText =
    connection?.secure === true
      ? t("diagnosis.secureHttps")
      : connection?.secure === false
        ? t("diagnosis.secureHttp")
        : notReported;
  const echText =
    connection?.echAccepted === true
      ? t("diagnosis.echAccepted")
      : connection?.echAccepted === false
        ? t("diagnosis.echNotAccepted")
        : notReported;
  // Optional: absent from older servers and without the proxy's key exchange header.
  const tlsGroup = connection?.tlsGroup?.trim() || null;
  const tlsGroupText = tlsGroup ?? notReported;

  const userLocaleLabel = user
    ? localeOptions.find((option) => option.value === user.language)?.label ?? user.language
    : null;
  const userThemeOption = user ? themeOptions.find((option) => option.value === user.themePreference) : null;
  const userThemeLabel = user ? (userThemeOption ? t(userThemeOption.labelKey) : user.themePreference) : null;

  const mailboxSessions = diagData?.mailbox?.sessions ?? [];
  const mailboxCounts = diagData?.mailbox?.counts ?? null;
  const recentOrigins = recordsState.data?.origins?.slice(0, 3) ?? [];

  const reportText = useMemo(
    () =>
      buildDiagnosisReport([
        t("diagnosis.title"),
        [t("diagnosis.ipAddress"), origin?.ip ?? notReported],
        [t("diagnosis.ipPort"), origin?.port != null ? String(origin.port) : notReported],
        [t("diagnosis.ipFamily"), ipFamilyDisplay],
        [t("diagnosis.viaProxyLabel"), origin ? t(origin.viaProxy ? "diagnosis.viaProxyYes" : "diagnosis.viaProxyNo") : notReported],
        [t("diagnosis.userAgent"), origin?.userAgent ?? notReported],
        [t("diagnosis.deviceModel"), origin?.reportedDeviceModel ?? notReported],
        [t("diagnosis.deviceOs"), origin?.reportedOs ?? notReported],
        [t("diagnosis.serverAddress"), origin?.serverIp ?? notReported],
        [t("diagnosis.serverPort"), origin?.serverPort != null ? String(origin.serverPort) : notReported],
        [t("diagnosis.clientKind"), origin ? t(recordClientKey(origin.client)) : notReported],
        [t("diagnosis.osFamily"), origin ? t(recordOsFamilyKey(origin.osFamily)) : notReported],
        [t("diagnosis.asnLabel"), origin ? diagnosisNetworkText(origin, t) : notReported],
        [t("diagnosis.httpServer"), serverHttpText],
        [t("diagnosis.httpBrowser"), browserHttpText],
        [t("diagnosis.secureLabel"), secureText],
        [t("diagnosis.tlsVersion"), connection?.tlsVersion ?? notReported],
        [t("diagnosis.tlsCipher"), connection?.tlsCipherSuite ?? notReported],
        [t("diagnosis.tlsGroup"), tlsGroupText],
        [t("diagnosis.echLabel"), echText],
        [t("diagnosis.latencyLabel"), latencyText],
        [t("diagnosis.serverTimeLabel"), serverTimeIso ?? notReported],
        [t("diagnosis.clockOffsetLabel"), clockOffsetText],
        [t("diagnosis.streamLabel"), streamText],
        [t("diagnosis.versionLabel"), versionText],
        user && mailboxCounts
          ? [
              t("diagnosis.mailboxCounts"),
              t("diagnosis.countsValue", {
                letters: String(mailboxCounts.letters),
                replies: String(mailboxCounts.replies),
                comments: String(mailboxCounts.comments)
              })
            ]
          : null
      ]),
    [
      browserHttpText,
      clockOffsetText,
      connection,
      echText,
      ipFamilyDisplay,
      latencyText,
      mailboxCounts,
      notReported,
      origin,
      secureText,
      serverHttpText,
      serverTimeIso,
      streamText,
      t,
      tlsGroupText,
      user,
      versionText
    ]
  );

  return (
    <section className="mx-auto max-w-2xl space-y-6 py-2">
      <header className="space-y-3">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
              {t("diagnosis.title")}
            </h1>
            <p className="mt-1 text-sm leading-relaxed text-muted-foreground">{t("diagnosis.subtitle")}</p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => setRunCount((count) => count + 1)}
              disabled={running}
              aria-busy={running}
              className={buttonVariants("secondary")}
            >
              <RotateCcw className={cn("h-4 w-4", running && "animate-spin")} aria-hidden="true" />
              <span>{t(running ? "diagnosis.rerunning" : "diagnosis.rerun")}</span>
            </button>
            {/* The copy button says "Copied" (or a failure) in its own status line. */}
            <CopyButton text={reportText} copyLabel={t("diagnosis.copyReport")} />
          </div>
        </div>
        <p role="note" className="rounded-xl border border-border/70 bg-muted/40 px-4 py-3 text-xs leading-relaxed text-muted-foreground">
          {t("diagnosis.onlyYouNote")}
        </p>
        <p role="status" aria-live="polite" className="sr-only">
          {liveStatus}
        </p>
      </header>

      {diagStatus === "not_available" ? (
        <div role="status" className="rounded-2xl border border-amber-500/30 bg-amber-500/10 p-4 text-sm text-foreground">
          {t("diagnosis.notAvailable")}
        </div>
      ) : null}

      {diagStatus === "error" ? (
        <div role="alert" className="rounded-2xl border border-rose-500/30 bg-rose-500/10 p-4 text-sm font-medium text-foreground">
          {isApiError(diagError, "RATE_LIMITED") ? t("error.RATE_LIMITED") : t("diagnosis.loadError")}
        </div>
      ) : null}

      <div className={CARD}>
        <CardHeading icon={<Server className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("diagnosis.serverSeesTitle")}
        </CardHeading>
        {diagStatus === "loading" ? (
          <p className="text-sm text-muted-foreground">{t("diagnosis.loading")}</p>
        ) : origin && seal ? (
          <>
            <dl>
              <DetailRow label={t("diagnosis.ipAddress")} value={origin.ip ?? notReported} />
              <DetailRow label={t("diagnosis.ipPort")} value={origin.port != null ? String(origin.port) : notReported} />
              <DetailRow label={t("diagnosis.ipFamily")} value={ipFamilyDisplay} />
              <DetailRow
                label={t("diagnosis.viaProxyLabel")}
                value={t(origin.viaProxy ? "diagnosis.viaProxyYes" : "diagnosis.viaProxyNo")}
              />
              <DetailRow label={t("diagnosis.userAgent")} value={origin.userAgent ?? notReported} />
              <DetailRow label={t("diagnosis.deviceModel")} value={origin.reportedDeviceModel ?? notReported} />
              <DetailRow label={t("diagnosis.deviceOs")} value={origin.reportedOs ?? notReported} />
              <DetailRow label={t("diagnosis.serverAddress")} value={origin.serverIp ?? notReported} />
              <DetailRow label={t("diagnosis.serverPort")} value={origin.serverPort != null ? String(origin.serverPort) : notReported} />
              <DetailRow label={t("diagnosis.clientKind")} value={t(recordClientKey(origin.client))} />
              <DetailRow label={t("diagnosis.osFamily")} value={t(recordOsFamilyKey(origin.osFamily))} />
              <DetailRow label={t("diagnosis.asnLabel")} value={diagnosisNetworkText(origin, t)} />
              <DetailRow
                label={t("diagnosis.sealStatusLabel")}
                value={
                  <span className="inline-flex flex-wrap justify-end gap-1.5">
                    <StatusBadge tone={seal.keysConfigured ? "good" : "warning"}>
                      {t(seal.keysConfigured ? "diagnosis.sealKeysOn" : "diagnosis.sealKeysOff")}
                    </StatusBadge>
                    <StatusBadge tone={seal.addressKnown ? "good" : "neutral"}>
                      {seal.addressKnown ? t("diagnosis.sealAddressKnown") : notReported}
                    </StatusBadge>
                  </span>
                }
              />
            </dl>
            <p className="mt-3 rounded-xl border border-border/60 bg-background/50 p-3 text-xs leading-relaxed text-muted-foreground">
              {t("diagnosis.clientHintsNote")}
            </p>
          </>
        ) : (
          <p className="text-sm text-muted-foreground">{notReported}</p>
        )}
      </div>

      <div className={CARD}>
        <CardHeading icon={<Lock className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("diagnosis.connectionTitle")}
        </CardHeading>
        <dl>
          <DetailRow label={t("diagnosis.httpServer")} value={serverHttpText} />
          <DetailRow label={t("diagnosis.httpBrowser")} value={browserHttpText} />
          <DetailRow label={t("diagnosis.secureLabel")} value={secureText} />
          <DetailRow label={t("diagnosis.tlsVersion")} value={connection?.tlsVersion ?? notReported} />
          <DetailRow label={t("diagnosis.tlsCipher")} value={connection?.tlsCipherSuite ?? notReported} />
          <DetailRow label={t("diagnosis.tlsGroup")} value={tlsGroupText} />
          <DetailRow label={t("diagnosis.echLabel")} value={echText} />
        </dl>
        {isPostQuantumGroup(tlsGroup) ? (
          <p className="mt-3 rounded-xl border border-border/60 bg-background/50 p-3 text-xs leading-relaxed text-muted-foreground">
            {t("diagnosis.tlsGroupPqNote")}
          </p>
        ) : null}
      </div>

      <div className={CARD}>
        <CardHeading icon={<Activity className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("diagnosis.browserChecksTitle")}
        </CardHeading>
        <dl>
          <DetailRow label={t("diagnosis.latencyLabel")} value={latencyText} />
          <DetailRow
            label={t("diagnosis.serverTimeLabel")}
            value={serverTimeIso ? <time dateTime={serverTimeIso}>{serverTimeIso}</time> : notReported}
          />
          <DetailRow label={t("diagnosis.clockOffsetLabel")} value={clockOffsetText} />
          <DetailRow
            label={t("diagnosis.streamLabel")}
            value={
              <StatusBadge tone={streamResult ? (streamResult.ok ? "good" : "warning") : "neutral"}>
                {streamText}
              </StatusBadge>
            }
          />
          {user ? (
            <DetailRow
              label={t("diagnosis.sharedStreamLabel")}
              value={
                <span className="inline-flex flex-wrap items-center justify-end gap-2">
                  <span className="text-xs text-muted-foreground">{t("diagnosis.sharedStreamState")}</span>
                  <StatusBadge
                    tone={
                      sharedStreamState === "open" ? "good" : sharedStreamState === "connecting" ? "neutral" : "warning"
                    }
                  >
                    {sharedStreamLabel}
                  </StatusBadge>
                </span>
              }
            />
          ) : null}
        </dl>
      </div>

      <div className={CARD}>
        <CardHeading icon={<Globe className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("diagnosis.ipv4Label")} / {t("diagnosis.ipv6Label")}
        </CardHeading>
        <dl>
          <DetailRow
            label={origin?.ipFamily === "IPV6" ? t("diagnosis.ipv6Label") : t("diagnosis.ipv4Label")}
            value={
              origin?.ipFamily === "IPV4" ? (
                <StatusBadge tone="good">{t("diagnosis.ipv4Active")}</StatusBadge>
              ) : origin?.ipFamily === "IPV6" ? (
                <StatusBadge tone="good">{t("diagnosis.ipv6Active")}</StatusBadge>
              ) : (
                notReported
              )
            }
          />
        </dl>
        <p className="mt-3 text-xs leading-relaxed text-muted-foreground">{t("diagnosis.ipv6SingleStackNote")}</p>
      </div>

      <div className={CARD}>
        <CardHeading icon={<UserRound className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("diagnosis.mailboxTitle")}
        </CardHeading>
        {user ? (
          <div className="space-y-4">
            <dl>
              <DetailRow
                label={t("diagnosis.mailboxProfile")}
                value={`${user.anonymousHandle} · ${t(ageLabelKey(user.ageRange))}`}
              />
              <DetailRow
                label={t("settings.preferences")}
                value={t("diagnosis.mailboxLocaleTheme", {
                  locale: userLocaleLabel ?? user.language,
                  theme: userThemeLabel ?? user.themePreference
                })}
              />
              {mailboxCounts ? (
                <DetailRow
                  label={t("diagnosis.mailboxCounts")}
                  value={t("diagnosis.countsValue", {
                    letters: String(mailboxCounts.letters),
                    replies: String(mailboxCounts.replies),
                    comments: String(mailboxCounts.comments)
                  })}
                />
              ) : null}
              {recordsState.data ? (
                <DetailRow
                  label={t("diagnosis.mailboxConsent")}
                  value={
                    <StatusBadge tone={recordsState.data.sensitiveConsentAt ? "good" : "neutral"}>
                      {t(recordsState.data.sensitiveConsentAt ? "diagnosis.mailboxConsentYes" : "diagnosis.mailboxConsentNo")}
                    </StatusBadge>
                  }
                />
              ) : null}
            </dl>

            {diagData?.mailbox ? (
              <div>
                <h3 className="mb-2 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                  {t("diagnosis.sessionsLabel")}
                </h3>
                {mailboxSessions.length === 0 ? (
                  <p className="text-sm text-muted-foreground">{t("diagnosis.sessionsEmpty")}</p>
                ) : (
                  <ul className="space-y-2">
                    {mailboxSessions.map((item, index) => (
                      <li
                        key={`${item.client}-${item.createdAt}-${index}`}
                        className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-border/60 bg-background/50 px-3.5 py-2.5 text-xs"
                      >
                        <span className="font-medium text-foreground">
                          {t("diagnosis.sessionItem", {
                            client: t(recordClientKey(item.client)),
                            expires: formatDate(item.expiresAt, locale)
                          })}
                        </span>
                        {item.current ? <StatusBadge tone="good">{t("diagnosis.sessionCurrent")}</StatusBadge> : null}
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            ) : null}

            {recordsState.status === "error" ? (
              <p role="alert" className="text-xs font-medium text-danger">
                {isApiError(recordsState.error, "RATE_LIMITED") ? t("error.RATE_LIMITED") : t("records.loadError")}
              </p>
            ) : null}

            {recentOrigins.length > 0 ? (
              <div>
                <h3 className="mb-2 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                  {t("records.originsTitle")}
                </h3>
                <ul className="space-y-2">
                  {recentOrigins.map((record) => (
                    <li
                      key={record.id}
                      className="rounded-xl border border-border/60 bg-background/50 px-3.5 py-2.5 text-xs leading-relaxed text-foreground"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-1.5">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <StatusBadge tone="neutral">{t(recordTargetTypeKey(record.targetType))}</StatusBadge>
                          <StatusBadge tone={record.tier === "TROUBLING" ? "warning" : "neutral"}>
                            {t(recordTierKey(record.tier))}
                          </StatusBadge>
                        </div>
                        <span className="text-muted-foreground">
                          {t("records.collectedAt", { date: formatDateWithYear(record.collectedAt, locale) })}
                        </span>
                      </div>
                      <p className="mt-1.5 text-muted-foreground">
                        {t("records.clientLabel", { client: t(recordClientKey(record.client)) })} ·{" "}
                        {t("records.osFamilyLabel", { os: t(recordOsFamilyKey(record.osFamily)) })}
                      </p>
                    </li>
                  ))}
                </ul>
              </div>
            ) : recordsState.status === "ready" ? (
              <p className="text-xs text-muted-foreground">{t("records.originsEmpty")}</p>
            ) : null}

            <div>
              <Link href="/settings/records" className={buttonVariants("secondary")}>
                <span>{t("diagnosis.mailboxDetailsLink")}</span>
                <ArrowRight className="h-4 w-4" aria-hidden="true" />
              </Link>
            </div>
          </div>
        ) : (
          <p className="text-sm leading-relaxed text-muted-foreground">{t("diagnosis.mailboxNone")}</p>
        )}
      </div>

      <div className={CARD}>
        <CardHeading icon={<Wifi className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("diagnosis.versionLabel")}
        </CardHeading>
        <p className="text-sm font-medium text-foreground">{versionText}</p>
        <div className="mt-4 flex flex-wrap items-center gap-3">
          <Link href="/privacy" className={buttonVariants("secondary")}>
            <ShieldCheck className="h-4 w-4" aria-hidden="true" />
            <span>{t("diagnosis.privacyLink")}</span>
          </Link>
          <Link
            href="/"
            className="inline-flex min-h-[44px] items-center gap-1.5 text-sm font-semibold text-muted-foreground transition-colors hover:text-foreground"
          >
            <Radio className="h-4 w-4" aria-hidden="true" />
            <span>{t("common.returnHome")}</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
