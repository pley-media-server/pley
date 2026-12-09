sub init()
    m.picture = m.top.findNode("picture")
    m.wait = m.top.findNode("wait")
    m.fade = m.top.findNode("fade")
    m.crossFade = m.top.findNode("crossFade")
    m.lateName = m.top.findNode("lateName")
    ' The logo's address as asked ("" for none), whether it is drawn, and
    ' whether the name shows in its slot while it is late.
    m.uri = ""
    m.drawn = false
    m.named = false
    m.picture.observeField("loadStatus", "onLoaded")
    m.wait.observeField("fire", "onWaited")
    ' The logos that failed, by address, for every screen until the app
    ' restarts: their titles show their names at once.
    if not m.global.hasField("failedTitleLogos") then m.global.addFields({ failedTitleLogos: {} })
end sub

sub onLogo()
    logo = m.top.logo
    path = ""
    aspect = 0
    if logo <> invalid
        if GetInterface(logo.path, "ifString") <> invalid then path = logo.path
        aspect = titleLogoAspect(logo.aspect)
    end if
    uri = titleLogoImage(m.global.session.server, path, aspect, m.top.maxWidth, m.top.maxHeight, themeIsLight(m.global.theme))
    ' The same title's details again (a reload, a rating) leave it be.
    if uri = m.uri then return
    m.uri = uri
    m.wait.control = "stop"
    m.fade.control = "stop"
    m.crossFade.control = "stop"
    ' Never the last title's logo by the next one's details.
    m.drawn = false
    m.picture.opacity = 0
    hideName()
    m.picture.uri = ""
    if uri = "" or m.global.failedTitleLogos.DoesExist(uri)
        m.top.textShown = true
        return
    end if
    ' The slot is kept from the aspect while the logo loads, so nothing
    ' moves when it comes; loaded to fit the whole box, it stays sharp
    ' when its real aspect differs.
    fit(aspect)
    m.top.textShown = false
    m.picture.loadWidth = m.top.maxWidth
    m.picture.loadHeight = m.top.maxHeight
    m.picture.setHttpAgent(m.top.getScene().getHttpAgent())
    m.picture.uri = uri
    if m.picture.loadStatus = "ready"
        ' Already loaded: drawn at once.
        draw(false)
    else
        m.wait.control = "start"
    end if
end sub

sub onLoaded()
    if m.uri = "" or m.picture.uri <> m.uri or m.drawn then return
    status = m.picture.loadStatus
    if status = "ready"
        m.wait.control = "stop"
        draw(true)
    else if status = "failed"
        m.wait.control = "stop"
        failed = m.global.failedTitleLogos
        failed[m.uri] = true
        m.global.failedTitleLogos = failed
        m.picture.uri = ""
        ' Only now does the slot give way to the screen's name.
        hideName()
        m.top.textShown = true
    end if
end sub

' Not there in 400 ms: the name shows in the slot until it comes.
sub onWaited()
    if m.uri <> "" and not m.drawn then showName()
end sub

' The name as the screen's label draws it, its last line on the slot's
' bottom: the slot keeps its height, so nothing moves now or as the logo
' comes. Lines that wouldn't fit the slot are cut to one. Without a label,
' the screen shows its own.
sub showName()
    label = m.top.label
    if label = invalid
        m.top.textShown = true
        return
    end if
    m.lateName.update({ text: label.text, font: label.font, color: label.color, width: label.width, wrap: label.wrap, maxLines: label.maxLines })
    bottom = lateNameBottom()
    if bottom > m.picture.height and m.lateName.maxLines <> 1
        m.lateName.maxLines = 1
        bottom = lateNameBottom()
    end if
    m.lateName.translation = [0, m.picture.height - bottom]
    m.lateName.opacity = 1
    m.named = true
end sub

function lateNameBottom() as float
    rect = m.lateName.localBoundingRect()
    return rect.y + rect.height
end function

sub hideName()
    m.named = false
    m.lateName.opacity = 0
    m.lateName.text = ""
end sub

' The logo in its slot, sized to its own aspect: faded in, or at once when
' it was already loaded. A late one cross-fades with the name in its slot,
' which stays until the logo is all there.
sub draw(fade as boolean)
    m.drawn = true
    if m.picture.bitmapWidth > 0 and m.picture.bitmapHeight > 0 then fit(m.picture.bitmapWidth / m.picture.bitmapHeight)
    m.top.textShown = false
    if m.named then m.lateName.translation = [0, m.picture.height - lateNameBottom()]
    if m.named
        m.named = false
        m.crossFade.control = "start"
    else if fade
        m.fade.control = "start"
    else
        m.picture.opacity = 1
    end if
end sub

sub fit(aspect as dynamic)
    size = titleLogoSize(aspect, m.top.maxWidth, m.top.maxHeight)
    m.picture.width = size.width
    m.picture.height = size.height
    slot = m.top.slot
    if slot <> invalid
        slot.width = size.width
        slot.height = size.height
    end if
end sub
