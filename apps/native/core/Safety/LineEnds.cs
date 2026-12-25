namespace Hz46.Core.Safety;

/// <summary>
/// Line ends as <c>\n</c>, as the server keeps them (<c>hz_core::text::unix_lines</c>). A Windows text box ends its lines
/// with <c>\r</c> alone: browsers and Android do not break a line there, and the safety patterns read <c>\n</c> as the
/// end of a line. An app may talk to an older server that stores what it is sent, so it sends them right itself.
/// </summary>
public static class LineEnds
{
    public static string Unix(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return text.Contains('\r', StringComparison.Ordinal)
            ? text.Replace("\r\n", "\n", StringComparison.Ordinal).Replace('\r', '\n')
            : text;
    }
}
