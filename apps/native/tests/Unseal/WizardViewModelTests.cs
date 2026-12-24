using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Processes;
using Hz46.Unseal.Core.Services;
using Hz46.Unseal.Core.ViewModels;

namespace Hz46.Tests.Unseal;

/// <summary>
/// A scripted key PC: hz-unseal answers the way the real one does (hz-unseal-v3 shapes copied from real runs), with
/// switches for the failures. Files it would write are written into real folders under a test folder.
/// </summary>
internal sealed class FakeKeyPc : IDisposable
{
    public const string UnsealPath = @"C:\kit\hz-unseal.exe";
    public const string KeyFingerprint = "470CB3CF33FA2E006F7607D295706CFBED9484910123456789ABCDEF01234567";
    public const string SubkeyFingerprint = "5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF";
    public const string KeyId = SubkeyFingerprint;
    public const string OtherKeyId = "7B9545110E2782FD112233445566778899AABBCCDDEEFF001122334455667788";
    public const string StampFingerprint = "C833B1EE2C7E15C2D5DE118D443C93FAFA717495FEDCBA9876543210FEDCBA98";

    /// <summary>The passphrase that unlocks the scripted key (a sentinel: no test output may ever show it).</summary>
    public const string Passphrase = "sentinel-passphrase-5c81e2 한글";

    private static readonly string[] KeyFiles = ["secret.asc", "secret-openssl.pem", "public.asc", "revocation.asc", "fingerprint.txt"];

    private readonly TempFolder _temp = new();

    public FakeKeyPc()
    {
        Runner = new ScriptedRunner(Handle);
        Text = new UnsealText("ko_KR");
        TempRoot = _temp.Combine("tmp");
        Wizard = new WizardViewModel(
            Text,
            new UnsealCli(Runner, () => UnsealAvailable ? UnsealPath : null),
            Pickers,
            Dialogs,
            Shell,
            Network,
            TimeProvider.System,
            () => _temp.Combine("Documents"),
            TempRoot,
            name => Environment.GetValueOrDefault(name),
            // Each USB drive is a folder named after its drive under the test folder.
            path => Path.GetRelativePath(_temp.Path, Path.GetFullPath(path)).Split(Path.DirectorySeparatorChar)[0]);
    }

    public string Folder => _temp.Path;

    public string Combine(params string[] parts) => _temp.Combine(parts);

    public ScriptedRunner Runner { get; }

    public UnsealText Text { get; }

    public WizardViewModel Wizard { get; }

    public FakePickers Pickers { get; } = new();

    public FakeDialogs Dialogs { get; } = new();

    public FakeShell Shell { get; } = new();

    public FakeNetwork Network { get; } = new();

    /// <summary>The OneDrive variables the app sees.</summary>
    public Dictionary<string, string?> Environment { get; } = new();

    public string TempRoot { get; }

    public bool UnsealAvailable { get; set; } = true;

    /// <summary>A failure envelope for <c>key-info</c>; <c>null</c> describes the key.</summary>
    public string? KeyInfoFailure { get; set; }

    /// <summary>The key id each bundle item is sealed to (one item per entry); <c>null</c> marks an item sealed classically.</summary>
    public List<string?> ItemKeys { get; set; } = [KeyId, KeyId];

    /// <summary>A failure envelope for <c>practice</c> after the passphrase was accepted; <c>null</c> passes.</summary>
    public string? PracticeFailure { get; set; }

    /// <summary>Item positions <c>open --bundle</c> reports as not matching the manifest.</summary>
    public HashSet<int> MismatchedItems { get; } = [];

    /// <summary>The bundle answers a person who asked for their own records, not an agency.</summary>
    public bool OwnRecords { get; set; }

    /// <summary>Sealed copies that also hold what other people wrote.</summary>
    public HashSet<int> OthersWriting { get; } = [];

    /// <summary>Backup finds no transfer copy beside the source and writes it anew.</summary>
    public bool TransferCopyMissing { get; set; }

    private ProcessResult Handle(ProcessRequest request)
    {
        Assert.Equal(UnsealPath, request.FileName);
        var args = request.Arguments;
        Assert.Equal("--json", args[0]);
        return args[1] switch
        {
            "selftest" => ScriptedRunner.Ok(Envelopes.Ok("selftest", Envelopes.SelfTest)),
            "key-info" => KeyInfoFailure is { } failure ? ScriptedRunner.Exit(1, failure) : ScriptedRunner.Ok(Envelopes.Ok("key-info", KeyInfo(args[2]))),
            "signer-check" => ScriptedRunner.Ok(Envelopes.Ok("signer-check", $$"""{"fingerprint":"{{StampFingerprint}}"}""")),
            "bundle-info" => ScriptedRunner.Ok(Envelopes.Ok("bundle-info", BundleInfo())),
            "open" when args[2] == "--bundle" => Unlocked(request, "open-bundle") ?? OpenBundle(args),
            "practice" => Unlocked(request, "practice")
                ?? (PracticeFailure is { } practiceFailure ? ScriptedRunner.Exit(1, practiceFailure) : ScriptedRunner.Ok(Envelopes.Ok("practice", Practice()))),
            "generate" => Generate(request),
            "backup" => Unlocked(request, "backup") ?? Backup(args),
            _ => ScriptedRunner.Exit(2, Envelopes.Failed("usage", "USAGE", "unknown command")),
        };
    }

    private static int Index(IReadOnlyList<string> args, string name) => args.ToList().IndexOf(name);

    private static string Json(string path) => path.Replace("\\", "\\\\", StringComparison.Ordinal);

    /// <summary>The passphrase check hz-unseal makes (one line on standard input); <c>null</c> when it unlocks.</summary>
    private static ProcessResult? Unlocked(ProcessRequest request, string command)
    {
        Assert.Contains("--passphrase-stdin", request.Arguments);
        if (request.StandardInput is not { } input || input.Length == 0)
        {
            return ScriptedRunner.Exit(1, Envelopes.Failed(command, "PASSPHRASE_MISSING", "no passphrase on standard input"));
        }
        return input == Passphrase + "\n"
            ? null
            : ScriptedRunner.Exit(1, Envelopes.Failed(command, "BAD_PASSPHRASE",
                "the passphrase does not unlock this key (a wrong passphrase, or keys whose secret part was damaged)"));
    }

    private static string KeyInfo(string file) => $$"""
        {"algorithms":{"encryption":"ML-KEM-1024 (FIPS 203)","primary":"SLH-DSA-SHAKE-256s (FIPS 205)"},"createdAt":"2026-11-23T11:43:39Z",
         "encryptionKeyId":"{{KeyId}}","encryptionSubkey":"{{SubkeyFingerprint}}","expiresAt":null,"file":"{{Json(file)}}",
         "fingerprint":"{{KeyFingerprint}}","protection":{"cipher":"AES-256-GCM","iterations":3,"kdf":"Argon2id","memoryKib":65536,"parallelism":1,"version":19},
         "subkeys":[{"algorithm":"ML-KEM-1024 (FIPS 203)","fingerprint":"{{SubkeyFingerprint}}","keyId":"{{KeyId}}"}],
         "transferCopy":"PRESENT","userIds":["46Hz representative 2026"]}
        """.ReplaceLineEndings("");

