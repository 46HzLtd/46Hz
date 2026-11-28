import { NotFoundView } from "@/components/ui/not-found-view";

// Static export emits this as 404.html (hz-server serves it with status 404).
export default function NotFound() {
  return <NotFoundView />;
}
