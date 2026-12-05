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
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** Deleting a title through Radarr or Sonarr from the phone's action sheet, for an administrator who manages the server. */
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

    @Test
    fun `Delete is offered for a deletable title to an administrator who manages the server`() = runTest(dispatcher) {
        data.admin = FakeServerAdmin(AdminAccess.Manages)
        data.set(movie().copy(deletable = true))
        assertTrue(actions(1).ready.deletable)
        data.set(season().copy(deletable = true))
        assertTrue(actions(31).ready.deletable)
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
        data.set(ItemDetail(id = 10, libraryId = 2, kind = ItemKind.Show, title = "Kestrel", deletable = true))
        assertFalse("Radarr and Sonarr delete movies, seasons and episodes", actions(10).ready.deletable)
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
    fun `deleting sends DELETE for the title and tells it went`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.Manages).apply { answer("DELETE /api/items/1", null) }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        val deleted = mutableListOf<ItemSummary>()
        backgroundScope.launch(dispatcher) { model.deleted.collect { deleted += it } }

        model.delete()

        assertEquals(listOf("DELETE /api/items/1"), server.calls.map { it.route })
        assertEquals(listOf(1L to "Saltwind"), deleted.map { it.id to it.title })
        assertFalse(model.deleting.value)
    }

    @Test
    fun `a refusal is told in the server's words and nothing is said deleted`() = runTest(dispatcher) {
        val refusal = ApiException(409, "not_in_arr", "Radarr doesn't have this movie.")
        val server = FakeServerAdmin(AdminAccess.Manages).apply { fail("DELETE /api/items/1", refusal) }
        data.admin = server
        data.set(movie().copy(deletable = true))
        val model = actions(1)
        val events = mutableListOf<ItemEvent>()
        val deleted = mutableListOf<ItemSummary>()
        backgroundScope.launch(dispatcher) { model.events.collect { events += it } }
        backgroundScope.launch(dispatcher) { model.deleted.collect { deleted += it } }

        model.delete()

        assertSame(refusal, (events.single() as ItemEvent.Failed).error)
        assertTrue(deleted.isEmpty())
        assertFalse(model.deleting.value)
        assertEquals("only a 403 asks again who the profile is", 0, server.rechecks)

        // Refused for want of the scope: the app asks again who the profile is, and Delete… goes.
        server.fail("DELETE /api/items/1", ApiException(403, "insufficient_scope", "This needs the server scope.", scope = "server"))
        model.delete()
        assertEquals(1, server.rechecks)
        assertEquals(2, events.size)
    }

    @Test
    fun `a delete on its way isn't sent again`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.Manages).apply { answer("DELETE /api/items/1", null) }
        val gate = CompletableDeferred<Unit>()
        data.admin = object : ServerAdmin by server {
            override suspend fun api(): AdminApi {
                gate.await()
                return server.api()
            }
        }
        data.set(movie().copy(deletable = true))
        val model = actions(1)

        model.delete()
        assertTrue(model.deleting.value)
        model.delete()
        gate.complete(Unit)

        assertEquals(1, server.callsTo("DELETE /api/items/1").size)
        assertFalse(model.deleting.value)
    }

    @Test
    fun `nothing is deleted where Delete isn't offered`() = runTest(dispatcher) {
        val server = FakeServerAdmin(AdminAccess.SignInAgain).apply { answer("DELETE /api/items/1", null) }
        data.admin = server
        data.set(movie().copy(deletable = true))
        actions(1).delete()
        assertTrue(server.calls.isEmpty())
    }
}
