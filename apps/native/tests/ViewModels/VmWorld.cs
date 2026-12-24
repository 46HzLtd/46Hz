using System.Net;
using System.Text.Json;
using System.Text.Json.Serialization.Metadata;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Safety;
using Hz46.Core.Session;
using Hz46.Core.Vault;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;
using Hz46.Tests.Support;
using ManualTimeProvider = Hz46.Tests.Support.ManualTimeProvider;

namespace Hz46.Tests.ViewModels;

/// <summary>
/// Everything a view model needs, faked: a routing fake API (<c>"METHOD /path"</c> → response), an active server
/// with an optional session token, an encrypted vault in a temp directory, a manual clock and recording
/// platform services.
/// </summary>
internal sealed class VmWorld : IDisposable
{
    public static readonly ServerOrigin Origin = ServerOrigin.Parse("https://seoul.46hz.kr");
    public const string Token = "tok-device-1";

    private readonly Dictionary<string, Func<HttpRequestMessage, HttpResponseMessage>> _routes = new(StringComparer.Ordinal);
    private readonly string _directory = Path.Combine(Path.GetTempPath(), "hz46-vm-tests", Guid.NewGuid().ToString("N"));
    private KeepsakeVaultService? _vault;

    public VmWorld(bool connected = true, bool signedIn = true, string locale = "ko_KR")
    {
        Handler = new FakeHttpHandler(request =>
        {
            if (Unreachable)
            {
                throw new HttpRequestException("connection refused");
            }
            var key = request.Method.Method + " " + request.RequestUri!.AbsolutePath;
            return _routes.TryGetValue(key, out var respond)
                ? respond(request)
                : Responses.Error(HttpStatusCode.NotFound, "NOT_FOUND");
        });
        Sessions = new SessionStore(Secure);
        Api = new HzApiClient(new HttpClient(Handler), Active, Sessions, Clock);
        I18n = new I18nService(Preferences);
        I18n.SetLocale(locale);
        Config = new ServerConfigService(Api, Active, Preferences);
        Privacy = new PrivacyPolicyLink(Active, Browser);
        StaffConsole = new StaffConsoleLink(Active, Browser);
        if (connected)
        {
            Active.Connect(Server);
        }
        if (signedIn)
        {
            Secure.SetAsync(SessionStore.TokenKey(Origin), Token).GetAwaiter().GetResult();
        }
    }

    public static SavedServer Server { get; } = new()
    {
        Id = "kr-seoul-1",
        Origin = Origin,
        Name = "서울 1",
        Names = new Dictionary<string, string> { ["ko_KR"] = "서울 1", ["en_US"] = "Seoul 1" },
        Region = CrisisRegion.Kr,
    };

    public FakeHttpHandler Handler { get; }

    /// <summary>Every request fails like a dead network.</summary>
    public bool Unreachable { get; set; }

    public InMemorySecureStore Secure { get; } = new();

    public InMemoryPreferences Preferences { get; } = new();

    public ActiveServerContext Active { get; } = new();

    public SessionStore Sessions { get; }

    public HzApiClient Api { get; }

    public I18nService I18n { get; }

    public ServerConfigService Config { get; }

    public ManualTimeProvider Clock { get; } = new();

    public IMessenger Messenger { get; } = new WeakReferenceMessenger();

    public ImmediateMainThread MainThread { get; } = new();

    public RecordingNavigator Navigator { get; } = new();

    public ScriptedDialogs Dialogs { get; } = new();

    public FakeClipboard Clipboard { get; } = new();

    public FakeHaptics Haptics { get; } = new();

    public FakeDialer Dialer { get; } = new();

    /// <summary>The system browser: records every page handed to it.</summary>
    public FakeBrowser Browser { get; } = new();

    /// <summary>The active server's privacy policy page, opened through <see cref="Browser"/>.</summary>
    public PrivacyPolicyLink Privacy { get; }

    /// <summary>The active server's staff console, opened through <see cref="Browser"/>.</summary>
    public StaffConsoleLink StaffConsole { get; }

    public FakeAccessibility Accessibility { get; } = new();

    public FakeTheme Theme { get; } = new();

    public FakeFileSaver FileSaver { get; } = new();

    public RecordingRouter Router { get; } = new();

    public OfflineSafetyPreview Safety { get; } = new();

    public KeepsakeVaultService Vault => _vault ??= new KeepsakeVaultService(Path.Combine(_directory, "vault.db"), Secure, timeProvider: Clock);

    public void On(string method, string path, Func<HttpRequestMessage, HttpResponseMessage> respond) =>
        _routes[method + " " + path] = respond;

    public void OnJson<T>(string method, string path, T body, JsonTypeInfo<T> info, HttpStatusCode status = HttpStatusCode.OK) =>
        On(method, path, _ => Responses.Json(status, JsonSerializer.Serialize(body, info)));

    public void OnError(string method, string path, HttpStatusCode status, string code) =>
        On(method, path, _ => Responses.Error(status, code));

    public void OnNoContent(string method, string path) => On(method, path, _ => Responses.NoContent());

    public IReadOnlyList<RecordedRequest> Requests(string method, string path) =>
        [.. Handler.Requests.Where(r => r.Method.Method == method && r.Uri.AbsolutePath == path)];

