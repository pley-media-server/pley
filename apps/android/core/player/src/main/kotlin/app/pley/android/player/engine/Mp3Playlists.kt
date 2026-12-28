package app.pley.android.player.engine

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.hls.playlist.DefaultHlsPlaylistParserFactory
import androidx.media3.exoplayer.hls.playlist.HlsMediaPlaylist
import androidx.media3.exoplayer.hls.playlist.HlsMultivariantPlaylist
import androidx.media3.exoplayer.hls.playlist.HlsPlaylist
import androidx.media3.exoplayer.hls.playlist.HlsPlaylistParserFactory
import androidx.media3.exoplayer.upstream.ParsingLoadable
import java.io.InputStream

/**
 * Media3's HLS playlist parsers, with MP3 known by the name the server's
 * master playlists give it. `mp4a.40.34` is MP3 (MPEG-4 audio's object type
 * 34), the name AVPlayer asks for. Media3 takes every `mp4a.40` for AAC, and
 * a playlist's word over the stream's own, so it would look for an AAC
 * decoder of a profile there is none of, and play no sound. It reads MP3
 * from `mp4a.6B`. Every other codec stays as the playlist names it.
 */
@OptIn(markerClass = [UnstableApi::class])
class Mp3Playlists(private val base: HlsPlaylistParserFactory = DefaultHlsPlaylistParserFactory()) : HlsPlaylistParserFactory {
    override fun createPlaylistParser(): ParsingLoadable.Parser<HlsPlaylist> = Mp3Named(base.createPlaylistParser())

    /** A media playlist names no codecs: Media3's parser as it is. */
    override fun createPlaylistParser(
        multivariantPlaylist: HlsMultivariantPlaylist,
        previousMediaPlaylist: HlsMediaPlaylist?,
    ): ParsingLoadable.Parser<HlsPlaylist> = base.createPlaylistParser(multivariantPlaylist, previousMediaPlaylist)

    private class Mp3Named(private val parser: ParsingLoadable.Parser<HlsPlaylist>) : ParsingLoadable.Parser<HlsPlaylist> {
        override fun parse(uri: Uri, inputStream: InputStream): HlsPlaylist {
            val playlist = parser.parse(uri, inputStream)
            return if (playlist is HlsMultivariantPlaylist) mp3Named(playlist) else playlist
        }
    }

    companion object {
        private const val MP3_IN_MPEG4 = "mp4a.40.34"
        private const val MP3 = "mp4a.6B"

        /**
         * [playlist] with its variants' MP3 under the name Media3 knows; the
         * same one when none has any. The server's sound comes with the
         * video, never as a rendition of its own.
         */
        private fun mp3Named(playlist: HlsMultivariantPlaylist): HlsMultivariantPlaylist {
            val variants = playlist.variants.map { variant ->
                val codecs = variant.format.codecs
                val named = codecs?.let(::mp3Named)
                if (named == codecs) variant else variant.copyWithFormat(variant.format.buildUpon().setCodecs(named).build())
            }
            if (variants == playlist.variants) return playlist
            return HlsMultivariantPlaylist(
                playlist.baseUri,
                playlist.tags,
                variants,
                playlist.videos,
                playlist.audios,
                playlist.subtitles,
                playlist.closedCaptions,
                playlist.muxedAudioFormat,
                playlist.muxedCaptionFormats,
                playlist.hasIndependentSegments,
                playlist.variableDefinitions,
                playlist.sessionKeyDrmInitData,
                playlist.contentSteeringInfo,
            )
        }

        /** A `CODECS` list, its MP3 named as Media3 knows it. */
        private fun mp3Named(codecs: String): String =
            codecs.split(',').joinToString(",") { if (it.trim().equals(MP3_IN_MPEG4, ignoreCase = true)) MP3 else it }
    }
}
