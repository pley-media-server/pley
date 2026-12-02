sub init()
    m.c = uiColors()
    uiRecolor(m.top, m.c)
    m.fill = m.top.findNode("fill")
    m.title = m.top.findNode("title")
    m.subtitle = m.top.findNode("subtitle")
    m.duration = m.top.findNode("duration")
    ' A disc's heading (kind "disc"): its words alone, never drawn focused.
    m.heading = m.top.findNode("heading")
    m.isHeading = false
    ' Pley's type where the markup names Roku's (a list's items are made
    ' after the scene restyled the screen).
    uiRestyle(m.top)
end sub

sub onContent()
    track = m.top.itemContent
    if track = invalid then return
    m.isHeading = m.heading <> invalid and track.hasField("kind") and track.kind = "disc"
    if m.heading <> invalid
        m.heading.visible = m.isHeading
        m.heading.text = ""
        if m.isHeading then m.heading.text = track.title
    end if
    m.title.font = uiSystemFont(33)
    m.title.visible = not m.isHeading
    m.title.text = track.title
    m.subtitle.text = track.subtitle
    m.duration.text = track.duration
    placeTitle()
    onFocus()
end sub

' As wide as the list's items: the length 32 px in from the right, the
' artist's column before it.
sub onWidth()
    w = m.top.width
    if w <= 0 then return
    m.fill.width = w
    m.heading.width = w - 64
    m.duration.translation = [w - 32 - m.duration.width, 0]
    m.subtitle.translation = [m.duration.translation[0] - 4 - m.subtitle.width, 0]
    placeTitle()
end sub

' Up to the artist's column, or to the length 16 px before it.
sub placeTitle()
    if m.subtitle.text <> ""
        m.title.width = m.subtitle.translation[0] - 8 - 32
    else
        m.title.width = m.duration.translation[0] - 16 - 32
    end if
end sub

' Focused, the accent fills the row and the words go dark on it.
sub onFocus()
    focused = m.top.itemHasFocus and m.top.listHasFocus and not m.isHeading
    m.fill.visible = focused
    if focused
        m.title.color = m.c.accentFg
        m.subtitle.color = themeAlpha(m.c.accentFg, "CC")
        m.duration.color = m.c.accentFg
    else
        m.title.color = m.c.fg
        m.subtitle.color = m.c.muted
        m.duration.color = m.c.muted
    end if
end sub