    private static string EncryptedTo(string? keyId) => keyId is null
        ? """[{"algorithm":"OpenPGP","keyId":null,"postQuantum":false,"version":0}]"""
        : $$"""[{"algorithm":"ML-KEM-1024","keyId":"{{keyId}}","postQuantum":true,"version":4}]""";

    private static string Kind(int position) => position == 1 ? "ORIGIN" : "SEALED_COPY";

    private string Request => OwnRecords
        ? """{"agency":"SELF","createdAt":"2026-12-25T03:04:05Z","documentNumber":"열람-1","ground":"SUBJECT_REQUEST"}"""
        : """{"agency":"서울중앙지방법원","createdAt":"2026-11-16T03:04:05Z","documentNumber":"2026-영장/204","ground":"WARRANT"}""";

    private string BundleInfo()
    {
        var items = ItemKeys.Select((keyId, i) => $$"""
            {"boundAt":"2026-11-15T00:00:00Z","encryptedTo":{{EncryptedTo(keyId)}},"itemId":"item-{{i + 1}}","kind":"{{Kind(i + 1)}}",
             "position":{{i + 1}},"readable":true,"sealedClassical":{{(keyId is null ? "true" : "false")}},"targetId":"letter-1","targetType":"LETTER"}
            """);
        return $$"""
            {"bundleSha256":"abc","items":[{{string.Join(',', items)}}],"recipients":["{{KeyFingerprint}}"],"request":{{Request}},
             "signedAt":"2026-11-16T03:04:06Z","signerFingerprint":"{{StampFingerprint}}"}
            """.ReplaceLineEndings("");
    }

    private ProcessResult OpenBundle(IReadOnlyList<string> args)
    {
        var outDir = args[Index(args, "--out") + 1];
        string Status(int position, string? keyId)
        {
            var failure = keyId is null ? "SEALED_CLASSICAL" : keyId != KeyId ? "NOT_RECIPIENT" : MismatchedItems.Contains(position) ? "MISMATCH" : null;
            return failure is null
                ? $$"""{"encryptedTo":{{EncryptedTo(keyId)}},"itemId":"item-{{position}}","kind":"{{Kind(position)}}","openedSha256":"0{{position}}","position":{{position}},"othersWriting":{{(OthersWriting.Contains(position) ? "true" : "false")}},"signedAt":"2026-11-15T00:00:00Z","status":"MATCH"}"""
                : $$"""{"code":"{{failure}}","encryptedTo":{{EncryptedTo(keyId)}},"itemId":"item-{{position}}","kind":"{{Kind(position)}}","message":"item {{position}} (item-{{position}}): {{failure}} contentSha256","position":{{position}},"status":"FAILED"}""";
        }
        var statuses = ItemKeys.Select((keyId, i) => Status(i + 1, keyId)).ToList();
        var failed = statuses.FirstOrDefault(status => status.Contains("\"FAILED\"", StringComparison.Ordinal));
        var head = $$"""{"bundleSha256":"abc","keyFingerprint":"{{KeyFingerprint}}","outDir":"{{Json(outDir)}}","request":{{Request}},"signerFingerprint":"{{StampFingerprint}}","items":[{{string.Join(',', statuses)}}]""";
        if (failed is not null)
        {
            var code = failed.Split("\"code\":\"")[1].Split('"')[0];
            return ScriptedRunner.Exit(1, Envelopes.Failed("open-bundle", code, "item differs: contentSha256; nothing was written",
                args[Index(args, "--bundle") + 1], head + ""","files":null}"""));
        }
        Directory.CreateDirectory(outDir);
        var records = ItemKeys.Select((_, i) => $"{i + 1:000}-item-{i + 1}.opened.json").ToList();
        string[] documents = OwnRecords ? ["answer.txt"] : ["provision.txt", "request-art18-5.txt", "receipt.txt"];
        foreach (var name in records.Concat(documents))
        {
            File.WriteAllText(Path.Combine(outDir, name), "document");
        }
        var papers = OwnRecords ? "\"receipt\":null,\"request\":null" : "\"receipt\":\"receipt.txt\",\"request\":\"request-art18-5.txt\"";
        var files = $$"""{"provision":"{{documents[0]}}",{{papers}},"records":[{{string.Join(',', records.Select(r => "\"" + r + "\""))}}]}""";
        return ScriptedRunner.Ok(Envelopes.Ok("open-bundle", head + ",\"files\":" + files + "}"));
    }

    private static string Practice() =>
        $$"""{"encryptionKeyId":"{{KeyId}}","encryptionSubkey":"{{SubkeyFingerprint}}","fingerprint":"{{KeyFingerprint}}","formats":{{Envelopes.Formats}},"transferCopy":"CHECKED"}""";

    private static ProcessResult Generate(ProcessRequest request)
    {
        var args = request.Arguments;
        var outDir = args[Index(args, "--out") + 1];
        var userId = args.Single(a => a.StartsWith("--user-id=", StringComparison.Ordinal))["--user-id=".Length..];
        var lines = (request.StandardInput ?? string.Empty).Split('\n');
        if (lines.Length < 2 || lines[0] != lines[1])
        {
            return ScriptedRunner.Exit(1, Envelopes.Failed("generate", "PASSPHRASE_MISMATCH", "the two passphrases differ"));
        }
        if (Directory.Exists(outDir) && Directory.EnumerateFileSystemEntries(outDir).Any())
        {
            return ScriptedRunner.Exit(1, Envelopes.Failed("generate", "EXISTS", "the folder is not empty", outDir));
        }
        Directory.CreateDirectory(outDir);
        foreach (var name in KeyFiles)
        {
            File.WriteAllText(Path.Combine(outDir, name), name);
        }
        return ScriptedRunner.Ok(Envelopes.Ok("generate", $$"""
            {"algorithms":{"encryption":"ML-KEM-1024 (FIPS 203)","primary":"SLH-DSA-SHAKE-256s (FIPS 205)"},"createdAt":"2026-11-23T11:43:39Z",
             "encryptionKeyId":"{{KeyId}}","encryptionSubkey":"{{SubkeyFingerprint}}",
             "files":{"fingerprintCard":"fingerprint.txt","public":"public.asc","revocation":"revocation.asc","secret":"secret.asc","transferCopy":"secret-openssl.pem"},
             "fingerprint":"{{KeyFingerprint}}","outDir":"{{Json(outDir)}}","selfCheck":true,"userId":"{{userId}}"}
            """.ReplaceLineEndings("")));
    }

    private ProcessResult Backup(IReadOnlyList<string> args)
    {
        var source = Path.GetDirectoryName(args[2])!;
        var outDir = args[Index(args, "--out") + 1];
        Directory.CreateDirectory(outDir);
        foreach (var name in KeyFiles)
        {
            File.Copy(Path.Combine(source, name), Path.Combine(outDir, name));
        }
        var transfer = TransferCopyMissing ? "WRITTEN" : "COPIED";
        var files = KeyFiles.Select(name => $$"""{"name":"{{name}}","sha256":"00","status":"{{(name == "secret-openssl.pem" ? transfer : "COPIED")}}"}""");
        return ScriptedRunner.Ok(Envelopes.Ok("backup",
            $$"""{"files":[{{string.Join(',', files)}}],"fingerprint":"{{KeyFingerprint}}","outDir":"{{Json(outDir)}}","practice":{{Practice()}},"transferCopy":"{{transfer}}"}"""));
    }

