//! Sync storage limits: what counts against them, and what still works at the limit.
//! Needs `VIDCUE_TEST_DATABASE_URL`, like the parent module.

use super::{client, fresh_db, position, register};
use crate::{api, sync};
use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

/// Pushes one operation and returns its result.
async fn push(
    c: &super::Client,
    token: &str,
    key: &str,
    value: Option<Value>,
    clock: i64,
) -> Value {
    let op = json!({ "id": Uuid::new_v4(), "collection": "positions", "key": key, "value": value, "clock": clock });
    let (status, body) = c
        .post("/api/sync/push", Some(token), json!({ "ops": [op] }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["results"][0].clone()
}

#[tokio::test]
async fn deleted_records_free_quota_and_replacements_need_none() {
    let Some((pool, _guard)) = fresh_db().await else {
        return;
    };
    let c = client(&pool);
    let account = register(&c, &pool, "alice", false).await;
    let token = account.token.as_str();
    let (_, me) = c.get("/api/me", Some(token)).await;
    let user: Uuid = me["user_id"].as_str().unwrap().parse().unwrap();
    let now = api::now_ms();
    let (a, b) = ("youtube:aaaaaaaaaaa", "youtube:bbbbbbbbbbb");
    let at = |s| Some(position("aaaaaaaaaaa", s));
    assert_eq!(
        push(&c, token, a, at(1.0), now - 9000).await["status"],
        "applied"
    );

    let db = pool.get().await.unwrap();
    db.execute(
        "INSERT INTO sync_records (user_id, collection, key, value, clock, device_id, seq)
         SELECT $1, 'history', 'fill' || g, '{}', 1, $1, 0 FROM generate_series(2, $2::BIGINT) g",
        &[&user, &sync::MAX_RECORDS_PER_USER],
    )
    .await
    .unwrap();

    // Full: a new record is refused, but the resume position of a known video still moves.
    let new = Some(position("bbbbbbbbbbb", 1.0));
    let refused = push(&c, token, b, new.clone(), now - 8000).await;
    assert_eq!(refused["status"], "rejected", "{refused}");
    assert_eq!(
        push(&c, token, a, at(2.0), now - 7000).await["status"],
        "applied"
    );

    // Deleting makes room, although the tombstones stay for other devices.
    db.execute(
        "UPDATE sync_records SET value = NULL WHERE user_id = $1 AND key IN ('fill2', 'fill3')",
        &[&user],
    )
    .await
    .unwrap();
    assert_eq!(
        push(&c, token, b, new, now - 6000).await["status"],
        "applied"
    );

    // Tombstones are bounded: only records the server has can be deleted past the limit.
    db.execute(
        "INSERT INTO sync_records (user_id, collection, key, value, clock, device_id, seq)
         SELECT $1, 'history', 'gone' || g, NULL, 1, $1, 0 FROM generate_series(1, $2::BIGINT) g",
        &[&user, &sync::MAX_RECORDS_PER_USER],
    )
    .await
    .unwrap();
    let unknown = push(&c, token, "youtube:ccccccccccc", None, now - 5000).await;
    assert_eq!(unknown["status"], "rejected", "{unknown}");
    assert_eq!(
        push(&c, token, a, None, now - 5000).await["status"],
        "applied"
    );
}

/// A refused operation was not applied, so sending it again later must not be answered
/// as a duplicate.
#[tokio::test]
async fn a_refused_operation_can_be_sent_again() {
    let Some((pool, _guard)) = fresh_db().await else {
        return;
    };
    let c = client(&pool);
    let account = register(&c, &pool, "alice", false).await;
    let token = Some(account.token.as_str());
    let (_, me) = c.get("/api/me", token).await;
    let user: Uuid = me["user_id"].as_str().unwrap().parse().unwrap();
    let db = pool.get().await.unwrap();
    db.execute(
        "INSERT INTO sync_records (user_id, collection, key, value, clock, device_id, seq)
         SELECT $1, 'history', 'fill' || g, '{}', 1, $1, 0 FROM generate_series(1, $2::BIGINT) g",
        &[&user, &sync::MAX_RECORDS_PER_USER],
    )
    .await
    .unwrap();
    let op = json!({ "ops": [{ "id": Uuid::new_v4(), "collection": "positions",
        "key": "youtube:aaaaaaaaaaa", "value": position("aaaaaaaaaaa", 1.0), "clock": api::now_ms() }] });
    let (_, first) = c.post("/api/sync/push", token, op.clone()).await;
    assert_eq!(first["results"][0]["status"], "rejected");
    db.execute("DELETE FROM sync_records WHERE user_id = $1", &[&user])
        .await
        .unwrap();
    let (_, second) = c.post("/api/sync/push", token, op).await;
    assert_eq!(second["results"][0]["status"], "applied", "{second}");
}
