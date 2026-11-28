using System.Text.Json;

namespace Hz46.Tests.Manager;

/// <summary>A throwaway folder with an environment file in it (the pages check that the file exists).</summary>
internal sealed class TempInstallation : IDisposable
{
    public TempInstallation(bool createEnvFile = true)
    {
        Home = Directory.CreateTempSubdirectory("hz46-mgr-pages-").FullName;
        EnvFile = Path.Combine(Home, "hz-server.env");
        if (createEnvFile)
        {
            File.WriteAllText(EnvFile, "HZ_ENV=production\n");
        }
    }

    public string Home { get; }

    public string EnvFile { get; }

    public string KeysFolder => Path.Combine(Home, "keys");

    public void Dispose()
    {
        try
        {
            Directory.Delete(Home, recursive: true);
        }
        catch (IOException)
        {
        }
    }
}

/// <summary>
/// The documents hz-server prints for the pages (config describe, show, check, set, seal status, history, diff,
/// restore), shaped like the Rust structs serialize them (camelCase).
/// </summary>
internal static class PageDocs
{
    private static readonly JsonSerializerOptions Options = new() { WriteIndented = true };

    public const string HistoryId = "0123456789abcdef0123456789abcdef01234567";

    public static string Json(object value) => JsonSerializer.Serialize(value, Options);

    public sealed record VarSpec(string Name, string Group, string Kind, bool Secret = false, bool Required = false, string? Default = null,
        string[]? Choices = null, bool ToolsOnly = false, bool Retired = false);

    /// <summary>A small but representative <c>config describe</c>: every kind, a retired and a tools-only variable.</summary>
    public static readonly VarSpec[] Variables =
    [
        new("HZ_ENV", "server", "choice", Default: "development", Choices: ["development", "production"]),
        new("HZ_BIND", "server", "text", Default: "127.0.0.1:4646"),
        new("HZ_SERVER_ID", "server", "text"),
        new("HZ_COOKIE_SECURE", "server", "bool", Default: "false"),
        new("HZ_WEBAUTHN_RP_ID", "server", "text", Required: true, Default: "localhost (development)"),
        new("HZ_WEBAUTHN_ORIGINS", "server", "list", Required: true, Default: "any localhost origin (development)"),
        new("HZ_SESSION_SECRET", "secrets", "secret", Secret: true, Required: true),
        new("HZ_MIGRATION_CODE_PEPPER", "secrets", "secret", Secret: true, Required: true),
        new("HZ_SETTINGS_ENCRYPTION_KEY", "secrets", "secret", Secret: true),
        new("DATABASE_URL", "storage", "secret", Secret: true),
        new("HZ_CONFIG_HISTORY_DIR", "paths", "path", Default: "data/config-history", ToolsOnly: true),
        new("HZ_SEAL_SIGNING_KEY", "seal", "path", Required: true),
        new("HZ_SEAL_PUBLIC_KEYS", "seal", "list", Required: true),
        new("ADMIN_PASSCODE", "retired", "secret", Secret: true, Retired: true),
    ];

    public static string Describe() => Json(new
    {
        program = "hz-server",
        version = "1.0.0",
        variables = Variables.Select(v => new
        {
            name = v.Name,
            group = v.Group,
            kind = v.Kind,
            secret = v.Secret,
            requiredInProduction = v.Required,
            @default = v.Default,
            choices = v.Choices ?? Array.Empty<string>(),
            toolsOnly = v.ToolsOnly,
            retired = v.Retired,
            description = "About " + v.Name + ".",
        }).ToArray(),
    });

    /// <summary><c>config show</c>: every described variable (a secret only as set), then the file's unknown names.</summary>
    public static string Show(string envFile, IReadOnlyDictionary<string, string?> values, params string[] unknown)
    {
        var variables = new List<object>();
        foreach (var v in Variables)
        {
            var has = values.TryGetValue(v.Name, out var value) && !string.IsNullOrWhiteSpace(value);
            variables.Add(new { name = v.Name, set = has, value = v.Secret || !has ? null : value, secret = v.Secret, known = true });
        }
        foreach (var name in unknown)
        {
            variables.Add(new { name, set = true, value = (string?)null, secret = true, known = false });
        }
        return Json(new { envFile, variables });
    }

    public static object CheckObject(string envFile, bool valid = true, string? errorVariable = null, string? warningVariable = null,
        string[]? proposed = null)
    {
        var errors = valid
            ? Array.Empty<object>()
            : [new { variable = errorVariable, code = "INVALID", message = (errorVariable ?? "the file") + " is not usable" }];
        var warnings = warningVariable is null
            ? Array.Empty<object>()
            : [new { variable = (string?)warningVariable, code = "SOME_WARNING", message = warningVariable + " deserves a look" }];
        return new
        {
            envFile,
            environment = "production",
            valid,
            errors,
            warnings,
            proposed = proposed ?? Array.Empty<string>(),
        };
    }

    public static string Check(string envFile, bool valid = true, string? errorVariable = null, string? warningVariable = null) =>
        Json(CheckObject(envFile, valid, errorVariable, warningVariable));