    /// <summary>Home, then the start of <paramref name="mode"/>.</summary>
    public async Task StartAsync(WizardMode mode)
    {
        await Wizard.InitializeAsync();
        (mode switch
        {
            WizardMode.Bundle => Wizard.StartBundleCommand,
            WizardMode.Practice => Wizard.StartPracticeCommand,
            _ => Wizard.StartCreateKeyCommand,
        }).Execute(null);
    }

    /// <summary>Chooses the key (and in bundle mode the stamp) and confirms both against "the paper".</summary>
    public async Task PrepareKeysAsync()
    {
        Pickers.Files[PickedFile.SecretKey].Enqueue(@"D:\key\secret.asc");
        await Wizard.Key.PickSecretCommand.ExecuteAsync(null);
        Wizard.Key.SecretConfirmed = true;
        if (Wizard.Key.ShowSigner)
        {
            Pickers.Files[PickedFile.SignerKey].Enqueue(@"D:\request\seal-signer.public.asc");
            await Wizard.Key.PickSignerCommand.ExecuteAsync(null);
            Wizard.Key.SignerConfirmed = true;
        }
    }

    public async Task PickBundleAsync()
    {
        Pickers.Files[PickedFile.Bundle].Enqueue(@"D:\request\bundle.json");
        await Wizard.Bundle.PickBundleCommand.ExecuteAsync(null);
    }

    /// <summary>A bundle session up to the check step.</summary>
    public async Task ReachCheckAsync()
    {
        await StartAsync(WizardMode.Bundle);
        await PrepareKeysAsync();
        Wizard.NextCommand.Execute(null);
        await PickBundleAsync();
        Wizard.NextCommand.Execute(null);
    }

    /// <summary>Every text the screens could show or log: none may ever hold the passphrase.</summary>
    public void AssertPassphraseNowhereButStandardInput()
    {
        foreach (var request in Runner.Requests)
        {
            Assert.DoesNotContain(request.Arguments, argument => argument.Contains("sentinel", StringComparison.Ordinal));
            Assert.DoesNotContain("sentinel", request.ToString(), StringComparison.Ordinal);
        }
        var notices = new[]
        {
            Wizard.Key.SecretNotice, Wizard.Bundle.Notice, Wizard.Check.Notice, Wizard.Practice.Notice, Wizard.Create.CreateNotice,
            Wizard.Create.BackupNotice,
        };
        foreach (var notice in notices.OfType<Notice>())
        {
            Assert.DoesNotContain("sentinel", notice.Title + notice.Message + notice.Details + notice, StringComparison.Ordinal);
        }
    }

    public void Dispose() => _temp.Dispose();
}

public class WizardViewModelTests
{
    private static FakePassphraseEntry Right() => new(FakeKeyPc.Passphrase);

    [Fact]
    public async Task The_bundle_flow_goes_from_the_keys_to_the_documents_with_one_passphrase_entry()
    {
        using var pc = new FakeKeyPc();
        var wizard = pc.Wizard;
        await wizard.InitializeAsync();
        Assert.True(wizard.Home.CanStart);
        Assert.Equal(ToolState.Ready, wizard.Home.UnsealState);
        Assert.False(wizard.ShowFooter);

        wizard.StartBundleCommand.Execute(null);
        Assert.Equal(WizardStep.Key, wizard.Step);
        Assert.Equal(4, wizard.Steps.Count);
        Assert.True(wizard.Steps[0].IsCurrent);
        Assert.Equal("4단계 중 1단계: 열쇠 준비 (지금 하는 단계)", wizard.Steps[0].AccessibleText);
        Assert.True(wizard.Key.ShowSigner);
        Assert.False(wizard.CanGoNext);

        await pc.PrepareKeysAsync();
        Assert.Equal("470C B3CF 33FA 2E00 6F76 07D2 9570 6CFB  ED94 8491 0123 4567 89AB CDEF 0123 4567", wizard.Key.SecretFingerprint);
        Assert.Equal("46Hz representative 2026", wizard.Key.SecretUserIds);
        Assert.Equal(pc.Text.KeyNever, wizard.Key.SecretExpires);
        Assert.Equal("C833 B1EE 2C7E 15C2 D5DE 118D 443C 93FA  FA71 7495 FEDC BA98 7654 3210 FEDC BA98", wizard.Key.SignerFingerprintText);
        Assert.Equal(@"D:\key\secret.asc", wizard.Context.Current!.SecretFile);
        Assert.True(wizard.CanGoNext);

        wizard.NextCommand.Execute(null);
        Assert.Equal(WizardStep.Bundle, wizard.Step);
        Assert.True(wizard.Steps[0].IsDone);
        await pc.PickBundleAsync();
        Assert.True(wizard.Bundle.HasBundle);
        Assert.Equal("서울중앙지방법원", wizard.Bundle.Agency);
        Assert.Equal("압수·수색영장", wizard.Bundle.Ground);
        Assert.Equal("항목 2건", wizard.Bundle.ItemCount);
        Assert.Equal(NoticeSeverity.Success, wizard.Bundle.Notice!.Severity);
        Assert.Equal(pc.Text.BundleVerified, wizard.Bundle.Notice.Title);
        Assert.Equal("접속 기록", wizard.Bundle.Items[0].KindText);
        Assert.Equal("편지 letter-1", wizard.Bundle.Items[0].TargetText);
        Assert.All(wizard.Bundle.Items, row => Assert.Equal(ItemKeyMatch.ThisKey, row.Match));
        Assert.Equal(pc.Text.BundleEncryptedTo + ": " + pc.Text.BundleKeyMatch, wizard.Bundle.Items[0].EncryptedToText);
        Assert.True(wizard.CanGoNext);

        wizard.NextCommand.Execute(null);
        Assert.Equal(WizardStep.Check, wizard.Step);
        // A new folder under Documents, named after the request (its "/" made safe).
        Assert.EndsWith(Path.Combine("46Hz 제공 문서", "2026-영장_204"), wizard.Check.OutputFolder);
        Assert.False(Directory.Exists(wizard.Check.OutputFolder));
        var entry = Right();
        await wizard.Check.RunCommand.ExecuteAsync(entry);
        Assert.True(wizard.Check.Succeeded, wizard.Check.Notice?.ToString() + " " + wizard.Check.Notice?.Details);
        Assert.Equal(1, entry.Reads);
        Assert.Equal(string.Empty, entry.Passphrase);
        Assert.Equal(4, wizard.Check.Files.Count);
        Assert.Equal("확인된 기록 2건", wizard.Check.Files[3].Label);
        Assert.All(wizard.Check.Results, row => Assert.True(row.Matches));
        Assert.Equal("모든 항목(2건)이 서명된 목록과 일치해요. 문서를 썼어요.", wizard.Check.Notice!.Title);
        Assert.True(File.Exists(Path.Combine(wizard.Check.OutputFolder, "receipt.txt")));
        Assert.False(wizard.CanGoBack, "nothing to go back to once the documents are written");
        var open = pc.Runner.Requests.Single(r => r.Arguments.Contains("--bundle"));
        Assert.Equal(["--lang", "ko_KR", "--passphrase-stdin"], open.Arguments.TakeLast(3));
        Assert.Equal(FakeKeyPc.Passphrase + "\n", open.StandardInput);
        wizard.Check.OpenFolderCommand.Execute(null);
        Assert.Equal([wizard.Check.OutputFolder], pc.Shell.Opened);

        wizard.NextCommand.Execute(null);
        Assert.Equal(WizardStep.Done, wizard.Step);
        Assert.True(wizard.Done.IsUnseal);
        Assert.Equal(wizard.Check.OutputFolder, wizard.Done.ResultsFolder);

        // Only the open step got the passphrase, and only on standard input.
        Assert.All(pc.Runner.Requests.Where(r => r != open), r => Assert.Null(r.StandardInput));
        pc.AssertPassphraseNowhereButStandardInput();

        wizard.StartOverCommand.Execute(null);
        Assert.Empty(pc.Dialogs.Asked);
        Assert.Equal(WizardStep.Home, wizard.Step);
        Assert.Null(wizard.Context.Current);
    }

