import Link from "next/link";
import { buttonVariants } from "@/components/ui/button";
import { TactileIcon, type TactileIconName } from "@/components/ui/icon";

/** Dashed empty-list card. `icon` is a registry name (serializable across the RSC boundary). */
export function EmptyState({
  title,
  body,
  href,
  action,
  icon = "mailbox",
  headingLevel = 2
}: {
  title: string;
  body: string;
  href?: string;
  action?: string;
  icon?: TactileIconName;
  headingLevel?: 2 | 3;
}) {
  const Heading = headingLevel === 2 ? "h2" : "h3";
  return (
    <div className="rounded-2xl border border-dashed border-border/80 bg-surface/60 p-8 text-center shadow-xs backdrop-blur-xs">
      <div className="mx-auto mb-3.5 grid h-12 w-12 place-items-center rounded-2xl bg-muted/70 text-muted-foreground">
        <TactileIcon name={icon} className="h-5 w-5" />
      </div>
      <Heading className="text-base font-semibold text-foreground tracking-tight">{title}</Heading>
      <p className="mx-auto mt-1.5 max-w-md text-sm leading-6 text-muted-foreground">{body}</p>
      {href && action ? (
        <div className="mt-5">
          <Link href={href} className={buttonVariants("secondary")}>
            {action}
          </Link>
        </div>
      ) : null}
    </div>
  );
}
