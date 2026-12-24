using System;
using Pley.Tv.Core.Api;

namespace Pley.Tv.Core.Ui;

/// <summary>
/// A movie's or show's title drawn as its logo, in place of its name on Home's hero and the title's
/// page, as every app draws it. The rules are the web TV app's (packages/tv's TitleLogo), pinned for
/// both by packages/tv/test/fixtures/title-logo.json.
/// </summary>
public static class TitleLogo
{
    /// <summary>The slot a logo not measured yet takes, as width ÷ height.</summary>
    public const double FallbackAspect = 3;
    const double MinAspect = 0.8, MaxAspect = 8;
    /// <summary>How long the slot stays empty for a logo before the title's text shows.</summary>
    public const int WaitMs = 400;
    /// <summary>A logo in by then fades in over the empty slot.</summary>
    public const int FadeMs = 150;
    /// <summary>A logo later than that cross-fades with the text.</summary>
    public const int CrossFadeMs = 200;
    /// <summary>The TV heroes' title box (Home's and a title's page), in dp: the 72 dp the name's two lines sit in.</summary>
    public const float HeroWidth = 464, HeroHeight = 72;

    static bool Known(double? aspect) => aspect is double a && !double.IsNaN(a) && !double.IsInfinity(a) && a > 0;

    /// <summary>A logo's width ÷ height as it is drawn: unmeasured is 3:1, and nothing is narrower than 0.8 or wider than 8.</summary>
    public static double Aspect(double? aspect) => Math.Min(MaxAspect, Math.Max(MinAspect, Known(aspect) ? aspect!.Value : FallbackAspect));

    /// <summary>
    /// A logo's size in a <paramref name="maxW"/> × <paramref name="maxH"/> box, whole units: as wide
    /// as the box's area allows at half of it, so a square emblem and a wide wordmark weigh about the
    /// same, never wider or taller than the box.
    /// </summary>
    public static (int W, int H) Box(double? aspect, double maxW, double maxH)
    {
        var a = Aspect(aspect);
        var w = Math.Min(Math.Min(maxW, maxH * a), Math.Sqrt(0.5 * maxW * maxH * a));
        return ((int)Math.Round(w, MidpointRounding.AwayFromZero), (int)Math.Round(w / a, MidpointRounding.AwayFromZero));
    }

    /// <summary>The width a logo is asked for at, in the box's units: as drawn, or the box's whole width while its shape isn't known.</summary>
    public static int AskWidth(double? aspect, double maxW, double maxH) => Known(aspect) ? Box(aspect, maxW, maxH).W : (int)Math.Ceiling(maxW);

    /// <summary>A logo's address for a picture <paramref name="px"/> wide, drawn on a dark or a light screen (the server turns one that would vanish around).</summary>
    public static string Address(string logoUrl, int px, bool dark) => Artwork.Sized(logoUrl, px) + "&on=" + (dark ? "dark" : "light");

    /// <summary>
    /// The full address of <paramref name="item"/>'s logo in the TV heroes' box, at
    /// <paramref name="pxPerDp"/> pixels a dp, on the server at <paramref name="origin"/>; null without one.
    /// </summary>
    public static string? HeroAddress(ItemSummary item, string origin, float pxPerDp, bool dark)
    {
        if (string.IsNullOrEmpty(item.LogoUrl)) return null;
        var px = (int)Math.Ceiling(AskWidth(item.LogoAspect, HeroWidth, HeroHeight) * pxPerDp);
        return Artwork.Absolute(Address(item.LogoUrl!, px, dark), origin);
    }

    /// <summary>
    /// How a logo comes in, <paramref name="ms"/> after it was asked for: one in memory at once; one in
    /// before the text showed fades in alone, a later one cross-fades with the text; at once with less motion.
    /// </summary>
    public static (int FadeMs, bool FromText) Arrival(bool cached, long ms, bool reduced)
    {
        if (cached) return (0, false);
        var fromText = ms >= WaitMs;
        return (reduced ? 0 : fromText ? CrossFadeMs : FadeMs, fromText);
    }
}
