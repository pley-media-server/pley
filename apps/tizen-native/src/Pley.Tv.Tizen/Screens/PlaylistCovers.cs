using System;
using System.Collections.Generic;
using System.Linq;
using Pley.Tv.Core.Ui;
using Pley.Tv.Tizen.Kit;
using Tizen.NUI;
using Tizen.NUI.BaseComponents;

namespace Pley.Tv.Tizen.Screens;

/// <summary>
/// Playlists' square covers, five across, captioned with the title and "12 items · 3h 12m" (the
/// Android app's TvPlaylistsGrid): on their page, and on a mixed library's Playlists tab. OK opens a
/// playlist; coming back to the covers lands on the one opened.
/// </summary>
sealed class PlaylistCovers : View
{
    const int Columns = PlaylistRules.Columns;
    const float RowGap = 22;

    readonly float top;
    readonly float height;
    readonly FocusTree tree;
    readonly Images images;
    readonly KeyRepeatGate gate;
    readonly Action<PageKey> go;
    readonly View covers = new View();
    IReadOnlyList<PlaylistCard> shown = Array.Empty<PlaylistCard>();
    string? lastCover;
    float scroll;

    /// <param name="top">The first row's top in the view, in dp: room above it for the focused cover's growth and ring.</param>
    /// <param name="height">The view's height in dp, which the covers scroll in.</param>
    /// <param name="toRail">Left from the first column.</param>
    public PlaylistCovers(float top, float height, FocusTree tree, Images images, KeyRepeatGate gate, Action<PageKey> go, Func<bool> toRail)
    {
        this.top = top;
        this.height = height;
        this.tree = tree;
        this.images = images;
        this.gate = gate;
        this.go = go;
        Size = new Size(Ui.Dp(PleyTv.CanvasWidth), Ui.Dp(height));
        ClippingMode = ClippingModeType.ClipChildren;
        covers.PositionY = Ui.Dp(top);
        Add(covers);
        Group.Exit = d => d switch
        {
            Direction.Left => Scrolling.Left(gate, toRail),
            Direction.Right => true,
            // A held Up stays in the covers: what is above them takes a press of its own.
            Direction.Up => gate.Holding,
            _ => false,
        };
        Group.ChildFocused += i =>
        {
            if (i < shown.Count) lastCover = Key(shown[i]);
            Reveal(i / Columns);
        };
    }

    public FocusGroup Group { get; } = new FocusGroup(Axis.Grid, "playlists") { Columns = Columns };

    static float Pitch => TileKind.Square.Height + PleyTv.TilesToCaption + PleyTv.CaptionHeight + RowGap;

    /// <summary>What a cover's focus item is called, to find it again when the covers are drawn again.</summary>
    static string Key(PlaylistCard card) => "playlist/" + card.Id;

    /// <summary>
    /// Shows <paramref name="list"/>. Focus on a cover stays on it, or goes to the first once it is
    /// gone; without focus, coming back lands on the cover opened last.
    /// </summary>
    public void Set(IReadOnlyList<PlaylistCard> list)
    {
        if (Group.Children.Count > 0 && Same(list, shown)) return;
        var hadFocus = tree.Current != null && tree.Current.Parent == Group;
        var back = hadFocus ? tree.Current!.Name : lastCover;
        shown = list;
        // Let go only once focus is on the new covers: the one with focus hears it leave.
        var old = covers.Children.ToList();
        foreach (var child in old) covers.Remove(child);
        Group.Clear();
        scroll = 0;
        covers.PositionY = Ui.Dp(top);
        for (var i = 0; i < list.Count; i++)
        {
            var card = list[i];
            var cover = new CoverTile(card, images);
            cover.Position = new Position(Ui.Dp(PleyTv.Gutter + i % Columns * (TileKind.Square.Width + PleyTv.TileGap)), Ui.Dp(i / Columns * Pitch));
            cover.Item.Selected = () => go(new PageKey.Playlist(card.Id));
            covers.Add(cover);
            Group.Add(cover.Item);
        }
        for (var i = 0; i < list.Count; i++)
            if (Key(list[i]) == back) Group.RememberChild(i);
        if (hadFocus) tree.Enter(Group);
        foreach (var child in old) child.Dispose();
    }

    /// <summary>Whether the covers would look the same: a refresh that changed nothing keeps them.</summary>
    public static bool Same(IReadOnlyList<PlaylistCard> a, IReadOnlyList<PlaylistCard> b) =>
        a.Count == b.Count && a.Zip(b, (x, y) => x.Id == y.Id && x.Title == y.Title && x.Caption == y.Caption && x.Video == y.Video && x.Artwork.SequenceEqual(y.Artwork)).All(same => same);

    /// <summary>Keeps the focused cover's row in view, with the grid's padding above and below.</summary>
    void Reveal(int row)
    {
        var rowTop = row * Pitch;
        // The caption's bottom, and room for the next row's ring to peek in.
        var bottom = top + rowTop + Pitch;
        var target = scroll;
        if (rowTop < target) target = rowTop;
        else if (bottom > target + height) target = bottom - height;
        if (target == scroll) return;
        scroll = target;
        var move = Scrolling.Glide(gate);
        move.AnimateTo(covers, "PositionY", Ui.Dp(top - scroll));
        move.PlayHeld();
    }

