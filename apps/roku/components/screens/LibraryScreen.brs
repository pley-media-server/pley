' A library as the web app shows it: Recommended (GET
' /api/libraries/{id}/hubs, as rows), Library (GET …/items a page at a time,
' sorted and filtered as the chips at the right say, with the A to Z beside
' it when sorted by title) and Collections (GET …/collections, grouped by
' GET /api/collection-categories as the web's tab: a row a category when
' there are several, else a grid, filtered by Category for this visit).
' A mixed library, of movies and shows, has Folders (GET …/folders, a
' folder at a time) before them and Playlists (GET
' /api/playlists?library_id=) after them. The sort and filters it was left
' with are kept on the Roku for each server, profile and library
' (lib/Library.brs), and the Library tab shows them again.

sub init()
    ' Without it the page can't take the focus from what is in it
    ' (showMessage).
    m.top.focusable = true
    m.c = uiColors()
    ' The page dimmed behind the panel, in the theme's shade.
    m.top.findNode("dim").color = themeShade(m.c, 0.5)
    m.title = m.top.findNode("title")
    m.path = m.top.findNode("path")
    m.countLabel = m.top.findNode("count")
    m.tabs = m.top.findNode("tabs")
    m.viewChips = m.top.findNode("view")
    m.grid = m.top.findNode("grid")
    m.letters = m.top.findNode("letters")
    m.jumpTimer = m.top.findNode("jumpTimer")
    m.rows = m.top.findNode("rows")
    m.groups = m.top.findNode("groups")
    m.playlists = m.top.findNode("playlists")
    m.message = m.top.findNode("message")
    m.message.text = t("common.states.loading")
    m.retry = m.top.findNode("retry")
    m.retry.buttons = [t("common.actions.tryAgain")]
    m.panel = m.top.findNode("panel")
    m.panelTitle = m.top.findNode("panelTitle")
    ' A side panel's title as the player's and Settings' (a section's).
    m.panelTitle.font = uiType("section")
    m.choices = m.top.findNode("choices")
    m.menu = m.top.findNode("menu")
    m.panelHint = m.top.findNode("panelHint")
    m.started = false
    m.library = invalid
    m.mixed = false
    m.view = libDefaultView()
    m.viewKey = ""
    ' Whether the view is a row's See all's, which isn't kept.
    m.seeAll = false
    m.tabList = []
    ' The Library tab's titles: their places so far (empty frames where a
    ' page hasn't come), how many in all, the pages asked for ({ "3": true
    ' }), and which listing (sort and filters) the answers must be for.
    m.content = CreateObject("roSGNode", "ContentNode")
    m.total = -1
    m.pages = {}
    m.listing = 0
    ' Its A to Z (lib/Library.brs): invalid until every title's letter
    ' came; the one being made; and the place a jump waits for.
    m.alpha = invalid
    m.alphaMaking = invalid
    m.jumpTo = -1
    ' The other tabs, once loaded (invalid until then). The collections are
    ' tiles' fields (lib/Pages.brs pageCollectionTile), grouped with the
    ' categories once both came (the categories [] when they didn't): as
    ' rows in m.groups when there are several groups, else as the grid's
    ' content (m.collections); m.collectionsShown counts them.
    m.collectionTiles = invalid
    m.categories = invalid
    m.collections = invalid
    m.collectionsShown = 0
    ' The Category filter ("" for every category, or a category's id), and
    ' the groups it offers.
    m.collectionCategory = ""
    m.categoryGroups = []
    m.recommended = invalid
    m.recommendedKeys = []
    ' The Folders tab: the folders opened, the library's first level first
    ' (newLevel), and what is being read into the last of them (readFolder;
    ' invalid for nothing), counted so that an earlier reading's answer is
    ' left.
    m.levels = []
    m.reading = invalid
    m.readings = 0
    ' How many playlists the Playlists tab shows, -1 until the server said.
    m.playlistsShown = -1
    ' The scene's count of changes elsewhere, as last heeded.
    m.remoteSeen = 0
    ' What the titles can be filtered by, once the server said
    ' (lib/Library.brs's libFilters); whether it's being asked, and the
    ' filter whose choices wait for it.
    m.filters = invalid
    m.filtersAsked = false
    m.filterWanted = ""
    ' What the panel shows: "sort", "filters", or a filter's choices
    ' ("watched", "genre", "year", "resolution", "dynamic_range"), and the
    ' values of its choices; the Filter panel's rows' actions.
    m.panelKind = ""
    m.values = []
    m.menuActions = []
    ' Where the focus goes once the first answer comes: into the titles.
    m.focusContent = true
    m.lastFocus = m.grid
    m.tabs.observeField("chosen", "onTabChosen")
    m.viewChips.observeField("chosen", "onViewChosen")
    m.grid.observeField("itemSelected", "onSelected")
    m.grid.observeField("itemFocused", "onFocused")
    m.letters.observeField("chosen", "onLetter")
    m.jumpTimer.observeField("fire", "onJumpDue")
    m.rows.observeField("rowItemSelected", "onRowTile")
    m.groups.observeField("rowItemSelected", "onGroupTile")
    m.playlists.observeField("itemSelected", "onPlaylist")
    m.retry.observeField("buttonSelected", "onRetry")
    m.choices.observeField("itemSelected", "onChoice")
    m.menu.observeField("itemSelected", "onMenu")
    m.top.observeField("active", "onActive")
    m.top.observeField("refresh", "onRefresh")
    m.top.observeField("focusedChild", "onOwnFocus")
end sub

function pageSize() as integer
    return 70
end function

