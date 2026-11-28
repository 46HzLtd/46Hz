import { Suspense } from "react";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { AdminSettingsView } from "@/components/views/AdminSettingsView";

// The view reads search params, so it renders inside Suspense (required for static rendering).
export default function Page() {
  return (
    <Suspense fallback={<PageSkeleton />}>
      <AdminSettingsView />
    </Suspense>
  );
}