    /// <summary>One still row of covers where the first one goes, while nothing is known.</summary>
    /// <param name="top">The row's top in the view it is put in, in dp.</param>
    public static View Skeletons(float top)
    {
        var row = new View { PositionY = Ui.Dp(top) };
        var size = TileKind.Square.Width;
        for (var i = 0; i < Columns; i++)
        {
            var x = PleyTv.Gutter + i * (size + PleyTv.TileGap);
            row.Add(new View { Position = new Position(Ui.Dp(x), 0), Size = new Size(Ui.Dp(size), Ui.Dp(size)), CornerRadius = Ui.Dp(PleyShape.TileRadius), BackgroundColor = PleyColors.Surface2 });
            var caption = size + PleyTv.TilesToCaption;
            row.Add(new View { Position = new Position(Ui.Dp(x), Ui.Dp(caption + 3)), Size = new Size(Ui.Dp(size * 0.6f), Ui.Dp(12)), CornerRadius = Ui.Dp(PleyShape.BadgeRadius), BackgroundColor = PleyColors.Surface2 });
            row.Add(new View { Position = new Position(Ui.Dp(x), Ui.Dp(caption + 23)), Size = new Size(Ui.Dp(size * 0.35f), Ui.Dp(12)), CornerRadius = Ui.Dp(PleyShape.BadgeRadius), BackgroundColor = PleyColors.Surface2 });
        }
        return row;
    }

    /// <summary>
    /// A playlist's cover in the grid (the Android app's TvTileFrame around TvPlaylistArt): the
    /// square art, and its title and "12 items · 3h 12m · Smart" under it. Focused, the art grows
    /// to 1.08 with the accent ring and the title turns bold.
    /// </summary>
    sealed class CoverTile : View
    {
        readonly View frame;
        readonly View ring;
        readonly TextLabel title;
        Animation? focusAnimation;

        public CoverTile(PlaylistCard card, Images images)
        {
            var size = TileKind.Square.Width;
            var w = Ui.Dp(size);
            Size = new Size(w, Ui.Dp(size + PleyTv.TilesToCaption + PleyTv.CaptionHeight));
            Item = new FocusItem(Key(card));
            frame = new View { Size = new Size(w, w), PivotPoint = global::Tizen.NUI.PivotPoint.Center, PositionUsesPivotPoint = false };
            var reach = Ui.Dp(PleyShape.RingOffset + PleyShape.RingStroke / 2);
            ring = new View
            {
                Size = new Size(w + 2 * reach, w + 2 * reach),
                Position = new Position(-reach, -reach),
                BackgroundColor = Color.Transparent,
                BorderlineWidth = Ui.Dp(PleyShape.RingStroke),
                BorderlineColor = PleyColors.AccentBright,
                BorderlineOffset = -1f,
                CornerRadius = Ui.Dp(PleyShape.TileRadius) + reach,
                Opacity = 0,
            };
            frame.Add(ring);
            frame.Add(new PlaylistArtView(card, images, size));
            Add(frame);
            var captionTop = Ui.Dp(size + PleyTv.TilesToCaption);
            title = Text.Label(card.Title, PleyType.Caption, PleyColors.Fg, width: size);
            title.PositionY = captionTop;
            Add(title);
            if (card.Caption.Length > 0)
            {
                var line = Text.Label(card.Caption, PleyType.Caption, PleyColors.Muted, width: size);
                line.PositionY = captionTop + Ui.Dp(PleyType.Caption.Line);
                Add(line);
            }
            Item.FocusChanged += Look;
        }

        public FocusItem Item { get; }

        void Look(bool on)
        {
            // Let go already: a focus change can still reach it on its way to the view in its place.
            if (Disposed) return;
            if (on) RaiseToTop();
            title.FontStyle = Text.Weight(on ? PleyType.Bold : PleyType.Caption.Weight);
            var scale = on ? PleyShape.TileScale : 1f;
            focusAnimation?.Stop();
            focusAnimation = new Animation(on ? PleyMotion.FocusMs : PleyMotion.UnfocusMs)
            {
                DefaultAlphaFunction = new AlphaFunction(on ? AlphaFunction.BuiltinFunctions.EaseOut : AlphaFunction.BuiltinFunctions.EaseIn),
            };
            focusAnimation.AnimateTo(frame, "Scale", new Vector3(scale, scale, 1));
            focusAnimation.AnimateTo(ring, "Opacity", on ? 1f : 0f);
            focusAnimation.Play();
        }

        protected override void Dispose(DisposeTypes type)
        {
            if (Disposed) return;
            Item.FocusChanged -= Look;
            // Only when disposed by the app: collected, the animation may have gone first (Kit/Held.cs).
            if (type == DisposeTypes.Explicit) focusAnimation?.Stop();
            base.Dispose(type);
        }
    }
}
