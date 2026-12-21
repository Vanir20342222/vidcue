//! The next queue item, ready before the current one ends.
//!
//! As soon as a track starts, the actor resolves the item that would play after it, off the
//! actor like any load. In the last [`WARM_LEAD`] of the track it asks the backend to start
//! that item's ffmpeg and parse its first packets, so when the track ends the next one starts
//! without waiting on YouTube, ffmpeg's connect or the Ogg probe. A queue change that puts a
//! different item next simply prefetches that one instead.

use super::*;

/// How long before the end the next item's ffmpeg is started. Long enough to connect and
/// probe on a slow network, short enough that the stream's connection never idles out.
pub(super) const WARM_LEAD: Duration = Duration::from_secs(20);
/// Signed stream URLs expire after hours; an older resolution is done again.
const MAX_AGE: Duration = Duration::from_secs(2 * 3600);

pub(super) struct Prefetch {
    source: SourceRef,
    generation: u64,
    /// `None` while resolving.
    result: Option<Result<Playable, LoadError>>,
    at: Instant,
    warmed: bool,
}

impl<B: AudioBackend> Actor<B> {
    /// What plays when the current item ends on its own, if it is worth preparing.
    fn upcoming(&self) -> Option<&Entry> {
        if self.queue.loop_mode == LoopMode::Track {
            return None; // the current item repeats from its own spec
        }
        self.queue
            .upcoming
            .front()
            .filter(|e| !e.live && self.queue.current.as_ref() != Some(*e))
    }

    /// Starts resolving the next item, or warms it up near the end of the current one.
    pub(super) async fn prefetch_next(&mut self) {
        if self.direct.is_some() || !self.ready() {
            return;
        }
        let Some(next) = self.upcoming().cloned() else {
            self.drop_prefetch().await;
            return;
        };
        let stale = self.prefetch.as_ref().is_none_or(|p| {
            p.source != next.source
                || p.at.elapsed() > MAX_AGE
                // A rate limit is never cached: the real start asks again.
                || matches!(p.result, Some(Err(LoadError::RateLimited)))
        });
        if stale {
            self.drop_prefetch().await;
            self.prefetch_gen += 1;
            self.prefetch = Some(Prefetch {
                source: next.source.clone(),
                generation: self.prefetch_gen,
                result: None,
                at: Instant::now(),
                warmed: false,
            });
            let (sources, tx, generation) = (
                self.services.sources.clone(),
                self.internal_tx.clone(),
                self.prefetch_gen,
            );
            tokio::spawn(async move {
                let result = sources.playable(&next, false).await;
                let _ = tx.send(Internal::Prefetched { generation, result });
            });
            return;
        }
        self.warm().await;
    }

    pub(super) async fn on_prefetched(
        &mut self,
        generation: u64,
        result: Result<Playable, LoadError>,
    ) {
        let Some(p) = self
            .prefetch
            .as_mut()
            .filter(|p| p.generation == generation)
        else {
            return;
        };
        p.result = Some(result);
        self.warm().await;
    }

    /// In the last [`WARM_LEAD`] of a playing track, has the backend start the next one.
    async fn warm(&mut self) {
        let Some(current) = self.current.as_ref() else {
            return;
        };
        let near_end = !current.live
            && !current.paused()
            && current
                .duration
                .is_some_and(|d| current.position() + WARM_LEAD >= d);
        let Some(p) = self.prefetch.as_mut() else {
            return;
        };
        let Some(Ok(playable)) = &p.result else {
            return;
        };
        if !near_end || p.warmed || playable.live {
            return;
        }
        p.warmed = true;
        let spec = playable.spec.clone();
        self.backend.prepare(self.guild, Some(spec)).await;
    }

    async fn drop_prefetch(&mut self) {
        if let Some(p) = self.prefetch.take()
            && p.warmed
        {
            self.backend.prepare(self.guild, None).await;
        }
    }

    /// The prefetched result for `entry`, when it is the item that was prefetched.
    pub(super) fn take_prefetched(&mut self, entry: &Entry) -> Option<Result<Playable, LoadError>> {
        let p = self.prefetch.take_if(|p| {
            p.source == entry.source
                && p.at.elapsed() <= MAX_AGE
                && matches!(p.result, Some(Ok(_)) | Some(Err(LoadError::Failed(_))))
        })?;
        p.result
    }
}
