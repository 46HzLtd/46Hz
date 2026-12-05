using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Processes;
using Hz46.Unseal.Core.Services;
using Hz46.Unseal.Core.ViewModels;

namespace Hz46.Tests.Unseal;

/// <summary>
/// Runs only when the Rust side is built (<c>cargo build -p hz-unseal --bins --examples</c>; <c>HZ_TEST_UNSEAL_DIR</c>
/// names another folder holding hz-unseal and examples\unseal-test-bundle). No GnuPG is needed: hz-unseal makes the key.
/// </summary>
public sealed class RealUnsealFactAttribute : FactAttribute
{
    public RealUnsealFactAttribute()
    {
        if (RealKeyPc.UnsealDirectory is null)
        {
            Skip = "build the Rust side first: cargo build -p hz-unseal --bins --examples";
        }
    }
}

/// <summary>The real tool: hz-unseal and the test-bundle example from cargo's output.</summary>
internal static class RealKeyPc
{
    public static string TestBundleExample => OperatingSystem.IsWindows() ? "unseal-test-bundle.exe" : "unseal-test-bundle";

    public static string? UnsealDirectory
    {
        get
        {
            var candidates = new List<string>();
            if (Environment.GetEnvironmentVariable("HZ_TEST_UNSEAL_DIR") is { Length: > 0 } pinned)
            {
                candidates.Add(pinned);
            }
            // Where cargo builds when the target folder is moved (the verify scripts honour it too).
            if (Environment.GetEnvironmentVariable("CARGO_TARGET_DIR") is { Length: > 0 } target)
            {
                candidates.Add(Path.Combine(target, "debug"));
            }
            for (var dir = new DirectoryInfo(AppContext.BaseDirectory); dir is not null; dir = dir.Parent)
            {
                if (File.Exists(Path.Combine(dir.FullName, "Cargo.toml")) && Directory.Exists(Path.Combine(dir.FullName, "crates")))
                {
                    candidates.Add(Path.Combine(dir.FullName, "target", "debug"));
                    break;
                }
            }
            return candidates.FirstOrDefault(dir =>
                File.Exists(Path.Combine(dir, UnsealToolLocator.ExecutableName))
                && File.Exists(Path.Combine(dir, "examples", TestBundleExample)));
        }
    }
}

public class UnsealIntegrationTests
{
    /// <summary>A throwaway passphrase with a non-ASCII part (hz-unseal takes the UTF-8 bytes as typed).</summary>
    private const string Passphrase = "integration test passphrase 한글";

    private static WizardViewModel Wizard(TempFolder temp, FakePickers pickers, string unsealDirectory) =>
        new(new UnsealText("ko_KR"),
            new UnsealCli(new SystemProcessRunner(), () => Path.Combine(unsealDirectory, UnsealToolLocator.ExecutableName)),
            pickers,
            new FakeDialogs(),
            new FakeShell(),
            new FakeNetwork(),
            TimeProvider.System,
            () => temp.Combine("Documents"),
            temp.Combine("tmp"),
            _ => null,
            // Each "USB drive" is a folder of its own under the test folder.
            path => Path.GetRelativePath(temp.Path, Path.GetFullPath(path)).Split(Path.DirectorySeparatorChar)[0]);

    /// <summary>Makes the key and its backup through the app, as the representative would.</summary>
    private static async Task<string> CreateKeyAsync(TempFolder temp, string unsealDirectory)
    {
        var pickers = new FakePickers();
        pickers.Folders[PickedFolder.KeyDrive].Enqueue(temp.Combine("usb-a", "46Hz key"));
        pickers.Folders[PickedFolder.BackupDrive].Enqueue(temp.Combine("usb-b", "46Hz key"));
        var wizard = Wizard(temp, pickers, unsealDirectory);
        await wizard.InitializeAsync();
        Assert.True(wizard.Home.CanStart, wizard.Home.UnsealStatusText);
        wizard.StartCreateKeyCommand.Execute(null);
        wizard.Create.ChecklistConfirmed = true;
        wizard.NextCommand.Execute(null);
        await wizard.Create.PickKeyFolderCommand.ExecuteAsync(null);
        wizard.Create.UserId = "46Hz test representative";
        await wizard.Create.GenerateCommand.ExecuteAsync(new FakePassphraseEntry(Passphrase, Passphrase));
        Assert.True(wizard.Create.IsGenerated, wizard.Create.CreateNotice?.ToString() + " " + wizard.Create.CreateNotice?.Details);
        wizard.NextCommand.Execute(null);
        wizard.Create.CardConfirmed = true;
        wizard.NextCommand.Execute(null);
        await wizard.Create.PickBackupFolderCommand.ExecuteAsync(null);
        await wizard.Create.BackupCommand.ExecuteAsync(new FakePassphraseEntry(Passphrase));
        Assert.True(wizard.Create.IsBackedUp, wizard.Create.BackupNotice?.ToString() + " " + wizard.Create.BackupNotice?.Details);
        wizard.NextCommand.Execute(null);
        Assert.True(wizard.Done.IsCreate);
        foreach (var drive in new[] { "usb-a", "usb-b" })
        {
            foreach (var name in new[] { "secret.asc", "secret-openssl.pem", "public.asc", "revocation.asc", "fingerprint.txt" })
            {
                Assert.True(File.Exists(temp.Combine(drive, "46Hz key", name)), drive + " " + name);
            }
        }
        return temp.Combine("usb-b", "46Hz key", "secret.asc");
    }

