package dev.ytui.android;

import android.net.Uri;
import androidx.media3.datasource.*;
import java.io.IOException;
import java.util.*;
import java.util.function.Function;

/**
 * Opens a stream URL through {@link StreamRenewal}: a renewed URL replaces the original, and a
 * refused URL is renewed and the same range opened again. Positions, lengths and the reported
 * URI stay the original ones, so the cache above keeps one identity per resource.
 */
@androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
final class RenewingDataSource implements DataSource {
  interface Renewer {
    String renew(String refused) throws IOException;
  }

  private final DataSource upstream;
  private final Function<String, String> current;
  private final Renewer renewer;
  private Uri original;

  RenewingDataSource(DataSource upstream, Function<String, String> current, Renewer renewer) {
    this.upstream = upstream;
    this.current = current;
    this.renewer = renewer;
  }

  static DataSource.Factory factory(DataSource.Factory upstream) {
    return () ->
        new RenewingDataSource(
            upstream.createDataSource(), StreamRenewal::current, StreamRenewal::renew);
  }

  @Override
  public long open(DataSpec spec) throws IOException {
    original = spec.uri;
    String url = current.apply(spec.uri.toString());
    try {
      return upstream.open(url.equals(spec.uri.toString()) ? spec : spec.withUri(Uri.parse(url)));
    } catch (IOException failure) {
      if (!StreamRenewal.refused(failure)) throw failure;
      String renewed = renewer.renew(url);
      if (renewed == null || renewed.equals(url)) throw failure;
      upstream.close();
      return upstream.open(spec.withUri(Uri.parse(renewed)));
    }
  }

  @Override
  public int read(byte[] buffer, int offset, int length) throws IOException {
    return upstream.read(buffer, offset, length);
  }

  @Override
  public Uri getUri() {
    return original == null ? upstream.getUri() : original;
  }

  @Override
  public Map<String, List<String>> getResponseHeaders() {
    return upstream.getResponseHeaders();
  }

  @Override
  public void addTransferListener(TransferListener listener) {
    upstream.addTransferListener(listener);
  }

  @Override
  public void close() throws IOException {
    try {
      upstream.close();
    } finally {
      original = null;
    }
  }
}
