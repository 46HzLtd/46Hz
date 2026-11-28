// What each staff role may open in the web console. UX only: hz-server answers every call with 401/403 itself.
// ADMIN does everything; MODERATOR moderates content; COUNSELOR answers the letters of people aged 14 to 17 (the
// counselor console) and moderates nothing.
import { StaffRoleValues, type StaffCapabilities, type StaffRole } from "@/lib/api/types.gen";
import type { TranslationKey } from "@/lib/i18n/keys.gen";

export const STAFF_ROLE_KEYS: Readonly<Record<StaffRole, TranslationKey>> = {
  ADMIN: "admin.roleAdmin",
  MODERATOR: "admin.roleModerator",
  COUNSELOR: "admin.roleCounselor"
};

/** A known staff role, or null (a value a newer server adds, or nothing). Never coerces one role into another. */
export function parseStaffRole(value: string | null | undefined): StaffRole | null {
  return value && (StaffRoleValues as readonly string[]).includes(value) ? (value as StaffRole) : null;
}

/** Locale key of a staff role; a role a newer server adds reads as unknown. */
export function staffRoleKey(role: string | null | undefined): TranslationKey {
  const known = parseStaffRole(role);
  return known ? STAFF_ROLE_KEYS[known] : "status.unrecognized";
}

/**
 * Whether the role moderates content (the dashboard, letters, replies, reports, the moderation log, compliance):
 * ADMIN or MODERATOR. The capability answer wins when it is known (`canModerateContent`); otherwise the role decides.
 */
export function staffCanModerate(role: StaffRole | null | undefined, capabilities?: StaffCapabilities | null): boolean {
  if (!role) return false;
  if (typeof capabilities?.canModerateContent === "boolean") return capabilities.canModerateContent;
  return role === "ADMIN" || role === "MODERATOR";
}

/**
 * Whether the role opens the counselor console (`/admin/counsel`): COUNSELOR or ADMIN. A known capability answer wins
 * (`canCounsel`, absent from older servers, which have no counselors); without one the role decides.
 */
export function staffCanCounsel(role: StaffRole | null | undefined, capabilities?: StaffCapabilities | null): boolean {
  if (!role) return false;
  if (capabilities) return capabilities.canCounsel === true;
  return role === "COUNSELOR" || role === "ADMIN";
}