    /// <summary>A person asked for their own records: one answer, no paper for an agency, and a warning when a sealed copy
    /// also holds what other people wrote.</summary>
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task A_persons_own_records_give_one_answer(bool othersWriting)
    {
        using var pc = new FakeKeyPc { OwnRecords = true };
        if (othersWriting)
        {
            pc.OthersWriting.Add(2);
        }
        await pc.ReachCheckAsync();
        Assert.Equal("본인 (열람 요구)", pc.Wizard.Bundle.Agency);
        Assert.Equal(pc.Text.ForCode("disclosureDoc.ground.", "SUBJECT_REQUEST"), pc.Wizard.Bundle.Ground);
        var check = pc.Wizard.Check;

        await check.RunCommand.ExecuteAsync(Right());

        Assert.True(check.Succeeded);
        Assert.Equal([pc.Text.CheckAnswer, "확인된 기록 2건"], check.Files.Select(file => file.Label));
        Assert.Equal("answer.txt", check.Files[0].FileName);
        Assert.Equal(othersWriting ? NoticeSeverity.Warning : NoticeSeverity.Success, check.Notice!.Severity);
        // Where to send the files, and that the folder goes afterwards, is said either way.
        Assert.Equal((othersWriting ? pc.Text.Format("unseal.check.othersWriting", ("positions", "2")) + "\n" : string.Empty) + pc.Text.CheckAnswerWarning,
            check.Notice.Message);
        Assert.Equal(pc.Text.CheckAnswerNextSteps, check.NextSteps);
    }

    /// <summary>A paper that names a letter does not name what others wrote under it: the representative is told which item
    /// to compare with the paper.</summary>
    [Fact]
    public async Task An_agencys_bundle_says_which_copy_holds_other_peoples_writing()
    {
        using var pc = new FakeKeyPc();
        pc.OthersWriting.Add(2);
        await pc.ReachCheckAsync();
        var check = pc.Wizard.Check;
        await check.RunCommand.ExecuteAsync(Right());
        Assert.Equal(NoticeSeverity.Warning, check.Notice!.Severity);
        Assert.Equal(pc.Text.Format("unseal.check.othersWritingAgency", ("positions", "2")) + "\n" + pc.Text.CheckRecordsWarning, check.Notice.Message);
    }

    [Fact]
    public async Task A_wrong_passphrase_writes_nothing_and_can_be_typed_again()
    {
        using var pc = new FakeKeyPc();
        await pc.ReachCheckAsync();
        var check = pc.Wizard.Check;
        Assert.Equal(pc.Text.CheckNextSteps, check.NextSteps);

        var wrong = new FakePassphraseEntry("sentinel-but-the-wrong-one");
        await check.RunCommand.ExecuteAsync(wrong);
        Assert.False(check.Succeeded);
        Assert.Equal(string.Empty, wrong.Passphrase);
        Assert.Equal(NoticeSeverity.Error, check.Notice!.Severity);
        Assert.Equal(pc.Text.ErrorBadPassphrase, check.Notice.Title);
        Assert.Empty(check.Results);
        Assert.False(Directory.Exists(check.OutputFolder));
        Assert.True(check.RunCommand.CanExecute(Right()));
        Assert.False(pc.Wizard.CanGoNext);

        await check.RunCommand.ExecuteAsync(Right());
        Assert.True(check.Succeeded);
        pc.AssertPassphraseNowhereButStandardInput();
    }

    [Fact]
    public async Task An_empty_passphrase_field_is_told_without_running_hz_unseal()
    {
        using var pc = new FakeKeyPc();
        await pc.ReachCheckAsync();
        var runs = pc.Runner.Requests.Count;
        await pc.Wizard.Check.RunCommand.ExecuteAsync(new FakePassphraseEntry(string.Empty));
        Assert.Equal(pc.Text.ErrorPassphraseMissing, pc.Wizard.Check.Notice!.Title);
        Assert.Equal(runs, pc.Runner.Requests.Count);

        pc.Wizard.NextCommand.Execute(null);
        Assert.Equal(WizardStep.Check, pc.Wizard.Step);
    }

    [Fact]
    public async Task An_item_sealed_to_another_key_stops_the_bundle_before_any_passphrase()
    {
        using var pc = new FakeKeyPc { ItemKeys = [FakeKeyPc.KeyId, FakeKeyPc.OtherKeyId] };
        await pc.StartAsync(WizardMode.Bundle);
        await pc.PrepareKeysAsync();
        pc.Wizard.NextCommand.Execute(null);
        await pc.PickBundleAsync();
        var bundle = pc.Wizard.Bundle;
        Assert.True(bundle.HasBundle);
        Assert.Equal(ItemKeyMatch.ThisKey, bundle.Items[0].Match);
        Assert.Equal(ItemKeyMatch.OtherKey, bundle.Items[1].Match);
        Assert.Equal(pc.Text.BundleKeyOther, bundle.Items[1].MatchText);
        Assert.Equal(1, bundle.OtherKeyCount);
        Assert.Equal(NoticeSeverity.Warning, bundle.Notice!.Severity);
        Assert.Equal(pc.Text.Format(UnsealKeys.BundleNeedsOtherKey, ("count", 1)), bundle.Notice.Title);
        Assert.False(bundle.CanContinue);
        Assert.False(pc.Wizard.CanGoNext);
        Assert.All(pc.Runner.Requests, r => Assert.Null(r.StandardInput));
    }

    [Fact]
    public async Task An_item_sealed_before_the_reset_cannot_be_finished_here()
    {
        using var pc = new FakeKeyPc { ItemKeys = [FakeKeyPc.KeyId, null] };
        await pc.StartAsync(WizardMode.Bundle);
        await pc.PrepareKeysAsync();
        pc.Wizard.NextCommand.Execute(null);
        await pc.PickBundleAsync();
        var bundle = pc.Wizard.Bundle;
        Assert.Equal(ItemKeyMatch.Classical, bundle.Items[1].Match);
        Assert.Equal(pc.Text.BundleKeyClassical, bundle.Items[1].MatchText);
        Assert.Equal(NoticeSeverity.Error, bundle.Notice!.Severity);
        Assert.Equal(pc.Text.Format(UnsealKeys.BundleSealedClassical, ("count", 1)), bundle.Notice.Title);
        Assert.False(pc.Wizard.CanGoNext);
    }

