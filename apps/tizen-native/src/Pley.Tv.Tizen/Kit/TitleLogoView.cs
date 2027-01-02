using System;
using System.Collections.Generic;
using System.Diagnostics;
using Pley.Tv.Core.Api;
using Pley.Tv.Core.Ui;
using Tizen.NUI;
using Tizen.NUI.BaseComponents;

namespace Pley.Tv.Tizen.Kit;

/// <summary>
/// A hero's title in its 72 dp box (Home's and a title's page; the Android app's TvTitleLogo): the
/// name in two lines at most, bottom-aligned, or the title's logo in its place, bottom-left
/// (<see cref="TitleLogo"/> sizes it). The slot is kept from the logo's shape while it loads, for up
/// to 400 ms; then the name shows until the logo comes, and cross-fades to it. A logo that can't be
/// had or drawn leaves the name at once, and isn't asked for again this session. Each hero draws a
/// view of its own, so the last title's logo never shows beside the next title.
/// </summary>
sealed class TitleLogoView : View
{
    /// <summary>Logos that couldn't be had or drawn: their titles show as text from then on.</summary>
    static readonly HashSet<string> Failed = new HashSet<string>();
    /// <summary>When each logo still loading was first asked for: a hero drawn again as its details come keeps the time it has waited.</summary>
    static readonly Dictionary<string, long> FirstAsked = new Dictionary<string, long>();
    const int AskedMost = 200;
    static readonly Stopwatch Clock = Stopwatch.StartNew();

    readonly TextLabel name;
    readonly string? url;
    readonly double? aspect;
    readonly bool reduceMotion;
    ImageView? logo;
    /// <summary>Held while it runs: a timer collected never ticks.</summary>
    Timer? wait;
    bool nameShown;
    bool cached;
    long asked;

    /// <param name="title">The title's name: the show's for a season or an episode, whose logo is the show's.</param>
    /// <param name="origin">The server's origin, for the logo's address.</param>
    /// <param name="grows">A name of two lines is shown whole, growing up out of the box (a title's page).</param>
    public TitleLogoView(Images images, string title, ItemSummary item, string origin, bool reduceMotion, bool grows = false)
    {
        this.reduceMotion = reduceMotion;
        aspect = item.LogoAspect;
        Size = new Size(Ui.Dp(TitleLogo.HeroWidth), Ui.Dp(TitleLogo.HeroHeight));
        name = Text.Label(title, PleyType.HeroTitle, PleyColors.Fg, maxLines: 2, width: TitleLogo.HeroWidth);
        name.VerticalAlignment = VerticalAlignment.Bottom;
        name.SizeHeight = Ui.Dp(TitleLogo.HeroHeight);
        if (grows)
        {
            var line = Text.LineHeight(PleyType.HeroTitle);
            name.SizeHeight = line * Math.Max(1, Math.Min(2, (float)Math.Round(name.GetHeightForWidth(Ui.Dp(TitleLogo.HeroWidth)) / line)));
            name.PositionY = Ui.Dp(TitleLogo.HeroHeight) - name.SizeHeight;
        }
        Add(name);
        url = TitleLogo.HeroAddress(item, origin, Ui.Scale, PleyColors.Now.Palette.Dark);
        if (url == null || Failed.Contains(url))
        {
            url = null;
            nameShown = true;
            return;
        }
        name.Opacity = 0;
        var file = images.Cached(url);
        if (file != null)
        {
            cached = true;
            Show(file);
            return;
        }
        var now = Clock.ElapsedMilliseconds;
        if (!FirstAsked.TryGetValue(url, out asked))
        {
            if (FirstAsked.Count >= AskedMost) FirstAsked.Clear();
            FirstAsked[url] = asked = now;
        }
        var left = TitleLogo.WaitMs - (now - asked);
        if (left <= 0) ShowName();
        else
        {
            wait = new Timer((uint)left);
            wait.Tick += (_, _) =>
            {
                wait = null;
                if (!Disposed && logo == null) ShowName();
                return false;
            };
            wait.Start();
        }
        string address = url;
        images.LoadAddress(address, f =>
        {
            // Answered, even for a view gone since: the next view has the file or asks again with a
            // wait of its own, rather than showing the name at once for a wait long over.
            FirstAsked.Remove(address);
            if (Disposed) return;
            if (f == null) Fail();
            else Show(f);
        });
    }

