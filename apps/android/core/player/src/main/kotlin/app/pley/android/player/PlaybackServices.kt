package app.pley.android.player

import android.content.res.Resources
import app.pley.android.player.session.SavedPlaybackState

/**
 * What to play: an item of the signed-in server, and how. Small enough to
 * travel in an Intent; everything else is fetched or cached.
 */
data class PlayRequest(
    val itemId: Long,
    /** The version (file) to play; `null` lets the app pick the best one for this device. */
    val fileId: Long? = null,
    /** Where to start; `null` resumes where the profile left off, unless it was watched. */
    val startMs: Long? = null,
    val fromStart: Boolean = false,
    /**
     * The server's audio stream index, as the person picked it; `null`: the
     * server picks, in the remembered or default language, the track this
     * device plays best.
     */
    val audioIndex: Long? = null,
    /**
     * The server's subtitle stream index, `-1` for none
     * ([PlayingSession.SUBTITLES_OFF][app.pley.android.model.PlayingSession.SUBTITLES_OFF]);
     * `null` keeps the remembered or default one.
     */
    val subtitleIndex: Long? = null,
    /** A playlist, a collection or a shuffled show to keep playing from, in its order. */
    val queue: PlayQueue? = null,
    /**
     * A video on a drive plugged into the TV, by its path: it plays as it
     * is, with no server ([itemId] is [DRIVE_ITEM]).
     */
    val drivePath: String? = null,
    /** A remote on another of the profile's devices sent it here: the player says so as it starts. */
    val castFrom: CastFrom? = null,
) {
    companion object {
        /** The item a video on a drive plays as: no server's item is negative. */
        const val DRIVE_ITEM = -1L

        /** The video at [path] on a drive, from where it stopped. */
        fun drive(path: String): PlayRequest = PlayRequest(itemId = DRIVE_ITEM, drivePath = path)
    }
}

/**
 * Something a remote on another of the profile's devices sent here to play
 * (docs/API.md, "Casting"): its [device], `null` when the server can't
 * name it.
 */
data class CastFrom(val device: String?) {
    /** What the players and the shells say as it starts: "Playing from Living room TV", or from another device. */
    fun notice(resources: Resources): String =
        device?.trim()?.takeIf { it.isNotEmpty() }?.let { resources.getString(R.string.cast_playing_from, it) }
            ?: resources.getString(R.string.cast_playing_from_another)

    companion object {
        /**
         * What the shells say when a cast from another profile's remote
         * couldn't switch this device to that profile, so nothing plays, in
         * every app's words.
         */
        fun switchFailed(resources: Resources): String = resources.getString(R.string.cast_switch_failed)
    }
}

/** Where the next item comes from when this one ends. */
sealed interface PlayQueue {
    data class Playlist(val playlistId: Long) : PlayQueue

    data class Collection(val collectionId: Long) : PlayQueue

    /** A Home row of several collections of one title, played through in the row's order. */
    data class MergedCollection(val collectionIds: List<Long>) : PlayQueue

    /**
     * Shuffle: the episodes of a show or a season ([of]) in a random order
     * ([episodeIds], as the server shuffled them), each played once.
     */
    data class Shuffled(val of: Long, val episodeIds: List<Long>) : PlayQueue
}

/**
 * Starts playbacks for the player screens. [prepare] runs when someone
 * presses play, before the player screen exists, so the server's answer,
 * the details and the decoders get ready while it opens.
 */
interface PlaybackServices {
    /** Starts preparing [request]; the key the player screen finds its controller by. */
    fun prepare(request: PlayRequest): String

    /** The controller [prepare] made for [key]; `null` once it was closed (or after process death). */
    fun controller(key: String): PlaybackController?

    /** Starts again what [saved] describes, after process death: a new key. */
    fun restore(saved: SavedPlaybackState): String = prepare(saved.toPlayRequest())

    /** Ends every playback now: each one's session ends, its last reports on their way ([flush]). */
    fun closeAll() {}

    /** Waits until the reports made so far went out, the ends of those [closeAll] closed too. */
    suspend fun flush() {}

    /** Drops the reports that haven't gone out yet: a switch of profile would send them as the next profile. */
    fun drop() {}
}
