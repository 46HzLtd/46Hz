"use client";

import { useSyncExternalStore } from "react";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { currentTheme, subscribeTheme } from "@/lib/preferences-client";
import type { ThemePreference } from "@/lib/theme";

const serverTheme = (): ThemePreference => BUILD_DEFAULTS.theme.defaultTheme;
const clientTheme = (): ThemePreference => currentTheme() ?? BUILD_DEFAULTS.theme.defaultTheme;

/** The theme applied to `<html>` (build default during hydration, then the boot script's choice). */
export function useThemePreference(): ThemePreference {
  return useSyncExternalStore(subscribeTheme, clientTheme, serverTheme);
}
