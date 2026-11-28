import { Suspense } from "react";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { SupportResourcesView } from "@/components/views/SupportResourcesView";

// The view reads search params, so it renders inside Suspense (required for static rendering).
export default function Page() {
  return (
    <Suspense fallback={<PageSkeleton />}>
      <SupportResourcesView />
    </Suspense>
  );
}
