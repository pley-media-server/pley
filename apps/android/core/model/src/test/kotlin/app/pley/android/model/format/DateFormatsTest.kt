package app.pley.android.model.format

import java.io.File
import java.time.LocalDate
import java.time.LocalTime
import java.util.Locale
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * Holds Settings' Date format and Time format to
 * packages/tv/test/fixtures/date-format.json, which every app writes its
 * dates and times by: the choices and their order, English's order in each
 * region, every date in every style and form, and the clock.
 */
class DateFormatsTest {
    private val spec: JsonObject by lazy {
        val here = File("").absoluteFile
        val file = generateSequence(here) { it.parentFile }
            .map { File(it, "packages/tv/test/fixtures/date-format.json") }
            .firstOrNull { it.isFile }
            ?: error("no packages/tv/test/fixtures/date-format.json above $here")
        Json.parseToJsonElement(file.readText()).jsonObject
    }

    private fun cases(name: String) = spec.getValue(name).jsonArray.map { it.jsonObject }

    private fun JsonObject.string(name: String): String? = get(name)?.takeUnless { it is JsonNull }?.jsonPrimitive?.content

    private val forms = mapOf("full" to DateForm.Full, "long" to DateForm.Long, "short" to DateForm.Short, "weekday" to DateForm.Weekday)

    @Test
    fun theChoicesAreTheFilesInItsOrder() {
        assertEquals(spec.getValue("dateFormats").jsonArray.map { it.jsonPrimitive.content }, DateStyle.entries.map { it.code })
        assertEquals(spec.getValue("timeFormats").jsonArray.map { it.jsonPrimitive.content }, TimeStyle.entries.map { it.code })
        assertEquals(DateStyle.Auto, DateStyle.of("something else"))
        assertEquals(TimeStyle.Auto, TimeStyle.of(null))
    }

    @Test
    fun aRegionIsReadFromALanguageTag() {
        for (case in cases("regionOf")) {
            assertEquals("regionOf(${case.string("tag")})", case.string("out"), regionOf(case.string("tag")))
        }
    }

    @Test
    fun englishFollowsTheRegionsOrder() {
        for (case in cases("englishOrder")) {
            assertEquals("englishOrder(${case.string("region")})", case.string("out"), englishOrder(case.string("region")).code)
        }
    }

    @Test
    fun everyStyleWritesItsDatesInEachForm() {
        for (case in cases("dates")) {
            val day = LocalDate.parse(case.string("date"))
            val writer = DateTimeWriter(Locale.forLanguageTag(case.string("language")!!), DateStyle.of(case.string("format")))
            for ((name, form) in forms) {
                val expected = case.string(name) ?: continue
                assertEquals("${case.string("language")} ${case.string("format")} $name", expected, writer.date(day, form))
            }
        }
    }

    @Test
    fun englishAutomaticIsTheRegionsOrder() {
        for (case in cases("automaticEnglish")) {
            val day = LocalDate.parse(case.string("date"))
            val writer = DateTimeWriter(Locale.ENGLISH, DateStyle.Auto, region = case.string("region"))
            for ((name, form) in forms) {
                assertEquals("${case.string("region")} $name", case.string(name), writer.date(day, form))
            }
        }
    }

    @Test
    fun timesFollowTheTimeFormatElseTheDevice() {
        for (case in cases("times")) {
            val hours24 = uses24Hours(case.getValue("device24").jsonPrimitive.boolean, TimeStyle.of(case.string("format")))
            val time = LocalTime.parse(case.string("time"))
            assertEquals("${case.string("format")} ${case.string("time")}", case.string("out"), writeTime(time, hours24))
            assertEquals(case.string("out"), DateTimeWriter(Locale.ENGLISH, hours24 = hours24).time(time))
        }
    }

    @Test
    fun otherLanguagesNameTheMonthAsADateDoes() {
        val day = LocalDate.of(2026, 12, 5)
        assertEquals("5 grudnia 2026", DateTimeWriter(Locale.forLanguageTag("pl"), DateStyle.Dmy).date(day, DateForm.Long))
        assertEquals("5 diciembre 2026", DateTimeWriter(Locale.forLanguageTag("es"), DateStyle.Dmy).date(day, DateForm.Long))
        assertEquals("5 12月 2026", DateTimeWriter(Locale.forLanguageTag("zh-CN"), DateStyle.Dmy).date(day, DateForm.Full))
        assertEquals("21:05:09", DateTimeWriter(Locale.FRENCH, hours24 = true).time(LocalTime.of(21, 5, 9), seconds = true))
        assertEquals("9:05:09 PM", DateTimeWriter(Locale.ENGLISH).time(LocalTime.of(21, 5, 9), seconds = true))
    }
}
