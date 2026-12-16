' Text subtitles drawn by the app (docs/ROKU.md, "Audio and subtitles"):
' the server's WebVTT of a track (GET /api/files/{id}/subtitles/{index}.vtt)
' read into cues off the render thread (the API task's "cues"), the ones
' showing at a position found, and whether the app's font draws the
' track's words. The Roku's own captions can't take Pley's style (their
' size has three steps, their colors are named ones, they can't be
' raised), so the player draws the words itself, as the other TVs do.

' A VTT answer read: { cues, complete, drawable }. Each cue is { startMs,
' endMs, lines, top }: its times, its lines of words without their tags,
' and whether it asks to stand at the top of the picture (a WebVTT line of
' 0 to 3, or under 50 %). Cues come in the order they start. complete is
' false for a track still being read out of its file (X-Pley-Complete: 0),
' which is asked for again.
function subCuesRead(body as dynamic, complete = true as boolean) as object
    cues = []
    text = httpString(body)
    if text = "" then return { cues: cues, complete: complete, drawable: true }
    tags = CreateObject("roRegex", "<[^>]*>", "")
    lines = text.Split(Chr(10))
    count = lines.Count()
    sorted = true
    i = 0
    while i < count
        line = subChomp(lines[i])
        arrow = Instr(1, line, "-->")
        i = i + 1
        if arrow > 0
            startMs = subTimeMs(Left(line, arrow - 1))
            rest = Mid(line, arrow + 3).Trim()
            settings = ""
            space = Instr(1, rest, " ")
            if space > 0
                settings = Mid(rest, space + 1)
                rest = Left(rest, space - 1)
            end if
            endMs = subTimeMs(rest)
            words = []
            while i < count
                said = subChomp(lines[i])
                if said.Trim() = "" then exit while
                if Instr(1, said, "-->") > 0 then exit while
                cleaned = subWords(tags.ReplaceAll(said, ""))
                if cleaned <> "" then words.Push(cleaned)
                i = i + 1
            end while
            if startMs >= 0 and endMs > startMs and words.Count() > 0
                if cues.Count() > 0 and startMs < cues[cues.Count() - 1].startMs then sorted = false
                cues.Push({ startMs: startMs, endMs: endMs, lines: words, top: subOnTop(settings) })
            end if
        end if
    end while
    if not sorted then cues = subSorted(cues)
    return { cues: cues, complete: complete, drawable: subDrawable(cues) }
end function

' Cues in the order they start, those that start together as they came: a
' track's are nearly always in order already.
function subSorted(cues as object) as object
    sorted = []
    for each cue in cues
        at = sorted.Count()
        while at > 0 and sorted[at - 1].startMs > cue.startMs
            at = at - 1
        end while
        moved = []
        while sorted.Count() > at
            moved.Unshift(sorted.Pop())
        end while
        sorted.Push(cue)
        sorted.Append(moved)
    end for
    return sorted
end function

' A line without the carriage return of a CRLF file.
function subChomp(line as string) as string
    if Right(line, 1) = Chr(13) then return Left(line, Len(line) - 1)
    return line
end function

' "01:02:03.456", "02:03.456" (or with a comma, as SRT writes it) in ms; -1
' for what isn't a time.
function subTimeMs(text as string) as integer
    parts = text.Trim().Replace(",", ".").Split(":")
    if parts.Count() < 2 or parts.Count() > 3 then return -1
    ms = 0
    for i = 0 to parts.Count() - 1
        part = parts[i]
        if part = "" then return -1
        if i < parts.Count() - 1
            ms = (ms + Int(Val(part))) * 60
        else
            ms = ms * 1000 + Int(Val(part) * 1000 + 0.5)
        end if
    end for
    return ms
end function

' A cue's words as they show: the entities written out, spaces kept single.
function subWords(text as string) as string
    words = text.Replace("&lt;", "<").Replace("&gt;", ">").Replace("&nbsp;", Chr(160)).Replace("&lrm;", "").Replace("&rlm;", "")
    words = words.Replace("&quot;", Chr(34)).Replace("&apos;", "'").Replace("&amp;", "&")
    return words.Trim()
