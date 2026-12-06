' Settings' Date format and Time format: every case of the rule every app
' shares (packages/tv/test/fixtures/date-format.json, which the runner
' gives as pkg:/fixtures/date-format.json).

function datesTestFixture() as object
    data = ParseJson(ReadAsciiFile("pkg:/fixtures/date-format.json"))
    if data = invalid or httpArray(data.dates).Count() = 0
        tkFail("the fixture packages/tv/test/fixtures/date-format.json didn't load")
        return invalid
    end if
    return data
end function

' "2026-12-05" as [2026, 12, 5].
function datesTestDay(iso as string) as object
    parts = iso.Split("-")
    return [parts[0].ToInt(), parts[1].ToInt(), parts[2].ToInt()]
end function

function datesTestShow(value as dynamic) as string
    if value = invalid then return "none"
    return value
end function

sub test_dates_offer_the_fixtures_choices_in_order()
    fixture = datesTestFixture()
    if fixture = invalid then return
    tkEqual(fmtDateFormats(), fixture.dateFormats)
    tkEqual(fmtTimeFormats(), fixture.timeFormats)
end sub

sub test_dates_find_a_tags_region()
    fixture = datesTestFixture()
    if fixture = invalid then return
    for each c in fixture.regionOf
        tkEqual(fmtRegionOf(c.tag), c.out, datesTestShow(c.tag))
    end for
end sub

sub test_dates_order_english_by_the_region()
    fixture = datesTestFixture()
    if fixture = invalid then return
    for each c in fixture.englishOrder
        tkEqual(fmtEnglishOrder(c.region), c.out, datesTestShow(c.region))
    end for
end sub

sub test_dates_write_each_date_format()
    fixture = datesTestFixture()
    if fixture = invalid then return
    for each c in fixture.dates
        i18nUse(c.language)
        day = datesTestDay(c.date)
        for each form in ["full", "long", "short", "weekday"]
            want = c.Lookup(form)
            if want <> invalid
                tkEqual(fmtWriteDate(day[0], day[1], day[2], form, c.format), want, c.language + " " + c.format + " " + c.date + " " + form)
            end if
        end for
    end for
end sub

sub test_dates_write_englishs_automatic_in_the_regions_order()
    fixture = datesTestFixture()
    if fixture = invalid then return
    for each c in fixture.automaticEnglish
        fmtUseRegion(c.region)
        day = datesTestDay(c.date)
        for each form in ["full", "long", "short", "weekday"]
            tkEqual(fmtWriteDate(day[0], day[1], day[2], form, "auto"), c.Lookup(form), datesTestShow(c.region) + " " + form)
        end for
    end for
end sub

sub test_dates_write_times_on_the_clock_picked_else_the_rokus()
    fixture = datesTestFixture()
    if fixture = invalid then return
    for each c in fixture.times
        parts = c.time.Split(":")
        twelve = not fmtUses24Hours(c.device24, c.format)
        tkEqual(fmtClockText(parts[0].ToInt(), parts[1].ToInt(), twelve), c.out, c.format + " " + c.time)
    end for
end sub

sub test_dates_read_back_what_was_kept()
    tkEqual(fmtDateFormatOf("dmy-dots"), "dmy-dots")
    tkEqual(fmtDateFormatOf("d/m/y"), "auto")
    tkEqual(fmtDateFormatOf(invalid), "auto")
    tkEqual(fmtDateFormatOf(""), "auto", "nothing in the registry")
    tkEqual(fmtTimeFormatOf("24"), "24")
    tkEqual(fmtTimeFormatOf(24), "auto")
end sub

' The formats picked write every date and time the app writes, the
' requests' and Live TV's among them.
sub test_dates_follow_the_formats_picked()
    now = 1793534400
    fmtUse("ymd", "24")
    tkEqual(fmtWriteDate(2026, 12, 5, "full"), "2026-12-05")
    tkEqual(fmtDay(now + 3 * 86400, now, 0), "11-04")
    tkEqual(fmtDay(now + 65 * 86400, now, 0), "2027-01-05")
    tkEqual(fmtDateText("2026-11-04", now, 0), "11-04")
    tkEqual(fmtAgo(now - 40 * 86400, now, 0), "2026-09-22")
    tkFalse(fmtTwelveHour(), "24 hours on a 12-hour Roku")
    tkEqual(fmtTimeOfDay(now + 9 * 3600 + 300, 0), "21:05")
    fmtUse("dmy", "12")
    GetGlobalAA().fmtClockFormat = "24h"
    tkTrue(fmtTwelveHour(), "12 hours on a 24-hour Roku")
    tkEqual(fmtTimeOfDay(now + 9 * 3600 + 300, 0), "9:05 PM")
    tkEqual(fmtDay(now + 3 * 86400, now, 0), "4 Nov")
    tkEqual(fmtFormatsKey(), "dmy 12")