sub onActive()
    if not m.top.active
        m.lastFocus = m.tabs
        if m.viewChips.isInFocusChain() then m.lastFocus = m.viewChips
        inside = focusedInside()
        if inside <> invalid then m.lastFocus = inside
        return
    end if
    if not m.started
        m.started = true
        uiChangesSince()
        m.remoteSeen = m.top.getScene().remoteChanges
        m.library = m.top.params.library
        m.mixed = m.library.category = "mixed"
        m.title.text = m.library.name
        ' Beside five tabs there is no room for a long sort and filters: the
        ' chips are over the tabs (placeTitle), the count at the tabs' end.
        if m.mixed then m.countLabel.translation = [1424, 152]
        session = m.global.session
        m.viewKey = libViewKey(session.server, session.profileId, m.library.id)
        m.view = libLoadView(viewSection(), m.viewKey, m.library.kind)
        ' A row's See all (params.sort): the Library tab in the row's order.
        sort = httpString(m.top.params.sort)
        if sort <> ""
            m.view = libSeeAllView(sort, m.library.kind)
            m.seeAll = true
        end if
        m.tabList = libTabs(m.library.category)
        ' A music library's artists are square.
        if m.library.kind = "music"
            m.grid.itemSize = [220, 320]
            m.grid.numRows = 3
        end if
        chips = []
        for each shownTab in m.tabList
            chips.Push({ label: libTabLabel(shownTab, m.library.category), width: 0 })
        end for
        m.tabs.chips = chips
        m.letters.letters = libLetters()
        m.tabs.setFocus(true)
        showViewChips()
        showTab(m.view.tab)
        return
    end if
    ' What was played or marked meanwhile.
    for each change in uiChangesSince()
        onTitleChanged(change)
    end for
    if m.panel.visible
        if m.menu.visible
            m.menu.setFocus(true)
        else
            m.choices.setFocus(true)
        end if
    else if m.lastFocus.visible
        m.lastFocus.setFocus(true)
    else
        m.tabs.setFocus(true)
    end if
    ' A playlist renamed, emptied or deleted meanwhile.
    if m.view.tab = "playlists" then loadPlaylists()
    heedChanges()
end sub

' The libraries changed, or a title was watched on another device, while
' the page shows.
sub onRefresh()
    if m.top.active and m.started then heedChanges()
end sub

' What changed elsewhere since the page last asked: the folder shown is
' read again, and each over it once it shows.
sub heedChanges()
    changes = m.top.getScene().remoteChanges
    if changes = m.remoteSeen then return
    m.remoteSeen = changes
    for each level in m.levels
        level.stale = true
    end for
    if m.view.tab = "folders" then readFolder(true)
end sub

' Where each library's tab, sort and filters are kept on this Roku.
function viewSection() as object
    return CreateObject("roRegistrySection", "libraryViews")
end function

' Keeps the view on the Roku. A See all's order isn't kept: the sort and
' filters kept before stay until the person changes them.
sub keepView()
    if m.seeAll then return
    libSaveView(viewSection(), m.viewKey, m.view)
end sub

sub onTitleChanged(change as object)
    uiPatchTiles(m.content, change)
    uiPatchTiles(m.recommended, change)
    for each level in m.levels
        uiPatchTiles(level.content, change)
    end for
end sub

' --- Tabs ---

sub onTabChosen(event as object)
    shownTab = m.tabList[event.getData()]
    ' Folders chosen again goes back to the library's first level.
    if shownTab <> m.view.tab or m.levels.Count() > 1 then showTab(shownTab)
end sub

' Shows tab, loading it the first time; the Roku keeps it for next time.
sub showTab(wanted as string)
    m.view.tab = wanted
    keepView()
    while m.levels.Count() > 1
        m.levels.Pop()
    end while
    for i = 0 to m.tabList.Count() - 1
        if m.tabList[i] = wanted
            m.tabs.current = i
            m.tabs.focusIndex = i
        end if
    end for
    showViewChips()
    if focusedInside() <> invalid then m.tabs.setFocus(true)
    m.grid.visible = false
    m.rows.visible = false
    m.groups.visible = false
    m.playlists.visible = false
    m.retry.visible = false
    showLetters()
    if wanted = "folders"
        if m.levels.Count() = 0 then m.levels.Push(newLevel("", ""))
        m.levels[0].at = 0
        showFolder()
    else if wanted = "playlists"
        if m.playlistsShown < 0
            showMessage(t("common.states.loading"))
        else
            showContent()
        end if
        loadPlaylists()
    else if wanted = "library"
        m.grid.content = m.content
        if m.content.getChildCount() > 0 or m.total = 0
            showContent()
        else
            ' Its first page asked for, or on its way: the other tab's
            ' message goes.
            showMessage(t("common.states.loading"))
            loadPage(0)
        end if
    else if wanted = "collections"
        if m.collections = invalid
            showMessage(t("common.states.loading"))
            if m.collectionTiles = invalid then uiRequest({ method: "GET", path: "/api/libraries/" + urlValue(m.library.id) + "/collections", build: "collectionTiles" }, "onCollections")
            if m.categories = invalid then uiGet("/api/collection-categories", "onCategories")
        else
            m.grid.content = m.collections
            showContent()
        end if
    else
        if m.recommended = invalid
            showMessage(t("common.states.loading"))
            uiRequest({ method: "GET", path: "/api/libraries/" + urlValue(m.library.id) + "/hubs", build: "rows" }, "onRecommended")
        else
            showContent()
        end if
    end if
    showCount()
end sub

