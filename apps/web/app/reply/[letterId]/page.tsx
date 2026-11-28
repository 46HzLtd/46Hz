import { ReplyComposeView } from "@/components/views/ReplyComposeView";

// Prerendered once as `/reply/_`; real ids are mapped onto it by Next rewrites (standalone/dev) or
// hz-server fallbacks (static export). The view reads the id from the address bar (useRouteParam).
export const dynamicParams = false;

export function generateStaticParams() {
  return [{ letterId: "_" }];
}

export default function Page() {
  return <ReplyComposeView />;
}
