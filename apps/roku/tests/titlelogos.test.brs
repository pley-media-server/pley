' Title logos: their size in the box they take the title's place in, and
' the address they are asked at.

sub test_title_logos_weigh_about_the_same_whatever_their_shape()
    tkEqual(titleLogoSize(3, 928, 144), { width: 432, height: 144 }, "3:1, as tall as the box")
    tkEqual(titleLogoSize(8, 928, 144), { width: 731, height: 91 }, "a wordmark: wider, not as tall")
    tkEqual(titleLogoSize(1, 928, 144), { width: 144, height: 144 }, "a square emblem")
    tkEqual(titleLogoSize(20, 928, 144), titleLogoSize(8, 928, 144), "held to 8:1")
    tkEqual(titleLogoSize(0.5, 928, 144), { width: 115, height: 144 }, "held to 0.8:1")
    tkEqual(titleLogoSize(3, 460, 144), { width: 315, height: 105 }, "a narrow box: the area rule")
    tkEqual(titleLogoSize(12, 460, 144), { width: 460, height: 58 }, "never wider than the box")
end sub

sub test_title_logos_assume_three_to_one_until_measured()
    tkEqual(titleLogoSize(0, 928, 144), titleLogoSize(3, 928, 144))
    tkEqual(titleLogoSize(invalid, 928, 144), titleLogoSize(3, 928, 144))
    tkEqual(titleLogoAspect(invalid), 0)
    tkEqual(titleLogoAspect("3.2"), 0, "not a number")
    tkEqual(titleLogoAspect(-1), 0)
    tkTrue(Abs(titleLogoAspect(ParseJson("3.2")) - 3.2) < 0.001)
end sub

sub test_title_logos_are_asked_at_their_size_for_the_theme()
    server = "http://nas:7539"
    tkEqual(titleLogoImage(server, "/api/items/1/images/logo?v=50", 3, 928, 144, false), "http://nas:7539/api/items/1/images/logo?v=50&w=480&on=dark", "432 px wide: the 480 bucket")
    tkEqual(titleLogoImage(server, "/api/items/1/images/logo?v=50", 8, 928, 144, true), "http://nas:7539/api/items/1/images/logo?v=50&w=960&on=light", "a light theme")
    tkEqual(titleLogoImage(server, "/api/items/1/images/logo?v=50", 0, 928, 144, false), "http://nas:7539/api/items/1/images/logo?v=50&w=960&on=dark", "unknown aspect: the box's width")
    tkEqual(titleLogoImage(server, "/api/items/1/images/logo", 1, 928, 144, false), "http://nas:7539/api/items/1/images/logo?w=160&on=dark")
    tkEqual(titleLogoImage(server, "", 3, 928, 144, false), "")
    tkEqual(titleLogoImage(server, invalid, 3, 928, 144, false), "")
    tkEqual(titleLogoAskedWidth(2400), 1920)
end sub
