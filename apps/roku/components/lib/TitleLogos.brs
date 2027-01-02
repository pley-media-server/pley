' A movie's or a show's title logo (its name drawn as a picture, the
' server's logo_url) in place of its name on its page and Home's hero
' (components/shared/TitleLogo): how big it is drawn and the address it is
' asked at. Every Pley app sizes them by the same rule.

' A logo's width ÷ height as the server says it (logo_aspect), 0 when it
' isn't measured yet.
function titleLogoAspect(value as dynamic) as float
    if GetInterface(value, "ifInt") = invalid and GetInterface(value, "ifFloat") = invalid and GetInterface(value, "ifDouble") = invalid then return 0
    if value <= 0 then return 0
    return value
end function

' The size a logo is drawn at in a box of maxWidth × maxHeight, its bottom
' left where the name's last line sat: { width, height } in pixels. Its
' area grows with the square root of its aspect, so a square emblem and an
' 8:1 wordmark weigh about the same. aspect: 3 while unknown (0), held to
' 0.8 to 8.
function titleLogoSize(aspect as dynamic, maxWidth as integer, maxHeight as integer) as object
    a = titleLogoAspect(aspect)
    if a = 0 then a = 3
    if a < 0.8 then a = 0.8
    if a > 8 then a = 8
    width = maxWidth * 1.0
    if maxHeight * a < width then width = maxHeight * a
    balanced = Sqr(0.5 * maxWidth * maxHeight * a)
    if balanced < width then width = balanced
    return { width: Int(width + 0.5), height: Int(width / a + 0.5) }
end function

' The width a logo drawn width pixels wide is asked at: the server's
' smallest size bucket that holds it. The Roku draws its 1920 × 1080 layout
' at the TV's own pixels, so once its width is plenty, as for the app's
' other pictures.
function titleLogoAskedWidth(width as integer) as integer
    for each bucket in [160, 240, 320, 480, 640, 960, 1280, 1920]
        if bucket >= width then return bucket
    end for
    return 1920
end function

' The address of a logo (logo_url, "" for none) at the size it is drawn in
' a box of maxWidth × maxHeight (the whole box's width while its aspect is
' unknown), on a light theme's page or a dark one's: the server then turns
' around one that would vanish on it. "" without one. As urlImage, which
' would bring the HTTP helpers into TitleLogo.xml.
function titleLogoImage(server as string, path as dynamic, aspect as dynamic, maxWidth as integer, maxHeight as integer, light as boolean) as string
    if GetInterface(path, "ifString") = invalid or path = "" then return ""
    width = maxWidth
    if titleLogoAspect(aspect) > 0 then width = titleLogoSize(aspect, maxWidth, maxHeight).width
    url = path
    if Left(path, 1) = "/" then url = server + path
    if Instr(1, url, "?") > 0
        url = url + "&w="
    else
        url = url + "?w="
    end if
    url = url + titleLogoAskedWidth(width).ToStr() + "&on="
    if light then return url + "light"
    return url + "dark"
end function