    [Theory]
    [InlineData("SEALED_CLASSICAL")]
    [InlineData("NOT_RECIPIENT")]
    public void The_key_match_follows_the_post_quantum_packet_and_its_key_id(string kind)
    {
        var item = new BundleInfoItem
        {
            Readable = true,
            SealedClassical = kind == "SEALED_CLASSICAL",
            EncryptedTo = [new EncryptedTo { Version = 4, KeyId = FakeKeyPc.KeyId.ToLowerInvariant(), Algorithm = "ML-KEM-1024", PostQuantum = true }],
        };
        var expected = kind == "SEALED_CLASSICAL" ? ItemKeyMatch.Classical : ItemKeyMatch.OtherKey;
        Assert.Equal(expected, BundleItemRow.MatchOf(item, [kind == "SEALED_CLASSICAL" ? FakeKeyPc.KeyId : FakeKeyPc.OtherKeyId]));
        if (kind == "NOT_RECIPIENT")
        {
            Assert.Equal(ItemKeyMatch.ThisKey, BundleItemRow.MatchOf(item, [" " + FakeKeyPc.KeyId + " "]));
            // A key with an older subkey too: an item sealed to either opens.
            Assert.Equal(ItemKeyMatch.ThisKey, BundleItemRow.MatchOf(item, [FakeKeyPc.OtherKeyId, FakeKeyPc.KeyId]));
            Assert.Equal(ItemKeyMatch.OtherKey, BundleItemRow.MatchOf(item, []));
            Assert.Equal(ItemKeyMatch.OtherKey, BundleItemRow.MatchOf(new BundleInfoItem { EncryptedTo = item.EncryptedTo }, [FakeKeyPc.KeyId]));
        }
        var info = new SecretKeyInfo
        {
            EncryptionKeyId = FakeKeyPc.KeyId,
            Subkeys = [new SecretSubkey { KeyId = FakeKeyPc.OtherKeyId }, new SecretSubkey { KeyId = FakeKeyPc.KeyId.ToLowerInvariant() }],
        };
        Assert.Equal([FakeKeyPc.OtherKeyId, FakeKeyPc.KeyId.ToLowerInvariant()], BundleStepViewModel.KeyIdsOf(info));
        Assert.Empty(BundleStepViewModel.KeyIdsOf(null));
        Assert.True(CreateKeyViewModel.MaxUserIdLength * 3 <= 256, "any user id the screen takes fits hz-unseal's 256 bytes");
    }

    [Fact]
    public async Task A_mismatch_shows_every_item_and_writes_nothing()
    {
        using var pc = new FakeKeyPc();
        pc.MismatchedItems.Add(2);
        await pc.ReachCheckAsync();
        await pc.Wizard.Check.RunCommand.ExecuteAsync(Right());

        var check = pc.Wizard.Check;
        Assert.False(check.Succeeded);
        Assert.Equal(NoticeSeverity.Error, check.Notice!.Severity);
        Assert.Equal(pc.Text.CheckFailed, check.Notice.Title);
        Assert.Equal(pc.Text.ErrorMismatch, check.Notice.Message);
        Assert.Contains("contentSha256", check.Notice.Details);
        Assert.Equal(2, check.Results.Count);
        Assert.True(check.Results[0].Matches);
        Assert.Equal("불일치", check.Results[1].StatusText);
        Assert.Equal(pc.Text.ErrorMismatch, check.Results[1].Problem);
        Assert.Empty(check.Files);
        Assert.False(Directory.Exists(check.OutputFolder));
        Assert.Null(pc.Wizard.Context.Current!.OutputFolder);
        Assert.False(pc.Wizard.CanGoNext);
    }

    [Fact]
    public async Task A_damaged_or_wrongly_protected_key_file_is_refused_by_key_info()
    {
        using var pc = new FakeKeyPc
        {
            KeyInfoFailure = Envelopes.Failed("key-info", "KEY_DAMAGED", "the armor checksum does not match", @"D:\key\secret.asc"),
        };
        await pc.StartAsync(WizardMode.Practice);
        pc.Pickers.Files[PickedFile.SecretKey].Enqueue(@"D:\key\secret.asc");
        await pc.Wizard.Key.PickSecretCommand.ExecuteAsync(null);
        var key = pc.Wizard.Key;
        Assert.False(key.HasSecretKey);
        Assert.Equal(pc.Text.ErrorKeyDamaged, key.SecretNotice!.Title);
        Assert.Contains(@"D:\key\secret.asc", key.SecretNotice.Message);
        Assert.Equal("the armor checksum does not match", key.SecretNotice.Details);
        Assert.Null(pc.Wizard.Context.Current!.SecretFile);
        key.SecretConfirmed = true;
        Assert.False(pc.Wizard.CanGoNext);

        pc.KeyInfoFailure = Envelopes.Failed("key-info", "KEY_UNPROTECTED", "the secret parts are not protected", @"D:\key\plain.asc");
        pc.Pickers.Files[PickedFile.SecretKey].Enqueue(@"D:\key\plain.asc");
        await key.PickSecretCommand.ExecuteAsync(null);
        Assert.Equal(pc.Text.ErrorKeyUnprotected, key.SecretNotice!.Title);
        Assert.False(key.SecretConfirmed, "a new file is compared with the card again");
    }

    [Fact]
    public async Task Another_secret_key_starts_the_later_steps_over_and_keeps_the_stamp()
    {
        using var pc = new FakeKeyPc();
        await pc.StartAsync(WizardMode.Bundle);
        await pc.PrepareKeysAsync();
        pc.Wizard.NextCommand.Execute(null);
        await pc.PickBundleAsync();
        pc.Wizard.BackCommand.Execute(null);
        Assert.Equal(WizardStep.Key, pc.Wizard.Step);
        Assert.True(pc.Wizard.Key.HasSecretKey, "going back keeps the key");
        Assert.True(pc.Wizard.Key.SecretConfirmed);

        pc.Pickers.Files[PickedFile.SecretKey].Enqueue(@"E:\key\secret.asc");
        await pc.Wizard.Key.PickSecretCommand.ExecuteAsync(null);
        Assert.False(pc.Wizard.Bundle.HasBundle, "the bundle step starts over with the new key");
        Assert.False(pc.Wizard.Key.SecretConfirmed, "a new fingerprint is compared again");
        Assert.True(pc.Wizard.Key.HasSigner, "the stamp stays");
        Assert.Equal(@"E:\key\secret.asc", pc.Wizard.Context.Current!.SecretFile);
    }

    [WindowsFact]
    public async Task The_practice_is_one_hz_unseal_call_that_writes_nothing()
    {
        using var pc = new FakeKeyPc();
        await pc.StartAsync(WizardMode.Practice);
        Assert.Equal(3, pc.Wizard.Steps.Count);
        Assert.False(pc.Wizard.Key.ShowSigner);
        await pc.PrepareKeysAsync();
        Assert.True(pc.Wizard.CanGoNext);
        pc.Wizard.NextCommand.Execute(null);
        Assert.Equal(WizardStep.Practice, pc.Wizard.Step);

        var entry = Right();
        await pc.Wizard.Practice.RunCommand.ExecuteAsync(entry);
        Assert.True(pc.Wizard.Practice.Succeeded, pc.Wizard.Practice.Notice?.ToString());
        Assert.Equal(string.Empty, entry.Passphrase);
        Assert.Equal(pc.Text.PracticeSuccess, pc.Wizard.Practice.Notice!.Title);
        Assert.Equal("형식 46hz-origin-v4, 46hz-copy-v3, 46hz-text-v3", pc.Wizard.Practice.Notice.Message);
        var practice = pc.Runner.Requests.Single(r => r.Arguments[1] == "practice");
        Assert.Equal(["--json", "practice", @"D:\key\secret.asc", "--passphrase-stdin"], practice.Arguments);
        Assert.False(pc.Wizard.Practice.RunCommand.CanExecute(Right()), "done once");

        pc.Wizard.NextCommand.Execute(null);
        Assert.Equal(WizardStep.Done, pc.Wizard.Step);
        Assert.False(pc.Wizard.Done.HasResults, "a practice writes no documents");
        Assert.True(pc.Wizard.Done.IsUnseal);
        pc.AssertPassphraseNowhereButStandardInput();
    }

