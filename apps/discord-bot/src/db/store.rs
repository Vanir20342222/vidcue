//! One database writer thread (plan §6 "one writer actor"): jobs run in submission order on a
//! dedicated thread, so async code never blocks on SQLite and writes never reorder.

use std::sync::mpsc;

use rusqlite::Connection;
use tokio::sync::oneshot;

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

#[derive(Clone)]
pub struct Store {
    tx: mpsc::Sender<Job>,
}

impl Store {
    /// Takes over a migrated connection.
    pub fn spawn(mut conn: Connection) -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("dcbot-db".into())
            .spawn(move || {
                for job in rx {
                    job(&mut conn);
                }
            })?;
        Ok(Self { tx })
    }

    /// A migrated in-memory database (tests).
    #[cfg(test)]
    pub fn in_memory() -> Self {
        let mut conn = super::open_in_memory().unwrap();
        super::migrate(&mut conn).unwrap();
        Self::spawn(conn).unwrap()
    }

    /// Fire and forget; failures are logged.
    pub fn submit(
        &self,
        what: &'static str,
        job: impl FnOnce(&mut Connection) -> anyhow::Result<()> + Send + 'static,
    ) {
        let _ = self.tx.send(Box::new(move |conn| {
            if let Err(err) = job(conn) {
                tracing::warn!("database {what} failed: {err:#}");
            }
        }));
    }

    pub async fn call<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Connection) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Box::new(move |conn| {
                let _ = reply.send(job(conn));
            }))
            .map_err(|_| anyhow::anyhow!("database writer stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("database writer stopped"))?
    }
}