    [RealUnsealFact]
    public async Task A_key_made_backed_up_and_practised_through_the_real_hz_unseal()
    {
        var unsealDirectory = RealKeyPc.UnsealDirectory!;
        using var temp = new TempFolder();
        var backup = await CreateKeyAsync(temp, unsealDirectory);

        var pickers = new FakePickers();
        pickers.Files[PickedFile.SecretKey].Enqueue(backup);
        var wizard = Wizard(temp, pickers, unsealDirectory);
        await wizard.InitializeAsync();
        wizard.StartPracticeCommand.Execute(null);
        await wizard.Key.PickSecretCommand.ExecuteAsync(null);
        Assert.True(wizard.Key.HasSecretKey, wizard.Key.SecretNotice?.ToString() + " " + wizard.Key.SecretNotice?.Details);
        Assert.Equal(["46Hz test representative"], wizard.Key.SecretKey!.UserIds);
        Assert.Equal("Argon2id", wizard.Key.SecretKey.Protection.Kdf);
        Assert.Equal(65536, wizard.Key.SecretKey.Protection.MemoryKib);
        Assert.Equal("AES-256-GCM", wizard.Key.SecretKey.Protection.Cipher);
        wizard.Key.SecretConfirmed = true;
        wizard.NextCommand.Execute(null);

        await wizard.Practice.RunCommand.ExecuteAsync(new FakePassphraseEntry("not the passphrase, but long"));
        Assert.False(wizard.Practice.Succeeded);
        Assert.Equal(wizard.Text.ErrorBadPassphrase, wizard.Practice.Notice!.Message);

        await wizard.Practice.RunCommand.ExecuteAsync(new FakePassphraseEntry(Passphrase));
        Assert.True(wizard.Practice.Succeeded, wizard.Practice.Notice?.ToString() + " " + wizard.Practice.Notice?.Details);
        Assert.Equal("형식 46hz-origin-v4, 46hz-copy-v4, 46hz-text-v3, 46hz-raw-v1", wizard.Practice.Notice!.Message);
    }

    [RealUnsealFact]
    public async Task A_bundle_is_opened_checked_and_written_through_the_real_hz_unseal()
    {
        var unsealDirectory = RealKeyPc.UnsealDirectory!;
        using var temp = new TempFolder();
        var secret = await CreateKeyAsync(temp, unsealDirectory);
        var request = temp.Combine("request");
        var made = await new SystemProcessRunner().RunAsync(new ProcessRequest(
            Path.Combine(unsealDirectory, "examples", RealKeyPc.TestBundleExample),
            [temp.Combine("usb-a", "46Hz key", "public.asc"), request]) { Timeout = TimeSpan.FromMinutes(2) });
        Assert.True(made.ExitCode == 0, made.StandardError);

        var pickers = new FakePickers();
        pickers.Files[PickedFile.SecretKey].Enqueue(secret);
        pickers.Files[PickedFile.SignerKey].Enqueue(Path.Combine(request, "seal-signer.public.asc"));
        pickers.Files[PickedFile.Bundle].Enqueue(Path.Combine(request, "bundle.json"));
        var wizard = Wizard(temp, pickers, unsealDirectory);
        await wizard.InitializeAsync();
        wizard.StartBundleCommand.Execute(null);
        await wizard.Key.PickSecretCommand.ExecuteAsync(null);
        Assert.True(wizard.Key.HasSecretKey, wizard.Key.SecretNotice?.ToString());
        await wizard.Key.PickSignerCommand.ExecuteAsync(null);
        Assert.True(wizard.Key.HasSigner, wizard.Key.SignerNotice?.ToString());
        wizard.Key.SecretConfirmed = true;
        wizard.Key.SignerConfirmed = true;
        wizard.NextCommand.Execute(null);

        await wizard.Bundle.PickBundleCommand.ExecuteAsync(null);
        Assert.True(wizard.Bundle.HasBundle, wizard.Bundle.Notice?.ToString() + " " + wizard.Bundle.Notice?.Details);
        Assert.Contains(wizard.Key.SecretKey!.Fingerprint, wizard.Bundle.Info!.Recipients, StringComparer.OrdinalIgnoreCase);
        Assert.Equal("TEST-2026-001", wizard.Bundle.DocumentNumber);
        Assert.Equal(3, wizard.Bundle.Items.Count);
        Assert.All(wizard.Bundle.Items, row => Assert.Equal(ItemKeyMatch.ThisKey, row.Match));
        Assert.True(wizard.CanGoNext);
        wizard.NextCommand.Execute(null);

        await wizard.Check.RunCommand.ExecuteAsync(new FakePassphraseEntry(Passphrase));
        Assert.True(wizard.Check.Succeeded, wizard.Check.Notice?.ToString() + " " + wizard.Check.Notice?.Details);
        var output = wizard.Check.OutputFolder;
        foreach (var name in new[] { "provision.txt", "request-art18-5.txt", "receipt.txt", "001-item-origin.opened.json" })
        {
            Assert.True(File.Exists(Path.Combine(output, name)), name);
        }
        Assert.Contains("TEST-2026-001", await File.ReadAllTextAsync(Path.Combine(output, "provision.txt")));
        wizard.NextCommand.Execute(null);
        Assert.Equal(output, wizard.Done.ResultsFolder);
    }
}