    [Fact]
    public async Task A_practice_that_fails_on_the_transfer_copy_or_the_passphrase_says_why()
    {
        using var pc = new FakeKeyPc
        {
            PracticeFailure = Envelopes.Failed("practice", "TRANSFER_COPY", "secret-openssl.pem holds another key", @"D:\key\secret-openssl.pem"),
        };
        await pc.StartAsync(WizardMode.Practice);
        await pc.PrepareKeysAsync();
        pc.Wizard.NextCommand.Execute(null);
        var practice = pc.Wizard.Practice;

        await practice.RunCommand.ExecuteAsync(new FakePassphraseEntry("sentinel wrong passphrase"));
        Assert.False(practice.Succeeded);
        Assert.Equal(pc.Text.PracticeFailed, practice.Notice!.Title);
        Assert.Equal(pc.Text.ErrorBadPassphrase, practice.Notice.Message);

        await practice.RunCommand.ExecuteAsync(Right());
        Assert.False(practice.Succeeded);
        Assert.Equal(pc.Text.PracticeFailed, practice.Notice!.Title);
        Assert.Equal(pc.Text.ErrorTransferCopy, practice.Notice.Message);
        Assert.Equal("secret-openssl.pem holds another key", practice.Notice.Details);
        Assert.False(pc.Wizard.CanGoNext);
        pc.AssertPassphraseNowhereButStandardInput();
    }

    [Fact]
    public async Task Creating_the_key_makes_it_on_one_drive_copies_the_card_and_backs_it_up_on_another()
    {
        using var pc = new FakeKeyPc();
        await pc.StartAsync(WizardMode.CreateKey);
        var wizard = pc.Wizard;
        var create = wizard.Create;
        Assert.Equal(WizardStep.Checklist, wizard.Step);
        Assert.Equal(5, wizard.Steps.Count);
        Assert.True(wizard.IsCreateFlow);
        Assert.False(wizard.CanGoNext);
        create.ChecklistConfirmed = true;
        Assert.True(wizard.CanGoNext);
        wizard.NextCommand.Execute(null);
        Assert.Equal(WizardStep.Create, wizard.Step);

        // A folder OneDrive copies, then one that is not empty, are refused.
        pc.Environment["OneDrive"] = pc.Combine("OneDrive");
        pc.Pickers.Folders[PickedFolder.KeyDrive].Enqueue(pc.Combine("OneDrive", "key"));
        await create.PickKeyFolderCommand.ExecuteAsync(null);
        Assert.Equal(pc.Text.CreateFolderSynced, create.KeyFolderNotice!.Title);
        Assert.False(create.HasKeyFolder);
        Directory.CreateDirectory(pc.Combine("usb-a", "full"));
        File.WriteAllText(pc.Combine("usb-a", "full", "x.txt"), "x");
        pc.Pickers.Folders[PickedFolder.KeyDrive].Enqueue(pc.Combine("usb-a", "full"));
        await create.PickKeyFolderCommand.ExecuteAsync(null);
        Assert.Equal(pc.Text.CreateFolderNotEmpty, create.KeyFolderNotice!.Title);
        pc.Pickers.Folders[PickedFolder.KeyDrive].Enqueue(pc.Combine("usb-a", "46Hz key"));
        await create.PickKeyFolderCommand.ExecuteAsync(null);
        Assert.Null(create.KeyFolderNotice);
        Assert.Equal(pc.Combine("usb-a", "46Hz key"), create.KeyFolder);
        Assert.False(create.CanGenerate, "a name is needed");
        create.UserId = "  46Hz representative 2026  ";
        Assert.True(create.CanGenerate);

        // Too short and not the same twice are told before hz-unseal runs.
        var runs = pc.Runner.Requests.Count;
        var tooShort = new FakePassphraseEntry("sentinel", "sentinel");
        await create.GenerateCommand.ExecuteAsync(tooShort);
        Assert.Equal(pc.Text.Format(UnsealKeys.PassphraseTooShort, ("min", PassphraseRule.MinChars)), create.CreateNotice!.Title);
        Assert.Equal(string.Empty, tooShort.Passphrase);
        Assert.Equal(string.Empty, tooShort.Repeat);
        await create.GenerateCommand.ExecuteAsync(new FakePassphraseEntry(FakeKeyPc.Passphrase, FakeKeyPc.Passphrase + "!"));
        Assert.Equal(pc.Text.PassphraseMismatch, create.CreateNotice!.Title);
        Assert.Equal(runs, pc.Runner.Requests.Count);
        Assert.False(create.IsGenerated);

        await create.GenerateCommand.ExecuteAsync(new FakePassphraseEntry(FakeKeyPc.Passphrase, FakeKeyPc.Passphrase));
        Assert.True(create.IsGenerated, create.CreateNotice?.ToString() + " " + create.CreateNotice?.Details);
        var generate = pc.Runner.Requests.Single(r => r.Arguments[1] == "generate");
        Assert.Equal(["--json", "generate", "--out", pc.Combine("usb-a", "46Hz key"), "--user-id=46Hz representative 2026", "--passphrase-stdin"],
            generate.Arguments);
        Assert.Equal(FakeKeyPc.Passphrase + "\n" + FakeKeyPc.Passphrase + "\n", generate.StandardInput);
        Assert.Equal(NoticeSeverity.Success, create.CreateNotice!.Severity);
        Assert.False(create.CanEditKey);
        Assert.False(create.GenerateCommand.CanExecute(null), "one key per run");
        Assert.True(wizard.CanGoNext);
        wizard.NextCommand.Execute(null);

        // The card.
        Assert.Equal(WizardStep.Card, wizard.Step);
        Assert.Equal("470C B3CF 33FA 2E00 6F76 07D2 9570 6CFB  ED94 8491 0123 4567 89AB CDEF 0123 4567", create.PrimaryFingerprint);
        Assert.Equal("5DCA 6160 C9F2 97D4 6D08 388E E861 5885  EAF7 8328 89AB CDEF 0123 4567 89AB CDEF", create.SubkeyFingerprint);
        Assert.Equal("SLH-DSA-SHAKE-256s (FIPS 205)\nML-KEM-1024 (FIPS 203)", create.AlgorithmsText);
        Assert.Equal("46Hz representative 2026", create.UserIdText);
        Assert.False(wizard.CanGoNext);
        create.CardConfirmed = true;
        wizard.NextCommand.Execute(null);

        // The backup: never on the same drive as the first copy.
        Assert.Equal(WizardStep.Backup, wizard.Step);
        pc.Pickers.Folders[PickedFolder.BackupDrive].Enqueue(pc.Combine("usb-a", "copy"));
        await create.PickBackupFolderCommand.ExecuteAsync(null);
        Assert.Equal(pc.Text.CreateSameDrive, create.BackupFolderNotice!.Title);
        Assert.False(create.CanBackup);
        pc.Pickers.Folders[PickedFolder.BackupDrive].Enqueue(pc.Combine("usb-b", "46Hz key"));
        await create.PickBackupFolderCommand.ExecuteAsync(null);
        Assert.True(create.CanBackup);

        await create.BackupCommand.ExecuteAsync(new FakePassphraseEntry("sentinel not this one"));
        Assert.Equal(pc.Text.ErrorBadPassphrase, create.BackupNotice!.Title);
        Assert.False(create.IsBackedUp);
        var entry = Right();
        await create.BackupCommand.ExecuteAsync(entry);
        Assert.True(create.IsBackedUp, create.BackupNotice?.ToString());
        Assert.Equal(string.Empty, entry.Passphrase);
        Assert.Equal(pc.Text.CreateBackedUp, create.BackupNotice!.Title);
        Assert.Equal(string.Empty, create.BackupNotice.Message);
        var backup = pc.Runner.Requests.Last(r => r.Arguments[1] == "backup");
        Assert.Equal(["--json", "backup", pc.Combine("usb-a", "46Hz key", "secret.asc"), "--out", pc.Combine("usb-b", "46Hz key"), "--passphrase-stdin"],
            backup.Arguments);
        Assert.True(File.Exists(pc.Combine("usb-b", "46Hz key", "secret-openssl.pem")));
        Assert.False(wizard.CanGoBack, "the backup is made");
        wizard.NextCommand.Execute(null);

        Assert.Equal(WizardStep.Done, wizard.Step);
        Assert.True(wizard.Done.IsCreate);
        Assert.False(wizard.Done.HasResults);
        // Three runs got a passphrase, only on standard input: generate (both entries), then the backup twice (wrong, right).
        Assert.Equal(3, pc.Runner.Requests.Count(r => r.StandardInput is not null));
        pc.AssertPassphraseNowhereButStandardInput();
    }