end function

' Whether a cue's settings place it at the top, as the other TVs read them:
' line:0 to line:3, or a line under 50 %.
function subOnTop(settings as string) as boolean
    for each setting in settings.Split(" ")
        if LCase(Left(setting, 5)) = "line:"
            value = Mid(setting, 6)
            comma = Instr(1, value, ",")
            if comma > 0 then value = Left(value, comma - 1)
            if value = "" then return false
            if Right(value, 1) = "%" then return Val(Left(value, Len(value) - 1)) < 50
            if Left(value, 1) = "-" then return false
            return Val(value) < 4
        end if
    end for
    return false
end function

' Whether the app's font has the track's words: Roboto draws Latin, Greek
' and Cyrillic (subCovered), and the music notes come from Noto Sans
' (subNoted). A track in another script (Chinese, Arabic, Hebrew, Thai…) is
' the Roku's to draw, as its captions are. A stray character among
' hundreds of lines (an emoji) doesn't count: only the first 400 lines are
' looked at, and more than three with a character the font lacks decide.
function subDrawable(cues as object) as boolean
    other = CreateObject("roRegex", "[^\x01-\x7E]", "")
    looked = 0
    missing = 0
    for each cue in cues
        for each line in cue.lines
            looked = looked + 1
            if looked > 400 then return true
            if other.IsMatch(line) and not subCoveredLine(line)
                missing = missing + 1
                if missing > 3 then return false
            end if
        end for
    end for
    return true
end function

function subCoveredLine(line as string) as boolean
    for i = 1 to Len(line)
        code = Asc(Mid(line, i, 1))
        if not subCovered(code) and not subNoted(code) then return false
    end for
    return true
end function

' The characters Roboto has, by block: Latin (and its extensions), Greek,
' Cyrillic, their combining marks, punctuation, currency and the like.
function subCovered(code as integer) as boolean
    if code <= &h052F then return true
    if code >= &h1AB0 and code <= &h1AFF then return true
    if code >= &h1D00 and code <= &h218F then return true
    if code >= &h2C60 and code <= &h2C7F then return true
    if code >= &h2DE0 and code <= &h2E7F then return true
    if code >= &hA640 and code <= &hA7FF then return true
    if code >= &hAB30 and code <= &hAB6F then return true
    if code >= &hFB00 and code <= &hFB06 then return true
    if code >= &hFE20 and code <= &hFE2F then return true
    return code = &hFEFF
end function

' The music notes of songs' lines, which Roboto lacks: a line with them is
' drawn in Noto Sans SC, which has them and Latin's letters.
function subNoted(code as integer) as boolean
    return code = &h266A or code = &h266B
end function

function subHasNotes(line as string) as boolean
    return Instr(1, line, Chr(&h266A)) > 0 or Instr(1, line, Chr(&h266B)) > 0
end function

' The cues showing at positionMs, moved syncMs later by subtitle sync:
' { shown, nextMs }, shown their indexes in the order they start, and
' nextMs the position at which what shows changes next (-1 never).
function subActive(cues as object, positionMs as integer, syncMs as integer) as object
    at = positionMs - syncMs
    count = cues.Count()
    ' The last cue that started by now.
    low = 0
    high = count - 1
    last = -1
    while low <= high
        middle = Int((low + high) / 2)
        if cues[middle].startMs <= at
            last = middle
            low = middle + 1
        else
            high = middle - 1
        end if
    end while
    shown = []
    nextMs = -1
    if last + 1 < count then nextMs = cues[last + 1].startMs
    ' Cues that started earlier may still show: a few back are looked at.
    first = last - 30
    if first < 0 then first = 0
    for i = last to first step -1
        cue = cues[i]
        if cue.endMs > at
            shown.Unshift(i)
            if nextMs < 0 or cue.endMs < nextMs then nextMs = cue.endMs
        end if
    end for
    if nextMs >= 0 then nextMs = nextMs + syncMs
    return { shown: shown, nextMs: nextMs }
end function
