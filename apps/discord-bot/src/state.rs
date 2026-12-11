//! State shared between the Discord client and the web server.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Health flags read by `/healthz`. The Go Live check replaces its placeholder in DC6.
#[derive(Debug, Default)]
pub struct Health {
    gateway_connected: AtomicBool,
    /// Guilds whose voice watchdog is recovering or has given up. A count only: `/healthz`
    /// is public and must not reveal which guilds the bot is in.
    voice_degraded_guilds: AtomicUsize,
}

impl Health {
    pub fn gateway_connected(&self) -> bool {
        self.gateway_connected.load(Ordering::Relaxed)
    }

    pub fn set_gateway_connected(&self, connected: bool) {
        self.gateway_connected.store(connected, Ordering::Relaxed);
    }

    /// Called by a guild player when its watchdog enters or leaves a degraded phase. Each
    /// player reports only transitions, so the count stays balanced.
    pub fn set_voice_guild_degraded(&self, degraded: bool) {
        if degraded {
            self.voice_degraded_guilds.fetch_add(1, Ordering::Relaxed);
        } else {
            // Never wraps below zero, even on an unbalanced call.
            let count = &self.voice_degraded_guilds;
            let mut n = count.load(Ordering::Relaxed);
            while n > 0 {
                match count.compare_exchange_weak(n, n - 1, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => break,
                    Err(current) => n = current,
                }
            }
        }
    }

    /// Voice is healthy when the gateway is up and no guild's voice driver is failing.
    pub fn voice_ok(&self) -> bool {
        self.gateway_connected() && self.voice_degraded_guilds.load(Ordering::Relaxed) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_is_degraded_while_any_guild_is() {
        let health = Health::default();
        assert!(!health.voice_ok(), "gateway down");
        health.set_gateway_connected(true);
        assert!(health.voice_ok());
        health.set_voice_guild_degraded(true);
        health.set_voice_guild_degraded(true);
        assert!(!health.voice_ok());
        health.set_voice_guild_degraded(false);
        assert!(!health.voice_ok(), "one guild still degraded");
        health.set_voice_guild_degraded(false);
        assert!(health.voice_ok());
        health.set_voice_guild_degraded(false);
        assert!(health.voice_ok(), "no underflow");
    }
}
