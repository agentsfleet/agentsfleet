//! A cancelled mutation closes its SQL socket before blocked work can retain locks.

use afd_db::Db;
use scopeguard::ScopeGuard;
use sqlx::{Postgres, pool::PoolConnection};

use crate::Result;

pub(in crate::run) type Connection =
    ScopeGuard<PoolConnection<Postgres>, fn(PoolConnection<Postgres>)>;

pub(super) async fn acquire(database: &Db) -> Result<Connection> {
    Ok(guard(database.acquire().await?))
}

pub(in crate::run) fn guard(connection: PoolConnection<Postgres>) -> Connection {
    scopeguard::guard(connection, discard)
}

pub(in crate::run) fn into_inner(connection: Connection) -> PoolConnection<Postgres> {
    ScopeGuard::into_inner(connection)
}

pub(super) fn recycle(connection: Connection) {
    drop(into_inner(connection));
}

fn discard(connection: PoolConnection<Postgres>) {
    drop(connection.detach());
}
