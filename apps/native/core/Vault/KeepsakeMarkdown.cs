using System.Globalization;
using System.Text;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;

namespace Hz46.Core.Vault;

/// <summary>Renders the vault as a Markdown keepsake. All copy comes from <c>vault.export.*</c> locale keys.</summary>
internal static class KeepsakeMarkdown
{
    public static string Render(IReadOnlyList<VaultLetterEntry> entries, string locale, LocaleCatalog catalog, TimeProvider time)
    {
        var culture = I18nService.CultureFor(locale);
        string T(string key, params (string Name, string Value)[] replacements) =>
            catalog.Translate(locale, key, replacements.Select(r => new KeyValuePair<string, string>(r.Name, r.Value)));
        string Date(DateTimeOffset value) =>
            TimeZoneInfo.ConvertTime(value, time.LocalTimeZone).ToString("f", culture);

        var output = new StringBuilder();
        output.Append("# ").AppendLine(Inline(T(LocaleKeys.VaultExportTitle))).AppendLine();
        output.AppendLine(Inline(T(LocaleKeys.VaultExportExportedAt, ("date", Date(time.GetUtcNow()))))).AppendLine();
        output.Append("> ").AppendLine(Inline(T(LocaleKeys.VaultExportPrivacyNote))).AppendLine();

        if (entries.Count == 0)
        {
            output.AppendLine(Inline(T(LocaleKeys.VaultExportEmpty)));
            return output.ToString();
        }

        foreach (var server in entries.GroupBy(e => e.Letter.Server, StringComparer.Ordinal))
        {
            output.Append("## ").AppendLine(Inline(T(LocaleKeys.VaultExportServerHeading, ("server", server.Key)))).AppendLine();
            foreach (var entry in server)
            {
                var letter = entry.Letter;
                output.Append("### ").AppendLine(Inline(T(LocaleKeys.VaultExportLetterHeading, ("date", Date(letter.CreatedAt)))))
                    .AppendLine();
                var status = letter.Status == LetterStatus.Unrecognized
                    ? LocaleKeys.StatusUnrecognized
                    : "letter.status." + WireEnum.ToWire(letter.Status);
                output.Append("- ").AppendLine(Inline(T(LocaleKeys.VaultExportStatus, ("status", T(status)))));
                var tags = letter.EmotionTags.Concat(letter.SituationTags).ToList();
                if (tags.Count > 0)
                {
                    var separator = culture.TextInfo.ListSeparator + " ";
                    output.Append("- ").AppendLine(Inline(T(LocaleKeys.VaultExportTags, ("tags", string.Join(separator, tags)))));
                }
                output.AppendLine();
                AppendBody(output, letter.ProcessedText);

                foreach (var reply in entry.Replies)
                {
                    output.Append("#### ")
                        .AppendLine(Inline(T(LocaleKeys.VaultExportReplyHeading, ("date", Date(reply.DeliveredAt ?? reply.CreatedAt)))))
                        .AppendLine();
                    AppendBody(output, reply.Text);
                }

                if (entry.Comments.Count > 0)
                {
                    output.Append("#### ").AppendLine(Inline(T(LocaleKeys.VaultExportCommentHeading))).AppendLine();
                    foreach (var comment in entry.Comments)
                    {
                        foreach (var line in Lines(comment.SelectedText))
                        {
                            output.Append("> ").AppendLine(line);
                        }
                        output.AppendLine();
                        AppendBody(output, comment.Content);
                    }
                }
            }
        }
        return output.ToString();
    }

    /// <summary><c>&lt;vault.export.fileName&gt;-yyyyMMdd.md</c> with characters invalid in file names removed.</summary>
    public static string FileName(string locale, LocaleCatalog catalog, TimeProvider time)
    {
        var baseName = catalog.Translate(LocaleCatalog.IsSupported(locale) ? locale : LocaleCatalog.DefaultLocale,
            LocaleKeys.VaultExportFileName);
        var invalid = Path.GetInvalidFileNameChars().Concat(['/', '\\', ':', '*', '?', '"', '<', '>', '|']).ToHashSet();
        var safe = new string([.. baseName.Where(c => !invalid.Contains(c) && !char.IsControl(c))]).Trim();
        var date = TimeZoneInfo.ConvertTime(time.GetUtcNow(), time.LocalTimeZone).ToString("yyyyMMdd", CultureInfo.InvariantCulture);
        return safe.Length == 0 ? $"{date}.md" : $"{safe}-{date}.md";
    }

    /// <summary>Body text as written; a line that would start Markdown structure is escaped.</summary>
    private static void AppendBody(StringBuilder output, string text)
    {
        foreach (var line in Lines(text))
        {
            var trimmed = line.TrimStart();
            if (trimmed.Length > 0 && trimmed[0] is '#' or '>' or '-' or '*' or '+' or '=' or '|' or '`' or '~')
            {
                output.Append(line, 0, line.Length - trimmed.Length).Append('\\').AppendLine(trimmed);
            }
            else
            {
                output.AppendLine(line);
            }
        }
        output.AppendLine();
    }

    private static string Inline(string text) => text.ReplaceLineEndings(" ");

    private static IEnumerable<string> Lines(string text) => text.ReplaceLineEndings("\n").Split('\n');
}
