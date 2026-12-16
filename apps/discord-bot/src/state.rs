//! State shared between the Discord client and the web server.

use std::sync::atomic::{AtomicBool, Ordering};

/// Health flags read by `/healthz`. Voice/Go Live checks replace the placeholders in DC2/DC6.
#[derive(Debug, Default)]
pub struct Health {
    gateway_connected: AtomicBool,
}

impl Health {
    pub fn gateway_connected(&self) -> bool {
        self.gateway_connected.load(Ordering::Relaxed)
    }

    pub fn set_gateway_connected(&self, connected: bool) {
        self.gateway_connected.store(connected, Ordering::Relaxed);
    }
}
