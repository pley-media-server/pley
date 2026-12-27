using System;
using System.Collections.Generic;
using System.Linq;
using Pley.Tv.Core.Ui;
using Pley.Tv.Tizen.Kit;
using Tizen.NUI;
using Tizen.NUI.BaseComponents;

namespace Pley.Tv.Tizen.Screens;

/// <summary>
/// The playlists page on TV (design spec §4.9; the Android app's TvPlaylistsScreen): "Playlists"
/// with New playlist at the right safe edge, then a grid of square covers (a mosaic of the first
/// four entries), five across, captioned with the title and "12 items · 3h 12m". Focus starts on
/// the first cover, or on New playlist when there are none, and comes back to the one opened.
/// </summary>
sealed class PlaylistsScreen : ShellPage
{
    const float HeaderHeight = PleyTv.ButtonHeight, GridTop = 28, MessageWidth = 520;

    readonly PlaylistsModel model;
    readonly IDisposable watch;
    readonly ButtonRow header = new ButtonRow();
    readonly View body = new View();
    readonly PlaylistCovers covers;
    readonly FocusGroup content = new FocusGroup(Axis.Column, "content");
    IReadOnlyList<PlaylistCard>? shown;

    public PlaylistsScreen(TvShell shell, PlaylistsModel model, Images images, KeyRepeatGate gate, Action<PageKey> go) : base(shell, new PageKey.Playlists(), "playlists")
    {
        this.model = model;
        var title = Text.Label(PlaylistText.PlaylistsTitle, PleyType.PageTitle, PleyColors.Fg, width: 480);
        title.Position = new Position(Ui.Dp(PleyTv.Gutter), Ui.Dp(PleyTv.SafeVertical + (HeaderHeight - PleyType.PageTitle.Line) / 2));
        View.Add(title);
        header.Add(new ButtonView(PlaylistText.New, ButtonKind.Pill, () => go(new NewPlaylistPage()), iconName: "plus"));
        header.Position = new Position(Ui.Dp(PleyTv.CanvasWidth - PleyTv.SafeHorizontal - header.WidthDp), Ui.Dp(PleyTv.SafeVertical));
        View.Add(header);
        var top = PleyTv.SafeVertical + HeaderHeight;
        body.Position = new Position(0, Ui.Dp(top));
        View.Add(body);
        covers = new PlaylistCovers(GridTop, PleyTv.CanvasHeight - top, Tree, images, gate, go, Shell.FocusRail);
        Group.Add(header.Group);
        Group.Add(content);
        // Left goes to the rail; Right stops at the edge.
        header.Group.Exit = d => d == Direction.Left ? Shell.FocusRail() : d == Direction.Right;
        watch = model.State.Watch(Show);
    }

    public override void Enter()
    {
        if (!Tree.Enter(content) && !Tree.Enter(Group)) Shell.FocusRail();
    }

    public override void Gone()
    {
        watch.Dispose();
        model.Dispose();
        // Not on the page while a message shows: it goes with the page otherwise.
        if (covers.GetParent() == null) covers.Dispose();
    }

    void Show(Loadable<IReadOnlyList<PlaylistCard>> state)
    {
        var list = state.Value;
        var hadFocus = Tree.Current != null && InPage(Tree.Current);
        if (PlaylistText.ShowsNew(state)) header.Show();
        else header.Hide();
        foreach (var child in header.Group.Children.OfType<FocusItem>()) child.Shown = PlaylistText.ShowsNew(state);
        if (list != null && shown != null && PlaylistCovers.Same(list, shown)) return;
        var wasLoading = shown == null;
        shown = list;
        var message = PlaylistText.PlaylistsMessage(state);
        if (message == null && list != null && covers.GetParent() != null)
        {
            covers.Set(list);
            if (Tree.Current == null) Enter();
            return;
        }

        // Let go only once focus is on what comes: what had it hears it leave.
        if (covers.GetParent() != null) body.Remove(covers);
        var old = body.Children.ToList();
        foreach (var child in old) body.Remove(child);
        content.Clear();
        if (message != null) Message(message, hadFocus);
        else if (list == null) body.Add(PlaylistCovers.Skeletons(GridTop));
        else
        {
            covers.Set(list);
            body.Add(covers);
            content.Add(covers.Group);
        }
        // New playlist keeps focus, unless it had it only while the covers loaded.
        var keepsNew = hadFocus && Tree.Current?.Parent == header.Group && !wasLoading && header.Group.CanTakeFocus;
        if (!keepsNew && (hadFocus || Tree.Current == null)) Enter();
        foreach (var child in old) child.Dispose();
    }

    bool InPage(FocusNode node)
    {
        for (var n = node.Parent; n != null; n = n.Parent)
            if (n == Group) return true;
        return false;
    }

