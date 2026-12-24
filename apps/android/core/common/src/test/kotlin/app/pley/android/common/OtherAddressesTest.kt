package app.pley.android.common

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The server's other addresses (docs/API.md, "The server's other
 * addresses"), as every app reads them: the cases of the shared fixtures in
 * packages/tv/test/fixtures.
 */
class OtherAddressesTest {
    private fun fixture(name: String): JsonObject {
        val file = generateSequence(File("").absoluteFile) { it.parentFile }
            .map { File(it, "packages/tv/test/fixtures/$name") }
            .first { it.isFile }
        return Json.parseToJsonElement(file.readText()).jsonObject
    }

    private val cases = fixture("other-addresses.json")

    private fun JsonElement.strings(): List<String> = jsonArray.map { it.jsonPrimitive.content }

    @Test
    fun tailnetAddressesAreTold() {
        val all = cases.getValue("onTailnet").jsonArray
        assertTrue(all.isNotEmpty())
        for (case in all) {
            val o = case.jsonObject
            val url = o.getValue("in").jsonPrimitive.content
            assertEquals(url, o.getValue("out").jsonPrimitive.boolean, Addresses.onTailnet(url))
        }
    }

    @Test
    fun theServersAnswerIsKeptAsTheRulesSay() {
        val all = cases.getValue("keep").jsonArray
        assertTrue(all.isNotEmpty())
        for ((i, case) in all.withIndex()) {
            val o = case.jsonObject
            val answer = o["answer"].takeUnless { it is JsonNull }
            val saved = o.getValue("saved").jsonPrimitive.content
            assertEquals("case $i", o.getValue("out").strings(), Addresses.keep(saved, answer))
        }
        assertEquals(emptyList<String>(), Addresses.keep("http://192.168.1.20:7539", null))
        assertEquals(emptyList<String>(), Addresses.keep("http://192.168.1.20:7539", JsonArray(emptyList())))
    }

    @Test
    fun theOtherNetworkIsTriedFirst() {
        val all = cases.getValue("tryOrder").jsonArray
        assertTrue(all.isNotEmpty())
        for ((i, case) in all.withIndex()) {
            val o = case.jsonObject
            assertEquals(
                "case $i",
                o.getValue("out").strings(),
                Addresses.tryOrder(o.getValue("failed").jsonPrimitive.content, o.getValue("kept").strings()),
            )
        }
    }

    @Test
    fun aServerNeverMovesToPlainHttpBeyondHomeOrTheTailnet() {
        val all = cases.getValue("mayMove").jsonArray
        assertTrue(all.isNotEmpty())
        for (case in all) {
            val o = case.jsonObject
            val to = o.getValue("to").jsonPrimitive.content
            assertEquals(to, o.getValue("out").jsonPrimitive.boolean, Addresses.mayMove(to))
        }
        assertFalse(Addresses.mayMove("ftp://192.168.1.20"))
        assertFalse(Addresses.mayMove("not an address"))
    }

    @Test
    fun typedAddressesAreTriedAsTheSharedFixtureHasThem() {
        val all = fixture("addresses.json").getValue("candidates").jsonArray
        assertTrue(all.isNotEmpty())
        for (case in all) {
            val o = case.jsonObject
            val typed = o.getValue("in").jsonPrimitive.content
            assertEquals(typed, o.getValue("out").strings(), Servers.candidates(typed))
        }
    }
}
