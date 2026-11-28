import { Suspense } from "react";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { AdminRequestsView } from "@/components/views/AdminRequestsView";

// The view uses the client router (staff guard), so it renders inside Suspense (required for static rendering).
export default function Page() {
  return (
    <Suspense fallback={<PageSkeleton />}>
      <AdminRequestsView />
    </Suspense>
  );
}
