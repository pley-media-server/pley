function cuesTestVtt() as string
    nl = Chr(10)
    lines = [
        "WEBVTT",
        "",
        "NOTE made by the server",
        "",
        "1",
        "00:00:01.000 --> 00:00:03.500",
        "<i>Hello</i> &amp; welcome.",
        "Second line",
        "",
        "00:00:03.000 --> 00:00:05.000 line:0 align:center",
        "A sign at the top",
        "",
        "00:01:02.250 --> 00:01:04.000 line:85%",
        "Down here",
        "",
        "01:00:00.000 --> 01:00:01.000",
        "An hour in"
    ]
    return lines.Join(nl) + nl
end function

sub test_cues_read_from_webvtt()
    read = subCuesRead(cuesTestVtt())
    tkTrue(read.complete)
    tkTrue(read.drawable)
    cues = read.cues
    tkEqual(cues.Count(), 4)
    tkEqual(cues[0], { startMs: 1000, endMs: 3500, lines: ["Hello & welcome.", "Second line"], top: false })
    tkEqual(cues[1].top, true, "line:0 stands at the top")
    tkEqual(cues[2].startMs, 62250)
    tkFalse(cues[2].top, "a line at 85 % stays at the bottom")
    tkEqual(cues[3].startMs, 3600000)
end sub

sub test_cues_crlf_srt_times_and_order()
    crlf = Chr(13) + Chr(10)
    text = "WEBVTT" + crlf + crlf + "00:05.000 --> 00:06.000" + crlf + "Later" + crlf + crlf + "00:01,000 --> 00:02,000" + crlf + "Earlier" + crlf
    read = subCuesRead(text, false)
    tkFalse(read.complete, "still being read")
    tkEqual(read.cues.Count(), 2)
    tkEqual(read.cues[0].lines, ["Earlier"], "in the order they start")
    tkEqual(read.cues[1], { startMs: 5000, endMs: 6000, lines: ["Later"], top: false })
    tkEqual(subCuesRead("").cues, [])
    tkEqual(subCuesRead("WEBVTT" + Chr(10) + Chr(10) + "nonsense --> 00:01.000" + Chr(10) + "x").cues, [], "no time, no cue")
end sub

sub test_cues_showing_at_a_position()
    cues = subCuesRead(cuesTestVtt()).cues
    tkEqual(subActive(cues, 500, 0), { shown: [], nextMs: 1000 })
    tkEqual(subActive(cues, 1000, 0), { shown: [0], nextMs: 3000 })
    tkEqual(subActive(cues, 3200, 0), { shown: [0, 1], nextMs: 3500 }, "two at once, in the order they start")
    tkEqual(subActive(cues, 4000, 0), { shown: [1], nextMs: 5000 })
    tkEqual(subActive(cues, 3600500, 0), { shown: [3], nextMs: 3601000 })
    tkEqual(subActive(cues, 3700000, 0), { shown: [], nextMs: -1 })
    ' Sync moves them 0.5 s later.
    tkEqual(subActive(cues, 1200, 500), { shown: [], nextMs: 1500 })
    tkEqual(subActive(cues, 1500, 500), { shown: [0], nextMs: 3500 })
    tkEqual(subActive([], 1000, 0), { shown: [], nextMs: -1 })
end sub

sub test_cues_drawable_in_the_apps_font()
    tkTrue(subCuesRead("00:01.000 --> 00:02.000" + Chr(10) + "Ça va, Łódź? Ελληνικά, Русский").drawable)
    tkTrue(subCuesRead("00:01.000 --> 00:02.000" + Chr(10) + Chr(&h266A) + " la la " + Chr(&h266A)).drawable, "music notes")
    chinese = ""
    for i = 1 to 5
        chinese = chinese + "00:0" + i.ToStr() + ".000 --> 00:0" + i.ToStr() + ".500" + Chr(10) + "字幕将显示成这样" + Chr(10) + Chr(10)
    end for
    tkFalse(subCuesRead(chinese).drawable, "Chinese is the Roku's to draw")
    ' A stray emoji among Latin lines doesn't count.
    tkTrue(subCuesRead("00:01.000 --> 00:02.000" + Chr(10) + "Fine " + Chr(&h2764)).drawable)
    tkTrue(subHasNotes("x " + Chr(&h266B)))
    tkFalse(subHasNotes("plain"))
end sub
