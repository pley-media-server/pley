package app.pley.android.screens.item

import app.pley.android.data.AdminAccess
import app.pley.android.data.ServerAdmin
import app.pley.android.model.ItemDetail
import app.pley.android.model.ItemKind
import app.pley.android.model.ItemSummary
import app.pley.android.network.AdminApi
import app.pley.android.network.ApiException
import app.pley.android.testing.data.FakeServerAdmin
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** Deleting a title from the phone's action sheet, for an administrator who manages the server. */
@OptIn(ExperimentalCoroutinesApi::class)
class DeleteItemTest {
    private val dispatcher = UnconfinedTestDispatcher()
    private val data = FakeData()
    private val launcher = RecordingLauncher()

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun TestScope.actions(id: Long): ItemActionsViewModel {
        val model = ItemActionsViewModel(data, launcher, id, compute = dispatcher, work = CoroutineScope(dispatcher))
        backgroundScope.launch(dispatcher) { model.state.collect { } }
        return model
    }

    private val ItemActionsViewModel.ready: ItemActionsUiState.Ready get() = state.value as ItemActionsUiState.Ready

    private fun season() = ItemDetail(id = 31, libraryId = 2, kind = ItemKind.Season, title = "Season 1", parentId = 10, parentTitle = "Kestrel")

    /** A plan where these ways may delete, Radarr having the title or not. */
    private fun plan(ways: String, inService: Boolean = false) =
        """{"files":1,"bytes":1024,"ways":[$ways],"service":"radarr","in_service":$inService}"""

    private val pleyAble = """{"by":"pley","able":true}"""
    private val arrAble = """{"by":"arr","able":true}"""

    @Test
    fun `Delete is offered for a deletable title to an administrator who manages the server`() = runTest(dispatcher) {
        data.admin = FakeServerAdmin(AdminAccess.Manages)
        data.set(movie().copy(deletable = true))
        assertTrue(actions(1).ready.deletable)
        data.set(season().copy(deletable = true))
        assertTrue(actions(31).ready.deletable)
        data.set(ItemDetail(id = 10, libraryId = 2, kind = ItemKind.Show, title = "Kestrel", deletable = true))
        assertTrue("a whole show too", actions(10).ready.deletable)
    }

    @Test
    fun `Delete is offered to no one else, and for no title the server keeps`() = runTest(dispatcher) {
        data.set(movie().copy(deletable = true))
        // No server to manage (a TV), an administrator whose sign-in lacks `server`, or another account.
        for (admin in listOf(ServerAdmin.None, FakeServerAdmin(AdminAccess.SignInAgain), FakeServerAdmin(AdminAccess.None))) {
            data.admin = admin
            assertFalse(actions(1).ready.deletable)
        }
        data.admin = FakeServerAdmin(AdminAccess.Manages)
        data.set(movie(id = 2))
        assertFalse("the server didn't say it may go", actions(2).ready.deletable)
        data.set(ItemDetail(id = 40, libraryId = 2, kind = ItemKind.Track, title = "Tide", deletable = true))
        assertFalse("only movies, shows, seasons and episodes are deleted", actions(40).ready.deletable)
    }

