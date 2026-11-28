import { Suspense } from "react";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { AdminCounselView } from "@/components/views/AdminCounselView";

// The view reads search params (`?letter=`, `?state=`), so it renders inside Suspense (required for static rendering).
export default function Page() {
  return (
    <Suspense fallback={<PageSkeleton />}>
      <AdminCounselView />
    </Suspense>
  );
}