' The tab's titles, or what it says when it has none; the focus goes to
' them the first time they come.
sub showContent()
    shownTab = m.view.tab
    empty = ""
    if shownTab = "recommended"
        if m.recommended.getChildCount() = 0 then empty = t("browse.library.noRecommendations")
    else if shownTab = "collections"
        if m.collectionsShown = 0 then empty = t("browse.library.noCollections")
    else if shownTab = "playlists"
        if m.playlistsShown = 0 then empty = t("browse.library.noPlaylists")
    else if shownTab = "folders"
        if m.grid.content.getChildCount() = 0
            empty = t("browse.library.empty")
            if m.levels.Count() > 1 then empty = t("browse.home.empty")
        end if
    else if m.content.getChildCount() = 0
        empty = t("browse.library.empty")
        if libFiltered(m.view) then empty = t("browse.library.noMatches")
    end if
    if empty <> ""
        ' An empty folder has only its way back to focus.
        if m.levels.Count() > 1 then showMessage(empty, m.viewChips) else showMessage(empty)
        return
    end if
    m.message.visible = false
    m.retry.visible = false
    if m.retry.isInFocusChain() then m.top.setFocus(true)
    ' Several groups of collections are rows; one is the grid.
    grouped = shownTab = "collections" and m.groups.content <> invalid and m.groups.content.getChildCount() > 1
    m.rows.visible = shownTab = "recommended"
    m.groups.visible = grouped
    m.playlists.visible = shownTab = "playlists"
    m.grid.visible = shownTab <> "recommended" and shownTab <> "playlists" and not grouped
    showLetters()
    if m.focusContent and m.top.isInFocusChain() and not m.panel.visible
        m.focusContent = false
        focusContent()
    end if
    onOwnFocus()
end sub

' Text in the titles' place. The focus leaves them for heir: the tabs, or
' m.retry, which shows under the text then, the page itself while a folder
' loads, or an empty folder's Back.
sub showMessage(text as string, heir = invalid as dynamic)
    if heir = invalid then heir = m.tabs
    m.grid.visible = false
    m.rows.visible = false
    m.groups.visible = false
    m.playlists.visible = false
    m.retry.visible = heir.isSameNode(m.retry)
    showLetters()
    m.message.text = text
    m.message.visible = true
    if not m.panel.visible and m.top.isInFocusChain() and not m.viewChips.isInFocusChain() and not m.tabs.isInFocusChain() then heir.setFocus(true)
end sub

' The page itself has the focus while a folder loads, or when the menu
' gives it back to titles gone meanwhile: the titles showing take it.
sub onOwnFocus()
    if m.top.hasFocus() and not m.panel.visible then focusContent()
end sub

' What the focus goes to under the tabs, the titles or Try again; invalid
' while there is neither.
function shownInside() as dynamic
    for each node in [m.rows, m.groups, m.grid, m.playlists, m.retry]
        if node.visible then return node
    end for
    return invalid
end function

' What has the focus under the tabs, or invalid.
function focusedInside() as dynamic
    for each node in [m.grid, m.letters, m.rows, m.groups, m.playlists, m.retry]
        if node.isInFocusChain() then return node
    end for
    return invalid
end function

sub focusContent()
    inside = shownInside()
    if inside <> invalid then inside.setFocus(true)
end sub

sub showCount()
    if m.view.tab = "library" and m.total >= 0
        ' Filtered, how many of the library's: "3 of 175 movies".
        if libFiltered(m.view) and httpNumber(m.library.itemCount, -1) >= m.total
            m.countLabel.text = fmtCountOf(m.total, m.library.itemCount, m.library.category)
        else
            m.countLabel.text = fmtCount(m.total, m.library.category)
        end if
    else if m.view.tab = "collections" and m.collections <> invalid
        m.countLabel.text = t("browse.counts.collections", { count: m.collectionsShown })
    else
        m.countLabel.text = fmtCount(m.library.itemCount, m.library.category)
    end if
end sub

sub onCollections(event as object)
    answer = event.getData()
    if not answer.ok
        if not uiFailed(answer) and m.view.tab = "collections" then showMessage(answer.message)
        return
    end if
    m.collectionTiles = httpArray(answer.data.tiles)
    showCollections()
end sub

' Without them, the collections' own categories stand in, in the order
' they come (lib/Pages.brs pageCollectionGroups).
sub onCategories(event as object)
    answer = event.getData()
    m.categories = []
    if answer.ok then m.categories = pageCategories(answer.data)
    showCollections()
end sub

' The collections by category, filtered, once both answers came: the
' grid's content when one group shows (no heading), else a row each.
sub showCollections()
    if m.collectionTiles = invalid or m.categories = invalid then return
    m.categoryGroups = pageCollectionGroups(m.collectionTiles, m.categories, "")
    ' A category emptied since it was chosen filters nothing.
    chosen = false
    for each group in m.categoryGroups
        if group.key = m.collectionCategory then chosen = true
    end for
    if not chosen then m.collectionCategory = ""
    groups = pageCollectionGroups(m.collectionTiles, m.categories, m.collectionCategory)
    m.collectionsShown = 0
    for each group in groups
        m.collectionsShown = m.collectionsShown + group.tiles.Count()
    end for
    ' The focus leaves what changes under it.
    if m.view.tab = "collections" and (m.groups.isInFocusChain() or m.grid.isInFocusChain()) then m.tabs.setFocus(true)
    if groups.Count() > 1
        m.groups.content = nodesRows(groups)
        m.collections = CreateObject("roSGNode", "ContentNode")
    else
        m.groups.content = invalid
        tiles = []
        if groups.Count() = 1 then tiles = groups[0].tiles
        m.collections = nodesContent(tiles)
    end if
    if m.view.tab <> "collections" then return
    m.grid.content = m.collections
    showViewChips()
    showCount()
    showContent()
end sub

sub onGroupTile(event as object)
    position = event.getData()
    row = m.groups.content.getChild(position[0])
    if row <> invalid then uiOpenTile(row.getChild(position[1]))
end sub

sub onRecommended(event as object)
    answer = event.getData()
    if not answer.ok
        if not uiFailed(answer) and m.view.tab = "recommended" then showMessage(answer.message)
        return
    end if
    content = event.getRoSGNode().content
    if content = invalid then content = CreateObject("roSGNode", "ContentNode")
    sizes = []
    heights = []
    m.recommendedKeys = []
    for each row in answer.data.rows
        m.recommendedKeys.Push(row.key)
        shape = contentRowSize(row.wide, row.square)
        sizes.Push(shape.size)
        heights.Push(shape.height)
    end for
    m.recommended = content
    if sizes.Count() > 0
        m.rows.rowItemSize = sizes
        m.rows.rowHeights = heights
        m.rows.content = content
    end if
    if m.view.tab = "recommended" then showContent()
