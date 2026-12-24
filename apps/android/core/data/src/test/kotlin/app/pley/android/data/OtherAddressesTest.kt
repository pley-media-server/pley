package app.pley.android.data

import app.pley.android.common.SavedServer
import app.pley.android.model.PleyJson
import app.pley.android.network.ApiException
import app.pley.android.network.OfflineException
import app.pley.android.testing.data.TestData
import java.io.File
import java.net.ConnectException
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/**
 * A server whose saved address stops answering is looked for at its other
 * addresses, and moves to the first that proves it is the same server
 * (docs/API.md, "The server's other addresses").
 */
class OtherAddressesTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val home = TestData.ISSUER
    private val serve = "https://nas.tail1234.ts.net"
    private val tailnet = "http://100.101.102.103:7539"
    private val other = "http://10.0.0.5:7539"

    private val answer = PleyJson.parseToJsonElement(
        """
        {"server_id": "3f2a", "addresses": [
          {"url": "$home", "network": "local"},
          {"url": "$other", "network": "local"},
          {"url": "$serve/", "network": "tailscale"},
          {"url": "$tailnet", "network": "tailscale"},
          {"url": "http://198.51.100.7:7539", "network": "relay"}
        ]}
        """,
    )

    private suspend fun kept(data: TestData): List<String> = data.graph.servers.saved.first().single().addresses

    private fun offline() = OfflineException(ConnectException("refused"))

    @Test
    fun `the server's other addresses are kept with it once it answers`() = runTest {
        val data = signedIn(folder.newFolder()) { api.answer("serverAddresses", answer) }
        assertEquals(listOf(other, serve, tailnet), kept(data))
        assertEquals(1, data.api.calls("serverAddresses").size)
    }

    @Test
    fun `a server before them keeps none, and one that doesn't answer keeps those it had`() = runTest {
        val data = signedIn(folder.newFolder()) { api.answer("serverAddresses", answer) }
        data.api.fail("serverAddresses", offline())
        data.graph.session.refresh()
        testScheduler.runCurrent()
        assertEquals(listOf(other, serve, tailnet), kept(data))

        data.api.reset()
        data.graph.session.refresh()
        testScheduler.runCurrent()
        assertEquals(emptyList<String>(), kept(data))
    }

    @Test
    fun `nothing at the saved address, so the app moves where the server proves itself`() = runTest {
        val dir = folder.newFolder()
        val data = signedIn(dir) { api.answer("serverAddresses", answer) }
        val before = data.graph.session.session.value!!
        data.graph.libraryViews.keep(1, "list")
        testScheduler.runCurrent()

        // Away from home: the home address doesn't answer; Tailscale Serve's answers, but not as the server.
        data.unanswering += home
        data.auth.proving += tailnet
        data.api.fail("server", offline())
        data.graph.session.refresh()
        testScheduler.runCurrent()

        // The tailnet's first, the one that couldn't prove it got the challenge and nothing more, the rest untried.
        assertEquals(listOf(serve, tailnet), data.auth.challenged)
        assertEquals(tailnet, data.graph.servers.active.value)
        val saved = data.graph.servers.saved.first().single()
        assertEquals(tailnet, saved.url)
        assertEquals("Home", saved.name)
        // The address it moved from comes first among the others.
        assertEquals(listOf(home, other, serve), saved.addresses)
        assertEquals(mapOf(home to tailnet), data.graph.servers.moved.first())

        // The same sign-in, and the same profile, at the new address.
        assertTrue(data.auth.store.has(tailnet))
        assertFalse(data.auth.store.has(home))
        assertFalse(data.auth.store.has(serve))
        val session = (data.graph.session.state.value as SessionState.SignedIn).session
        assertEquals(tailnet, session.issuer)
        assertEquals(before.me, session.me)

        // What was kept by the old address follows it.
        val scope = ProfileScope(tailnet, before.me!!.id)
        assertTrue(snapshotFile(dir, scope, SnapshotKeys.ME).isFile)
        assertFalse(File(dir, "files/snapshots/${ProfileScope.serverKey(home)}").exists())
        assertEquals("list", data.graph.libraryViews.of(1))
        assertEquals(tailnet, File(dir, "files/${StartupFiles.SERVER}").readText())
    }

    @Test
    fun `an address that answers stays, whatever it answers`() = runTest {
        val data = signedIn(folder.newFolder()) { api.answer("serverAddresses", answer) }
        data.auth.proving += tailnet
        data.api.fail("server", ApiException(502, null, "bad gateway"))
        data.graph.session.refresh()
        testScheduler.runCurrent()

        assertEquals(emptyList<String>(), data.auth.challenged)
        assertEquals(home, data.graph.servers.active.value)
    }

    @Test
    fun `where nothing proves it, the server stays where it was saved`() = runTest {
        val data = signedIn(folder.newFolder()) { api.answer("serverAddresses", answer) }
        data.unanswering += home
        assertNull(data.graph.servers.reach(home))

        assertEquals(listOf(serve, tailnet, other), data.auth.challenged)
        assertEquals(home, data.graph.servers.active.value)
        assertTrue(data.auth.store.has(home))
        assertEquals(listOf(other, serve, tailnet), kept(data))
        assertEquals(emptyMap<String, String>(), data.graph.servers.moved.first())
    }

    @Test
    fun `plain http beyond home or the tailnet gets nothing, the challenge included`() = runTest {
        val internet = "http://203.0.113.7:7539"
        val data = signedIn(folder.newFolder()) {
            api.answer(
                "serverAddresses",
                PleyJson.parseToJsonElement("""{"addresses": [{"url": "$internet", "network": "local"}, {"url": "$other", "network": "local"}]}"""),
            )
        }
        data.unanswering += home
        data.auth.proving += internet
        assertNull(data.graph.servers.reach(home))

        assertEquals(listOf(other), data.auth.challenged)
        assertTrue(data.auth.store.has(home))
        assertFalse(data.auth.store.has(internet))
    }

    @Test
    fun `an address on another saved server's host is left to it`() = runTest {
        val data = signedIn(folder.newFolder()) { api.answer("serverAddresses", answer) }
        // Another server on the tailnet machine, on another port.
        data.graph.servers.use(SavedServer("http://100.101.102.103:8096", "Den", "9c1d", 0))
        data.unanswering += home
        data.auth.proving += tailnet
        assertNull(data.graph.servers.reach(home))

        assertEquals(listOf(serve, other), data.auth.challenged)
        assertTrue(data.auth.store.has(home))
        assertFalse(data.auth.store.has(tailnet))
        assertEquals(home, data.graph.servers.saved.first().single { it.name == "Home" }.url)
    }

    @Test
    fun `a screen's request without an answer looks for the server too`() = runTest {
        val data = signedIn(folder.newFolder()) { api.answer("serverAddresses", answer) }
        data.unanswering += home
        data.auth.proving += other
        data.api.fail("homeHubs", offline())
        collect(data.graph.hubs.home())
        testScheduler.runCurrent()

        assertEquals(other, data.graph.servers.active.value)
        assertEquals(other, data.graph.session.session.value?.issuer)
    }
}