    [Fact]
    public async Task A_backup_whose_source_had_no_transfer_copy_says_it_was_written_anew()
    {
        using var pc = new FakeKeyPc { TransferCopyMissing = true };
        await pc.StartAsync(WizardMode.CreateKey);
        var create = pc.Wizard.Create;
        create.ChecklistConfirmed = true;
        pc.Wizard.NextCommand.Execute(null);
        pc.Pickers.Folders[PickedFolder.KeyDrive].Enqueue(pc.Combine("usb-a", "k"));
        await create.PickKeyFolderCommand.ExecuteAsync(null);
        create.UserId = "Rep";
        await create.GenerateCommand.ExecuteAsync(new FakePassphraseEntry(FakeKeyPc.Passphrase, FakeKeyPc.Passphrase));
        pc.Pickers.Folders[PickedFolder.BackupDrive].Enqueue(pc.Combine("usb-b", "k"));
        await create.PickBackupFolderCommand.ExecuteAsync(null);
        await create.BackupCommand.ExecuteAsync(Right());
        Assert.True(create.IsBackedUp);
        Assert.Equal(pc.Text.CreateTransferWritten, create.BackupNotice!.Message);
    }

    [Fact]
    public async Task Starting_over_forgets_the_new_key_but_leaves_its_files()
    {
        using var pc = new FakeKeyPc();
        await pc.StartAsync(WizardMode.CreateKey);
        var create = pc.Wizard.Create;
        create.ChecklistConfirmed = true;
        pc.Wizard.NextCommand.Execute(null);
        pc.Pickers.Folders[PickedFolder.KeyDrive].Enqueue(pc.Combine("usb-a", "k"));
        await create.PickKeyFolderCommand.ExecuteAsync(null);
        create.UserId = "Rep";
        await create.GenerateCommand.ExecuteAsync(new FakePassphraseEntry(FakeKeyPc.Passphrase, FakeKeyPc.Passphrase));
        Assert.True(create.IsGenerated);

        pc.Wizard.StartOverCommand.Execute(null);
        Assert.Equal(WizardStep.Home, pc.Wizard.Step);
        Assert.False(create.IsGenerated);
        Assert.False(create.ChecklistConfirmed);
        Assert.Equal(string.Empty, create.UserId);
        Assert.True(File.Exists(pc.Combine("usb-a", "k", "secret.asc")));
    }

    [Fact]
    public async Task Closing_while_hz_unseal_runs_waits()
    {
        using var pc = new FakeKeyPc();
        await pc.ReachCheckAsync();

        var running = new TaskCompletionSource();
        pc.Runner.Gate = request => request.Arguments.Contains("--bundle") ? running.Task : Task.CompletedTask;
        var opening = pc.Wizard.Check.RunCommand.ExecuteAsync(Right());
        Assert.True(pc.Wizard.IsBusy);
        Assert.False(pc.Wizard.StartOverCommand.CanExecute(null), "no Start over while hz-unseal runs");
        Assert.False(pc.Wizard.CanGoBack);
        Assert.False(await pc.Wizard.ConfirmCloseAsync());
        Assert.Single(pc.Dialogs.Alerts);
        Assert.StartsWith(pc.Text.NavBusyTitle, pc.Dialogs.Alerts[0]);
        Assert.Empty(pc.Dialogs.Asked);

        running.SetResult();
        await opening;
        Assert.True(pc.Wizard.Check.Succeeded);
        Assert.True(await pc.Wizard.ConfirmCloseAsync());
        Assert.Null(pc.Wizard.Context.Current);
    }

    [Fact]
    public async Task The_start_screen_reports_a_missing_tool_the_network_and_wipes_leftovers()
    {
        using var pc = new FakeKeyPc { UnsealAvailable = false };
        pc.Network.Connected = true;
        var leftover = Path.Combine(pc.TempRoot, Hz46.Unseal.Core.Session.Leftovers.Prefix + "0123456789ab");
        Directory.CreateDirectory(Path.Combine(leftover, "gnupg"));
        File.WriteAllText(Path.Combine(leftover, "gnupg", "private.key"), "old");
        await pc.Wizard.InitializeAsync();
        var home = pc.Wizard.Home;
        Assert.False(home.CanStart);
        Assert.False(pc.Wizard.StartBundleCommand.CanExecute(null));
        Assert.False(pc.Wizard.StartCreateKeyCommand.CanExecute(null));
        Assert.Equal(ToolState.Missing, home.UnsealState);
        Assert.Equal(pc.Text.HomeUnsealMissing, home.UnsealStatusText);
        Assert.Equal(pc.Text.HomeOnlineShort, home.NetworkText);
        Assert.True(home.LeftoversCleaned);
        Assert.False(Directory.Exists(leftover));
        Assert.Empty(pc.Runner.Requests);
    }

    [Fact]
    public async Task A_stale_hz_unseal_of_another_kit_fails_its_self_test()
    {
        using var pc = new FakeKeyPc();
        var runner = new ScriptedRunner(_ => ScriptedRunner.Ok(
            """{"schema":"hz-unseal-v1","version":"1.0.0","command":"selftest","ok":true,"result":{"formats":["46hz-origin-v2"],"bundle":true},"warnings":[]}"""));
        var wizard = new WizardViewModel(pc.Text, new UnsealCli(runner, () => FakeKeyPc.UnsealPath), pc.Pickers, pc.Dialogs, pc.Shell,
            pc.Network, TimeProvider.System, () => pc.Combine("Documents"), pc.TempRoot);
        await wizard.InitializeAsync();
        Assert.Equal(ToolState.Failed, wizard.Home.UnsealState);
        Assert.False(wizard.Home.CanStart);
    }

