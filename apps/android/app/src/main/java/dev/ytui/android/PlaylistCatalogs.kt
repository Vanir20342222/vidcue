package dev.ytui.android

/**
 * YouTube Music versus YouTube (video) playlists. The Rust engine decides the catalog and
 * carries it on the card's URL host (`music.youtube.com` for Music, see
 * `vidcue_core::playlist_catalog`); this file routes and groups cards by it.
 */
internal object PlaylistCatalogs {
    const val MUSIC_SHELF = "Music"
    const val VIDEO_SHELF = "Videos"

    /** A card that opens as songs in the music player: a Music playlist or any album. */
    fun music(media: MediaCard): Boolean =
        media.collection && (media.kind == "album" || (media.kind == "playlist" && media.musicSource))

    /**
     * Client override for opening [media] as a page on [tab]: a Music collection outside the
     * Music tab asks for the Music client, so its rows arrive as songs. Otherwise the tab
     * decides, as before.
     */
    fun musicOverride(tab: Int, media: MediaCard): Boolean? = if (tab != 2 && music(media)) true else null

    /** The Library's account playlists split into a Music and a Videos shelf. */
    fun splitsByCatalog(tab: Int, request: Any): Boolean = tab == 0 && request.toString() == "Playlists"

    /** Music first, then videos; null when everything belongs to one of them. */
    fun shelves(cards: List<MediaCard>): List<Pair<String, List<MediaCard>>>? {
        val (songs, videos) = cards.partition(::music)
        return if (songs.isEmpty() || videos.isEmpty()) null
        else listOf(MUSIC_SHELF to songs, VIDEO_SHELF to videos)
    }

    /** [cards] with the playlists whose id is in [musicIds] moved to YouTube Music. */
    fun withMusicVerdicts(cards: List<MediaCard>, musicIds: Set<String>): List<MediaCard> {
        if (musicIds.isEmpty()) return cards
        return cards.map { card ->
            val id = card.value.optString("id").removePrefix("VL")
            if (card.kind == "playlist" && !card.musicSource && id in musicIds)
                MediaCard(card.value.copyJson().put("url", "https://music.youtube.com/playlist?list=$id"))
            else card
        }
    }
}