end sub

' --- The Folders tab ---

' A folder opened, key "" for the library's first level: { key; names,
' where it is (libFolderPath); content, its tiles, invalid until its first
' page came; listed and more, how far it was read; held, what its tiles are
' known by (libFolderHeld); sigs, its pages' fingerprints; at, the tile the
' focus was on as another opened; stale, whether something changed since it
' was read }.
function newLevel(key as string, name as string) as object
    names = []
    if key <> "" then names = libFolderPath(key, name)
    return { key: key, names: names, content: invalid, listed: 0, more: false, held: libFolderHeld(), sigs: "", at: 0, stale: false }
end function

' The folder opened last, at the tile it was left on; the first time, once
' its first page came.
sub showFolder()
    libLetGoOfReading(m.reading)
    m.reading = invalid
    level = m.levels.Peek()
    if level.content = invalid
        showMessage(t("common.states.loading"), m.top)
        readFolder(true)
        return
    end if
    m.grid.content = level.content
    if level.at > 0 then m.grid.jumpToItem = level.at
    showContent()
    if level.stale then readFolder(true)
end sub

sub openFolder(tile as object)
    m.levels.Peek().at = m.grid.itemFocused
    m.levels.Push(newLevel(tile.folderKey, tile.title))
    showViewChips()
    showFolder()
end sub

' The folder above, on the one it came from.
sub leaveFolder()
    m.levels.Pop()
    showViewChips()
    showFolder()
    focusContent()
end sub

' Reads the folder shown: afresh, as many titles as it had, or its next
' page.
sub readFolder(afresh as boolean)
    level = m.levels.Peek()
    m.reading = { level: level, afresh: false, content: level.content, listed: level.listed, held: level.held, sigs: level.sigs, wanted: 0 }
    if afresh
        level.stale = false
        m.reading = { level: level, afresh: true, content: CreateObject("roSGNode", "ContentNode"), listed: 0, held: libFolderHeld(), sigs: "", wanted: level.listed }
    end if
    askFolder()
end sub

sub askFolder()
    m.readings = m.readings + 1
    uiRequest({ method: "GET", path: libFolderQuery(m.library.id, m.reading.level.key, m.reading.listed), build: "folder", reading: m.readings }, "onFolder")
end sub

sub onFolder(event as object)
    request = event.getRoSGNode()
    reading = m.reading
    if reading = invalid or request.spec.reading <> m.readings then return
    level = reading.level
    answer = event.getData()
    if not answer.ok
        libLetGoOfReading(reading)
        m.reading = invalid
        ' With tiles showing, asked again as the focus nears their end, as
        ' something changes, or as the folder shows again.
        if level.content = invalid and not uiFailed(answer) and m.view.tab = "folders" then showMessage(answer.message, m.retry)
        return
    end if
    page = answer.data
    nodes = libFolderNew(request.content.getChildren(-1, 0), reading.held)
    if nodes.Count() > 0 then reading.content.appendChildren(nodes)
    reading.listed = reading.listed + page.listed
    reading.sigs = reading.sigs + page.sig + " "
    if page.more and (reading.listed < reading.wanted or reading.content.getChildCount() = 0)
        askFolder()
        return
    end if
    m.reading = invalid
    level.listed = reading.listed
    level.held = reading.held
    level.more = page.more
    ' The same as before, read again, or a page more: nothing moves.
    same = reading.wanted > 0 and reading.sigs = level.sigs
    level.sigs = reading.sigs
    if same or reading.content.isSameNode(level.content)
        nearFolderEnd()
        return
    end if
    shown = m.view.tab = "folders"
    if level.content <> invalid and shown then level.at = placeKept(level.content, reading.content, m.grid.itemFocused)
    level.content = reading.content
    if shown then showFolder()
end sub

' Where the focus goes as a folder's tiles change under it.
function placeKept(was as object, fresh as object, at as integer) as integer
    focused = was.getChild(at)
    if focused = invalid then return 0
    folderKey = ""
    if focused.kind = "folder" then folderKey = focused.folderKey
    return libFolderFocus(fresh.getChildren(-1, 0), folderKey, focused.itemId, at)
end function

' Two rows before the folder's end, its next page comes.
sub nearFolderEnd()
    if m.view.tab <> "folders" or m.reading <> invalid or not m.levels.Peek().more then return
    if m.grid.content.getChildCount() - m.grid.itemFocused <= 14 then readFolder(false)
end sub

' --- The Playlists tab ---

' Asked for each time the tab or the page shows.
sub loadPlaylists()
    uiRequest({ method: "GET", path: urlWithQuery("/api/playlists", { library_id: m.library.id }), build: "playlists" }, "onPlaylists")
end sub

sub onPlaylists(event as object)
    answer = event.getData()
    if not answer.ok
        if m.playlistsShown < 0 and not uiFailed(answer) and m.view.tab = "playlists" then showMessage(answer.message, m.retry)
        return
    end if
    m.playlistsShown = answer.data.shown
    focused = m.playlists.itemFocused
    m.playlists.content = event.getRoSGNode().content
    if focused > 0 and focused < m.playlistsShown then m.playlists.jumpToItem = focused
    if m.view.tab = "playlists" then showContent()
end sub

sub onPlaylist(event as object)
    uiOpenTile(m.playlists.content.getChild(event.getData()))
end sub

' Try again under a folder or the playlists that didn't come.
sub onRetry()
    showMessage(t("common.states.loading"), m.top)
    if m.view.tab = "playlists"
        loadPlaylists()
    else
        readFolder(true)
    end if
end sub

' --- The Library tab ---

' A page of posters, by its number; the task makes their ContentNodes.
sub loadPage(page as integer)
    at = page * pageSize()
    if page < 0 or m.pages.DoesExist(page.ToStr()) or (m.total >= 0 and at >= m.total) then return
    m.pages[page.ToStr()] = true
    if m.content.getChildCount() = 0 then showMessage(t("common.states.loading"))
    query = libQuery(m.view, at, pageSize())
    path = urlWithQuery("/api/libraries/" + urlValue(m.library.id) + "/items", query)
    uiRequest({ method: "GET", path: path, build: "tiles", badges: libShowsBadges(m.view), bitrate: m.view.sort = "bitrate", listing: m.listing, page: page }, "onPage")
end sub

sub onPage(event as object)
    request = event.getRoSGNode()
    spec = request.spec
    if spec.listing <> m.listing then return
    answer = event.getData()
    if not answer.ok
        ' Asked again when the focus comes near it.
        m.pages.Delete(spec.page.ToStr())
        if m.content.getChildCount() = 0 and not uiFailed(answer) and m.view.tab = "library" then showMessage(answer.message)
        return
    end if
    page = answer.data
    at = spec.page * pageSize()
    m.total = page.total
    nodes = []
    if request.content <> invalid then nodes = request.content.getChildren(-1, 0)
    place(at, nodes)
    ' An empty page ends the listing, whatever the total said.
    if page.listed = 0 then m.total = at
    count = m.content.getChildCount()
    if m.total >= 0 and count > m.total then m.content.removeChildrenIndex(count - m.total, m.total)
    askLetters()
    ' A jump waited for this page.
    if m.jumpTo >= 0 and m.jumpTo < m.content.getChildCount() then m.jumpTimer.control = "start"
    if m.view.tab <> "library" then return
    showCount()
    showContent()
end sub

' A page's tiles at at. The places between the last title here and the
' page (a jump far down) are empty frames until their titles come: plain
' ContentNodes, which Tile draws as frames, made in one native call however
' many (a library of thousands). The tiles take the frames' places, or
' come after the rest.
sub place(at as integer, nodes as object)
    count = m.content.getChildCount()
    if at > count
        m.content.createChildren(at - count, "ContentNode")
        count = at
    end if
    over = []
    after = []
    for i = 0 to nodes.Count() - 1
        if at + i < count
            over.Push(nodes[i])
        else
            after.Push(nodes[i])
        end if
    end for
    if over.Count() > 0 then m.content.replaceChildren(over, at)
    if after.Count() > 0 then m.content.appendChildren(after)
end sub

' The pages near the focus come, and the A to Z follows it.
sub onFocused(event as object)
    nearFolderEnd()
    if m.view.tab <> "library" then return
    near(event.getData())
    if m.alpha <> invalid then m.letters.current = libAlphaLetterAt(m.alpha, event.getData())
end sub

' Two rows before a page's end, the next page comes; two rows into a page
' (after a jump), the one before.
sub near(index as integer)
    page = Int(index / pageSize())
    loadPage(page)
    if index - page * pageSize() < 14 then loadPage(page - 1)
    if (page + 1) * pageSize() - index <= 14 then loadPage(page + 1)
end sub

sub onSelected(event as object)
    tile = m.grid.content.getChild(event.getData())
    if m.view.tab = "folders" and tile <> invalid and tile.kind = "folder"
        openFolder(tile)
    else
        uiOpenTile(tile)
    end if
end sub

' A title opens; See all shows the Library tab in its row's order, which
' isn't kept, the focus in the titles once they come.
sub onRowTile(event as object)
    position = event.getData()
    row = m.rows.content.getChild(position[0])
    if row = invalid then return
    tile = row.getChild(position[1])
    if tile <> invalid and tile.kind = "more" and tile.hasField("sort")
        m.view = libSeeAllView(tile.sort, m.library.kind)
        m.seeAll = true
        m.focusContent = true
        relist()
        showTab("library")
        return
    end if
    uiOpenTile(tile)
end sub

' The sort and the filters as chips, at the right of the tabs; on the
' Collections tab, its Category filter, where there are two groups or
' more to choose between; in a folder, Back.
sub showViewChips()
    grouped = m.view.tab = "collections" and m.collectionTiles <> invalid and m.categories <> invalid and m.categoryGroups.Count() > 1
    m.viewChips.visible = m.view.tab = "library" or grouped or m.levels.Count() > 1
    if not m.viewChips.visible and m.viewChips.isInFocusChain() then m.tabs.setFocus(true)
    if m.view.tab = "library"
        showLibraryChips()
    else if grouped
        showCollectionChips()
    else if m.levels.Count() > 1
        m.viewChips.chips = [{ label: t("common.actions.back"), icon: "arrow-left", width: 0 }]
        m.viewChips.current = -1
        m.viewChips.focusIndex = 0
    end if
    m.viewChips.translation = [1824 - m.viewChips.rowWidth, 132]
    if m.mixed then placeTitle()
end sub

' A mixed library's chips at the end of its title's line, and between
' them, in a folder, where it is. A long name gives way to that down to
' half of the line; the path then loses its first folders.
sub placeTitle()
    room = 1632
    if m.viewChips.visible
        m.viewChips.translation = [1824 - m.viewChips.rowWidth, 44]
        room = room - m.viewChips.rowWidth - 32
    end if
    names = []
    if m.levels.Count() > 1 then names.Append(m.levels.Peek().names)
    m.path.visible = names.Count() > 0
    if names.Count() = 0
        m.title.width = room
        return
    end if
    m.title.width = 0
    title = Int(m.title.boundingRect().width) + 2
    m.path.width = 0
    m.path.text = names.Join(" / ")
    left = room - Int(m.path.boundingRect().width) - 26
    if left < room / 2 then left = Int(room / 2)
    if title > left then title = left
    m.title.width = title
    room = room - title - 24
    while names.Count() > 1 and m.path.boundingRect().width > room
        names.Shift()
        m.path.text = "… / " + names.Join(" / ")
    end while
    m.path.width = room
    m.path.translation = [192 + title + 24, 74]
end sub

sub showLibraryChips()
    ' As wide as their words, the filters' at most 420 pixels, so that many
    ' filters clear the tabs; the filters' led by the sliders, as Android
    ' TV's Filter chip, or by the accent's check once some are kept.
    filterLabel = libFilterLabel(m.view)
    filterWidth = 0
    if Len(filterLabel) > 20 then filterWidth = 420
    filterIcon = "sliders-horizontal"
    if libFiltered(m.view) then filterIcon = "check"
    m.viewChips.chips = [libSortChip(m.view.sort, m.view.order), { label: filterLabel, icon: filterIcon, width: filterWidth }]
    m.viewChips.current = -1
    if libFiltered(m.view) then m.viewChips.current = 1
end sub

sub showCollectionChips()
    chosen = m.collectionCategory <> ""
    m.viewChips.chips = [chipOf(collectionCategoryLabel(), chosen)]
    m.viewChips.current = -1
    if chosen then m.viewChips.current = 0
    m.viewChips.focusIndex = 0
end sub

' A chip as wide as its words, at most 400 pixels: a long category's name
' clears the tabs. A category chosen leads with the accent's check.
function chipOf(label as string, chosen as boolean) as object
    width = 0
    if Len(label) > 22 then width = 400
    chip = { label: label, width: width }
    if chosen then chip.icon = "check"
    return chip
end function

' The category the Collections tab shows, in words.
function collectionCategoryLabel() as string
    for each group in m.categoryGroups
        if group.key = m.collectionCategory then return group.title
    end for
    return t("browse.collections.allCategories")
end function

' A new sort or filters: the Roku keeps them, and the titles come again.
sub applyView()
    m.seeAll = false
    keepView()
    relist()
end sub

' The Library tab's titles of the view, from the top, with their A to Z.
sub relist()
    showViewChips()
    m.listing = m.listing + 1
    m.content = CreateObject("roSGNode", "ContentNode")
    m.grid.content = m.content
    m.total = -1
    m.pages = {}
    m.alpha = invalid
    m.alphaMaking = invalid
    m.jumpTo = -1
    showLetters()
    loadPage(0)
end sub

' --- The A to Z ---

' Sorted by title with more than 30 titles, the listing's letters come in
' pages of a thousand, once the first page said how many there are.
sub askLetters()
    if m.alpha <> invalid or m.alphaMaking <> invalid or not libShowsJump(m.view, m.total) then return
    m.alphaMaking = libAlphaNew()
    loadLetters()
end sub

sub loadLetters()
    query = libQuery(m.view, m.alphaMaking.count, 1000)
    uiRequest({ method: "GET", path: urlWithQuery("/api/libraries/" + urlValue(m.library.id) + "/items", query), build: "letters", listing: m.listing }, "onLetters")
end sub

' Without an answer, this listing has no A to Z.
sub onLetters(event as object)
    if event.getRoSGNode().spec.listing <> m.listing or m.alphaMaking = invalid then return
    answer = event.getData()
    if not answer.ok then return
    page = answer.data
    libAlphaAdd(m.alphaMaking, page.runs, page.listed)
    if page.listed > 0 and m.alphaMaking.count < page.total
        loadLetters()
        return
    end if
    m.alpha = m.alphaMaking
    has = []
    for i = 0 to 26
        has.Push(libAlphaHas(m.alpha, i))
    end for
    m.letters.has = has
    m.letters.current = libAlphaLetterAt(m.alpha, m.grid.itemFocused)
    showLetters()
end sub

' Beside the Library tab's grid while it shows, once its letters came.
sub showLetters()
    shown = m.alpha <> invalid and m.view.tab = "library" and m.grid.visible
    if not shown and m.letters.isInFocusChain()
        if m.grid.visible
            m.grid.setFocus(true)
        else
            m.tabs.setFocus(true)
        end if
    end if
    m.letters.visible = shown
end sub

' OK on a letter: the grid at its first title (lib/Library.brs's
' libAlphaJump), once that title's page is here.
sub onLetter(event as object)
    if m.alpha = invalid then return
    target = libAlphaJump(m.alpha, event.getData())
    if target < m.content.getChildCount()
        jumpTo(target)
    else
        m.jumpTo = target
        loadPage(Int(target / pageSize()))
    end if
end sub

' The page a jump waited for came: the grid goes there, unless the focus
' left the letters meanwhile.
sub onJumpDue()
    if m.jumpTo >= 0 and m.letters.isInFocusChain() then jumpTo(m.jumpTo)
    m.jumpTo = -1
end sub

sub jumpTo(position as integer)
    m.grid.jumpToItem = position
    m.grid.setFocus(true)
    near(position)
end sub

' --- The sort's and the filters' panel ---

sub onViewChosen(event as object)
    if m.view.tab = "folders"
        leaveFolder()
        return
    end if
    if m.view.tab = "collections"
        openCollectionCategories()
        return
    end if
    if event.getData() = 0
        openSort()
    else
        openFilters()
    end if
end sub

' The Collections tab's Category filter: every category, then each of
' the library's, Other among them, in the categories' order.
sub openCollectionCategories()
    labels = [t("browse.collections.allCategories")]
    values = [""]
    current = 0
    for each group in m.categoryGroups
        if group.key = m.collectionCategory then current = values.Count()
        labels.Push(group.title)
        values.Push(group.key)
    end for
    showChoices("collectionCategory", t("browse.collections.category"), labels, values, current, "")
end sub

sub openSort()
    labels = []
    values = []
    current = 0
    for each sort in libSorts(m.library.kind)
        if sort.id = m.view.sort then current = values.Count()
        labels.Push(sort.label)
        values.Push(sort.id)
    end for
    ' The order shows as the current sort's arrow, up rising, down falling;
    ' OK on it turns it around (onChoice).
    arrow = "down"
    if m.view.order = "asc" then arrow = "up"
    showChoices("sort", t("browse.library.sortBy"), labels, values, current, arrow)
end sub

' The filters, each with what it keeps; OK opens its choices. Once some
' are set, Clear filters and Save as…. What the titles can be filtered by
' is asked the first time: Resolution and Dynamic range join the rows when
' it comes, the focus staying on its row.
sub openFilters()
    m.panelKind = "filters"
    m.panelTitle.text = t("browse.library.filter")
    rows = libFilterRows(m.view, m.library.kind, m.filters)
    at = m.menu.itemFocused
    focused = ""
    if at >= 0 and at < m.menuActions.Count() then focused = m.menuActions[at]
    m.menuActions = []
    for i = 0 to rows.Count() - 1
        m.menuActions.Push(rows[i].action)
        if rows[i].action = focused then at = i
    end for
    m.menu.content = nodesContent(rows)
    if at > 0 and at < rows.Count() then m.menu.jumpToItem = at
    m.panelHint.text = ""
    m.choices.visible = false
    m.menu.visible = true
    m.panel.visible = true
    m.menu.setFocus(true)
    if m.filters = invalid then askFilters()
end sub

sub onMenu(event as object)
    at = event.getData()
    if at < 0 or at >= m.menuActions.Count() then return
    action = m.menuActions[at]
    if action = "watched"
        current = 0
        if m.view.watched = "false" then current = 1
        if m.view.watched = "true" then current = 2
        labels = [libWatchedLabel(""), libWatchedLabel("false"), libWatchedLabel("true")]
        showChoices("watched", t("browse.library.show"), labels, ["", "false", "true"], current, "")
    else if action = "clear"
        libClearFilters(m.view)
        applyView()
        openFilters()
    else if action = "save"
        saveAs()
    else if m.filters = invalid
        ' Its choices once the server says what they are.
        m.filterWanted = action
        m.panelHint.text = t("common.states.loading")
        askFilters()
    else
        openFilter(action)
    end if
end sub

sub askFilters()
    if m.filtersAsked then return
    m.filtersAsked = true
    uiRequest({ method: "GET", path: "/api/libraries/" + urlValue(m.library.id) + "/filters" }, "onFilters")
end sub

' --- Save as… ---

' These filters, and the order, as a smart playlist (POST /api/playlists
' with library_id and smart_filter): its name typed on the keyboard, what
' it finds said above. The panel closes, back to the Filter chip.
sub saveAs()
    closePanel()
    m.smartFilter = libSmartFilter(m.view)
    dialog = uiDialog("keyboard")
    dialog.title = t("browse.library.saveFilters")
    dialog.message = [t("browse.library.saveFiltersHint", { filters: libSmartFilterWords(m.view).Join(" · ") })]
    dialog.buttons = [t("common.actions.cancel"), t("common.actions.save")]
    dialog.focusButton = 1
    dialog.observeField("buttonSelected", "onSaveNamed")
    uiShowDialog(dialog)
end sub

sub onSaveNamed(event as object)
    dialog = uiShownDialog()
    name = ""
    if dialog <> invalid then name = dialog.text.Trim()
    uiCloseDialog()
    if event.getData() <> 1 or name = "" then return
    uiRequest({ method: "POST", path: "/api/playlists", json: { title: name, library_id: m.library.id, smart_filter: m.smartFilter } }, "onSaved")
end sub

' Saved: the new playlist's page.
sub onSaved(event as object)
    answer = event.getData()
    if answer.ok and httpObject(answer.data) <> invalid
        uiNavigate({ to: "playlist", params: { id: answer.data.id, title: httpSentence(answer.data.title) } })
    else if not uiFailed(answer)
        uiMessage(t("common.states.failed"), [pagePlaylistRefusal(answer)])
    end if
end sub

' Asked again the next time the panel opens when it didn't come. Once it
' does, the filter chosen meanwhile opens; else the Filter panel, showing,
' takes the rows it adds.
sub onFilters(event as object)
    m.filtersAsked = false
    wanted = m.filterWanted
    m.filterWanted = ""
    answer = event.getData()
    if not answer.ok or answer.data = invalid
        ' Only the Filter panel waits for it: another panel's hint stays its own.
        if not uiFailed(answer) and m.panel.visible and m.panelKind = "filters" then m.panelHint.text = answer.message
        return
    end if
    m.filters = libFilters(answer.data)
    if not m.panel.visible or m.panelKind <> "filters" then return
    if wanted <> ""
        openFilter(wanted)
    else if libFilterRows(m.view, m.library.kind, m.filters).Count() <> m.menuActions.Count()
        openFilters()
    end if
end sub

' A genre, a year, a resolution or a dynamic range to keep, or Any.
sub openFilter(kind as string)
    current = 0
    if kind = "genre"
        labels = [t("browse.library.allGenres")]
        values = [""]
        for each genre in m.filters.genres
            if genre = m.view.genre then current = values.Count()
            labels.Push(genre)
            values.Push(genre)
        end for
        showChoices("genre", t("browse.library.genre"), labels, values, current, "")
    else if kind = "resolution"
        choices = libQualityChoices(fmtResolutions(), m.filters.resolutions, m.view.resolution, t("browse.library.allResolutions"))
        showChoices("resolution", t("browse.library.resolution"), choices.labels, choices.values, choices.current, "")
    else if kind = "dynamic_range"
        choices = libQualityChoices(fmtDynamicRanges(), m.filters.dynamicRanges, m.view.dynamic_range, t("browse.library.allDynamicRanges"))
        showChoices("dynamic_range", t("browse.library.dynamicRange"), choices.labels, choices.values, choices.current, "")
    else
        labels = [t("browse.library.allYears")]
        values = [0]
        for each year in m.filters.years
            if year = m.view.year then current = values.Count()
            labels.Push(urlValue(year))
            values.Push(year)
        end for
        showChoices("year", t("browse.library.year"), labels, values, current, "")
    end if
end sub

' The current choice checked, or, given an arrow ("up", "down"), marked
' with it.
sub showChoices(kind as string, title as string, labels as object, values as object, current as integer, arrow as string)
    m.panelKind = kind
    m.values = values
    m.panelTitle.text = title
    items = []
    for i = 0 to labels.Count() - 1
        mark = ""
        if i = current then mark = arrow
        items.Push({ title: labels[i], checked: i = current and arrow = "", arrow: mark })
    end for
    m.choices.content = nodesContent(items)
    m.choices.jumpToItem = current
    m.panelHint.text = ""
    m.menu.visible = false
    m.choices.visible = true
    m.panel.visible = true
    m.choices.setFocus(true)
end sub

sub onChoice(event as object)
    at = event.getData()
    if at < 0 or at >= m.values.Count() then return
    value = m.values[at]
    kind = m.panelKind
    if kind = "collectionCategory"
        m.collectionCategory = value
        closePanel()
        showCollections()
        return
    end if
    if kind = "sort"
        if value = m.view.sort
            if m.view.order = "asc"
                m.view.order = "desc"
            else
                m.view.order = "asc"
            end if
        else
            m.view.sort = value
            m.view.order = libDefaultOrder(value)
        end if
        closePanel()
        applyView()
        return
    end if
    if kind = "watched" then m.view.watched = value
    if kind = "genre" then m.view.genre = value
    if kind = "year" then m.view.year = value
    if kind = "resolution" then m.view.resolution = value
    if kind = "dynamic_range" then m.view.dynamic_range = value
    applyView()
    openFilters()
end sub

sub closePanel()
    m.panel.visible = false
    m.panelKind = ""
    ' A filter picked while its choices were loading is forgotten with the panel.
    m.filterWanted = ""
    m.viewChips.setFocus(true)
end sub

' Down from the chips goes to the titles, up from their top row (or the
' A to Z's first letter) back; right from the last tab reaches the sort
' and filters, and from the grid's last column the A to Z, at the letter
' of the title it leaves, which Left goes back to. A mixed library's chips
' are over its tabs, Up from them. Back closes the panel (a filter's
' choices go back to the filters), and in a folder goes to the one above.
' The Options key on a title offers what can be done with it.
function onKeyEvent(key as string, press as boolean) as boolean
    if not press then return false
    if m.panel.visible
        if key = "back" or key = "left"
            if m.panelKind <> "sort" and m.panelKind <> "filters" and Left(m.panelKind, 10) <> "collection"
                openFilters()
            else
                closePanel()
            end if
            return true
        end if
        return false
    end if
    if key = "back" and m.levels.Count() > 1
        leaveFolder()
        return true
    end if
    if m.mixed and key = "down" and m.viewChips.isInFocusChain()
        m.tabs.setFocus(true)
        return true
    end if
    if m.mixed and key = "up" and m.tabs.isInFocusChain() and m.viewChips.visible
        m.viewChips.setFocus(true)
        return true
    end if
    chips = m.tabs.isInFocusChain() or m.viewChips.isInFocusChain()
    if key = "down" and chips and shownInside() <> invalid
        focusContent()
        return true
    end if
    if key = "up" and (focusedInside() <> invalid or m.top.hasFocus())
        m.tabs.setFocus(true)
        return true
    end if
    if key = "right" and m.grid.isInFocusChain() and m.letters.visible
        m.letters.focusIndex = m.letters.current
        m.letters.setFocus(true)
        return true
    end if
    if key = "left" and m.letters.isInFocusChain()
        m.grid.setFocus(true)
        return true
    end if
    if key = "right" and m.tabs.isInFocusChain() and m.viewChips.visible
        m.viewChips.focusIndex = 0
        m.viewChips.setFocus(true)
        return true
    end if
    if key = "left" and m.viewChips.isInFocusChain()
        m.tabs.setFocus(true)
        return true
    end if
    ' Play plays the title in focus, as on Roku's own screens.
    tile = gridTile()
    if key = "play" and tile <> invalid
        if httpString(tile.kind) = "folder"
            openFolder(tile)
        else
            uiPlayTile(tile)
        end if
        return true
    end if
    if key = "play" and (m.rows.isInFocusChain() or m.groups.isInFocusChain())
        list = m.rows
        if m.groups.isInFocusChain() then list = m.groups
        position = list.rowItemFocused
        row = list.content.getChild(position[0])
        if row <> invalid then uiPlayTile(row.getChild(position[1]))
        return true
    end if
    if key = "options" and tile <> invalid
        uiTileOptions(tile, false)
        return true
    end if
    if key = "options" and m.groups.isInFocusChain()
        position = m.groups.rowItemFocused
        row = m.groups.content.getChild(position[0])
        if row <> invalid then uiTileOptions(row.getChild(position[1]), false)
        return true
    end if
    if key = "options" and m.rows.isInFocusChain()
        position = m.rows.rowItemFocused
        row = m.rows.content.getChild(position[0])
        if row <> invalid then uiTileOptions(row.getChild(position[1]), contentContinueWatching(m.recommendedKeys[position[0]]))
        return true
    end if
    return false
end function

' The tile in focus in the grid or among the playlists, or invalid.
function gridTile() as dynamic
    for each grid in [m.grid, m.playlists]
        if grid.isInFocusChain() and grid.content <> invalid then return grid.content.getChild(grid.itemFocused)
    end for
    return invalid
end function
