package app.pley.android.common

import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Which language Pley is shown in: the account's, else the device's (one picked on it, else the system's), else the server language, else English. */
class LanguageTest {
    private val dutch = listOf(Locale.forLanguageTag("nl-NL"))

    @Test
    fun aTagCountsByItsLanguage() {
        assertEquals(Language.French, Language.of("fr"))
        assertEquals(Language.French, Language.of("fr-CA"))
        assertEquals(Language.Spanish, Language.of("es_ES"))
        assertEquals(Language.Spanish, Language.of(" ES-419 "))
        assertEquals(Language.English, Language.of("en-GB"))
        // Chinese is the one pair a region or script chooses, not just the first part of the tag.
        assertEquals(Language.SimplifiedChinese, Language.of("zh-CN"))
        assertEquals(Language.SimplifiedChinese, Language.of("zh-Hans"))
        assertEquals(Language.SimplifiedChinese, Language.of("zh"))
        assertEquals(Language.TraditionalChinese, Language.of("zh-TW"))
        assertEquals(Language.TraditionalChinese, Language.of("zh-Hant"))
        assertEquals(Language.TraditionalChinese, Language.of("zh-HK"))
        assertEquals(Language.TraditionalChinese, Language.of("zh-MO"))
        assertEquals(Language.Polish, Language.of("pl"))
        assertEquals(Language.Polish, Language.of("pl-PL"))
        assertEquals(Language.Polish, Language.of("pl_PL"))
        assertEquals(Language.Italian, Language.of("it"))
        assertEquals(Language.Italian, Language.of("it-IT"))
        assertEquals(Language.Italian, Language.of("IT_ch"))
        assertEquals(Language.Turkish, Language.of("tr"))
        assertEquals(Language.Turkish, Language.of("tr-TR"))
        assertEquals(Language.Turkish, Language.of("TR_tr"))
        assertEquals(Language.Japanese, Language.of("ja"))
        assertEquals(Language.Japanese, Language.of("ja-JP"))
        assertEquals(Language.Japanese, Language.of("ja_JP"))
        assertEquals(Language.Korean, Language.of("ko"))
        assertEquals(Language.Korean, Language.of("ko-KR"))
        assertEquals(Language.Korean, Language.of("ko_KR"))
        assertEquals(Language.Korean, Language.of("ko-Kore-KR"))
        assertNull(Language.of("nl"))
        assertNull(Language.of("français"))
        assertNull(Language.of(""))
        assertNull(Language.of(null))
    }

    @Test
    fun theAccountsComesFirstThenTheDevicesThenTheServersThenEnglish() {
        assertEquals(Language.Spanish, Language.pick("es", "fr", listOf(Locale.FRANCE)))
        // The device's English before the server's French; a German device's, the server's.
        assertEquals(Language.English, Language.pick(null, "fr", listOf(Locale.US)))
        assertEquals(Language.French, Language.pick(null, "fr", dutch))
        assertEquals(Language.Spanish, Language.pick(null, null, listOf(Locale.forLanguageTag("es-MX"))))
        assertEquals(Language.English, Language.pick(null, null, dutch))
        assertEquals(Language.English, Language.pick(null, null, emptyList()))
    }

    @Test
    fun aLanguagePickedOnTheDeviceComesAfterTheAccountsBeforeTheSystems() {
        assertEquals(Language.Spanish, Language.pick(null, "fr", listOf(Locale.FRANCE), picked = Language.Spanish))
        assertEquals(Language.Spanish, Language.pick(null, "fr", dutch, picked = Language.Spanish))
        assertEquals(Language.French, Language.pick("fr", "en", dutch, picked = Language.Spanish))
        // An account's language Pley doesn't have counts as none: the device's pick.
        assertEquals(Language.English, Language.pick("nl", "fr", listOf(Locale.FRANCE), picked = Language.English))
    }

    @Test
    fun aCodePleyDoesntHaveCountsAsNone() {
        assertEquals(Language.French, Language.pick("nl", "fr", dutch))
        assertEquals(Language.Spanish, Language.pick("nl", "pt", listOf(Locale.forLanguageTag("nl-NL"), Locale.forLanguageTag("es-ES"))))
        assertEquals(Language.English, Language.pick("", "xx", dutch))
    }

    @Test
    fun theDevicesFirstLanguagePleyHasIsTheDevices() {
        // A Dutch device that reads French next: French, not English.
        assertEquals(Language.French, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.forLanguageTag("fr-CA"), Locale.US)))
        assertEquals(Language.English, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.UK, Locale.FRANCE)))
        assertEquals(Language.SimplifiedChinese, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.CHINA)))
        assertEquals(Language.TraditionalChinese, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.TAIWAN)))
        assertEquals(Language.TraditionalChinese, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.forLanguageTag("zh-Hant"))))
        assertEquals(Language.Italian, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.ITALY, Locale.US)))
        assertEquals(Language.Polish, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.forLanguageTag("pl-PL"), Locale.US)))
        assertEquals(Language.Turkish, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.forLanguageTag("tr-TR"), Locale.US)))
        assertEquals(Language.Japanese, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.JAPAN, Locale.US)))
        assertEquals(Language.Korean, Language.ofDevice(listOf(Locale.forLanguageTag("nl-NL"), Locale.KOREA, Locale.US)))
        assertNull(Language.ofDevice(dutch))
    }

    @Test
    fun theDevicesRegionStaysWhereTheDeviceIsInThatLanguage() {
        val device = listOf(Locale.forLanguageTag("nl-NL"), Locale.UK, Locale.forLanguageTag("fr-CA"), Locale.forLanguageTag("zh-TW"))
        // en-GB keeps its day before the month and its 24-hour clock.
        assertEquals(Locale.UK, Language.localeOf(Language.English, device))
        assertEquals(Locale.forLanguageTag("fr-CA"), Language.localeOf(Language.French, device))
        assertEquals(Locale.forLanguageTag("es"), Language.localeOf(Language.Spanish, device))
        // The two Chineses keep their own regions, and a zh-HK device keeps HK's ways.
        assertEquals(Locale.forLanguageTag("zh-TW"), Language.localeOf(Language.TraditionalChinese, device))
        assertEquals(Locale.forLanguageTag("zh-CN"), Language.localeOf(Language.SimplifiedChinese, device))
        assertEquals(
            Locale.forLanguageTag("zh-HK"),
            Language.localeOf(Language.TraditionalChinese, listOf(Locale.forLanguageTag("zh-HK"))),
        )
        assertEquals(Locale.forLanguageTag("it"), Language.localeOf(Language.Italian, device))
        assertEquals(Locale.ITALY, Language.localeOf(Language.Italian, listOf(Locale.ITALY)))
        assertEquals(Locale.forLanguageTag("pl"), Language.localeOf(Language.Polish, device))
        assertEquals(Locale.forLanguageTag("pl-PL"), Language.localeOf(Language.Polish, listOf(Locale.forLanguageTag("pl-PL"))))
        assertEquals(Locale.forLanguageTag("tr"), Language.localeOf(Language.Turkish, device))
        assertEquals(Locale.forLanguageTag("tr-TR"), Language.localeOf(Language.Turkish, listOf(Locale.forLanguageTag("tr-TR"))))
        assertEquals(Locale.forLanguageTag("ja"), Language.localeOf(Language.Japanese, device))
        assertEquals(Locale.JAPAN, Language.localeOf(Language.Japanese, listOf(Locale.JAPAN)))
        assertEquals(Locale.forLanguageTag("ko"), Language.localeOf(Language.Korean, device))
        assertEquals(Locale.KOREA, Language.localeOf(Language.Korean, listOf(Locale.KOREA)))
    }

    @Test
    fun aTagReadsTheSameOnADeviceInTurkish() {
        // Turkish lower-cases "I" to a dotless "ı": a tag is read without the device's language.
        val before = Locale.getDefault()
        Locale.setDefault(Locale.forLanguageTag("tr-TR"))
        try {
            assertEquals(Language.TraditionalChinese, Language.of("ZH-HANT"))
            assertEquals(Language.SimplifiedChinese, Language.of("ZH-HANS"))
            assertEquals(Language.Turkish, Language.of("TR"))
            assertEquals(Language.Korean, Language.of("KO-KR"))
            assertEquals(Language.Italian, Language.of("IT"))
        } finally {
            Locale.setDefault(before)
        }
    }
}
