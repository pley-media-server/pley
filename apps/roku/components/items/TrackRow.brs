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
    ' Up to the artist's column, or to the length 16 px before it.
    if track.subtitle <> ""
        m.title.width = 760
    else
        m.title.width = 936
    end if
    onFocus()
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
