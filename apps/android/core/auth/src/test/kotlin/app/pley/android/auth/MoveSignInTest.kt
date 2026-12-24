package app.pley.android.auth

import app.pley.android.common.Addresses
import java.util.Base64
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A sign-in moves to another address of its server only once the server
 * there proved it holds the sign-in's key (docs/API.md, "The server's
 * other addresses"): what can't prove it gets the challenge, and nothing
 * else.
 */
class MoveSignInTest {
    private val key = ByteArray(32) { 3 }
    private val proof = ServerProof(SERVER_ID, "7", Base64.getUrlEncoder().withoutPadding().encodeToString(key))
    private val store = TokenStore(MemoryShelf(), testVault())

    /** The address saved: nothing listens there any more. */
    private val saved = "http://127.0.0.1:9"

    /** The server itself, at another address. */
    private val server = pley(proves = true)

    /** Another device, which answers as the server would but for the proof. */
    private val impostor = pley(proves = false)

    /** A server answering /api/server (with the right proof when [proves]) and its metadata, recording every request. */
    private fun pley(proves: Boolean, issuerOf: (String) -> String = { it }): MockWebServer = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val here = Addresses.origin(request.requestUrl.toString())!!
                return when (request.requestUrl!!.encodedPath) {
                    "/api/server" -> {
                        val challenge = request.requestUrl!!.queryParameter("challenge")!!
                        val given = if (proves) ServerProofs.proof(key, SERVER_ID, here, challenge) else "bm90IHRoZSBwcm9vZg"
                        MockResponse().setBody(JSONObject().put("id", SERVER_ID).put("proof", given).toString())
                    }
                    ServerMetadata.PATH -> {
                        val issuer = issuerOf(here)
                        MockResponse().setHeader("Content-Type", "application/json").setBody(
                            JSONObject()
                                .put("issuer", issuer)
                                .put("authorization_endpoint", "$issuer/oauth/authorize")
                                .put("token_endpoint", "$issuer/api/oauth/token")
                                .put("revocation_endpoint", "$issuer/api/oauth/revoke")
                                .put("code_challenge_methods_supported", JSONArray(listOf("S256")))
                                .toString(),
                        )
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
    }

    private val started = mutableListOf(server, impostor)

    @After
    fun stop() = started.forEach { it.shutdown() }

    private fun signedIn(withProof: ServerProof? = proof): Tokens {
        store.save(savedTokens(saved).copy(proof = withProof))
        return Tokens(saved, store, endpointsClient())
    }

    /** Every request [this] got, as far as it got them. */
    private fun MockWebServer.requests(): List<RecordedRequest> = List(requestCount) { asked() }

    @Test
    fun theSignInMovesWhereTheServerProvesItself() = runBlocking {
        val tokens = signedIn()
        val to = issuerOf(server)
        assertTrue(tokens.moveTo(to))

        val moved = store.load(to)!!
        assertEquals(to, moved.issuer)
        assertEquals("$to/api/oauth/token", moved.tokenEndpoint)
        assertEquals("$to/api/oauth/revoke", moved.revocationEndpoint)
        // The same sign-in: its tokens and its key.
        assertEquals("pley_at_one", moved.accessToken)
        assertEquals("pley_rt_one", moved.refreshToken)
        assertEquals(proof, moved.proof)
        assertNull(store.load(saved))
        // Whoever follows the old address isn't told it signed out: it moved.
        assertTrue(tokens.signedIn.value)
        assertNull(tokens.accessToken())

        val asked = server.requests()
        assertEquals(listOf("/api/server", ServerMetadata.PATH), asked.map { it.requestUrl!!.encodedPath })
        assertTrue(asked.all { it.getHeader("Authorization") == null })
    }

    @Test
    fun anAddressThatDoesntProveItGetsNothingElse() = runBlocking {
        val tokens = signedIn()
        assertFalse(tokens.moveTo(issuerOf(impostor)))

        val asked = impostor.requests()
        assertEquals(1, asked.size)
        assertEquals("/api/server", asked[0].requestUrl!!.encodedPath)
        assertEquals("7", asked[0].requestUrl!!.queryParameter("proof_id"))
        assertNull(asked[0].getHeader("Authorization"))
        // The sign-in stays where it was.
        assertEquals("pley_at_one", store.load(saved)!!.accessToken)
        assertNull(store.load(issuerOf(impostor)))
    }

    @Test
    fun anAddressWhoseMetadataNamesAnotherIssuerIsntUsed() = runBlocking {
        val proxy = pley(proves = true) { "https://pley.example.com" }.also { started += it }
        val tokens = signedIn()
        assertFalse(tokens.moveTo(issuerOf(proxy)))
        assertEquals("pley_at_one", store.load(saved)!!.accessToken)
        assertTrue(proxy.requests().all { it.getHeader("Authorization") == null })
    }

    @Test
    fun aSignInWithoutAKeyHasNothingToProveAndStays() = runBlocking {
        val tokens = signedIn(withProof = null)
        assertFalse(tokens.moveTo(issuerOf(server)))
        assertEquals(0, server.requestCount)
        assertEquals("pley_at_one", store.load(saved)!!.accessToken)
    }

    @Test
    fun plainHttpBeyondTheHomeNetworkIsntTried() = runBlocking {
        val tokens = signedIn()
        assertFalse(tokens.moveTo("http://pley.example.com:7539"))
        assertFalse(tokens.moveTo(saved))
        assertEquals("pley_at_one", store.load(saved)!!.accessToken)
    }

    @Test
    fun anAddressWithAnotherSignInsTokensGetsNothing() = runBlocking {
        val tokens = signedIn()
        val to = issuerOf(server)
        store.save(savedTokens(to, access = "pley_at_theirs"))
        assertFalse(tokens.moveTo(to))

        assertEquals(0, server.requestCount)
        assertEquals("pley_at_one", store.load(saved)!!.accessToken)
        assertEquals("pley_at_theirs", store.load(to)!!.accessToken)
    }

    companion object {
        const val SERVER_ID = "0123456789abcdef0123456789abcdef01234567"
    }
}
