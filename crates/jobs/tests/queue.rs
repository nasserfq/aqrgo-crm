#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use jobs::{JobState, Jobs};

async fn queue() -> Jobs {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, jobs::SCHEMA, &jobs::MIGRATOR)
        .await
        .unwrap();
    Jobs::new(pool)
}

#[tokio::test]
async fn a_queued_job_runs_exactly_once_with_its_payload() {
    let q = queue().await;
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let s = seen.clone();
    let worker = q.worker().register("greet", move |p| {
        let s = s.clone();
        async move {
            s.lock()
                .unwrap()
                .push(p["name"].as_str().unwrap().to_string());
            Ok(())
        }
    });
    let id = q
        .enqueue("greet", &serde_json::json!({ "name": "ناصر" }))
        .await
        .unwrap();

    assert!(worker.run_one().await.unwrap());
    assert!(
        !worker.run_one().await.unwrap(),
        "queue should now be empty"
    );
    assert_eq!(*seen.lock().unwrap(), vec!["ناصر".to_string()]);
    assert_eq!(q.state(id).await.unwrap(), Some(JobState::Done));
}

#[tokio::test]
async fn a_failed_job_is_retried_later_not_immediately() {
    let q = queue().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let worker = q.worker().register("flaky", move |_| {
        let c = c.clone();
        async move {
            c.fetch_add(1, Ordering::SeqCst);
            Err("SES down".to_string())
        }
    });
    let id = q.enqueue("flaky", &serde_json::json!({})).await.unwrap();

    assert!(worker.run_one().await.unwrap());
    assert!(
        !worker.run_one().await.unwrap(),
        "retry must wait for its backoff"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(q.state(id).await.unwrap(), Some(JobState::Queued));
}

#[tokio::test]
async fn a_job_gives_up_after_its_last_attempt() {
    let q = queue().await;
    let worker = q
        .worker()
        .register("doomed", |_| async { Err("nope".to_string()) });
    let id = q
        .enqueue_with_attempts("doomed", &serde_json::json!({}), 1)
        .await
        .unwrap();

    assert!(worker.run_one().await.unwrap());
    assert_eq!(q.state(id).await.unwrap(), Some(JobState::Failed));
}

#[tokio::test]
async fn unknown_job_kinds_fail_instead_of_vanishing() {
    let q = queue().await;
    let worker = q.worker();
    let id = q
        .enqueue_with_attempts("mystery", &serde_json::json!({}), 1)
        .await
        .unwrap();
    assert!(worker.run_one().await.unwrap());
    assert_eq!(q.state(id).await.unwrap(), Some(JobState::Failed));
}

#[tokio::test]
async fn a_panicking_job_fails_without_killing_the_worker() {
    let q = queue().await;
    let worker = q
        .worker()
        .register("boom", |_| async { panic!("unexpected crash") })
        .register("ok", |_| async { Ok(()) });
    let bad = q
        .enqueue_with_attempts("boom", &serde_json::json!({}), 1)
        .await
        .unwrap();
    let good = q
        .enqueue_with_attempts("ok", &serde_json::json!({}), 1)
        .await
        .unwrap();

    assert!(worker.run_one().await.unwrap());
    assert_eq!(q.state(bad).await.unwrap(), Some(JobState::Failed));
    assert!(worker.run_one().await.unwrap());
    assert_eq!(q.state(good).await.unwrap(), Some(JobState::Done));
}

#[tokio::test]
async fn a_reserved_worker_only_takes_its_own_kinds() {
    let q = queue().await;
    let slow = q
        .enqueue("telegram_update", &serde_json::json!({}))
        .await
        .unwrap();
    let mail = q
        .enqueue("send_email", &serde_json::json!({}))
        .await
        .unwrap();
    let mail_worker = q
        .worker()
        .register("send_email", |_| async { Ok(()) })
        .register("telegram_update", |_| async { Ok(()) })
        .only(&["send_email"]);

    // The older bot update is skipped; the email goes straight through.
    assert!(mail_worker.run_one().await.unwrap());
    assert_eq!(q.state(mail).await.unwrap(), Some(JobState::Done));
    assert!(!mail_worker.run_one().await.unwrap());
    assert_eq!(q.state(slow).await.unwrap(), Some(JobState::Queued));
}

#[tokio::test]
async fn a_payload_with_a_nul_character_is_queued_without_it() {
    let q = queue().await;
    let seen = Arc::new(std::sync::Mutex::new(String::new()));
    let s = seen.clone();
    let worker = q.worker().register("echo", move |p| {
        let s = s.clone();
        async move {
            *s.lock().unwrap() = p["text"].as_str().unwrap().to_string();
            Ok(())
        }
    });
    // Postgres JSONB can't hold \u0000; a message containing one must not
    // fail the webhook forever.
    q.enqueue(
        "echo",
        &serde_json::json!({ "text\u{0}": "فيلا\u{0} للبيع" }),
    )
    .await
    .unwrap();
    assert!(worker.run_one().await.unwrap());
    assert_eq!(*seen.lock().unwrap(), "فيلا للبيع");
}