    @Test
    fun `Delete goes once the sign-in no longer manages the server`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.Manages)
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        assertTrue(model.ready.deletable)
        server.accessState.value = AdminAccess.None
        assertFalse(model.ready.deletable)
    }

    @Test
    fun `the confirmation asks the server what deleting would do`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.Manages).apply { answer("GET /api/items/1/delete", plan("$arrAble,$pleyAble", inService = true)) }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        assertNull(model.confirmation.value)

        model.confirmDelete()

        val open = model.confirmation.value!!
        assertEquals(listOf("arr", "pley"), open.plan!!.ways.map { it.by })
        assertEquals("Radarr first, the server's default", "arr", open.firstAble)
        model.dismissDelete()
        assertNull(model.confirmation.value)
    }

    @Test
    fun `deleting sends who deletes and what becomes of it in Radarr, and tells it went`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.Manages).apply {
            answer("GET /api/items/1/delete", plan("$arrAble,$pleyAble", inService = true))
            answer("DELETE /api/items/1", null)
        }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        val deleted = mutableListOf<ItemSummary>()
        backgroundScope.launch(dispatcher) { model.deleted.collect { deleted += it } }

        model.confirmDelete()
        model.delete("pley", "remove")

        assertEquals(listOf("by" to "pley", "arr" to "remove"), server.callsTo("DELETE /api/items/1").single().query)
        assertEquals(listOf(1L to "Saltwind"), deleted.map { it.id to it.title })
        assertNull("the confirmation closes", model.confirmation.value)
        assertFalse(model.deleting.value)
    }

    @Test
    fun `Radarr is left as it is where it doesn't have the title`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.Manages).apply {
            answer("GET /api/items/1/delete", plan(pleyAble))
            answer("DELETE /api/items/1", null)
        }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)

        model.confirmDelete()
        model.delete("pley", "unmonitor")

        assertEquals(listOf("by" to "pley", "arr" to "keep"), server.callsTo("DELETE /api/items/1").single().query)
    }

    @Test
    fun `nobody deletes by a way that can't`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.Manages).apply {
            answer("GET /api/items/1/delete", plan("""$arrAble,{"by":"pley","able":false,"code":"no_write","why":"pley can't write"}"""))
            answer("DELETE /api/items/1", null)
        }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)

        model.confirmDelete()
        model.delete("pley")

        assertTrue(server.callsTo("DELETE /api/items/1").isEmpty())
    }

    @Test
    fun `files deleted before Radarr failed still leave the page`() = runTest(dispatcher) {
        val failure = ApiException(409, "arr_failed_after", "the files were deleted, but Radarr or Sonarr then failed")
        val server = FakeServerAdmin(AdminAccess.Manages).apply {
            answer("GET /api/items/1/delete", plan(pleyAble, inService = true))
            fail("DELETE /api/items/1", failure)
        }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        val events = mutableListOf<ItemEvent>()
        val deleted = mutableListOf<ItemSummary>()
        backgroundScope.launch(dispatcher) { model.events.collect { events += it } }
        backgroundScope.launch(dispatcher) { model.deleted.collect { deleted += it } }

        model.confirmDelete()
        model.delete("pley", "unmonitor")

        assertSame(failure, (events.single() as ItemEvent.Failed).error)
        assertEquals(listOf(1L), deleted.map { it.id })
    }

    @Test
    fun `a refusal that changed nothing stays in the confirmation, which asks again`() = runTest(dispatcher) {
        val refusal = ApiException(409, "no_write", "Pley can't write to this library's folders, so it can't delete their files")
        val server = FakeServerAdmin(AdminAccess.Manages).apply {
            answer("GET /api/items/1/delete", plan(pleyAble))
            fail("DELETE /api/items/1", refusal)
        }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        val events = mutableListOf<ItemEvent>()
        val deleted = mutableListOf<ItemSummary>()
        backgroundScope.launch(dispatcher) { model.events.collect { events += it } }
        backgroundScope.launch(dispatcher) { model.deleted.collect { deleted += it } }

        model.confirmDelete()
        model.delete("pley")

        assertEquals(refusal.message, model.confirmation.value?.refusal)
        assertEquals("asked again what can be done", 2, server.callsTo("GET /api/items/1/delete").size)
        assertTrue(events.isEmpty() && deleted.isEmpty())
        assertFalse(model.deleting.value)
        assertEquals(0, server.rechecks)

        // Refused for want of the scope: the app asks again who the profile is, and Delete… goes.
        server.fail("DELETE /api/items/1", ApiException(403, "insufficient_scope", "This needs the server scope.", scope = "server"))
        model.delete("pley")
        assertEquals(1, server.rechecks)
        assertNull(model.confirmation.value)
        assertEquals(1, events.size)
    }

    @Test
    fun `a delete on its way isn't sent again`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.Manages).apply {
            answer("GET /api/items/1/delete", plan(pleyAble))
            answer("DELETE /api/items/1", null)
        }
        val gate = CompletableDeferred<Unit>()
        var gated = false
        data.admin = object : ServerAdmin by server {
            override suspend fun api(): AdminApi {
                if (gated) gate.await()
                return server.api()
            }
        }
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        model.confirmDelete()
        gated = true

        model.delete("pley")
        assertTrue(model.deleting.value)
        model.delete("pley")
        gate.complete(Unit)

        assertEquals(1, server.callsTo("DELETE /api/items/1").size)
        assertFalse(model.deleting.value)
    }

    @Test
    fun `nothing is deleted where Delete isn't offered`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.SignInAgain).apply {
            answer("GET /api/items/1/delete", plan(pleyAble))
            answer("DELETE /api/items/1", null)
        }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        model.confirmDelete()
        model.delete("pley")
        assertTrue(server.calls.isEmpty())
    }
}
