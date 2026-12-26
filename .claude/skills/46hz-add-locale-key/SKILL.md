---
name: 46hz-add-locale-key
description: >-
  Add or change user-facing text in 46Hz: the three shared/locales files, key order and placeholders, tone, and the
  regenerated web, MAUI and WinUI outputs. Use for any text a user or staff member sees, including error messages.
---

# Add or change user-facing text

`shared/locales/ko_KR.json`, `en_US.json` and `zh_CN.json` are the only home of user-facing text for the web, MAUI,
WinUI and the server's localized answers. No Korean, English or Chinese copy is hard-coded anywhere else.

## Rules
- Flat dotted keys (`admin.staffTitle`, `error.LOGIN_ID_TAKEN`), **sorted ordinally**, the **same key set** in all
  three files, the **same `{placeholder}` set** in each translation of a key.
- Configurable numbers (limits, minutes, lengths) are `{placeholders}` filled from config, never written into the
  text (several i18n tests check this).
- Korean in gentle, dignified 해요체 ("~해요", "~해 주세요"); the privacy policy (`privacy.*`) in formal 합니다체. English plain and warm. Simplified Chinese for mainland
  China. Crisis copy names only Korean and mainland Chinese hotlines, the Chinese ones in `zh_CN` alone (AGENTS.md
  section 4).
- Never write the service's name into a string: use `{brand}` (the web fills it with `brandReplacements(config)`,
  the live `brandName`). In Korean, do not follow `{brand}` with a particle that depends on the name's last sound
  (은/는, 이/가, 을/를, 과/와, 로/으로): write `{brand}에서`, `{brand}의`, or put a noun in between.
- API errors use `error.<WIRE_NAME>` matching `hz_core::ErrorCode`.

## Steps
1. Add the key to all three files in sorted position. The files are `JSON.stringify(sorted, null, 2)` with a final
   newline; keep their existing line ending. The Edit tool works; for many keys a small Node script that parses,
   inserts, sorts and rewrites is safer than hand edits.
2. Regenerate: `npm run codegen` (after an API change, `npm run contracts` instead). This rewrites
   `apps/web/locales/*.ts`, `apps/web/lib/i18n/keys.gen.ts`, `apps/native/core/Localization/LocaleKeys.g.cs`
   `apps/native/winui/Localization/Strings.g.cs` and, for `unseal.*` keys, the key-PC app's
   `apps/native/unseal/Core/Localization/UnsealText.g.cs`. Never edit those by hand.
3. Use the key:
   - Web Client Components: `const { t } = useI18n(); t("admin.staffTitle", { count: "3" })`; Server Components:
     `createTranslator(locale)`.
   - MAUI: `{local:Translate admin.staffTitle}` in XAML or `I18nService` with `LocaleKeys.AdminStaffTitle`.
   - WinUI: `{x:Bind Strings.AdminStaffTitle, Mode=OneWay}`.
   - Key-PC app (`apps/native/unseal`, `unseal.*` keys only): `{x:Bind Text.HomeTitle, Mode=OneWay}` in XAML, or
     `UnsealText.Format(UnsealKeys.HomeTitle, ...)` in its view models.
4. Removing a key: grep `apps/web`, `apps/native` and `crates` first. WinUI's compiled `x:Bind` fails
   the build when a key it binds disappears; MAUI's XAML key check fails only in `npm run test:native`.
5. Gates: `npm run codegen:check`, `npm run test:contracts`, `npm run lint`, `npm run test:web`, `npm run test:native`,
   and the WinUI build when a WinUI binding changed.