    [Fact]
    public async Task Another_bundle_starts_the_check_over_with_its_own_folder()
    {
        using var pc = new FakeKeyPc();
        pc.MismatchedItems.Add(1);
        await pc.ReachCheckAsync();
        await pc.Wizard.Check.RunCommand.ExecuteAsync(Right());
        Assert.NotEmpty(pc.Wizard.Check.Results);
        Assert.NotNull(pc.Wizard.Check.Notice);

        pc.Wizard.BackCommand.Execute(null);
        await pc.PickBundleAsync();
        Assert.Empty(pc.Wizard.Check.Results);
        Assert.Null(pc.Wizard.Check.Notice);
        Assert.Equal(string.Empty, pc.Wizard.Check.OutputFolder);
        pc.Wizard.NextCommand.Execute(null);
        Assert.EndsWith("2026-영장_204", pc.Wizard.Check.OutputFolder);
    }

    [Fact]
    public async Task Another_stamp_means_the_bundle_is_checked_again()
    {
        using var pc = new FakeKeyPc();
        await pc.StartAsync(WizardMode.Bundle);
        await pc.PrepareKeysAsync();
        pc.Wizard.NextCommand.Execute(null);
        await pc.PickBundleAsync();
        Assert.True(pc.Wizard.Bundle.HasBundle);

        pc.Wizard.BackCommand.Execute(null);
        // The same stamp again: the bundle stays.
        pc.Pickers.Files[PickedFile.SignerKey].Enqueue(@"D:\request\seal-signer.public.asc");
        await pc.Wizard.Key.PickSignerCommand.ExecuteAsync(null);
        Assert.NotNull(pc.Wizard.Context.Current!.Bundle);

        // A stamp that does not read: no stamp, so the bundle must be checked again.
        pc.UnsealAvailable = false;
        pc.Pickers.Files[PickedFile.SignerKey].Enqueue(@"D:\request\other.asc");
        await pc.Wizard.Key.PickSignerCommand.ExecuteAsync(null);
        Assert.Null(pc.Wizard.Context.Current!.Bundle);
        Assert.False(pc.Wizard.Bundle.HasBundle);
        Assert.Empty(pc.Wizard.Bundle.Items);
    }

    [Fact]
    public async Task A_new_secret_key_resets_the_later_steps_on_the_ui_thread()
    {
        using var pc = new FakeKeyPc();
        using var ui = new UiThreadContext();
        pc.Runner.CompleteOnThreadPool = true;
        var threads = new List<int>();
        await ui.RunAsync(async () =>
        {
            await pc.StartAsync(WizardMode.Bundle);
            await pc.PrepareKeysAsync();
            pc.Wizard.NextCommand.Execute(null);
            await pc.PickBundleAsync();
            pc.Wizard.Bundle.Items.CollectionChanged += (_, _) => threads.Add(Environment.CurrentManagedThreadId);
            pc.Wizard.BackCommand.Execute(null);
            pc.Pickers.Files[PickedFile.SecretKey].Enqueue(@"E:\key\secret.asc");
            await pc.Wizard.Key.PickSecretCommand.ExecuteAsync(null);
        });
        Assert.NotEmpty(threads);
        Assert.All(threads, id => Assert.Equal(ui.ThreadId, id));
        Assert.False(pc.Wizard.Bundle.HasBundle);
    }

    [Fact]
    public async Task The_step_bar_says_each_steps_place_and_state_and_the_banner_of_leftovers_goes_once_a_session_starts()
    {
        using var pc = new FakeKeyPc();
        Directory.CreateDirectory(Path.Combine(pc.TempRoot, Hz46.Unseal.Core.Session.Leftovers.Prefix + "abcdef012345"));
        await pc.Wizard.InitializeAsync();
        Assert.True(pc.Wizard.Home.LeftoversCleaned);
        pc.Wizard.StartBundleCommand.Execute(null);
        Assert.False(pc.Wizard.Home.LeftoversCleaned);
        Assert.Equal("4단계 중 1단계: 열쇠 준비 (지금 하는 단계)", pc.Wizard.Steps[0].AccessibleText);
        Assert.Equal("4단계 중 2단계: 묶음 열기 (남은 단계)", pc.Wizard.Steps[1].AccessibleText);
        await pc.PrepareKeysAsync();
        pc.Wizard.NextCommand.Execute(null);
        Assert.Equal("4단계 중 1단계: 열쇠 준비 (마친 단계)", pc.Wizard.Steps[0].AccessibleText);
    }

    [Theory]
    [InlineData(@"C:\Users\rep\OneDrive\Documents\46Hz 제공 문서\A", true)]
    [InlineData(@"C:\Users\rep\OneDrive", true)]
    [InlineData(@"C:\Users\rep\OneDriveBackup\x", false)]
    [InlineData(@"C:\Users\rep\Documents\46Hz 제공 문서\A", false)]
    [InlineData(@"E:\46Hz", false)]
    public void Folders_onedrive_copies_off_the_pc_are_recognised(string path, bool synced)
    {
        if (!OperatingSystem.IsWindows())
        {
            return;
        }
        var env = new Dictionary<string, string?> { ["OneDrive"] = @"C:\Users\rep\OneDrive", ["OneDriveCommercial"] = "relative" };
        Assert.Equal(synced, SyncedFolders.IsSynced(path, name => env.GetValueOrDefault(name)));
        Assert.Equal(@"C:\Users\rep",
            SyncedFolders.ResultParent(@"C:\Users\rep\OneDrive\Documents", @"C:\Users\rep", name => env.GetValueOrDefault(name)));
        Assert.Equal(@"C:\Users\rep\Documents",
            SyncedFolders.ResultParent(@"C:\Users\rep\Documents", @"C:\Users\rep", name => env.GetValueOrDefault(name)));
    }

    [Fact]
    public void A_passphrase_input_never_prints_itself()
    {
        var input = new PassphraseInput(FakeKeyPc.Passphrase, FakeKeyPc.Passphrase);
        Assert.DoesNotContain("sentinel", input.ToString(), StringComparison.Ordinal);
        Assert.Equal(16, PassphraseRule.MinChars);
        // Counted as hz-unseal counts: Unicode scalar values, not UTF-16 units.
        Assert.Equal(2, PassphraseRule.CharCount("😀한"));
    }

    [Fact]
    public async Task Switching_the_language_on_the_start_screen_changes_every_text()
    {
        using var pc = new FakeKeyPc();
        await pc.Wizard.InitializeAsync();
        Assert.Equal(["한국어", "English", "中文"], pc.Wizard.Home.Languages.Select(l => l.Name));
        Assert.Equal(0, pc.Wizard.Home.SelectedLanguageIndex);
        pc.Wizard.Home.SelectedLanguageIndex = 1;
        Assert.Equal("en_US", pc.Text.Locale);
        Assert.Equal("Not connected to a network.", pc.Wizard.Home.NetworkText);
        Assert.StartsWith("Checking tool hz-unseal 1.0.0", pc.Wizard.Home.UnsealStatusText);
    }
}
