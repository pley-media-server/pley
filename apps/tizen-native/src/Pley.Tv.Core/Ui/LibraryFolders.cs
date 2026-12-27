using System;
using System.Collections.Generic;
using System.Linq;
using Pley.Tv.Core.Api;

namespace Pley.Tv.Core.Ui;

/// <summary>
/// Where a mixed library's Folders tab is (the Android app's FolderTrail): the folders opened one
/// in another, the outermost first, none at the library's top. Their keys are the server's own;
/// the app opens the ones it was given and makes none.
/// </summary>
/// <param name="From">The key of the folder just gone up from, which the tab comes back to; null in a folder just opened.</param>
public sealed record FolderTrail(IReadOnlyList<LibraryFolder> Open, string? From = null)
{
    public static readonly FolderTrail Start = new FolderTrail(Array.Empty<LibraryFolder>());

    /// <summary>The folder shown, as the server knows it; null at the library's top.</summary>
    public string? Key => Open.Count > 0 ? Open[Open.Count - 1].Key : null;

    public bool Top => Open.Count == 0;

    /// <summary>
    /// Where the tab is, in words: "Nature / Oceans". A key starts with which of the library's own
    /// folders it is in, which is no name: one of those is called by its own.
    /// </summary>
    public string Path
    {
        get
        {
            if (Top) return "";
            var shown = Open[Open.Count - 1];
            var path = string.Join(" / ", shown.Key.Split('/').Skip(1));
            return path.Length > 0 ? path : shown.Name;
        }
    }

    public FolderTrail Into(LibraryFolder folder) => new FolderTrail(Open.Append(folder).ToList());

    /// <summary>Up a folder, to the one it came from; null at the top, where Back does what it does on the other tabs.</summary>
    public FolderTrail? Up() => Top ? null : new FolderTrail(Open.Take(Open.Count - 1).ToList(), Key);
}

/// <summary>
/// What a folder shows, a cell each: its folders first, then its titles, as far as they are read
/// (<paramref name="More"/>: the server has further ones). The Android app's FolderCells.
/// </summary>
public sealed record FolderCells(IReadOnlyList<LibraryFolder> Folders, GridCells Titles, bool More)
{
    /// <summary>Cells before the end at which the next page is asked for: some rows ahead of the grid.</summary>
    public const int Ahead = 40;

    public int Size => Folders.Count + Titles.Total;

    /// <summary>The folder at <paramref name="position"/>; null where a title is.</summary>
    public LibraryFolder? FolderAt(int position) => position >= 0 && position < Folders.Count ? Folders[position] : null;

    /// <summary>The title at <paramref name="position"/>; null where a folder is.</summary>
    public TileModel? TitleAt(int position) => Titles[position - Folders.Count];

    /// <summary>The cell the folder opens on: the folder gone up from (<see cref="FolderTrail.From"/>), else the first.</summary>
    public int Landing(FolderTrail trail)
    {
        for (var i = 0; i < Folders.Count; i++)
            if (Folders[i].Key == trail.From) return i;
        return 0;
    }

    /// <summary>The end is near enough to <paramref name="position"/>, where focus is, for the next page to be read.</summary>
    public bool WantsMore(int position) => More && position >= Size - Ahead;
}

/// <summary>The Folders tab: where it is, and what is there.</summary>
/// <param name="MoreFailed">The next page didn't come: it waits for Retry, rather than be asked for at each move.</param>
public sealed record FoldersView(FolderTrail Trail, Loadable<FolderCells> Cells, bool MoreFailed = false)
{
    public FoldersView() : this(FolderTrail.Start, new Loadable<FolderCells>.Loading())
    {
    }

    /// <summary>
    /// The positions a grid of <paramref name="columns"/> has for the folder: its cells, and after
    /// them wells to the end of their row while more is to come, or Retry (<see cref="RetryAt"/>)
    /// once a page didn't come. Null while nothing is read.
    /// </summary>
    public int? Positions(int columns) => Cells.Value is not { } cells ? null
        : MoreFailed ? cells.Size + 1
        : cells.More ? (cells.Size / columns + 1) * columns
        : cells.Size;

    /// <summary>Whether <paramref name="position"/> is Retry's, after the last cell.</summary>
    public bool RetryAt(int position) => MoreFailed && position == Cells.Value?.Size;
}

