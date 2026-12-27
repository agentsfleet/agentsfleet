//! Lazy single-connection holder for sequential database reads at run issue.

use afd_db::Db;
use sqlx::{PgConnection, Postgres, pool::PoolConnection};

use crate::Result;

/// Holds at most one pooled connection across sequential assignment-context
/// reads so the path checks out a single connection and releases it before any
/// external network or cross-pool work.
pub(in crate::run) struct ContextConn<'a> {
    pool: &'a Db,
    connection: Option<PoolConnection<Postgres>>,
}

impl<'a> ContextConn<'a> {
    pub(in crate::run) const fn new(pool: &'a Db) -> Self {
        Self {
            pool,
            connection: None,
        }
    }

    /// Returns the held connection, acquiring one lazily on first use.
    pub(in crate::run) async fn get(&mut self) -> Result<&mut PgConnection> {
        let connection = match self.connection {
            Some(ref mut existing) => existing,
            None => self.connection.insert(self.pool.acquire().await?),
        };
        Ok(&mut **connection)
    }

    /// Takes the held connection (or acquires one) for a transaction guard that
    /// discards the socket on cancellation.
    pub(in crate::run) async fn take_or_acquire(&mut self) -> Result<PoolConnection<Postgres>> {
        match self.connection.take() {
            Some(existing) => Ok(existing),
            None => Ok(self.pool.acquire().await?),
        }
    }

    /// Returns a recycled connection to this holder for subsequent reads.
    pub(in crate::run) fn put(&mut self, connection: PoolConnection<Postgres>) {
        self.connection = Some(connection);
    }

    /// Drops any held connection immediately before cross-pool or network I/O.
    pub(in crate::run) fn release(&mut self) {
        drop(self.connection.take());
    }
}
