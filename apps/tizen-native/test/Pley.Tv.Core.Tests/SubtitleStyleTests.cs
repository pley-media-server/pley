using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Threading.Tasks;
using Pley.Tv.Core.Api;
using Pley.Tv.Core.Net;
using Pley.Tv.Core.Player;
using Xunit;

namespace Pley.Tv.Core.Tests;

/// <summary>The subtitles' look as the Style panel and Settings step it: its brightness's colour and words.</summary>
[Collection(LanguageShown.Name)]
public sealed class SubtitleStyleTests : IDisposable
{
    public void Dispose() => Strings.Reset();

    [Fact]
    public void Brightness_dims_the_texts_white_only()
    {
        // The levels and their colours, as packages/tv's subtitle-brightness fixture has them.
        var levels = Fixtures.Load("subtitle-brightness").GetProperty("levels").EnumerateArray().ToList();
        Assert.Equal(levels.Select(l => l.GetProperty("level").GetInt32()), Settings.SubtitleBrightnesses.Select(b => (int)Math.Round(b * 100)));
        foreach (var l in levels)
        {
            var fill = SubtitleStyle.Fill(l.GetProperty("level").GetInt32() / 100f);
            Assert.Equal(l.GetProperty("color").GetString(), $"#{fill:x2}{fill:x2}{fill:x2}");
        }
        // Out of range, the nearest end; nothing, full.
        Assert.Equal((0xFF, 0x00, 0xFF), (SubtitleStyle.Fill(1.5f), SubtitleStyle.Fill(-1), SubtitleStyle.Fill(float.NaN)));
    }

    /// <summary>
    /// A saved brightness as the web TV app reads its own (packages/tv's subtitle-brightness
    /// fixture, in percent where this app keeps a share): the nearest level, the brighter of two as
    /// near, and 100 % for what isn't a number. The rest of the settings stay.
    /// </summary>
    public static IEnumerable<object[]> SavedCases =>
        Fixtures.Load("subtitle-brightness").GetProperty("saved").EnumerateArray()
            .Select(c => new object[] { c.GetProperty("saved").GetRawText(), c.GetProperty("level").GetInt32() });

    [Theory]
    [MemberData(nameof(SavedCases))]
    public void A_saved_brightness_reads_as_the_nearest_level(string saved, int level)
    {
        var json = double.TryParse(saved, NumberStyles.Float, CultureInfo.InvariantCulture, out var percent)
            ? (percent / 100).ToString(CultureInfo.InvariantCulture)
            : saved;
        var store = new MemoryKeyValue();
        store.Set("pley.settings", "{\"quality\":\"original\",\"subtitleBrightness\":" + json + "}");
        var settings = new AppState(new AppPlatform("tizen", "client", store), new FakeServer().Transport,
            (_, _, _, _, _) => Task.FromResult(new EventEnd(0, false)), new FakeScheduler()).Settings.Value;
        Assert.Equal((level, "original"), ((int)Math.Round(settings.SubtitleBrightness * 100), settings.Quality));
    }

    [Fact]
    public void Steps_stop_at_the_ends_and_ok_goes_round()
    {
        var full = new Settings();
        Assert.Equal(full, SubtitleStyle.Step(full, SubtitleStyleSetting.Brightness, -1));
        Assert.Equal(0.85f, SubtitleStyle.Step(full, SubtitleStyleSetting.Brightness, 1).SubtitleBrightness);
        var dim = full with { SubtitleBrightness = 0.55f };
        Assert.Equal(dim, SubtitleStyle.Step(dim, SubtitleStyleSetting.Brightness, 1));
        Assert.Equal(1f, SubtitleStyle.Step(dim, SubtitleStyleSetting.Brightness, 1, wrap: true).SubtitleBrightness);
        var casual = full with { SubtitleFont = SubtitleFont.Casual };
        Assert.Equal(SubtitleFont.Sans, SubtitleStyle.Step(casual, SubtitleStyleSetting.Font, 1, wrap: true).SubtitleFont);
        // A size saved between two offered steps from the nearest.
        Assert.Equal(0.06f, SubtitleStyle.Step(full with { SubtitleSize = 0.05f }, SubtitleStyleSetting.Size, 1).SubtitleSize);
    }

    [Fact]
    public void The_words_in_every_language_percentages_as_each_writes_them()
    {
        Assert.Equal(("Style", "Subtitles will look like this.", "Subtitle brightness", "85%"),
            (SubtitleStyle.Title, SubtitleStyle.Sample, SubtitleStyle.Brightness, SubtitleStyle.BrightnessLabel(0.85f)));
        Strings.Use("fr");
        Assert.Equal(("Style", "Les sous-titres ressembleront à ceci.", "Luminosité des sous-titres", "85\u00a0%"),
            (SubtitleStyle.Title, SubtitleStyle.Sample, SubtitleStyle.Brightness, SubtitleStyle.BrightnessLabel(0.85f)));
        Assert.Equal("Luminosité des sous-titres", Ui.SettingsText.SubtitleBrightness);
        Strings.Use("de");
        Assert.Equal(("Stil", "So sehen die Untertitel aus.", "55\u00a0%"), (SubtitleStyle.Title, SubtitleStyle.Sample, SubtitleStyle.BrightnessLabel(0.55f)));
        Strings.Use("es");
        Assert.Equal(("Estilo", "Así se verán los subtítulos.", "70\u00a0%"), (SubtitleStyle.Title, SubtitleStyle.Sample, SubtitleStyle.BrightnessLabel(0.7f)));
        Strings.Use("pl");
        Assert.Equal(("Styl", "Tak będą wyglądać napisy.", "Jasność napisów", "100%"),
            (SubtitleStyle.Title, SubtitleStyle.Sample, SubtitleStyle.Brightness, SubtitleStyle.BrightnessLabel(1f)));
        Strings.Use("zh-CN");
        Assert.Equal(("样式", "字幕将显示成这样。", "字幕亮度"), (SubtitleStyle.Title, SubtitleStyle.Sample, SubtitleStyle.Brightness));
        Strings.Use("zh-TW");
        Assert.Equal(("樣式", "字幕將顯示成這樣。", "字幕亮度"), (SubtitleStyle.Title, SubtitleStyle.Sample, SubtitleStyle.Brightness));
    }
}
