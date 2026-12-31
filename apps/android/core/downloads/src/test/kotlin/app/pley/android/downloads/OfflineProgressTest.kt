package app.pley.android.downloads

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import app.pley.android.data.AppSettings
import app.pley.android.data.DownloadState
import app.pley.android.data.Session
import app.pley.android.data.Settings
import app.pley.android.model.ItemDetail
import app.pley.android.model.ItemKind
import app.pley.android.model.Marker
import app.pley.android.model.MarkerKind
import app.pley.android.model.Me
import app.pley.android.model.MediaFile
import app.pley.android.model.PleyJson
import app.pley.android.model.ProgressReport
import app.pley.android.model.ProgressState
import app.pley.android.testing.network.FakePleyApi
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** What a download played here keeps, and tells the server: [AppDownloads.report] with [FinishedPlays]' rules. */
@RunWith(RobolectricTestRunner::class)
class OfflineProgressTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val server = "https://pley.example.com"
    private val hour = 3_600_000L
    private var now = 1_000_000_000_000L
    private val api = FakePleyApi(server)
    private val key = Key(server, 1, 42)

    private val store by lazy { DownloadStore(folder.root.resolve("downloads")) }
    private val queue by lazy { PendingReports(folder.root.resolve("reports.json")) }
    private val downloads by lazy {
        AppDownloads(
            context = ApplicationProvider.getApplicationContext<Context>(),
            session = MutableStateFlow(Session(server, Me(id = 1, username = "a", name = "a"), emptySet())),
            settings = object : AppSettings {
                override val settings: Flow<Settings> = flowOf(Settings())
                override suspend fun update(change: (Settings) -> Settings) = Unit
            },
            sources = object : DownloadSources {
                override fun api(server: String, userId: Long) = api
                override fun media(server: String) = OkHttpClient()
                override fun subtitles(server: String) = OkHttpClient()
                override val images = OkHttpClient()
            },
            store = store,
            reports = queue,
            gate = object : NetworkGate {
                override fun open(mobile: Boolean, server: String?) = true
                override suspend fun await(mobile: Boolean, timeoutMs: Long, server: String?) = true
            },
            scope = CoroutineScope(Dispatchers.Default),
            clock = { now },
        )
    }

    /** An hour of [kind] downloaded, its file 7, with [markers] in its saved details. */
    private fun saved(kind: ItemKind = ItemKind.Movie, markers: List<Marker> = emptyList(), positionMs: Long = 0) {
        store.add(
            listOf(
                Saved(
                    server, 1, key.itemId, fileId = 7, kind = kind, title = "A", durationMs = hour, addedAt = 0,
                    container = "mkv", state = DownloadState.Done, extrasSaved = true, positionMs = positionMs,
                ),
            ),
        )
        val saved = store.get(key)!!
        store.dirOf(saved).mkdirs()
        store.mediaOf(saved).writeText("x")
        val detail = ItemDetail(
            id = key.itemId, libraryId = 1, kind = kind, title = "A", durationMs = hour,
            files = listOf(MediaFile(7, "a.mkv", durationMs = hour), MediaFile(8, "b.mkv", durationMs = hour)), markers = markers,
        )
        store.detailOf(saved).writeText(PleyJson.encodeToString(ItemDetail.serializer(), detail))
    }

    private fun at(second: Long, state: ProgressState = ProgressState.Playing) =
        runBlocking { downloads.report(key.itemId, ProgressReport(positionMs = second * 1000, durationMs = hour, state = state)) }

    private fun offline() = api.fail("reportProgress", IOException("away"))
    private fun place() = store.get(key)!!.let { it.positionMs / 1000 to it.watched }
    private fun waiting() = queue.of(server, 1).map { it.positionMs / 1000 }
    private fun sent() = api.calls("reportProgress").map { (it.args[1] as ProgressReport).positionMs / 1000 }

    @Test
    fun theCreditsOfTheFileDownloadedFinishIt() {
        offline()
        saved(markers = listOf(Marker(7, MarkerKind.Intro, 0, 60_000), Marker(8, MarkerKind.Credits, 3_000_000, hour), Marker(7, MarkerKind.Credits, 3_500_000, hour)))
        at(3479)
        assertEquals(3479L to false, place())
        at(3480)
        assertEquals(0L to true, place())
        assertEquals(listOf(3480L), waiting())
    }

    @Test
    fun withoutCreditsAMovieKeepsItsPlaceTo925() {
        offline()
        saved()
        at(3300)
        assertEquals(3300L to false, place())
    }

    @Test
    fun withoutCreditsAnEpisodeIsWatchedAt90() {
        offline()
        saved(ItemKind.Episode)
        at(3300)
        assertEquals(0L to true, place())
    }

    @Test
    fun goneBackALittleTheReportThatFinishedItIsTheOneThatWaits() {
        offline()
        saved()
        at(3400)
        now += 10_000
        at(3300, ProgressState.Stopped)
        assertEquals(0L to true, place())
        assertEquals(listOf(3400L), waiting())
    }

    @Test
    fun downloadedAgainItsPlaceIsKept() {
        offline()
        saved()
        at(3400)
        store.remove(key)
        saved(positionMs = 3_250_000)
        at(3260)
        assertEquals(3260L to false, place())
        assertEquals(listOf(3260L), waiting())
    }

    @Test
    fun goneBackALittleOnceTheServerIsBackTheReportThatFinishedItGoesFirst() {
        offline()
        saved()
        at(3400)
        now += 61_000
        api.reset()
        at(3300, ProgressState.Stopped)
        assertEquals(listOf(3400L, 3300L), sent())
        assertEquals(emptyList<Long>(), waiting())
        assertEquals(0L to true, place())
    }
}
