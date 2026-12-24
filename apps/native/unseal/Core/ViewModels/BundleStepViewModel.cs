using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Services;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>Who one bundle item is sealed to, compared with the chosen key.</summary>
public enum ItemKeyMatch
{
    /// <summary>Sealed to the chosen key's encryption subkey: it opens with it.</summary>
    ThisKey,

    /// <summary>Sealed to another key (or not a sealed value hz-unseal could read): the chosen key cannot open it.</summary>
    OtherKey,

    /// <summary>Sealed to a classical key before the post-quantum reset: hz-unseal cannot open it at all.</summary>
    Classical,
}

/// <summary>One item of the bundle: what it is (from the signed manifest) and whether the chosen key opens it.</summary>
public sealed partial class BundleItemRow : ObservableObject
{
    private readonly UnsealText _text;

    public BundleItemRow(UnsealText text, BundleInfoItem item, IReadOnlyCollection<string> keyIds)
    {
        _text = text ?? throw new ArgumentNullException(nameof(text));
        Item = item ?? throw new ArgumentNullException(nameof(item));
        Match = MatchOf(item, keyIds);
    }

    public BundleInfoItem Item { get; }

    public ItemKeyMatch Match { get; }

    public bool OpensWithThisKey => Match == ItemKeyMatch.ThisKey;

    public string PositionText => Item.Position.ToString(_text.Culture);

    public string KindText => _text.ForCode("unseal.item.kind.", Item.Kind);

    public string TargetText => _text.ForCode("unseal.item.target.", Item.TargetType) + " " + Item.TargetId;

    /// <summary>"Sealed to: this key" (or another key, or a key from before the reset).</summary>
    public string MatchText => Match switch
    {
        ItemKeyMatch.ThisKey => _text.BundleKeyMatch,
        ItemKeyMatch.Classical => _text.BundleKeyClassical,
        _ => _text.BundleKeyOther,
    };

    public string EncryptedToText => _text.BundleEncryptedTo + ": " + MatchText;

    public string AccessibleText => _text.Format(UnsealKeys.ItemAccessible,
        ("position", PositionText), ("kind", KindText), ("target", TargetText), ("status", EncryptedToText));

    public void Refresh() => OnPropertyChanged(string.Empty);

    /// <summary>
    /// The chosen key opens an item hz-unseal could read, sealed after the reset, that names one of the key's encryption
    /// subkeys (hz-unseal makes the same comparison before it asks for the passphrase).
    /// </summary>
    internal static ItemKeyMatch MatchOf(BundleInfoItem item, IReadOnlyCollection<string> keyIds)
    {
        if (item.SealedClassical)
        {
            return ItemKeyMatch.Classical;
        }
        var opens = item.Readable
            && item.EncryptedTo.Any(to => to.PostQuantum && keyIds.Any(id => string.Equals(to.KeyId, id.Trim(), StringComparison.OrdinalIgnoreCase)));
        return opens ? ItemKeyMatch.ThisKey : ItemKeyMatch.OtherKey;
    }
}

/// <summary>
/// Step 2 of a bundle: hz-unseal checks the bundle (<c>bundle-info</c>: the server stamp over its manifest, exactly the
/// listed sealed values) and says who each item is sealed to. Nothing is opened here and no passphrase is asked for: the
/// check step opens every item in memory. A bundle with an item the chosen key cannot open goes no further.
/// </summary>
public sealed partial class BundleStepViewModel : ObservableObject
{
    private readonly UnsealText _text;
    private readonly SessionContext _context;
    private readonly IUnsealPickers _pickers;
    private readonly UnsealCli _cli;

    public BundleStepViewModel(UnsealText text, SessionContext context, IUnsealPickers pickers, UnsealCli cli)
    {
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _context = context ?? throw new ArgumentNullException(nameof(context));
        _pickers = pickers ?? throw new ArgumentNullException(nameof(pickers));
        _cli = cli ?? throw new ArgumentNullException(nameof(cli));
        PickBundleCommand = new AsyncRelayCommand(PickBundleAsync, () => !IsBusy);
        _context.KeyChanged += (_, _) => Reset();
        // Another stamp: the bundle is checked again.
        _context.BundleChanged += (_, _) =>
        {
            if (_context.Current?.Bundle is null)
            {
                Reset();
            }
        };
        _text.LocaleChanged += (_, _) =>
        {
            foreach (var row in Items)
            {
                row.Refresh();
            }
            OnPropertyChanged(string.Empty);
        };
    }

    public IAsyncRelayCommand PickBundleCommand { get; }