    /// <summary>None yet: a heading and a sentence, 40 under the header; or a failure with Retry.</summary>
    void Message(LibraryMessage m, bool hadFocus)
    {
        var view = new View { Position = new Position(Ui.Dp(PleyTv.Gutter), Ui.Dp(40)) };
        var title = Text.Label(m.Title, PleyType.Section, PleyColors.Fg, width: PleyTv.CanvasWidth - PleyTv.Gutter - PleyTv.SafeHorizontal);
        view.Add(title);
        var words = PanelColumn.Lines(m.Body, PleyType.Body, PleyColors.Muted, m.ActionLabel == null ? PleyTv.CanvasWidth - PleyTv.Gutter - PleyTv.SafeHorizontal : MessageWidth, 3);
        words.PositionY = Ui.Dp(PleyType.Section.Line + 8);
        view.Add(words);
        body.Add(view);
        if (m.ActionLabel is { } action)
        {
            var row = new ButtonRow();
            row.Add(new ButtonView(action, ButtonKind.Pill, model.Retry, iconName: "refresh-cw"));
            row.PositionY = Ui.Dp(PleyType.Section.Line + 8 + 16) + words.SizeHeight;
            view.Add(row);
            row.Group.Exit = d => d == Direction.Left && Shell.FocusRail();
            content.Add(row.Group);
        }
        // With none, New playlist takes focus.
        else if (hadFocus || Tree.Current == null) Tree.Enter(header.Group);
    }
}

/// <summary>
/// A playlist's square art (the Android app's TvPlaylistArt; the web's PlaylistArt): a 2 by 2
/// mosaic of its first four entries' pictures, or its first entry's picture over the title's own
/// gradient (Pley's mark on it if the picture doesn't load, music's glyph or the logo's play cut out
/// of it; the caption or the row beside the cover names it), or, empty, its kind's glyph
/// (list-video or list-music) on a Surface3 to Surface2 gradient; with the tile's 1 dp hairline.
/// </summary>
sealed class PlaylistArtView : View
{
    public PlaylistArtView(PlaylistCard card, Images images, float size, float glyph = 48, float radius = PleyShape.TileRadius)
    {
        var w = Ui.Dp(size);
        Size = new Size(w, w);
        CornerRadius = Ui.Dp(radius);
        BackgroundColor = PleyColors.Surface2;
        ClippingMode = ClippingModeType.ClipChildren;
        var art = card.Artwork;
        if (art.Count >= 4)
        {
            var half = size / 2;
            for (var i = 0; i < 4; i++) Add(Picture(images, art[i], half, (i % 2) * half, (i / 2) * half));
        }
        else if (art.Count > 0)
        {
            var (from, to) = Placeholder.Colors(card.Title);
            var well = new View { Size = new Size(w, w), Background = Gradients.Diagonal(AvatarView.Rgb(from), AvatarView.Rgb(to)) };
            Add(well);
            Add(Picture(images, art[0], size, 0, 0, failed: () => Mark(well, size, card.MarkGlyph)));
        }
        else
        {
            var well = new View { Size = new Size(w, w), Background = Gradients.Diagonal(PleyColors.Surface3, PleyColors.Surface2) };
            var icon = Icons.Icon(card.Video ? "list-video" : "list-music", glyph, PleyColors.Subtle);
            icon.Position = new Position(Ui.Dp((size - glyph) / 2), Ui.Dp((size - glyph) / 2));
            well.Add(icon);
            Add(well);
        }
        Add(new View
        {
            Size = new Size(w, w),
            CornerRadius = Ui.Dp(radius),
            BackgroundColor = Color.Transparent,
            BorderlineWidth = Ui.Dp(1),
            BorderlineColor = PleyColors.TileHairline,
            BorderlineOffset = -1,
        });
    }

    /// <summary>Pley's mark on the cover's placeholder once its picture didn't load, <paramref name="glyph"/> cut out of it.</summary>
    static void Mark(View well, float size, string glyph)
    {
        var spot = Placeholder.Layout(size, size, missing: true, glyph);
        if (spot.Glyph == null) return;
        well.Add(Icons.PlaceholderMark(spot.Glyph, spot.MarkSide, (size - spot.MarkSide) / 2, spot.MarkTop));
    }

    /// <summary>
    /// One picture, <paramref name="size"/> square at (x, y), fading in once it has loaded;
    /// <paramref name="failed"/> hears that it didn't.
    /// </summary>
    ImageView Picture(Images images, string url, float size, float x, float y, Action? failed = null)
    {
        var px = Ui.Dp(size);
        var picture = new ImageView
        {
            Size = new Size(px, px),
            Position = new Position(Ui.Dp(x), Ui.Dp(y)),
            DesiredWidth = (int)px,
            DesiredHeight = (int)px,
            FittingMode = FittingModeType.ScaleToFill,
            Opacity = 0,
        };
        images.Load(new[] { url }, size, file =>
        {
            if (Disposed) return;
            if (file == null)
            {
                failed?.Invoke();
                return;
            }
            picture.ResourceUrl = file;
            var fade = new Animation(PleyMotion.ImageFadeMs);
            fade.AnimateTo(picture, "Opacity", 1f);
            fade.PlayHeld();
        });
        return picture;
    }
}
