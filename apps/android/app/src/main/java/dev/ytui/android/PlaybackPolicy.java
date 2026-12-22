package dev.ytui.android;

/** The Rust MediaKind JSON contract uses lowercase names. */
final class PlaybackPolicy {
  /**
   * Playback starts as soon as {@link #START_BUFFER_MS} is buffered (startup latency is
   * unchanged), then the loader keeps 30-60 s ahead. The former 5-20 s window turned any slow CDN
   * request, network handoff or stream renewal into a visible stall.
   */
  static final int MIN_BUFFER_MS = 30_000;

  static final int MAX_BUFFER_MS = 60_000;
  static final int START_BUFFER_MS = 100;

  /** After a stall, resume with enough margin not to stall again within a second. */
  static final int REBUFFER_MS = 1_500;

  /**
   * A stream that played this long since it was last started works. Later failures get the full
   * number of automatic reconnects and refreshes again; otherwise a station or a long video stops
   * for good after a few drops, even hours apart.
   */
  static final long HEALTHY_RUN_MS = 5 * 60_000;

  /** {@code startedAt} is when the current source was handed to the player, 0 if it never played. */
  static boolean healthyRun(long startedAt, long now) {
    return startedAt > 0 && now - startedAt >= HEALTHY_RUN_MS;
  }

  /** Every automatic start must re-check visibility, including delayed handoffs. */
  static boolean mayAutoPlay(boolean uiVisible, boolean backgroundPlayback, boolean preview) {
    return uiVisible || (backgroundPlayback && !preview);
  }

  static boolean refreshableStatus(int status) {
    return status == 403 || status == 410;
  }

  /** The server answered that there is nothing to play; asking again right away cannot help. */
  static boolean goneStatus(int status) {
    return status == 404 || status == 410 || status == 451;
  }

  static boolean audioOnly(String kind) {
    return "song".equals(kind) || "station".equals(kind);
  }

  /** The save preference belongs to Music; ordinary YouTube saves retain video. */
  static boolean audioForSave(String kind, boolean musicSource, boolean audioOnlySaves) {
    return "station".equals(kind)
        || (audioOnlySaves && ("song".equals(kind) || musicSource));
  }

  static String liveTitle(CharSequence title) {
    if (title == null) return "";
    return title
        .toString()
        .codePoints()
        .limit(512)
        .map(cp -> Character.isISOControl(cp) ? ' ' : cp >= 0xd800 && cp <= 0xdfff ? 0xfffd : cp)
        .collect(StringBuilder::new, StringBuilder::appendCodePoint, StringBuilder::append)
        .toString()
        .trim();
  }

  private static String clean(String title, String fallback) {
    String clean = title.replaceAll("[\\p{Cntrl}/\\\\:*?\"<>|]", "_").trim();
    if (clean.isEmpty()) clean = fallback;
    return clean
        .codePoints()
        .limit(100)
        .collect(StringBuilder::new, StringBuilder::appendCodePoint, StringBuilder::append)
        .toString();
  }

  static String exportName(String title, String extension) {
    return clean(title, "vidcue-media") + "." + extension;
  }

  /** Playlist folder name; same rules as export names, so it never becomes a path. */
  static String folderName(String title) {
    return clean(title, "Downloaded playlist");
  }

  /** Playlist zip name, sanitized like the folder it packs. */
  static String archiveName(String title) {
    return folderName(title) + ".zip";
  }

  /**
   * Playlist exports carry a numeric prefix so the playlist order survives on any device or file
   * browser.
   */
  static String exportName(String title, String extension, int position) {
    return String.format(java.util.Locale.ROOT, "%03d - ", position + 1)
        + exportName(title, extension);
  }

  private PlaybackPolicy() {}
}