end sub

' Automatic tells the time as the language does: English on the Roku's
' clock, the other languages on 24 hours whatever the Roku says.
sub test_dates_automatic_time_is_the_languages()
    tkTrue(fmtTwelveHour(), "English on a 12-hour Roku")
    i18nUse("fr")
    tkFalse(fmtTwelveHour(), "French on a 12-hour Roku")
    tkEqual(fmtClockText(21, 5, fmtTwelveHour()), "21:05")
    fmtUse("auto", "12")
    tkEqual(fmtClockText(21, 5, fmtTwelveHour()), "9:05 PM", "12 hours picked")
    fmtUse("auto", "auto")
    GetGlobalAA().fmtClockFormat = "24h"
    i18nUse("en")
    tkFalse(fmtTwelveHour(), "English on a 24-hour Roku")
    i18nUse("es")
    tkEqual(fmtClockText(9, 5, fmtTwelveHour()), "09:05", "zero-padded, as every app writes it")
    i18nUse("en")
end sub

' What Settings' Automatic is named by: 24 hours in French on a 12-hour
' Roku, the Roku's clock in English.
sub test_dates_automatic_clock_by_language()
    i18nUse("fr")
    tkTrue(fmtAutomatic24(), "French on a 12-hour Roku")
    i18nUse("en")
    tkFalse(fmtAutomatic24(), "English on a 12-hour Roku")
end sub

' English's Automatic in a region that writes the day first.
sub test_dates_english_automatic_in_britain()
    now = 1793534400
    fmtUseRegion("GB")
    tkEqual(fmtDay(now + 3 * 86400, now, 0), "4 Nov")
    tkEqual(fmtDay(now + 65 * 86400, now, 0), "5 Jan 2027")
    tkEqual(fmtWriteDate(2026, 12, 5, "weekday"), "Sat 5 Dec")
end sub

' The other languages' names, as a date says them; their Automatic as
' they write it.
sub test_dates_name_the_month_as_a_date_says_it()
    i18nUse("fr")
    tkEqual(fmtWriteDate(2026, 12, 5, "long", "dmy"), "5 décembre 2026")
    tkEqual(fmtWriteDate(2026, 12, 5, "weekday", "dmy"), "sam. 5 déc.")
    tkEqual(fmtWriteDate(2026, 12, 5, "full", "auto"), "5 déc. 2026")
    tkEqual(fmtWriteDate(2026, 12, 5, "weekday", "auto"), "sam. 5 déc.")
    i18nUse("pl")
    tkEqual(fmtWriteDate(2026, 12, 5, "long", "dmy"), "5 grudnia 2026")
    tkEqual(fmtWriteDate(2026, 12, 5, "long", "auto"), "5 grudnia 2026")
    i18nUse("es")
    tkEqual(fmtWriteDate(2026, 12, 5, "long", "dmy"), "5 diciembre 2026")
    i18nUse("zh-CN")
    tkEqual(fmtWriteDate(2026, 12, 5, "short", "mdy"), "12月 5")
    tkEqual(fmtWriteDate(2026, 12, 5, "full", "auto"), "2026年12月5日")
    tkEqual(fmtWriteDate(2026, 12, 5, "weekday", "auto"), "12月5日 周六")
    i18nUse("zh-TW")
    tkEqual(fmtWriteDate(2026, 12, 5, "weekday", "auto"), "12月5日 週六")
end sub

sub test_dates_know_the_day_of_the_week()
    tkEqual(fmtDayOfWeek(2026, 12, 5), 6, "a Saturday")
    tkEqual(fmtDayOfWeek(2026, 3, 9), 1, "a Monday")
    tkEqual(fmtDayOfWeek(2024, 2, 29), 4, "a leap day, a Thursday")
    tkEqual(fmtDayOfWeek(2000, 1, 1), 6, "a Saturday")
end sub