    /// <summary>What <c>config set</c> / <c>config generate-secret</c> print.</summary>
    public static string Write(string envFile, string[] changed, bool restartRequired = true, string[]? warnings = null, bool valid = true,
        string? historyId = HistoryId, string? historyWarning = null, string? errorVariable = null) => Json(new
        {
            envFile,
            changed,
            written = true,
            restartRequired,
            warnings = warnings ?? Array.Empty<string>(),
            check = CheckObject(envFile, valid, errorVariable),
            history = new
            {
                dir = "C:\\46Hz\\data\\config-history",
                recorded = historyId is not null,
                id = historyId,
                changedFiles = new[] { "hz-server.env" },
                warning = historyWarning,
            },
        });

    public static string Fingerprint(char c) => new(c, 40);

    /// <summary><c>seal status</c> for an installation in <paramref name="home"/>.</summary>
    public static string SealStatus(string home, bool configured = true, bool ok = true, bool signingExists = true, bool readable = false,
        bool publicExists = true, bool expiresSoon = false, string? error = null, string[]? warnings = null, bool withSigningKey = true)
    {
        object? signing = configured && withSigningKey
            ? new
            {
                path = Path.Combine(home, "keys", "seal-signing.asc"),
                exists = signingExists,
                readableByOthers = readable,
                fingerprint = signingExists ? Fingerprint('A') : null,
            }
            : null;
        var publicKeys = configured
            ? new object[]
            {
                new
                {
                    path = Path.Combine(home, "keys", "rep.asc"),
                    exists = publicExists,
                    fingerprint = publicExists ? Fingerprint('B') : null,
                    expiresAt = publicExists ? "2027-11-01T00:00:00Z" : null,
                    expiresSoon,
                },
            }
            : Array.Empty<object>();
        return Json(new
        {
            envFile = Path.Combine(home, "hz-server.env"),
            environment = "production",
            configured,
            ok,
            signingKey = signing,
            publicKeys,
            error,
            warnings = warnings ?? Array.Empty<string>(),
        });
    }

    public static string History(string dir, params (string Id, string Summary, string[] Variables)[] entries) => Json(new
    {
        historyDir = dir,
        exists = entries.Length > 0,
        entries = entries.Select((e, i) => new
        {
            id = e.Id,
            shortId = e.Id[..7],
            parent = i + 1 < entries.Length ? entries[i + 1].Id : null,
            recordedAt = "2026-11-16T02:00:00Z",
            user = "SERVER\\Administrator",
            source = "config set",
            summary = e.Summary,
            changedFiles = new[] { "hz-server.env" },
            changedVariables = e.Variables,
        }).ToArray(),
    });

    public static string Diff(string id) => Json(new
    {
        historyDir = "d",
        entry = new
        {
            id,
            shortId = id[..7],
            parent = (string?)null,
            recordedAt = "2026-11-16T02:00:00Z",
            user = "SERVER\\Administrator",
            source = "config set",
            summary = "config set: HZ_BIND",
            changedFiles = new[] { "hz-server.env" },
            changedVariables = new[] { "HZ_BIND" },
        },
        files = new[]
        {
            new
            {
                file = "hz-server.env",
                change = "modified",
                hunks = new[]
                {
                    new
                    {
                        oldStart = 1,
                        oldLines = 2,
                        newStart = 1,
                        newLines = 2,
                        lines = new[]
                        {
                            new { kind = "context", text = "HZ_ENV=production" },
                            new { kind = "removed", text = "HZ_BIND=0.0.0.0:4646" },
                            new { kind = "added", text = "HZ_BIND=127.0.0.1:4646" },
                            new { kind = "context", text = "HZ_SESSION_SECRET=set 1a2b3c4d" },
                        },
                    },
                },
            },
        },
    });

    public static string Restore(string envFile, string record) => Json(new
    {
        record,
        restoredVariables = new[] { "HZ_BIND" },
        removedVariables = new[] { "HZ_SERVER_ID" },
        secretsNotRestored = new[] { "HZ_SESSION_SECRET" },
        settingsFileRestored = false,
        envFile,
        changed = new[] { "HZ_BIND", "HZ_SERVER_ID" },
        written = true,
        restartRequired = true,
        warnings = Array.Empty<string>(),
        check = CheckObject(envFile),
        history = new
        {
            dir = "d",
            recorded = true,
            id = "fedcba9876543210fedcba9876543210fedcba98",
            changedFiles = new[] { "hz-server.env" },
            warning = (string?)null,
        },
    });

    public static string Words(string loginId, string role, string words, string status = "ACTIVE") => Json(new
    {
        account = Account(loginId, role, status),
        words,
    });

    public static string Change(string loginId, string role, string status, bool changed) => Json(new
    {
        account = Account(loginId, role, status),
        changed,
    });

    private static object Account(string loginId, string role, string status) => new
    {
        loginId,
        displayName = loginId,
        role,
        status,
        representative = false,
        devSeeded = false,
        // Words just issued: no passkey yet, the words enroll the first one until they expire.
        passkeys = 0,
        enrollmentPending = true,
        enrollmentExpiresAt = "2026-11-23T01:00:00.000Z",
        createdAt = "2026-11-16T01:00:00.000Z",
        lastLoginAt = (string?)null,
    };
}
