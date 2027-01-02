package app.pley.android.designsystem.image

import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import app.pley.android.model.ItemKind
import app.pley.android.model.ItemSummary
import java.io.File
import kotlin.math.roundToInt
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.double
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Holds title logos to packages/tv/test/fixtures/title-logo.json, the rule
 * every app follows: the size in its box, the width asked for, the address
 * and how a logo shows as it comes (with a TV's fade).
 */
class TitleLogoTest {
    private val origin = "http://192.168.1.20:7539"

    private val fixture: JsonObject by lazy {
        val here = File("").absoluteFile
        val file = generateSequence(here) { it.parentFile }
            .map { File(it, "packages/tv/test/fixtures/title-logo.json") }
            .firstOrNull { it.isFile }
            ?: error("no packages/tv/test/fixtures/title-logo.json above $here")
        Json.parseToJsonElement(file.readText()).jsonObject
    }

    private fun JsonObject.cases(name: String) = getValue(name).jsonArray.map { it.jsonObject }

    @Test
    fun everyBoxCaseHasTheFixturesSizeAndWidth() {
        for (case in fixture.cases("box")) {
            val name = case.getValue("name").jsonPrimitive.content
            val aspect = case.getValue("aspect").takeUnless { it is JsonNull }?.jsonPrimitive?.double
            val max = case.getValue("max").jsonArray.map { it.jsonPrimitive.int }
            val out = case.getValue("out").jsonArray.map { it.jsonPrimitive.int }
            val box = DpSize(max[0].dp, max[1].dp)
            val size = TitleLogos.size(aspect, box)
            assertEquals(name, out, listOf(size.width.value.roundToInt(), size.height.value.roundToInt()))
            assertEquals(name, case.getValue("ask").jsonPrimitive.int, TitleLogos.askWidth(aspect, box).value.roundToInt())
        }
    }

    @Test
    fun everyAddressCaseIsTheFixtures() {
        for (case in fixture.cases("address")) {
            val name = case.getValue("name").jsonPrimitive.content
            val url = case.getValue("logo_url").jsonPrimitive.content
            val light = !case.getValue("dark").jsonPrimitive.boolean
            assertEquals(name, case.getValue("out").jsonPrimitive.content, TitleLogos.address(url, case.getValue("px").jsonPrimitive.int, light))
        }
    }

    @Test
    fun everyArrivalCaseIsTheFixtures() {
        for (case in fixture.cases("arrival")) {
            val name = case.getValue("name").jsonPrimitive.content
            val ms = case.getValue("ms").jsonPrimitive.long
            val arrival = TitleLogos.arrival(
                cached = case.getValue("cached").jsonPrimitive.boolean,
                late = ms >= TitleLogos.WAIT_MS,
                reduced = case.getValue("reduced").jsonPrimitive.boolean,
                fadeMillis = TitleLogos.TV_FADE_MS,
            )
            val out = case.getValue("out").jsonObject
            assertEquals(name, out.getValue("fade_ms").jsonPrimitive.int, arrival.fadeMillis)
            assertEquals(name, out.getValue("from_text").jsonPrimitive.boolean, arrival.fromText)
        }
    }

    @Test
    fun aPhoneFadesLongerAndTheSlowestTvsNever() {
        assertEquals(TitleLogos.Arrival(200, fromText = false), TitleLogos.arrival(cached = false, late = false, reduced = false, fadeMillis = TitleLogos.FADE_MS))
        assertEquals(TitleLogos.Arrival(0, fromText = true), TitleLogos.arrival(cached = false, late = true, reduced = false, fadeMillis = 0))
    }

    @Test
    fun theFormulaHoldsInThePhonesBoxes() {
        val detail = DpSize(300.dp, 96.dp)
        assertEquals(300f, TitleLogos.size(8.0, detail).width.value, 0.05f)
        assertEquals(37.5f, TitleLogos.size(8.0, detail).height.value, 0.05f)
        assertEquals(207.8f, TitleLogos.size(3.0, detail).width.value, 0.05f)
        assertEquals(76.8f, TitleLogos.size(0.3, detail).width.value, 0.05f)
        assertEquals(96f, TitleLogos.size(0.3, detail).height.value, 0.05f)
        assertEquals(3.0, TitleLogos.aspect(Double.NaN), 0.0)
    }

    @Test
    fun theToneReplacesOneTheAddressHad() {
        assertEquals("/logo?on=light", TitleLogos.toned("/logo?on=dark", light = true))
        assertEquals("/logo?on=dark", TitleLogos.toned("/logo", light = false))
    }

    @Test
    fun aLogoIsShownWhereItsTitlesNameIs() {
        val movie = ItemSummary(id = 1, libraryId = 1, kind = ItemKind.Movie, title = "Arrival", logoUrl = "/api/items/1/images/logo?v=50", logoAspect = 3.2)
        assertEquals(TitleLogo("$origin/api/items/1/images/logo?v=50", 3.2), TitleLogo.of(movie, origin))
        assertNull(TitleLogo.of(movie.copy(logoUrl = null), origin))
        assertNull(TitleLogo.of(movie.copy(logoUrl = ""), origin))
        // An episode's is its show's: only where the show's name is what is shown.
        val episode = movie.copy(kind = ItemKind.Episode, logoUrl = "/api/items/9/images/logo?v=4", logoAspect = null)
        assertNull(TitleLogo.of(episode, origin))
        assertEquals(TitleLogo("$origin/api/items/9/images/logo?v=4", null), TitleLogo.of(episode, origin, show = true))
        assertNull(TitleLogo.of(movie.copy(kind = ItemKind.Extra), origin, show = true))
    }

    @Test
    fun aLogoThatFailedIsRemembered() {
        val address = TitleLogos.address("$origin/api/items/77/images/logo?v=1", 480, light = false)
        assertFalse(TitleLogos.hasFailed(address))
        TitleLogos.markFailed(address)
        assertTrue(TitleLogos.hasFailed(address))
        assertFalse(TitleLogos.hasFailed(TitleLogos.address("$origin/api/items/77/images/logo?v=1", 480, light = true)))
    }
}
