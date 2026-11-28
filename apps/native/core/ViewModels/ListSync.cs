using System.Collections.ObjectModel;

namespace Hz46.Core.ViewModels;

/// <summary>
/// Brings a list a screen shows to fresh data in place, instead of clearing and refilling it. An item whose data has not
/// changed stays the same object, so the screen keeps the element showing it, and keyboard focus on it, through the
/// refreshes that F5 and live events trigger; a refill made every element new and dropped the focus.
/// </summary>
public static class ListSync
{
    /// <summary>
    /// Makes <paramref name="items"/> match <paramref name="sources"/> (same keys, same order): items whose key is gone
    /// are removed, new ones created where the source lists them, moved ones moved, and an item that
    /// <paramref name="isCurrent"/> says is out of date is replaced in place (without it, an item with the same key is
    /// kept as it is).
    /// </summary>
    public static void Sync<TItem, TSource>(ObservableCollection<TItem> items, IReadOnlyList<TSource> sources,
        Func<TItem, string> itemKey, Func<TSource, string> sourceKey, Func<TSource, TItem> create,
        Func<TItem, TSource, bool>? isCurrent = null)
    {
        ArgumentNullException.ThrowIfNull(items);
        ArgumentNullException.ThrowIfNull(sources);
        var keys = new HashSet<string>(sources.Select(sourceKey), StringComparer.Ordinal);
        for (var i = items.Count - 1; i >= 0; i--)
        {
            if (!keys.Contains(itemKey(items[i])))
            {
                items.RemoveAt(i);
            }
        }
        for (var i = 0; i < sources.Count; i++)
        {
            var key = sourceKey(sources[i]);
            var existing = -1;
            for (var j = i; j < items.Count; j++)
            {
                if (string.Equals(itemKey(items[j]), key, StringComparison.Ordinal))
                {
                    existing = j;
                    break;
                }
            }
            if (existing < 0)
            {
                items.Insert(i, create(sources[i]));
                continue;
            }
            if (existing > i)
            {
                items.Move(existing, i);
            }
            if (isCurrent is not null && !isCurrent(items[i], sources[i]))
            {
                items[i] = create(sources[i]);
            }
        }
        // A key listed twice once (a glitch) left a second item for it; the removal pass above keeps that item while the
        // key is still listed, so trim whatever the sources no longer reach.
        while (items.Count > sources.Count)
        {
            items.RemoveAt(items.Count - 1);
        }
    }
}
