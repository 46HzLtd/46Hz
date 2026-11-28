"use client";

import { useEffect } from "react";
import { ErrorPanel } from "@/components/ui/error-panel";

/** Route error boundary. Never prints `error.message` (it may be server/English prose). */
export default function ErrorPage({
  error,
  reset
}: {
  error: Error & { digest?: string };
  reset: () => void;
}) {
  useEffect(() => {
    console.error("[app error]", error);
  }, [error]);

  return <ErrorPanel onRetry={() => reset()} showHome />;
}