    public ObservableCollection<BundleItemRow> Items { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsIdle), nameof(CanContinue))]
    public partial bool IsBusy { get; private set; }

    public bool IsIdle => !IsBusy;

    [ObservableProperty]
    public partial string BusyText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string? BundleFile { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasBundle), nameof(Agency), nameof(DocumentNumber), nameof(Ground), nameof(CreatedAt),
        nameof(SignedAt), nameof(ItemCount), nameof(ClassicalCount), nameof(OtherKeyCount), nameof(CanContinue), nameof(PickBundleText))]
    public partial BundleInfoResult? Info { get; private set; }

    [ObservableProperty]
    public partial Notice? Notice { get; private set; }

    public bool HasBundle => Info is not null;

    public string Agency => Info is not { } bundle ? Display.None : bundle.Request.IsOwnRecords ? _text.BundleSelf : bundle.Request.Agency;

    public string DocumentNumber => Info?.Request.DocumentNumber ?? Display.None;

    /// <summary>The ground in words (<c>disclosureDoc.ground.*</c>, the same words the documents use).</summary>
    public string Ground => Info is { } bundle ? _text.ForCode("disclosureDoc.ground.", bundle.Request.Ground) : Display.None;

    public string CreatedAt => Display.Time(Info?.Request.CreatedAt);

    public string SignedAt => Display.Time(Info?.SignedAt);

    public string ItemCount => _text.Format(UnsealKeys.BundleItemCount, ("count", Info?.Items.Count ?? 0));

    /// <summary>Items sealed before the post-quantum reset: hz-unseal cannot open them, so the bundle cannot be finished here.</summary>
    public int ClassicalCount => Items.Count(row => row.Match == ItemKeyMatch.Classical);

    /// <summary>Items sealed to another key than the chosen one.</summary>
    public int OtherKeyCount => Items.Count(row => row.Match == ItemKeyMatch.OtherKey);

    /// <summary>A checked bundle whose every item opens with the chosen key, and nothing running.</summary>
    public bool CanContinue => HasBundle && !IsBusy && Items.Count > 0 && Items.All(row => row.OpensWithThisKey);

    public string PickBundleText => HasBundle ? _text.KeyChange : _text.BundlePick;

    partial void OnIsBusyChanged(bool value) => PickBundleCommand.NotifyCanExecuteChanged();

    /// <summary>The key ids of every encryption subkey <c>key-info</c> listed, else the one it named.</summary>
    internal static IReadOnlyCollection<string> KeyIdsOf(SecretKeyInfo? key)
    {
        if (key is null)
        {
            return [];
        }
        var ids = key.Subkeys.Select(subkey => subkey.KeyId).Append(key.EncryptionKeyId)
            .Where(id => !string.IsNullOrWhiteSpace(id))
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToList();
        return ids;
    }

    public void Reset()
    {
        Items.Clear();
        BundleFile = null;
        Info = null;
        Notice = null;
    }

    private async Task PickBundleAsync()
    {
        if (_context.Current is not { } session || _context.SignerFile is not { } signer)
        {
            return;
        }
        var file = await _pickers.PickFileAsync(PickedFile.Bundle);
        if (file is null)
        {
            return;
        }
        IsBusy = true;
        BusyText = _text.BundleChecking;
        try
        {
            Reset();
            session.Bundle = null;
            session.BundleFile = null;
            // Whatever the check step holds belongs to the earlier bundle.
            _context.OnBundleChanged();
            var result = await _cli.BundleInfoAsync(file, signer);
            if (!result.IsSuccess)
            {
                Notice = Notices.For(_text, result);
                return;
            }
            var info = result.Value!;
            session.BundleFile = file;
            session.Bundle = info;
            // Every encryption subkey of the chosen key (hz-unseal opens an item sealed to any of them).
            var keyIds = KeyIdsOf(session.Key);
            foreach (var item in info.Items.OrderBy(item => item.Position))
            {
                Items.Add(new BundleItemRow(_text, item, keyIds));
            }
            BundleFile = file;
            Info = info;
            Notice = ClassicalCount > 0
                ? new Notice(NoticeSeverity.Error, _text.Format(UnsealKeys.BundleSealedClassical, ("count", ClassicalCount)))
                : OtherKeyCount > 0
                    ? new Notice(NoticeSeverity.Warning, _text.Format(UnsealKeys.BundleNeedsOtherKey, ("count", OtherKeyCount)))
                    : new Notice(NoticeSeverity.Success, _text.BundleVerified);
        }
        finally
        {
            IsBusy = false;
            BusyText = string.Empty;
        }
    }
}