    /// <summary>The title's top in its box, in px: a label above it (why a featured title is there) sits 12 dp over it.</summary>
    public float TopPx => logo != null || !nameShown
        ? Ui.Dp(TitleLogo.HeroHeight - TitleLogo.Box(aspect ?? Natural(), TitleLogo.HeroWidth, TitleLogo.HeroHeight).H)
        : Ui.Dp(TitleLogo.HeroHeight) - Math.Min(Ui.Dp(TitleLogo.HeroHeight), name.GetHeightForWidth(Ui.Dp(TitleLogo.HeroWidth)));

    /// <summary>The height of the name, or of its logo's slot where that is taller, in px: the name may show until the logo comes.</summary>
    public float TallestPx => url == null
        ? name.SizeHeight
        : Math.Max(name.SizeHeight, Ui.Dp(TitleLogo.Box(aspect, TitleLogo.HeroWidth, TitleLogo.HeroHeight).H));

    /// <summary>Called when <see cref="TopPx"/> changes: the name took the slot, or the logo the name's place.</summary>
    public Action? Moved { get; set; }

    void ShowName()
    {
        if (nameShown) return;
        nameShown = true;
        name.Opacity = 1;
        Moved?.Invoke();
    }

    void Fail()
    {
        if (url != null) Failed.Add(url);
        wait?.Stop();
        wait = null;
        if (logo != null)
        {
            Remove(logo);
            logo.Dispose();
            logo = null;
        }
        if (nameShown) Moved?.Invoke();
        else ShowName();
    }

    /// <summary>The logo's own width ÷ height once drawn, for one the server hadn't measured; null until then.</summary>
    double? Natural()
    {
        if (logo == null || logo.LoadingStatus != ImageView.LoadingStatusType.Ready) return null;
        var size = logo.NaturalSize2D;
        return size.Width > 0 && size.Height > 0 ? (double)size.Width / size.Height : null;
    }

    void Place()
    {
        if (logo == null) return;
        var (w, h) = TitleLogo.Box(aspect ?? Natural(), TitleLogo.HeroWidth, TitleLogo.HeroHeight);
        logo.Size = new Size(Ui.Dp(w), Ui.Dp(h));
        logo.Position = new Position(0, Ui.Dp(TitleLogo.HeroHeight - h));
    }

    /// <summary>The logo, once NUI has it ready: at once when it was on the TV already, else faded in, or cross-faded with the name.</summary>
    void Show(string file)
    {
        var picture = logo = new ImageView { Opacity = 0 };
        Place();
        picture.ResourceReady += (_, _) =>
        {
            if (Disposed || logo != picture) return;
            if (picture.LoadingStatus != ImageView.LoadingStatusType.Ready)
            {
                Fail();
                return;
            }
            wait?.Stop();
            wait = null;
            Place();
            var (fadeMs, fromText) = TitleLogo.Arrival(cached, Clock.ElapsedMilliseconds - asked, reduceMotion);
            var crossFade = fromText && nameShown;
            nameShown = false;
            Moved?.Invoke();
            if (fadeMs == 0)
            {
                picture.Opacity = 1;
                name.Opacity = 0;
                return;
            }
            var fade = new Animation(fadeMs);
            fade.AnimateTo(picture, "Opacity", 1f);
            if (crossFade) fade.AnimateTo(name, "Opacity", 0f);
            else name.Opacity = 0;
            Profile.Slowed(fade);
            fade.PlayHeld();
        };
        picture.ResourceUrl = file;
        Add(picture);
    }
}
