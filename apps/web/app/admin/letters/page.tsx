import { Suspense } from "react";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { AdminLettersView } from "@/components/views/AdminLettersView";

// The view reads search params, so it renders inside Suspense (required for static rendering).
export default function Page() {
  return (
    <Suspense fallback={<PageSkeleton />}>
      <AdminLettersView />
    </Suspense>
  );
}
