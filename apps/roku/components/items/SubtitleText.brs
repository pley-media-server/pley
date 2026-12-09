sub init()
    m.measure = m.top.findNode("measure")
    ' The lines drawn, kept and hidden when fewer show: each a group of
    ' its box, the eight copies of its words that make the outline, and its
    ' words.
    m.lines = []
end sub

' The outline's copies, as the other TVs' text shadow: four straight out
' and four on the slants.
function outlineOffsets(look as object) as object
    o = look.outline
    d = look.diagonal
    return [[o, 0], [-o, 0], [0, o], [0, -o], [d, d], [-d, -d], [d, -d], [-d, d]]
end function

sub onDraw()
    draw = m.top.draw
    if draw = invalid or draw.look = invalid
        showLines(0)
        return
    end if
    look = draw.look
    roboto = uiFontOf("roboto", "bold", look.px)
    notes = uiFontOf("noto-sc", "bold", look.px)
    room = draw.maxWidth - 2 * look.padding
    bottom = []
    top = []
    for each cue in draw.cues
        for each said in cue.lines
            font = roboto
            if subHasNotes(said) then font = notes
            for each line in wrapped(said, font, room)
                if cue.top then top.Push(line) else bottom.Push(line)
            end for
        end for
    end for
    showLines(bottom.Count() + top.Count())
    pitch = look.lineHeight + look.gap
    ' The bottom lines end at the bottom asked for, never above the top's
    ' margin; cues placed at the top stand from it down.
    y = draw.bottom - bottom.Count() * pitch + look.gap
    if y < look.top then y = look.top
    at = 0
    for each line in bottom
        place(m.lines[at], line, look, draw.width, y)
        y = y + pitch
        at = at + 1
    end for
    y = look.top
    for each line in top
        place(m.lines[at], line, look, draw.width, y)
        y = y + pitch
        at = at + 1
    end for
end sub

' Lines enough for count, the others hidden.
sub showLines(count as integer)
    while m.lines.Count() < count
        m.lines.Push(newLine())
    end while
    for i = 0 to m.lines.Count() - 1
        m.lines[i].group.visible = i < count
    end for
end sub

function newLine() as object
    group = m.top.createChild("Group")
    plate = group.createChild("Poster")
    plate.uri = "pkg:/images/ui/r6.9.png"
    plate.blendColor = "0x000000FF"
    plate.opacity = 0.66
    shadows = []
    for i = 1 to 8
        shadow = group.createChild("Label")
        shadow.color = "0x000000FF"
        shadow.horizAlign = "center"
        shadow.vertAlign = "center"
        shadows.Push(shadow)
    end for
    words = group.createChild("Label")
    words.horizAlign = "center"
    words.vertAlign = "center"
    return { group: group, box: plate, shadows: shadows, words: words }
end function

' A line centered in the area, its top at y: on its box, or with its
' outline.
sub place(node as object, line as object, look as object, areaWidth as integer, y as integer)
    width = line.width + 2 * look.padding
    node.group.translation = [Int((areaWidth - width) / 2), y]
    node.box.visible = look.box
    node.box.width = width
    node.box.height = look.lineHeight
    ' A little room either side, so no line is cut short by a pixel.
    labelWidth = line.width + 8
    x = look.padding - 4
    offsets = outlineOffsets(look)
    for i = 0 to 7
        shadow = node.shadows[i]
        shadow.visible = not look.box
        if shadow.visible
            shadow.font = line.font
            shadow.text = line.text
            shadow.width = labelWidth
            shadow.height = look.lineHeight
            shadow.translation = [x + offsets[i][0], offsets[i][1]]
        end if
    end for
    words = node.words
    words.font = line.font
    words.text = line.text
    words.color = look.fill
    words.width = labelWidth
    words.height = look.lineHeight
    words.translation = [x, 0]
end sub

' A cue's line as it shows in room px: whole where it fits, else broken
' between words into as few lines as fit, as even as they can be (the
' narrowest room that still takes that many), so a short word isn't left
' alone on the last. A word longer than room has a line of its own, cut
' to it. [{ text, width, font }].
function wrapped(text as string, font as object, room as integer) as object
    ' Measured once a line ("Hello" and "hello" apart).
    m.widths = {}
    m.widths.SetModeCaseSensitive()
    whole = widthOf(text, font)
    if whole <= room then return [{ text: text, width: whole, font: font }]
    words = []
    for each word in text.Split(" ")
        if word <> "" then words.Push(word)
    end for
    lines = broken(words, font, room)
    ' No room is narrower than the widest word, nor needs to be wider than
    ' the widest line.
    low = 0
    for each word in words
        width = widthOf(word, font)
        if width > low then low = width
    end for
    low = low - 1
    high = 0
    for each line in lines
        if line.width > high then high = line.width
    end for
    ' The narrowest room under which the lines stay as many.
    while high - low > 4
        middle = Int((low + high) / 2)
        if broken(words, font, middle).Count() > lines.Count()
            low = middle
        else
            high = middle
        end if
    end while
    lines = broken(words, font, high)
    for each line in lines
        if line.width > room then line.width = room
    end for
    return lines
end function

' Words into lines no wider than room, each as full as fits.
function broken(words as object, font as object, room as integer) as object
    lines = []
    current = ""
    currentWidth = 0
    for each word in words
        candidate = word
        if current <> "" then candidate = current + " " + word
        width = widthOf(candidate, font)
        if width <= room or current = ""
            current = candidate
            currentWidth = width
        else
            lines.Push({ text: current, width: currentWidth, font: font })
            current = word
            currentWidth = widthOf(word, font)
        end if
    end for
    if current <> "" then lines.Push({ text: current, width: currentWidth, font: font })
    return lines
end function

' How wide text is in font.
function widthOf(text as string, font as object) as integer
    known = m.widths[text]
    if known <> invalid then return known
    m.measure.font = font
    m.measure.text = text
    width = Int(m.measure.boundingRect().width + 0.5)
    m.widths[text] = width
    return width
end function