    public void Publish(HzEvent hzEvent) => Messenger.Send(new HzEventMessage(hzEvent));

    public void Dispose()
    {
        _vault?.Dispose();
        try
        {
            if (Directory.Exists(_directory))
            {
                Directory.Delete(_directory, recursive: true);
            }
        }
        catch (IOException)
        {
        }
    }
}

internal sealed class RecordingNavigator : INavigator
{
    public List<(string Route, IReadOnlyDictionary<string, object>? Parameters, bool Root)> Calls { get; } = [];

    public int BackCount { get; private set; }

    public (string Route, IReadOnlyDictionary<string, object>? Parameters, bool Root) Last => Calls[^1];

    public Task GoToAsync(string route, IReadOnlyDictionary<string, object>? parameters = null)
    {
        Calls.Add((route, parameters, false));
        return Task.CompletedTask;
    }

    public Task GoToRootAsync(string route, IReadOnlyDictionary<string, object>? parameters = null)
    {
        Calls.Add((route, parameters, true));
        return Task.CompletedTask;
    }

    public Task GoBackAsync()
    {
        BackCount++;
        return Task.CompletedTask;
    }
}

internal sealed class ScriptedDialogs : IDialogs
{
    public bool ConfirmAnswer { get; set; } = true;

    public List<string> Shown { get; } = [];

    public (string Title, string Message, string Accept, string Cancel)? LastConfirm { get; private set; }

    public (string Title, string Message)? LastAlert { get; private set; }

    public Task AlertAsync(string title, string message, string accept)
    {
        Shown.Add(title);
        LastAlert = (title, message);
        return Task.CompletedTask;
    }

    public Task<bool> ConfirmAsync(string title, string message, string accept, string cancel)
    {
        Shown.Add(title);
        LastConfirm = (title, message, accept, cancel);
        return Task.FromResult(ConfirmAnswer);
    }
}

internal sealed class FakeClipboard : IClipboard
{
    public string? Text { get; set; }

    public Task SetTextAsync(string text)
    {
        Text = text;
        return Task.CompletedTask;
    }

    public Task<string?> GetTextAsync() => Task.FromResult(Text);
}

internal sealed class FakeHaptics : IHaptics
{
    public List<HapticKind> Performed { get; } = [];

    public void Perform(HapticKind kind) => Performed.Add(kind);
}

internal sealed class FakeDialer : IPhoneDialer
{
    public bool IsSupported { get; set; } = true;

    public List<string> Dialed { get; } = [];

    public void Open(string number) => Dialed.Add(number);
}

internal sealed class FakeBrowser : IExternalBrowser
{
    /// <summary>Whether a browser takes the page (<c>false</c>: none is installed or none could be reached).</summary>
    public bool Accepts { get; set; } = true;

    public List<Uri> Opened { get; } = [];

    public Task<bool> OpenAsync(Uri uri)
    {
        Opened.Add(uri);
        return Task.FromResult(Accepts);
    }
}


internal sealed class FakeAccessibility : IAccessibility
{
    public bool PrefersReducedMotion { get; set; }

    public List<string> Announced { get; } = [];

    public void Announce(string text) => Announced.Add(text);
}

internal sealed class FakeTheme : IThemeService
{
    public string Current { get; private set; } = ThemeIds.System;

    public void Apply(string theme) => Current = theme;
}

internal sealed class FakeFileSaver : IKeepsakeFileSaver
{
    public bool Accept { get; set; } = true;

    public string? FileName { get; private set; }

    public string? Content { get; private set; }

    public async Task<bool> SaveAsync(string suggestedFileName, string contentType, Stream content, CancellationToken cancellationToken = default)
    {
        if (!Accept)
        {
            return false;
        }
        FileName = suggestedFileName;
        using var reader = new StreamReader(content);
        Content = await reader.ReadToEndAsync(cancellationToken);
        return true;
    }
}

internal sealed class RecordingRouter : ISessionRouter
{
    public List<string> Calls { get; } = [];

    public Task RouteAfterConnectAsync(string? notice = null)
    {
        Calls.Add("connect");
        return Task.CompletedTask;
    }

    public Task CompleteSignInAsync(string route, string? notice = null)
    {
        Calls.Add("signin:" + route + (notice is null ? string.Empty : ":" + notice));
        return Task.CompletedTask;
    }

    public Task SignedOutAsync(string? notice = null)
    {
        Calls.Add("signout");
        return Task.CompletedTask;
    }

    /// <summary>What a kept screen does when told to forget (runs before the vault is cleared).</summary>
    public Action? OnForget { get; set; }

    public void ForgetLetterbox()
    {
        Calls.Add("forget");
        OnForget?.Invoke();
    }

    public Task LeaveAsync(string? notice = null)
    {
        Calls.Add("leave" + (notice is null ? string.Empty : ":" + notice));
        return Task.CompletedTask;
    }

    /// <summary>The health failure the last offline read was opened with.</summary>
    public HealthFailure? OfflineFailure { get; private set; }

    public Task OpenOfflineAsync(HealthFailure? failure)
    {
        Calls.Add("offline");
        OfflineFailure = failure;
        return Task.CompletedTask;
    }
}