/// <summary>
/// One folder of a mixed library, read a page at a time into one list: the first page as it opens,
/// the next ones as the grid nears the end of what is there. Read again (the library changed), it
/// goes as far as it was read, and shows what it had until all of that has come.
/// </summary>
internal sealed class FolderListing
{
    readonly ILibrarySource source;
    readonly long libraryId;
    readonly string? key;
    readonly IScheduler scheduler;
    readonly Action changed;
    int asks;
    bool loading, readingMore;

    public FolderListing(ILibrarySource source, long libraryId, string? key, IScheduler scheduler, Action changed)
    {
        this.source = source;
        this.libraryId = libraryId;
        this.key = key;
        this.scheduler = scheduler;
        this.changed = changed;
    }

    public Loadable<FolderPage> State { get; private set; } = new Loadable<FolderPage>.Loading();

    public bool MoreFailed { get; private set; }

    /// <summary>The library changed while a folder further in showed: read again when this one does.</summary>
    public bool Stale { get; set; }

    /// <summary>Reads the folder from its start, or again.</summary>
    public void Load()
    {
        Stale = false;
        // The page on its way is read with the rest.
        var until = State.Value is { } shown ? SizeOf(shown) + (readingMore ? 1 : 0) : 0;
        readingMore = false;
        loading = true;
        Read(null, until, ++asks);
    }

    /// <summary>Reads the next page, or again after one that didn't come.</summary>
    public void More()
    {
        if (loading || readingMore || State.Value is not { More: true } shown) return;
        readingMore = true;
        var again = MoreFailed;
        MoreFailed = false;
        var at = asks;
        Plays.When(scheduler, () => source.Folder(libraryId, key, SizeOf(shown)), page =>
        {
            if (at != asks) return;
            readingMore = false;
            Set(new Loadable<FolderPage>.Ready(Joined(shown, page)));
        }, _ =>
        {
            if (at != asks) return;
            readingMore = false;
            MoreFailed = true;
            changed();
        });
        if (again) changed();
    }

    /// <summary>Answers still on their way are dropped.</summary>
    public void Drop()
    {
        asks++;
        loading = readingMore = false;
    }

    /// <summary>
    /// <paramref name="page"/> after what was read before it. A list that moved between the two
    /// (a title added meanwhile) repeats some of it, which is left out; a page with nothing new is
    /// the last, whatever it says.
    /// </summary>
    internal static FolderPage Joined(FolderPage? before, FolderPage page)
    {
        var folders = before?.Folders ?? Array.Empty<LibraryFolder>();
        var items = before?.Items ?? Array.Empty<ItemSummary>();
        var keys = new HashSet<string>(folders.Select(f => f.Key));
        var ids = new HashSet<long>(items.Select(i => i.Id));
        var newFolders = page.Folders.Where(f => keys.Add(f.Key)).ToList();
        var newItems = page.Items.Where(i => ids.Add(i.Id)).ToList();
        return new FolderPage
        {
            Folders = folders.Concat(newFolders).ToList(),
            Items = items.Concat(newItems).ToList(),
            More = page.More && newFolders.Count + newItems.Count > 0,
        };
    }

    /// <summary>How many folders and titles are read: where the next page starts.</summary>
    internal static int SizeOf(FolderPage? page) => page == null ? 0 : page.Folders.Count + page.Items.Count;

    /// <summary>The pages after <paramref name="read"/>, up to <paramref name="until"/> cells or the folder's end.</summary>
    void Read(FolderPage? read, int until, int at)
    {
        Plays.When(scheduler, () => source.Folder(libraryId, key, SizeOf(read)), page =>
        {
            if (at != asks) return;
            var now = Joined(read, page);
            if (now.More && SizeOf(now) < until)
            {
                Read(now, until, at);
                return;
            }
            loading = false;
            MoreFailed = false;
            Set(new Loadable<FolderPage>.Ready(now));
        }, e =>
        {
            if (at != asks) return;
            loading = false;
            Set(new Loadable<FolderPage>.Failed(e, State.Value));
        });
    }

    void Set(Loadable<FolderPage> state)
    {
        State = state;
        changed();
    }
}
