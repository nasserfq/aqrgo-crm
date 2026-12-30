use std::{sync::Arc, time::Duration};

use anyhow::Context;
use app::{Config, Modules};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

// Sentry starts before the async runtime so it sees every thread, then the
// guard lives until the program ends and flushes queued errors on the way out.
/// Longest a single Bedrock call may take before the lead is given up on.
const BEDROCK_TIMEOUT: Duration = Duration::from_secs(40);
/// Workers that take any job; one more only sends emails and notifications.
const GENERAL_WORKERS: usize = 4;

fn main() -> anyhow::Result<()> {
    tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn".into()))
        .with(tracing_subscriber::fmt::layer())
        .with(app::telemetry::tracing_layer())
        .init();

    let cfg = Config::from_env()?;
    let _sentry = app::telemetry::init(&cfg);
    if _sentry.is_some() {
        tracing::info!("Sentry error reporting on");
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cfg))
}

async fn run(cfg: Config) -> anyhow::Result<()> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&cfg.database_url)
        .await
        .context("connecting to Postgres")?;
    app::migrate(&pool).await.context("running migrations")?;

    // AWS (SES for email, Bedrock for AI) uses the standard AWS env vars.
    let aws = if cfg.aws_enabled {
        Some(aws_config::load_from_env().await)
    } else {
        None
    };
    if aws.is_none() {
        tracing::warn!("AWS_REGION not set: emails go to the log and AI lead reading is off");
    }

    let jobs = jobs::Jobs::new(pool.clone());
    let mailer = mailer::Mailer::new(jobs.clone());
    let code_mailer: Arc<dyn auth::CodeMailer> = Arc::new(auth::MailerCodeSender {
        mailer,
        public_url: cfg.public_url.clone(),
    });
    let auth_config = auth::AuthConfig {
        allowed_emails: cfg.allowed_emails.clone(),
        review_login: cfg.review_login.clone(),
    };

    // Telegram: point the webhook at us and learn the bot's username.
    let tg_api = cfg.telegram_bot_token.clone().map(teloxide_core::Bot::new);
    let mut bot_username = None;
    if let (Some(api), Some(secret)) = (&tg_api, &cfg.telegram_webhook_secret) {
        match telegram::webhook::setup(api, &cfg.public_url, secret).await {
            Ok(name) => {
                tracing::info!(bot = %name, "telegram webhook set");
                bot_username = Some(name);
            }
            Err(e) => {
                tracing::error!(error = %e, "telegram webhook setup failed (is PUBLIC_URL reachable over https?)")
            }
        }
    }

    // WhatsApp: learn the business number for the account page's wa.me link.
    // The webhook itself is registered once, by hand, in the Meta app dashboard.
    let wa_api = cfg
        .whatsapp
        .as_ref()
        .map(|w| whatsapp::cloud::CloudApi::new(w.token.clone(), w.phone_number_id.clone()));
    let mut whatsapp_number = None;
    if let Some(api) = &wa_api {
        match api.phone_number().await {
            Ok(n) => {
                tracing::info!(number = %n, "whatsapp ready");
                whatsapp_number = Some(n);
            }
            Err(e) => {
                tracing::error!(error = %e, "whatsapp number lookup failed (check WHATSAPP_TOKEN and WHATSAPP_PHONE_NUMBER_ID)")
            }
        }
    }

    let google = match (&cfg.google_client_id, &cfg.google_client_secret) {
        (Some(id), Some(secret)) => Some(auth::web::GoogleConfig {
            client_id: id.clone(),
            client_secret: secret.clone(),
        }),
        _ => None,
    };
    let web_config = auth::web::WebConfig {
        public_url: cfg.public_url.clone(),
        google,
        telegram_bot: bot_username,
        whatsapp_number,
        apple_web_client_id: cfg.apple_web_client_id.clone(),
    };
    let mut modules = Modules::new(
        pool.clone(),
        jobs.clone(),
        code_mailer,
        auth_config.clone(),
        web_config,
        tg_api.as_ref().and(cfg.telegram_webhook_secret.clone()),
        cfg.whatsapp
            .as_ref()
            .map(|w| whatsapp::webhook::HookConfig {
                app_secret: w.app_secret.clone(),
                verify_token: w.verify_token.clone(),
            }),
    );

    // Background worker: emails, phone notifications, Telegram updates and WhatsApp messages.
    let ses = mailer::SesSender {
        client: aws.as_ref().filter(|_| cfg.mail_from.is_some()).map(|a| {
            let mut ses = aws_sdk_sesv2::config::Builder::from(a);
            if let Some(r) = cfg.ses_region.clone() {
                ses = ses.region(aws_sdk_sesv2::config::Region::new(r));
            }
            aws_sdk_sesv2::Client::from_conf(ses.build())
        }),
        from: cfg.mail_from.clone().unwrap_or_default(),
    };
    let mut worker = mailer::register(jobs.worker(), ses);
    worker = push::register(
        worker,
        modules.push.clone(),
        Arc::new(push::ExpoSender::new(cfg.expo_access_token.clone())),
    );
    let extractor: Option<Arc<dyn ai::LeadExtractor>> = aws.as_ref().map(|a| {
        let model = cfg
            .bedrock_model_id
            .clone()
            .unwrap_or_else(|| "amazon.nova-pro-v1:0".into());
        tracing::info!(%model, "AI lead reading via Amazon Bedrock");
        // A hung Bedrock call must not hold a job worker (or the app's paste
        // box) forever: give up after BEDROCK_TIMEOUT.
        let bedrock_conf = aws_sdk_bedrockruntime::config::Builder::from(a)
            .timeout_config(
                aws_config::timeout::TimeoutConfig::builder()
                    .connect_timeout(Duration::from_secs(5))
                    .operation_attempt_timeout(BEDROCK_TIMEOUT)
                    .operation_timeout(BEDROCK_TIMEOUT)
                    .build(),
            )
            .build();
        let bedrock: Arc<dyn ai::LeadExtractor> = Arc::new(ai::BedrockExtractor::new(
            aws_sdk_bedrockruntime::Client::from_conf(bedrock_conf),
            model,
        ));
        match cfg.typesafe_api_key.clone() {
            Some(key) => {
                let jev_model = cfg
                    .typesafe_model
                    .clone()
                    .unwrap_or_else(|| ai::jev::DEFAULT_MODEL.into());
                tracing::info!(model = %jev_model, "Jev judgments on incoming leads");
                let judge = Arc::new(ai::jev::JevClient::new(key, jev_model));
                Arc::new(ai::jev::JudgedExtractor::new(bedrock, judge)) as _
            }
            None => Arc::new(ai::faithful::SpellingGuard::new(bedrock)) as _,
        }
    });
    modules.extractor = extractor.clone();
    // Accounts deleted after the backup a restore came from are deleted
    // again before anyone can sign in to them (docs/privacy/pdpl.md).
    modules.erasure_log = cfg.erasure_log.clone();
    if let Some(log) = &cfg.erasure_log {
        match modules.replay_erasures(log).await {
            Ok(0) => {}
            Ok(n) => tracing::warn!(accounts = n, "re-deleted accounts restored from a backup"),
            Err(e) => tracing::error!(error = %e, "erasure log replay failed"),
        }
    } else {
        tracing::warn!("ERASURE_LOG not set: a backup restore could bring back deleted accounts");
    }
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    {
        // Personal data is kept only as long as it is needed (PDPL).
        let sweep_modules = modules.clone();
        let mut sweep_shutdown = shutdown_rx.clone();
        tokio::spawn(async move {
            loop {
                if let Err(e) = sweep_modules.retention_sweep().await {
                    tracing::warn!(error = %e, "retention sweep failed");
                }
                tokio::select! {
                    changed = sweep_shutdown.changed() => {
                        if changed.is_err() || *sweep_shutdown.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(3600)) => {}
                }
            }
        });
    }
    if tg_api.is_some() || wa_api.is_some() {
        let auth_service = modules.auth_web.service.clone();
        let bot = telegram::Bot::new(
            pool.clone(),
            auth_service,
            modules.listings.clone(),
            extractor,
        )
        .with_teams(modules.teams.service().clone())
        .with_ai_budget(modules.ai_budget.clone());
        let cleanup_bot = bot.clone();
        let cleanup_pool = pool.clone();
        let mut cleanup_shutdown = shutdown_rx.clone();
        tokio::spawn(async move {
            loop {
                if let Err(e) = cleanup_bot.cleanup().await {
                    tracing::warn!(error = %e, "draft cleanup failed");
                }
                if let Err(e) = whatsapp::webhook::cleanup(&cleanup_pool).await {
                    tracing::warn!(error = %e, "whatsapp cleanup failed");
                }
                tokio::select! {
                    changed = cleanup_shutdown.changed() => {
                        if changed.is_err() || *cleanup_shutdown.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(6 * 3600)) => {}
                }
            }
        });
        if let Some(api) = tg_api.clone() {
            worker = telegram::webhook::register(
                worker,
                bot.clone(),
                telegram::webhook::TelegramOutbox(api),
            );
        }
        if let Some(api) = wa_api.clone() {
            worker = whatsapp::webhook::register(worker, bot, whatsapp::cloud::CloudOutbox(api));
        }
    }
    // A few workers side by side, so one slow job doesn't block the rest.
    // Chat messages can wait on AI reading (and on each other, one chat at a
    // time), so one more worker is kept for emails and phone notifications
    // only: sign-in codes go out even when every other worker is busy.
    let mut workers = Vec::with_capacity(GENERAL_WORKERS + 1);
    for _ in 0..GENERAL_WORKERS {
        workers.push(tokio::spawn(worker.clone().run_until(shutdown_rx.clone())));
    }
    workers.push(tokio::spawn(
        worker
            .clone()
            .only(&[mailer::JOB_KIND, push::JOB_KIND])
            .run_until(shutdown_rx.clone()),
    ));

    let app = app::router(&modules);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", cfg.port)).await?;
    tracing::info!(port = cfg.port, url = %cfg.public_url, "AQRGO listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        // Fails only when every worker has already stopped, which is the goal.
        if shutdown_tx.send(true).is_err() {
            tracing::debug!("no job workers left to stop");
        }
    })
    .await?;
    if tokio::time::timeout(Duration::from_secs(25), async {
        for handle in workers {
            let _ = handle.await;
        }
    })
    .await
    .is_err()
    {
        tracing::warn!("timed out waiting for background workers to drain");
    }
    Ok(())
}

/// Stops on Ctrl-C or SIGTERM (what `docker stop` sends).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
    tracing::info!("shutting down");
}
